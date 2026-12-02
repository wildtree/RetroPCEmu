//! Zilog Z80 SIO (Z8440 family), two channels, as far as asynchronous use goes:
//! the write and read registers, status, the modem lines and IM2 interrupts
//! (the vector on channel B, "status affects vector").
//!
//! regs:    0 = A data, 1 = A control, 2 = B data, 3 = B control
//! inputs:  cts_a, dcd_a, cts_b, dcd_b (1 = asserted; default 1)
//! outputs: int, rts_a, dtr_a, rts_b, dtr_b (1 = asserted)
//!
//! Nothing is attached to the serial lines: a character written is sent at once
//! (the transmit buffer is empty again, "all sent"), and nothing is received unless
//! a device hands bytes in with `receive`.

use emu_core::state::StateField;
use emu_core::{BuildCtx, Ctx, Device, SigId, StateIo};
use std::collections::VecDeque;

#[derive(Default)]
struct Chan {
    wr: [u8; 8],
    ptr: usize,
    rx: VecDeque<u8>,
    /// interrupt pending: receive, transmit buffer empty, external / status
    rx_ip: bool,
    tx_ip: bool,
    ext_ip: bool,
    /// "enable interrupt on next receive character" armed
    rx_first: bool,
    overrun: bool,
    cts: SigId,
    dcd: SigId,
    rts: SigId,
    dtr: SigId,
}

impl StateField for Chan {
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.wr);
        s.f(&mut self.ptr);
        s.f(&mut self.rx);
        s.f(&mut self.rx_ip);
        s.f(&mut self.tx_ip);
        s.f(&mut self.ext_ip);
        s.f(&mut self.rx_first);
        s.f(&mut self.overrun);
    }
}

pub struct Z80Sio {
    ch: [Chan; 2],
    int: SigId,
}

impl Z80Sio {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let mut mk = |n: &str, i: u32| Chan {
            cts: bc.input_listen(&format!("cts_{}", n), 1, i),
            dcd: bc.input_listen(&format!("dcd_{}", n), 1, i),
            rts: bc.output(&format!("rts_{}", n)),
            dtr: bc.output(&format!("dtr_{}", n)),
            ..Default::default()
        };
        let a = mk("a", 0);
        let b = mk("b", 1);
        Ok(Z80Sio { ch: [a, b], int: bc.output("int") })
    }

    /// A character arrives on channel `c` (0 = A, 1 = B): kept when the receiver is on.
    pub fn receive(&mut self, c: usize, v: u8, ctx: &mut Ctx) {
        let ch = &mut self.ch[c];
        if ch.wr[3] & 1 == 0 {
            return;
        }
        if ch.rx.len() >= 3 {
            ch.overrun = true;
            ch.rx.pop_back();
        }
        ch.rx.push_back(v);
        // WR1 bits 4-3: 01 first character, 10 / 11 every character
        let mode = (ch.wr[1] >> 3) & 3;
        if mode >= 2 || (mode == 1 && ch.rx_first) {
            ch.rx_ip = true;
            ch.rx_first = false;
        }
        self.update_int(ctx);
    }

    fn update_int(&self, ctx: &mut Ctx) {
        ctx.set_signal(self.int, self.pending().is_some() as u32);
    }

    /// The highest pending interrupt: (vector bits 3-1 when status affects vector).
    fn pending(&self) -> Option<u8> {
        // A receive, A transmit, A external, B receive, B transmit, B external
        let [a, b] = &self.ch;
        if a.rx_ip {
            Some(6)
        } else if a.tx_ip {
            Some(4)
        } else if a.ext_ip {
            Some(5)
        } else if b.rx_ip {
            Some(2)
        } else if b.tx_ip {
            Some(0)
        } else if b.ext_ip {
            Some(1)
        } else {
            None
        }
    }

    fn vector(&self) -> u8 {
        let base = self.ch[1].wr[2];
        // "status affects vector" (WR1 bit 2 of channel B); nothing pending: 011
        if self.ch[1].wr[1] & 4 != 0 {
            (base & 0xF1) | self.pending().unwrap_or(3) << 1
        } else {
            base
        }
    }

    fn rr0(&self, c: usize, ctx: &Ctx) -> u8 {
        let ch = &self.ch[c];
        let mut v = 0x04; // the transmit buffer is always empty
        if !ch.rx.is_empty() {
            v |= 0x01;
        }
        if c == 0 && self.pending().is_some() {
            v |= 0x02;
        }
        if ctx.signal(ch.dcd) != 0 {
            v |= 0x08;
        }
        if ctx.signal(ch.cts) != 0 {
            v |= 0x20;
        }
        v
    }

    fn lines(&self, ctx: &mut Ctx) {
        for ch in &self.ch {
            ctx.set_signal(ch.rts, (ch.wr[5] >> 1 & 1) as u32);
            ctx.set_signal(ch.dtr, (ch.wr[5] >> 7 & 1) as u32);
        }
    }

    fn channel_reset(&mut self, c: usize, ctx: &mut Ctx) {
        let ch = &mut self.ch[c];
        let keep_vector = ch.wr[2];
        ch.wr = [0; 8];
        ch.wr[2] = keep_vector;
        ch.ptr = 0;
        ch.rx.clear();
        ch.rx_ip = false;
        ch.tx_ip = false;
        ch.ext_ip = false;
        ch.rx_first = false;
        ch.overrun = false;
        self.lines(ctx);
        self.update_int(ctx);
    }

    fn control(&mut self, c: usize, v: u8, ctx: &mut Ctx) {
        let ptr = self.ch[c].ptr;
        self.ch[c].ptr = 0;
        if ptr != 0 {
            self.ch[c].wr[ptr] = v;
            if ptr == 5 {
                self.lines(ctx);
            }
            if ptr == 2 {
                // the vector is shared: written through either channel
                self.ch[1].wr[2] = v;
            }
            self.update_int(ctx);
            return;
        }
        self.ch[c].wr[0] = v;
        self.ch[c].ptr = (v & 7) as usize;
        match (v >> 3) & 7 {
            2 => self.ch[c].ext_ip = false,
            3 => self.channel_reset(c, ctx),
            4 => self.ch[c].rx_first = true,
            5 => self.ch[c].tx_ip = false,
            6 => self.ch[c].overrun = false,
            _ => {}
        }
        self.update_int(ctx);
    }
}

impl Device for Z80Sio {
    fn reset(&mut self, ctx: &mut Ctx) {
        for c in 0..2 {
            self.channel_reset(c, ctx);
        }
        self.ch[1].wr[2] = 0;
    }
    fn io_regs(&self) -> u32 {
        4
    }
    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        let c = (reg >> 1 & 1) as usize;
        if reg & 1 == 0 {
            let v = self.ch[c].rx.pop_front().unwrap_or(0);
            if self.ch[c].rx.is_empty() {
                self.ch[c].rx_ip = false;
                self.update_int(ctx);
            }
            return v;
        }
        let ptr = self.ch[c].ptr;
        self.ch[c].ptr = 0;
        match ptr {
            1 => 0x01 | (self.ch[c].overrun as u8) << 5,
            2 if c == 1 => self.vector(),
            _ => self.rr0(c, ctx),
        }
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        let c = (reg >> 1 & 1) as usize;
        if reg & 1 == 0 {
            // sent at once: the buffer is empty again
            let _ = v;
            if self.ch[c].wr[5] & 0x08 != 0 && self.ch[c].wr[1] & 0x02 != 0 {
                self.ch[c].tx_ip = true;
                self.update_int(ctx);
            }
        } else {
            self.control(c, v, ctx);
        }
    }
    fn int_ack(&mut self, ctx: &mut Ctx) -> u8 {
        let v = self.vector();
        // the acknowledged source is served: transmit / external clear here, receive
        // when the data is read
        match self.pending() {
            Some(4) => self.ch[0].tx_ip = false,
            Some(5) => self.ch[0].ext_ip = false,
            Some(0) => self.ch[1].tx_ip = false,
            Some(1) => self.ch[1].ext_ip = false,
            _ => {}
        }
        self.update_int(ctx);
        v
    }
    fn on_signal(&mut self, input: u32, _value: u32, ctx: &mut Ctx) {
        let c = input as usize;
        if self.ch[c].wr[1] & 1 != 0 {
            self.ch[c].ext_ip = true;
            self.update_int(ctx);
        }
    }
    fn query(&self, key: &str) -> Option<i64> {
        let (c, r) = key.strip_prefix("wr")?.split_once(':')?;
        let c = if c == "a" { 0 } else { 1 };
        self.ch[c].wr.get(r.parse::<usize>().ok()?).map(|v| *v as i64)
    }
    fn debug_state(&self) -> String {
        format!("A wr={:02X?} B wr={:02X?} int={:?}", self.ch[0].wr, self.ch[1].wr, self.pending())
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.ch);
    }
}

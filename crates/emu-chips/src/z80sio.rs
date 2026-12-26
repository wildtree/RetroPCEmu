//! Zilog Z80 SIO (Z8440 family), two channels, as far as asynchronous use goes:
//! the write and read registers, status, the modem lines and IM2 interrupts
//! (the vector on channel B, "status affects vector").
//!
//! regs:    0 = A data, 1 = A control, 2 = B data, 3 = B control
//! inputs:  for each channel (_a, _b): cts, dcd (1 = asserted; default 1), rxd (a new
//!          character each time the value changes; low 8 bits = data), clk (the clock on
//!          the channel's TxC and RxC in Hz; 0, the default: what is written is sent at
//!          once)
//! outputs: int, and for each channel: rts, dtr (1 = asserted), brk, txd (changes once per
//!          character; low 8 bits = data), rxfull (no room for another character), baud
//!          (the speed WR4 makes of `clk`), format (`emu_core::serial::SerialFormat::pack`)

use crate::serial::{assembled, Transmitter};
use emu_core::serial::{Parity, SerialFormat};
use emu_core::state::StateField;
use emu_core::{BuildCtx, Ctx, DevId, Device, SigId, StateIo};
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
    tx: Transmitter,
    cts: SigId,
    dcd: SigId,
    clk: SigId,
    rts: SigId,
    dtr: SigId,
    brk: SigId,
    txd: SigId,
    rxfull: SigId,
    baud: SigId,
    format: SigId,
}

const BITS: [u8; 4] = [5, 7, 6, 8];
// what an input is (+ the channel)
const IN_LINE: u32 = 0;
const IN_RXD: u32 = 2;
const IN_CLK: u32 = 4;

impl Chan {
    /// WR4 bits 7-6 the clock's divisor, 3-2 the stop bits, 1-0 the parity; WR5 bits 6-5
    /// the data bits.
    fn line_format(&self, ctx: &Ctx) -> SerialFormat {
        SerialFormat {
            baud: ctx.signal(self.clk) / [1, 16, 32, 64][self.wr[4] as usize >> 6],
            data_bits: BITS[self.wr[5] as usize >> 5 & 3],
            parity: match self.wr[4] & 3 {
                1 => Parity::Odd,
                3 => Parity::Even,
                _ => Parity::None,
            },
            stop_half_bits: [2, 2, 3, 4][self.wr[4] as usize >> 2 & 3],
        }
    }

    /// Auto enables (WR3 bit 5): CTS holds the transmitter, DCD the receiver.
    fn enabled(&self, line: SigId, ctx: &Ctx) -> bool {
        self.wr[3] & 0x20 == 0 || ctx.signal(line) != 0
    }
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
        s.f(&mut self.tx);
    }
}

pub struct Z80Sio {
    id: DevId,
    ch: [Chan; 2],
    int: SigId,
}

impl Z80Sio {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let mut mk = |n: &str, i: u32| Chan {
            cts: bc.input_listen(&format!("cts_{}", n), 1, IN_LINE + i),
            dcd: bc.input_listen(&format!("dcd_{}", n), 1, IN_LINE + i),
            clk: bc.input_listen(&format!("clk_{}", n), 0, IN_CLK + i),
            rts: bc.output(&format!("rts_{}", n)),
            dtr: bc.output(&format!("dtr_{}", n)),
            brk: bc.output(&format!("brk_{}", n)),
            txd: bc.output(&format!("txd_{}", n)),
            rxfull: bc.output(&format!("rxfull_{}", n)),
            baud: bc.output(&format!("baud_{}", n)),
            format: bc.output(&format!("format_{}", n)),
            ..Default::default()
        };
        let a = mk("a", 0);
        let b = mk("b", 1);
        bc.input_listen("rxd_a", 0, IN_RXD);
        bc.input_listen("rxd_b", 0, IN_RXD + 1);
        Ok(Z80Sio { id: bc.id, ch: [a, b], int: bc.output("int") })
    }

    /// A character arrives on channel `c` (0 = A, 1 = B): kept when the receiver is on.
    pub fn receive(&mut self, c: usize, v: u8, ctx: &mut Ctx) {
        let ch = &mut self.ch[c];
        if ch.wr[3] & 1 == 0 || !ch.enabled(ch.dcd, ctx) {
            return;
        }
        let v = assembled(v, BITS[ch.wr[3] as usize >> 6], ch.line_format(ctx).parity);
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
        for ch in &self.ch {
            ctx.set_signal(ch.rxfull, (ch.rx.len() >= 3) as u32);
        }
    }

    /// Start on the waiting character, when nothing is in its way. The buffer is empty
    /// then, which is what the transmit interrupt says.
    fn send(&mut self, c: usize, ctx: &mut Ctx) {
        let ch = &mut self.ch[c];
        if ch.wr[5] & 0x08 == 0 || !ch.enabled(ch.cts, ctx) {
            return;
        }
        if ctx.signal(ch.clk) == 0 {
            let Some(v) = ch.tx.buf.take() else { return };
            ch.tx.put(v, ch.txd, ctx);
        } else {
            let Some(t) = ch.tx.start(&ch.line_format(ctx)) else { return };
            ctx.schedule_in(self.id, c as u32, t);
        }
        if ch.wr[1] & 0x02 != 0 {
            ch.tx_ip = true;
        }
        self.update_int(ctx);
    }

    /// The highest pending interrupt: (vector bits 3-1 when status affects vector).
    fn pending(&self) -> Option<u8> {
        // A receive (7: with an error), A transmit, A external, B the same
        let [a, b] = &self.ch;
        if a.rx_ip {
            Some(6 | a.overrun as u8)
        } else if a.tx_ip {
            Some(4)
        } else if a.ext_ip {
            Some(5)
        } else if b.rx_ip {
            Some(2 | b.overrun as u8)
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
        let mut v = if ch.tx.buf.is_none() { 0x04 } else { 0 };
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
            ctx.set_signal(ch.brk, (ch.wr[5] >> 4 & 1) as u32);
            let f = ch.line_format(ctx);
            ctx.set_signal(ch.baud, f.baud);
            ctx.set_signal(ch.format, f.pack());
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
        ch.tx.clear();
        ctx.cancel(self.id, c as u32);
        self.lines(ctx);
        self.update_int(ctx);
    }

    fn control(&mut self, c: usize, v: u8, ctx: &mut Ctx) {
        let ptr = self.ch[c].ptr;
        self.ch[c].ptr = 0;
        if ptr != 0 {
            self.ch[c].wr[ptr] = v;
            if ptr >= 3 {
                self.lines(ctx);
                self.send(c, ctx);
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
            }
            self.update_int(ctx);
            return v;
        }
        let ptr = self.ch[c].ptr;
        self.ch[c].ptr = 0;
        match ptr {
            1 => self.ch[c].tx.idle() as u8 | (self.ch[c].overrun as u8) << 5,
            2 if c == 1 => self.vector(),
            _ => self.rr0(c, ctx),
        }
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        let c = (reg >> 1 & 1) as usize;
        if reg & 1 == 0 {
            self.ch[c].tx.buf = Some(v);
            self.ch[c].tx_ip = false;
            self.update_int(ctx);
            self.send(c, ctx);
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
    fn on_signal(&mut self, input: u32, value: u32, ctx: &mut Ctx) {
        let c = (input & 1) as usize;
        match input & !1 {
            IN_RXD => return self.receive(c, value as u8, ctx),
            IN_CLK => {
                self.lines(ctx);
                return self.send(c, ctx);
            }
            _ => self.send(c, ctx),
        }
        if self.ch[c].wr[1] & 1 != 0 {
            self.ch[c].ext_ip = true;
            self.update_int(ctx);
        }
    }
    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        let ch = &mut self.ch[tag as usize];
        ch.tx.sent(ch.txd, ctx);
        self.send(tag as usize, ctx);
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

//! Zilog Z8530 SCC (serial communications controller), register level, with an
//! optional serial mouse on channel B (the X68000's).
//!
//! regs:    0 channel B control, 1 channel B data, 2 channel A control, 3
//!          channel A data. A control write sets the register pointer (WR0 bits
//!          2-0, bit 3 the high half) and the next control access reaches that
//!          register; the data ports are WR8 / RR8.
//! inputs:  for each channel (_a, _b): cts, dcd (1 = asserted; default 1), rxd (a new
//!          character each time the value changes; low 8 bits = data)
//! outputs: int (an enabled interrupt is pending and WR9 MIE is set), and for each
//!          channel: rts, dtr (1 = asserted), brk, txd (changes once per character; low 8
//!          bits = data), rxfull (no room for another character), baud, format
//!          (`emu_core::serial::SerialFormat::pack`)
//! params:  clock_hz (the clock on PCLK and RTxC; 0, the default: what is written is sent
//!          at once), mouse (false: channel B's receiver gets a mouse's 3-byte packets: one
//!          is sent each time WR5's RTS bit goes from 1 to 0, as the X68000's IOCS
//!          asks for it: buttons (bit 0 left, bit 1 right, bits 4 / 5 X / Y
//!          overflow), X and Y movement)
//!
//! Asynchronous use only: the speed is the baud rate generator's (WR12, WR13; WR14 bit
//! 0) or the clock itself, divided as WR4 says. Received characters raise channel
//! interrupts as WR1 asks (the first or every character). The acknowledge (`int_ack`) answers WR2, with the status in bits 3-1
//! when WR9 VIS is set (bits 6-4 with WR9 bit 4).

use crate::serial::{assembled, Transmitter};
use emu_core::host::{MOUSE_LEFT, MOUSE_RIGHT};
use emu_core::serial::{Parity, SerialFormat};
use emu_core::{BuildCtx, Ctx, DevId, Device, SigId, StateIo, MS};
use std::collections::VecDeque;

#[derive(Clone, Default)]
struct Chan {
    wr: [u8; 16],
    ptr: u8,
    rx: VecDeque<u8>,
    rx_ip: bool,
    tx_ip: bool,
    /// the transmit buffer became empty since the interrupt was last reset
    tx_empty: bool,
    tx: Transmitter,
    /// CTS or DCD changed, one WR15 watches
    ext_ip: bool,
    overrun: bool,
}

const BITS: [u8; 4] = [5, 7, 6, 8];

impl Chan {
    /// WR4 bits 7-6 the clock's divisor, 3-2 the stop bits, 1-0 the parity; WR5 bits 6-5
    /// the data bits.
    fn line_format(&self, clock: u32) -> SerialFormat {
        let clock = if self.wr[14] & 1 != 0 { clock / 2 / (u16::from_le_bytes([self.wr[12], self.wr[13]]) as u32 + 2) } else { clock };
        SerialFormat {
            baud: clock / [1, 16, 32, 64][self.wr[4] as usize >> 6],
            data_bits: BITS[self.wr[5] as usize >> 5 & 3],
            parity: match self.wr[4] & 3 {
                1 => Parity::Odd,
                3 => Parity::Even,
                _ => Parity::None,
            },
            stop_half_bits: [2, 2, 3, 4][self.wr[4] as usize >> 2 & 3],
        }
    }
}

struct Pins {
    cts: SigId,
    dcd: SigId,
    rts: SigId,
    dtr: SigId,
    brk: SigId,
    txd: SigId,
    rxfull: SigId,
    baud: SigId,
    format: SigId,
}

pub struct Z8530 {
    id: DevId,
    int_out: SigId,
    ch: [Chan; 2],
    pins: [Pins; 2],
    clock: u32,
    mouse: bool,
    dx: i32,
    dy: i32,
    buttons: u32,
}

const EV_MOUSE: u32 = 0;
const EV_SENT: u32 = 2; // + the channel
// what an input is (+ the channel)
const IN_CTS: u32 = 0;
const IN_DCD: u32 = 2;
const IN_RXD: u32 = 4;

impl Z8530 {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let mouse = bc.bool("mouse", false);
        if mouse {
            bc.w.mouse = true;
        }
        let clock = bc.int("clock_hz", 0) as u32;
        let mut mk = |n: &str, i: u32| {
            bc.input_listen(&format!("rxd_{}", n), 0, IN_RXD + i);
            Pins {
                cts: bc.input_listen(&format!("cts_{}", n), 1, IN_CTS + i),
                dcd: bc.input_listen(&format!("dcd_{}", n), 1, IN_DCD + i),
                rts: bc.output(&format!("rts_{}", n)),
                dtr: bc.output(&format!("dtr_{}", n)),
                brk: bc.output(&format!("brk_{}", n)),
                txd: bc.output(&format!("txd_{}", n)),
                rxfull: bc.output(&format!("rxfull_{}", n)),
                baud: bc.output(&format!("baud_{}", n)),
                format: bc.output(&format!("format_{}", n)),
            }
        };
        let pins = [mk("a", 0), mk("b", 1)];
        Ok(Z8530 { id: bc.id, int_out: bc.output("int"), ch: [Chan::default(), Chan::default()], pins, clock, mouse, dx: 0, dy: 0, buttons: 0 })
    }

    /// index 0 = channel A, 1 = channel B
    fn chan_of(reg: u32) -> usize {
        if reg < 2 { 1 } else { 0 }
    }

    fn mie(&self) -> bool {
        self.ch[0].wr[9] & 0x08 != 0
    }

    /// The highest interrupt pending: (channel, kind) with kind 0 Tx, 1 external / status,
    /// 2 Rx, 3 Rx with an error.
    fn pending(&self) -> Option<(usize, u8)> {
        if !self.mie() {
            return None;
        }
        for c in 0..2 {
            if self.ch[c].rx_ip {
                return Some((c, 2 | self.ch[c].overrun as u8));
            }
            if self.ch[c].tx_ip {
                return Some((c, 0));
            }
            if self.ch[c].ext_ip && self.ch[c].wr[1] & 1 != 0 {
                return Some((c, 1));
            }
        }
        None
    }

    fn update_int(&mut self, ctx: &mut Ctx) {
        for c in 0..2 {
            let ch = &mut self.ch[c];
            let rx_mode = (ch.wr[1] >> 3) & 3;
            ch.rx_ip = !ch.rx.is_empty() && rx_mode != 0;
            ch.tx_ip = ch.tx_empty && ch.wr[1] & 0x02 != 0;
            ctx.set_signal(self.pins[c].rxfull, (ch.rx.len() >= 3) as u32);
        }
        ctx.set_signal(self.int_out, self.pending().is_some() as u32);
    }

    /// The lines and the speed, as the registers have them.
    fn lines(&self, ctx: &mut Ctx) {
        for (ch, p) in self.ch.iter().zip(&self.pins) {
            ctx.set_signal(p.rts, (ch.wr[5] >> 1 & 1) as u32);
            ctx.set_signal(p.dtr, (ch.wr[5] >> 7 & 1) as u32);
            ctx.set_signal(p.brk, (ch.wr[5] >> 4 & 1) as u32);
            let f = ch.line_format(self.clock);
            ctx.set_signal(p.baud, f.baud);
            ctx.set_signal(p.format, f.pack());
        }
    }

    /// Start on the waiting character, when nothing is in its way (WR3 bit 5, auto
    /// enables: CTS off is). The buffer is empty then, which is what the transmit
    /// interrupt says.
    fn send(&mut self, c: usize, ctx: &mut Ctx) {
        let (ch, p) = (&mut self.ch[c], &self.pins[c]);
        if self.clock == 0 {
            let Some(v) = ch.tx.buf.take() else { return };
            ch.tx.put(v, p.txd, ctx);
        } else {
            if ch.wr[5] & 0x08 == 0 || (ch.wr[3] & 0x20 != 0 && ctx.signal(p.cts) == 0) {
                return;
            }
            let Some(t) = ch.tx.start(&ch.line_format(self.clock)) else { return };
            ctx.schedule_in(self.id, EV_SENT + c as u32, t);
        }
        ch.tx_empty = true;
        self.update_int(ctx);
    }

    /// A character arrives: kept when the receiver is on.
    fn receive(&mut self, c: usize, v: u8, ctx: &mut Ctx) {
        let ch = &mut self.ch[c];
        if ch.wr[3] & 1 == 0 || (ch.wr[3] & 0x20 != 0 && ctx.signal(self.pins[c].dcd) == 0) {
            return;
        }
        if ch.rx.len() >= 3 {
            ch.overrun = true;
            ch.rx.pop_back();
        }
        ch.rx.push_back(assembled(v, BITS[ch.wr[3] as usize >> 6], ch.line_format(self.clock).parity));
        self.update_int(ctx);
    }

    fn rr(&mut self, c: usize, r: u8, ctx: &Ctx) -> u8 {
        let ch = &self.ch[c];
        match r {
            0 => {
                (!ch.rx.is_empty()) as u8
                    | (ch.tx.buf.is_none() as u8) << 2
                    | ((ctx.signal(self.pins[c].dcd) != 0) as u8) << 3
                    | ((ctx.signal(self.pins[c].cts) != 0) as u8) << 5
            }
            1 => ch.tx.idle() as u8 | (ch.overrun as u8) << 5,
            2 => {
                if c == 1 {
                    self.vector()
                } else {
                    self.ch[0].wr[2]
                }
            }
            3 => {
                if c != 0 {
                    return 0;
                }
                let a = &self.ch[0];
                let b = &self.ch[1];
                ((a.rx_ip as u8) << 5) | ((a.tx_ip as u8) << 4) | ((a.ext_ip as u8) << 3) | ((b.rx_ip as u8) << 2) | ((b.tx_ip as u8) << 1) | b.ext_ip as u8
            }
            8 => self.read_data(c),
            10 => 0,
            12 => ch.wr[12],
            13 => ch.wr[13],
            15 => ch.wr[15],
            _ => 0,
        }
    }

    fn read_data(&mut self, c: usize) -> u8 {
        self.ch[c].rx.pop_front().unwrap_or(0)
    }

    /// The interrupt vector (WR2), with the status of the pending interrupt.
    fn vector(&self) -> u8 {
        let v = self.ch[0].wr[2];
        let wr9 = self.ch[0].wr[9];
        let status: u8 = match self.pending() {
            // V3-V1: B Tx 000, B ext 001, B Rx 010, B special 011, A Tx 100, A ext 101, A Rx 110, A special 111
            Some((1, kind)) => kind,
            Some((_, kind)) => 4 | kind,
            None => 3,
        };
        if wr9 & 0x01 == 0 {
            return v;
        }
        if wr9 & 0x10 != 0 {
            // status high: bits 6-4, in reversed order
            let s = ((status & 1) << 2) | (status & 2) | ((status >> 2) & 1);
            (v & 0x8F) | (s << 4)
        } else {
            (v & 0xF1) | (status << 1)
        }
    }

    fn wr(&mut self, c: usize, r: u8, v: u8, ctx: &mut Ctx) {
        match r {
            0 => {
                self.ch[c].ptr = (v & 7) | if v & 0x38 == 0x08 { 8 } else { 0 };
                match (v >> 3) & 7 {
                    2 => self.ch[c].ext_ip = false,
                    5 => self.ch[c].tx_empty = false, // reset Tx interrupt pending
                    6 => self.ch[c].overrun = false,
                    _ => {}
                }
                return self.update_int(ctx);
            }
            2 | 9 => {
                // shared by both channels
                if r == 9 {
                    match v >> 6 {
                        1 => self.channel_reset(1, ctx),
                        2 => self.channel_reset(0, ctx),
                        3 => {
                            self.channel_reset(0, ctx);
                            self.channel_reset(1, ctx);
                        }
                        _ => {}
                    }
                }
                self.ch[0].wr[r as usize] = v;
                self.ch[1].wr[r as usize] = v;
            }
            5 => {
                let old = self.ch[c].wr[5];
                self.ch[c].wr[5] = v;
                if self.mouse && c == 1 && old & 0x02 != 0 && v & 0x02 == 0 {
                    // the mouse answers a little later
                    ctx.schedule_in(self.id, EV_MOUSE, MS / 2);
                }
            }
            8 => {
                self.ch[c].tx.buf = Some(v);
                self.ch[c].tx_empty = false;
            }
            _ => self.ch[c].wr[r as usize] = v,
        }
        self.lines(ctx);
        self.send(c, ctx);
        self.update_int(ctx);
    }

    fn channel_reset(&mut self, c: usize, ctx: &mut Ctx) {
        // the transmitter's count goes on, so that whoever hears `txd` hears the next one
        let mut tx = std::mem::take(&mut self.ch[c].tx);
        tx.clear();
        self.ch[c] = Chan { tx, ..Default::default() };
        ctx.cancel(self.id, EV_SENT + c as u32);
        self.lines(ctx);
    }

    fn send_mouse(&mut self, ctx: &mut Ctx) {
        let clamp = |v: i32| v.clamp(-128, 127);
        let (dx, dy) = (clamp(self.dx), clamp(self.dy));
        let mut st = 0u8;
        if self.buttons & MOUSE_LEFT != 0 {
            st |= 1;
        }
        if self.buttons & MOUSE_RIGHT != 0 {
            st |= 2;
        }
        if self.dx != dx {
            st |= if self.dx > 0 { 0x10 } else { 0x20 };
        }
        if self.dy != dy {
            st |= if self.dy > 0 { 0x40 } else { 0x80 };
        }
        self.dx -= dx;
        self.dy -= dy;
        self.ch[1].rx.extend([st, dx as u8, dy as u8]);
        self.update_int(ctx);
    }
}

impl Device for Z8530 {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.channel_reset(0, ctx);
        self.channel_reset(1, ctx);
        self.update_int(ctx);
    }
    fn io_regs(&self) -> u32 {
        4
    }
    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        let c = Self::chan_of(reg);
        let v = if reg & 1 != 0 {
            self.read_data(c)
        } else {
            let p = std::mem::take(&mut self.ch[c].ptr);
            self.rr(c, p, ctx)
        };
        self.update_int(ctx);
        v
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        let c = Self::chan_of(reg);
        if reg & 1 != 0 {
            self.wr(c, 8, v, ctx);
        } else {
            let p = std::mem::take(&mut self.ch[c].ptr);
            self.wr(c, p, v, ctx);
        }
    }
    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        if tag == EV_MOUSE {
            return self.send_mouse(ctx);
        }
        let c = (tag - EV_SENT) as usize;
        self.ch[c].tx.sent(self.pins[c].txd, ctx);
        self.send(c, ctx);
    }
    fn on_signal(&mut self, input: u32, value: u32, ctx: &mut Ctx) {
        let c = (input & 1) as usize;
        if input >= IN_RXD {
            return self.receive(c, value as u8, ctx);
        }
        // WR15: bit 3 watches DCD, bit 5 CTS
        if self.ch[c].wr[15] & (if input < IN_DCD { 0x20 } else { 0x08 }) != 0 {
            self.ch[c].ext_ip = true;
        }
        self.send(c, ctx);
        self.update_int(ctx);
    }
    fn mouse_event(&mut self, dx: i32, dy: i32, buttons: u32, _ctx: &mut Ctx) -> bool {
        if !self.mouse {
            return false;
        }
        self.dx += dx;
        self.dy += dy;
        self.buttons = buttons;
        true
    }
    fn int_ack(&mut self, _ctx: &mut Ctx) -> u8 {
        self.vector()
    }
    fn debug_state(&self) -> String {
        format!("A: WR={:02X?} rx={} | B: WR={:02X?} rx={}", self.ch[0].wr, self.ch[0].rx.len(), self.ch[1].wr, self.ch[1].rx.len())
    }
    fn state(&mut self, s: &mut StateIo) {
        for c in &mut self.ch {
            s.f(&mut c.wr);
            s.f(&mut c.ptr);
            s.f(&mut c.tx_empty);
            s.f(&mut c.tx);
            s.f(&mut c.ext_ip);
            s.f(&mut c.overrun);
            let mut rx: Vec<u8> = c.rx.iter().copied().collect();
            s.f(&mut rx);
            c.rx = rx.into();
        }
        s.f(&mut self.dx);
        s.f(&mut self.dy);
        s.f(&mut self.buttons);
    }
}

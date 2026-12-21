//! Zilog Z8530 SCC (serial communications controller), register level, with an
//! optional serial mouse on channel B (the X68000's).
//!
//! regs:    0 channel B control, 1 channel B data, 2 channel A control, 3
//!          channel A data. A control write sets the register pointer (WR0 bits
//!          2-0, bit 3 the high half) and the next control access reaches that
//!          register; the data ports are WR8 / RR8.
//! outputs: int (an enabled interrupt is pending and WR9 MIE is set)
//! params:  mouse (false: channel B's receiver gets a mouse's 3-byte packets: one
//!          is sent each time WR5's RTS bit goes from 1 to 0, as the X68000's IOCS
//!          asks for it: buttons (bit 0 left, bit 1 right, bits 4 / 5 X / Y
//!          overflow), X and Y movement)
//!
//! Received characters raise channel interrupts as WR1 asks (the first or
//! every character); transmitted ones go nowhere and leave the buffer empty at
//! once. The acknowledge (`int_ack`) answers WR2, with the status in bits 3-1
//! when WR9 VIS is set (bits 6-4 with WR9 bit 4).

use emu_core::host::{MOUSE_LEFT, MOUSE_RIGHT};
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
}

pub struct Z8530 {
    id: DevId,
    int_out: SigId,
    ch: [Chan; 2],
    mouse: bool,
    dx: i32,
    dy: i32,
    buttons: u32,
}

const EV_MOUSE: u32 = 0;

impl Z8530 {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let mouse = bc.bool("mouse", false);
        if mouse {
            bc.w.mouse = true;
        }
        Ok(Z8530 { id: bc.id, int_out: bc.output("int"), ch: [Chan::default(), Chan::default()], mouse, dx: 0, dy: 0, buttons: 0 })
    }

    /// index 0 = channel A, 1 = channel B
    fn chan_of(reg: u32) -> usize {
        if reg < 2 { 1 } else { 0 }
    }

    fn mie(&self) -> bool {
        self.ch[0].wr[9] & 0x08 != 0
    }

    /// The highest interrupt pending: (channel, kind) with kind 0 Tx, 2 Rx.
    fn pending(&self) -> Option<(usize, u8)> {
        if !self.mie() {
            return None;
        }
        for c in 0..2 {
            if self.ch[c].rx_ip {
                return Some((c, 2));
            }
            if self.ch[c].tx_ip {
                return Some((c, 0));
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
        }
        ctx.set_signal(self.int_out, self.pending().is_some() as u32);
    }

    fn rr(&mut self, c: usize, r: u8) -> u8 {
        let ch = &self.ch[c];
        match r {
            0 => (!ch.rx.is_empty()) as u8 | 0x04 | 0x08 | 0x20,
            1 => 0x01,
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
                ((a.rx_ip as u8) << 5) | ((a.tx_ip as u8) << 4) | ((b.rx_ip as u8) << 2) | ((b.tx_ip as u8) << 1)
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
            Some((1, 0)) => 0,
            Some((1, _)) => 2,
            Some((0, 0)) => 4,
            Some((_, _)) => 6,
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
                if (v >> 3) & 7 == 5 {
                    // reset Tx interrupt pending
                    self.ch[c].tx_empty = false;
                }
                return self.update_int(ctx);
            }
            2 | 9 => {
                // shared by both channels
                if r == 9 {
                    match v >> 6 {
                        1 => self.ch[1] = Chan::default(),
                        2 => self.ch[0] = Chan::default(),
                        3 => {
                            self.ch = [Chan::default(), Chan::default()];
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
                self.ch[c].tx_empty = true;
            }
            _ => self.ch[c].wr[r as usize] = v,
        }
        self.update_int(ctx);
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
        self.ch = [Chan::default(), Chan::default()];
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
            self.rr(c, p)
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
    fn on_event(&mut self, _tag: u32, ctx: &mut Ctx) {
        self.send_mouse(ctx);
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
            let mut rx: Vec<u8> = c.rx.iter().copied().collect();
            s.f(&mut rx);
            c.rx = rx.into();
        }
        s.f(&mut self.dx);
        s.f(&mut self.dy);
        s.f(&mut self.buttons);
    }
}

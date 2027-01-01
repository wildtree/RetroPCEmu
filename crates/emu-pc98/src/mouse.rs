//! PC-9801 bus mouse interface: an 8255 (7FD9h port A, 7FDBh port B, 7FDDh port C,
//! 7FDFh control) with the mouse's two movement counters, and the interrupt timer
//! (its rate port is BFDBh on the models that have one; the PC-9801VM2 does not).
//!
//! The host mouse's movement adds to the counters (right and down positive). A write
//! of port C with bit 7 (HC) going 0 -> 1 latches both counters (clamped to
//! -128..127) and clears them; port A then reads a nibble of the latched value,
//! chosen by port C bits 6-5 (00 X low, 01 X high, 10 Y low, 11 Y high; with HC 0
//! the live counters). Port A bit 7 is the left button and bit 5 the right one, 0
//! when pressed. While port C bit 4 is 0 the interface raises its interrupt line
//! (a short pulse) 120 times a second, or 60 / 30 / 15 by the rate port's bits 1-0.
//!
//! regs:    0 port A (r), 1 port B (r: `port_b`), 2 port C (r / w: bits 7-4 as above,
//!          bits 3-0 read 0 as inputs, and what was written as outputs: a driver looks
//!          for the board so), 3 control (w: bit 7 = 1 a mode word, of which only bit 0
//!          counts: port C bits 3-0 are inputs (1) or outputs (0); bit 7 = 0 sets
//!          (bit 0 = 1) or clears port C bit (bits 3-1)), 4 interrupt rate (w)
//! outputs: int
//! params:  port_b (0: some machines have switches there; bit 6 = 1 the RAM at 80000h is used)

use emu_core::host::{MOUSE_LEFT, MOUSE_RIGHT};
use emu_core::{BuildCtx, Ctx, DevId, Device, SigId, StateIo, Time, SEC, US};

const EV_TICK: u32 = 0;
const EV_DROP: u32 = 1;

pub struct Pc98Mouse {
    id: DevId,
    int_out: SigId,
    x: i32,
    y: i32,
    latch_x: i8,
    latch_y: i8,
    buttons: u32,
    portc: u8,
    /// port C bits 3-0 are outputs (mode word bit 0 = 0)
    low_out: bool,
    rate: u8,
    port_b: u8,
}

impl Pc98Mouse {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        bc.w.mouse = true;
        Ok(Pc98Mouse { id: bc.id, int_out: bc.output("int"), x: 0, y: 0, latch_x: 0, latch_y: 0, buttons: 0, portc: 0, low_out: false, rate: 0, port_b: bc.int("port_b", 0) as u8 })
    }

    fn period(&self) -> Time {
        SEC / (120 >> (self.rate & 3)) as Time
    }

    fn set_portc(&mut self, v: u8) {
        if v & 0x80 != 0 && self.portc & 0x80 == 0 {
            self.latch_x = self.x.clamp(-128, 127) as i8;
            self.latch_y = self.y.clamp(-128, 127) as i8;
            self.x = 0;
            self.y = 0;
        }
        self.portc = v;
    }
}

impl Device for Pc98Mouse {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.x = 0;
        self.y = 0;
        self.latch_x = 0;
        self.latch_y = 0;
        self.portc = 0;
        self.low_out = false;
        self.rate = 0;
        ctx.set_signal(self.int_out, 0);
        ctx.cancel(self.id, EV_TICK);
        ctx.cancel(self.id, EV_DROP);
        ctx.schedule_in(self.id, EV_TICK, self.period());
    }

    fn io_regs(&self) -> u32 {
        5
    }

    fn io_read(&mut self, reg: u32, _ctx: &mut Ctx) -> u8 {
        match reg {
            0 => {
                let (x, y) = if self.portc & 0x80 != 0 { (self.latch_x, self.latch_y) } else { (self.x.clamp(-128, 127) as i8, self.y.clamp(-128, 127) as i8) };
                let v = match self.portc & 0x60 {
                    0x00 => x as u8 & 0x0F,
                    0x20 => x as u8 >> 4,
                    0x40 => y as u8 & 0x0F,
                    _ => y as u8 >> 4,
                };
                let left = if self.buttons & MOUSE_LEFT != 0 { 0 } else { 0x80 };
                let right = if self.buttons & MOUSE_RIGHT != 0 { 0 } else { 0x20 };
                v | left | right | 0x40
            }
            1 => self.port_b,
            2 => self.portc & if self.low_out { 0xFF } else { 0xF0 },
            _ => 0x00,
        }
    }

    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        match reg {
            2 => self.set_portc(v),
            3 => {
                if v & 0x80 == 0 {
                    let bit = 1u8 << ((v >> 1) & 7);
                    let c = if v & 1 != 0 { self.portc | bit } else { self.portc & !bit };
                    self.set_portc(c);
                } else {
                    self.low_out = v & 1 == 0;
                }
            }
            4 => {
                self.rate = v & 3;
                ctx.cancel(self.id, EV_TICK);
                ctx.schedule_in(self.id, EV_TICK, self.period());
            }
            _ => {}
        }
    }

    fn mouse_event(&mut self, dx: i32, dy: i32, buttons: u32, _ctx: &mut Ctx) -> bool {
        self.x = (self.x + dx).clamp(-4096, 4096);
        self.y = (self.y + dy).clamp(-4096, 4096);
        self.buttons = buttons;
        true
    }

    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        match tag {
            EV_TICK => {
                if self.portc & 0x10 == 0 {
                    ctx.set_signal(self.int_out, 1);
                    ctx.schedule_in(self.id, EV_DROP, 2 * US);
                }
                ctx.schedule_in(self.id, EV_TICK, self.period());
            }
            _ => ctx.set_signal(self.int_out, 0),
        }
    }

    fn query(&self, key: &str) -> Option<i64> {
        match key {
            "x" => Some(self.x as i64),
            "y" => Some(self.y as i64),
            "buttons" => Some(self.buttons as i64),
            "portc" => Some(self.portc as i64),
            _ => None,
        }
    }

    fn debug_state(&self) -> String {
        format!("count x={} y={} latched x={} y={} buttons={:X} portC={:02X} rate={}Hz", self.x, self.y, self.latch_x, self.latch_y, self.buttons, self.portc, 120 >> self.rate)
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.x);
        s.f(&mut self.y);
        s.f(&mut self.latch_x);
        s.f(&mut self.latch_y);
        s.f(&mut self.buttons);
        s.f(&mut self.portc);
        s.f(&mut self.rate);
        // (a state saved before this one has no mode)
        if !s.loading() || s.left() > 0 {
            s.f(&mut self.low_out);
        }
    }
}

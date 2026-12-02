//! Intel 8255 PPI (mode 0).
//!
//! inputs:  pa, pb, pc   (values seen on pins configured as inputs)
//! outputs: pa, pb, pc   (output latches; `idle` on pins configured as inputs)
//! params:  sync = "none" | "write" | "rw"  – yield the CPU slice on access so another
//!          CPU on the other side of the PPI catches up (default "rw").
//!          idle (0xFF) – what the outputs show while their pins are inputs (after
//!          reset): 0xFF pulled up, 0x00 pulled down

use emu_core::{BuildCtx, Ctx, Device, SigId, StateIo};

pub struct I8255 {
    pa: u8,
    pb: u8,
    pc: u8,
    ctrl: u8,
    in_a: SigId,
    in_b: SigId,
    in_c: SigId,
    out_a: SigId,
    out_b: SigId,
    out_c: SigId,
    sync_w: bool,
    sync_r: bool,
    idle: u8,
}

impl I8255 {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let sync = bc.str("sync").unwrap_or("rw").to_string();
        Ok(I8255 {
            pa: 0,
            pb: 0,
            pc: 0,
            ctrl: 0x9B,
            in_a: bc.input("pa", 0xFF),
            in_b: bc.input("pb", 0xFF),
            in_c: bc.input("pc", 0xFF),
            out_a: bc.output("pa"),
            out_b: bc.output("pb"),
            out_c: bc.output("pc"),
            sync_w: sync.contains('w'),
            sync_r: sync.contains('r'),
            idle: bc.int("idle", 0xFF) as u8,
        })
    }

    fn update(&self, ctx: &mut Ctx) {
        let a = if self.ctrl & 0x10 != 0 { self.idle } else { self.pa };
        let b = if self.ctrl & 0x02 != 0 { self.idle } else { self.pb };
        let hi = if self.ctrl & 0x08 != 0 { self.idle & 0xF0 } else { self.pc & 0xF0 };
        let lo = if self.ctrl & 0x01 != 0 { self.idle & 0x0F } else { self.pc & 0x0F };
        ctx.set_signal(self.out_a, a as u32);
        ctx.set_signal(self.out_b, b as u32);
        ctx.set_signal(self.out_c, (hi | lo) as u32);
    }
}

impl Device for I8255 {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.ctrl = 0x9B;
        self.pa = 0;
        self.pb = 0;
        self.pc = 0;
        self.update(ctx);
    }
    fn io_regs(&self) -> u32 {
        4
    }
    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        if self.sync_r {
            ctx.yield_now();
        }
        match reg & 3 {
            0 => {
                if self.ctrl & 0x10 != 0 { ctx.signal(self.in_a) as u8 } else { self.pa }
            }
            1 => {
                if self.ctrl & 0x02 != 0 { ctx.signal(self.in_b) as u8 } else { self.pb }
            }
            2 => {
                let inc = ctx.signal(self.in_c) as u8;
                let hi = if self.ctrl & 0x08 != 0 { inc & 0xF0 } else { self.pc & 0xF0 };
                let lo = if self.ctrl & 0x01 != 0 { inc & 0x0F } else { self.pc & 0x0F };
                hi | lo
            }
            _ => 0xFF,
        }
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        match reg & 3 {
            0 => self.pa = v,
            1 => self.pb = v,
            2 => self.pc = v,
            _ => {
                if v & 0x80 != 0 {
                    self.ctrl = v;
                    self.pa = 0;
                    self.pb = 0;
                    self.pc = 0;
                } else {
                    let bit = 1 << ((v >> 1) & 7);
                    if v & 1 != 0 { self.pc |= bit } else { self.pc &= !bit }
                }
            }
        }
        self.update(ctx);
        if self.sync_w {
            ctx.yield_now();
        }
    }
    fn debug_state(&self) -> String {
        format!("ctrl={:02X} A={:02X} B={:02X} C={:02X}", self.ctrl, self.pa, self.pb, self.pc)
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.pa);
        s.f(&mut self.pb);
        s.f(&mut self.pc);
        s.f(&mut self.ctrl);
    }
}

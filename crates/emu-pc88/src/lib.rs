//! PC-8801 series specific chips. Only the GVRAM ALU (a custom gate array) lives here;
//! everything else in a PC-88 (video layers, palette, banking, DIP switches, interrupt
//! masks, the disk unit) is built from generic parts in the machine definition.

use emu_core::memory::RegionId;
use emu_core::{BuildCtx, Ctx, Device, SigId, StateIo};

pub fn register(reg: &mut emu_core::Registry) {
    reg.add("pc88_alu", "PC-8801 SR+ GVRAM ALU (expanded access mode)", |bc| Ok(Box::new(Pc88Alu::new(bc)?)));
}

// ---------------------------------------------------------------- ALU

/// Memory-mapped (map rule `rw = "@alu"`). inputs: ctrl1 (port 34), ctrl2 (port 35)
pub struct Pc88Alu {
    gvram: RegionId,
    ctrl1: SigId,
    ctrl2: SigId,
    latch: [u8; 3],
}

impl Pc88Alu {
    fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(Pc88Alu { gvram: bc.region("gvram")?, ctrl1: bc.input("ctrl1", 0), ctrl2: bc.input("ctrl2", 0), latch: [0; 3] })
    }
}

impl Device for Pc88Alu {
    fn mem_read(&mut self, off: u32, ctx: &mut Ctx) -> u8 {
        let o = (off & 0x3FFF) as usize;
        let c2 = ctx.signal(self.ctrl2) as u8;
        let gv = ctx.w.mem.region(self.gvram);
        let mut r = 0xFFu8;
        for p in 0..3 {
            let v = gv[p * 0x4000 + o];
            self.latch[p] = v;
            r &= if c2 & (1 << p) != 0 { v } else { !v };
        }
        r
    }
    fn mem_write(&mut self, off: u32, v: u8, ctx: &mut Ctx) {
        let o = (off & 0x3FFF) as usize;
        let c1 = ctx.signal(self.ctrl1) as u8;
        let c2 = ctx.signal(self.ctrl2) as u8;
        let latch = self.latch;
        let gv = ctx.w.mem.region_mut(self.gvram);
        match c2 & 0x30 {
            0x00 => {
                for p in 0..3 {
                    let b = &mut gv[p * 0x4000 + o];
                    match (c1 >> p) & 0x11 {
                        0x00 => *b &= !v,
                        0x01 => *b |= v,
                        0x10 => *b ^= v,
                        _ => {}
                    }
                }
            }
            0x10 => {
                for p in 0..3 {
                    gv[p * 0x4000 + o] = latch[p];
                }
            }
            0x20 => gv[o] = latch[1],
            _ => gv[0x4000 + o] = latch[0],
        }
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.latch);
    }
}

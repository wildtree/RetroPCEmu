//! HAL Laboratory PCG-8100 / PCG-8200 / PCG-8800: programmable character generator
//! (pattern RAM replacing the character ROM) for the PC-8001 / PC-8001mkII / PC-8801.
//! The board's 8253 sound (three square-wave channels on ports 0Ch-0Fh, key-on bits
//! in the control port) is an ordinary `i8253` wired in machines/parts/pcg.toml.
//!
//! regs (write only): 0 pattern data, 1 address bits 7-0, 2 control,
//!                    3 code range (256-character models)
//! control: bits 1-0 address bits 9-8, bit 3 sound ch1 on, bit 4 write strobe (the
//!          pattern is stored when it goes 1 -> 0), bit 5 copy the pattern from the
//!          character ROM instead of the data register, bit 6 ch2 on, bit 7 ch3 on
//! code range (PCG-8200/8800): bit 4 = 1 selects codes 00h-7Fh (OUT 3,&H13),
//!          0 selects 80h-FFh (OUT 3,8). The PCG-8100 has only 80h-FFh.
//!
//! params:  font (RAM region, 2KB: the patterns of all 256 codes, 8 bytes each, as
//!          the text screen reads them), cg_space (address space with the original
//!          character ROM at 0)
//! inputs:  chars256 (1: PCG-8200/8800 code-range register)
//! outputs: ctrl (last value written to the control port)

use emu_core::memory::{RegionId, SpaceId};
use emu_core::{BuildCtx, Ctx, Device, SigId, StateIo};

pub struct Pcg {
    font: RegionId,
    cg: SpaceId,
    chars256: SigId,
    ctrl_out: SigId,
    data: u8,
    addr: u8,
    ctrl: u8,
    low_codes: bool,
}

impl Pcg {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let font = bc.region("font")?;
        if bc.w.mem.region(font).len() < 0x800 {
            return Err(format!("pcg '{}': font region must be 2KB", bc.name));
        }
        Ok(Pcg {
            font,
            cg: bc.space("cg_space")?,
            chars256: bc.input("chars256", 0),
            ctrl_out: bc.output("ctrl"),
            data: 0,
            addr: 0,
            ctrl: 0,
            low_codes: false,
        })
    }

    fn store(&mut self, ctrl: u8, ctx: &mut Ctx) {
        let mut a = ((ctrl as u32 & 3) << 8) | self.addr as u32;
        if !self.low_codes {
            a |= 0x400;
        }
        let v = if ctrl & 0x20 != 0 { ctx.peek(self.cg, a) } else { self.data };
        ctx.w.mem.region_mut(self.font)[a as usize] = v;
    }
}

impl Device for Pcg {
    fn reset(&mut self, ctx: &mut Ctx) {
        // power-on: the pattern RAM starts as a copy of the character ROM
        for a in 0..0x800u32 {
            let v = ctx.peek(self.cg, a);
            ctx.w.mem.region_mut(self.font)[a as usize] = v;
        }
        self.ctrl = 0;
        self.low_codes = false;
        ctx.set_signal(self.ctrl_out, 0);
    }
    fn io_regs(&self) -> u32 {
        4
    }
    fn io_read(&mut self, _reg: u32, _ctx: &mut Ctx) -> u8 {
        0xFF
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        match reg {
            0 => self.data = v,
            1 => self.addr = v,
            2 => {
                let old = self.ctrl;
                self.ctrl = v;
                if old & 0x10 != 0 && v & 0x10 == 0 {
                    self.store(old, ctx);
                }
                ctx.set_signal(self.ctrl_out, v as u32);
            }
            3 => {
                if ctx.signal(self.chars256) != 0 {
                    self.low_codes = v & 0x10 != 0;
                }
            }
            _ => {}
        }
    }
    fn debug_state(&self) -> String {
        format!("data={:02X} addr={:02X} ctrl={:02X} low_codes={}", self.data, self.addr, self.ctrl, self.low_codes)
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.data);
        s.f(&mut self.addr);
        s.f(&mut self.ctrl);
    }
}

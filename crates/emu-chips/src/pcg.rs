//! HAL Laboratory programmable character generators: pattern RAM replacing part of
//! the character ROM.
//!
//! PCG-8100 / PCG-8200 / PCG-8800 (PC-8001 / PC-8001mkII / PC-8801), variant "pcg8100".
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
//! PCG-700 (MZ-700, memory-mapped at E010h-E012h), variant "pcg700": 2KB of RAM for
//! codes 80h-FFh of both character sets.
//! regs: 0 pattern data, 1 address bits 7-0, 2 control (register 3 is not used)
//! control: bits 2-0 address bits 10-8 (bit 2 = the character set, attribute bit 7),
//!          bit 3 (SSW) = 1 shows the character ROM, 0 the PCG (the machine maps it),
//!          bit 4 (WE) write enable: programs toggle it 0 -> 1 -> 0; while it is 1,
//!          every write to a register stores the pattern at the address then set,
//!          bit 5 (COPY) store the character ROM's pattern instead of the data register
//! After reset the control reads 08h (the ROM shown). The pattern RAM is a copy of the
//! ROM at power-on and is kept over a reset.
//! The board decodes E010h-E012h even while that area is DRAM: the memory handler
//! (map `write = "@pcg"` over that page) stores each write in `ram` at `ram_base` +
//! offset, and takes offsets `reg_offset` to `reg_offset` + 2 as register writes too.
//! (youkan's MZ-700 I/O map, http://www.maroon.dti.ne.jp/youkan/mz700/mziomap.html;
//! Takeda's eMZ-700 stores on the 0 -> 1 edge of WE, MZ700WIN on each control write
//! with WE set: storing on every write while WE is 1 covers both.)
//!
//! params:  variant ("pcg8100" or "pcg700"),
//!          font (RAM region, 2KB: for "pcg8100" the patterns of all 256 codes, 8 bytes
//!          each, as the text screen reads them; for "pcg700" the 2KB pattern RAM in
//!          register address order), cg_space (address space with the original
//!          patterns at the same addresses as `font`),
//!          ram, ram_base, reg_offset (pcg700: the memory handler's RAM region, the
//!          handler's first address in it, and the registers' offset in the handler)
//! inputs:  chars256 (1: PCG-8200/8800 code-range register)
//! outputs: ctrl (last value written to the control port)

use emu_core::memory::{RegionId, SpaceId};
use emu_core::{BuildCtx, Ctx, Device, SigId, StateIo};

pub struct Pcg {
    pcg700: bool,
    font: RegionId,
    cg: SpaceId,
    chars256: SigId,
    ctrl_out: SigId,
    data: u8,
    addr: u8,
    ctrl: u8,
    low_codes: bool,
    powered: bool,
    ram: Option<RegionId>,
    ram_base: usize,
    reg_offset: u32,
}

impl Pcg {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let pcg700 = match bc.str("variant").unwrap_or("pcg8100") {
            "pcg8100" => false,
            "pcg700" => true,
            v => return Err(format!("pcg '{}': unknown variant '{}'", bc.name, v)),
        };
        let font = bc.region("font")?;
        if bc.w.mem.region(font).len() < 0x800 {
            return Err(format!("pcg '{}': font region must be 2KB", bc.name));
        }
        Ok(Pcg {
            pcg700,
            font,
            cg: bc.space("cg_space")?,
            chars256: bc.input("chars256", 0),
            ctrl_out: bc.output("ctrl"),
            data: 0,
            addr: 0,
            ctrl: 0,
            low_codes: false,
            powered: false,
            ram: bc.region_opt("ram")?,
            ram_base: bc.int("ram_base", 0) as usize,
            reg_offset: bc.int("reg_offset", 0) as u32,
        })
    }

    fn store(&mut self, ctrl: u8, ctx: &mut Ctx) {
        let a = if self.pcg700 {
            ((ctrl as u32 & 7) << 8) | self.addr as u32
        } else {
            let a = ((ctrl as u32 & 3) << 8) | self.addr as u32;
            if self.low_codes { a } else { a | 0x400 }
        };
        let v = if ctrl & 0x20 != 0 { ctx.peek(self.cg, a) } else { self.data };
        ctx.w.mem.region_mut(self.font)[a as usize] = v;
    }
}

impl Device for Pcg {
    fn reset(&mut self, ctx: &mut Ctx) {
        // power-on: the pattern RAM starts as a copy of the character ROM
        // (the PCG-8100 does this on every reset, as it always has here)
        if !self.pcg700 || !self.powered {
            for a in 0..0x800u32 {
                let v = ctx.peek(self.cg, a);
                ctx.w.mem.region_mut(self.font)[a as usize] = v;
            }
            self.powered = true;
        }
        self.ctrl = if self.pcg700 { 0x08 } else { 0 };
        self.low_codes = false;
        ctx.set_signal(self.ctrl_out, self.ctrl as u32);
    }
    fn io_regs(&self) -> u32 {
        if self.pcg700 { 3 } else { 4 }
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
                if !self.pcg700 && old & 0x10 != 0 && v & 0x10 == 0 {
                    self.store(old, ctx);
                }
                ctx.set_signal(self.ctrl_out, v as u32);
            }
            3 if !self.pcg700 && ctx.signal(self.chars256) != 0 => self.low_codes = v & 0x10 != 0,
            _ => {}
        }
        if self.pcg700 && reg < 3 && self.ctrl & 0x10 != 0 {
            self.store(self.ctrl, ctx);
        }
    }
    fn mem_read(&mut self, offset: u32, ctx: &mut Ctx) -> u8 {
        match self.ram {
            Some(r) => ctx.w.mem.region(r).get(self.ram_base + offset as usize).copied().unwrap_or(0xFF),
            None => 0xFF,
        }
    }
    fn mem_write(&mut self, offset: u32, v: u8, ctx: &mut Ctx) {
        if let Some(r) = self.ram {
            if let Some(b) = ctx.w.mem.region_mut(r).get_mut(self.ram_base + offset as usize) {
                *b = v;
            }
        }
        if (self.reg_offset..self.reg_offset + self.io_regs()).contains(&offset) {
            self.io_write(offset - self.reg_offset, v, ctx);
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

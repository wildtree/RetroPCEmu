//! Motorola MC68030 / MC68EC030 CPU module.
//!
//! ```toml
//! [[device]]
//! name = "cpu"
//! type = "mc68030"
//! # clock, space, reset_base, bus_error, int_ack, inputs, outputs: as for "mc68000"
//! areas = [                # the bus, by ranges of 64KB; a later one wins. The rest
//!                          # of the space is a 32-bit bus of 3 clock cycles, cached
//!   { range = [0xC00000, 0xEFFFFF], width = 16, cycles = 8, cache = false },
//! ]
//! inputs = { fpu = "fpu_fitted" }   # 1 at a reset: there is an MC68882
//! ```
//!
//! `width` is the port's (8, 16 or 32 bits: a long word takes 4, 2 or 1 bus
//! cycles), `cycles` the clock cycles of one bus cycle, `cache` whether what is
//! read there may stay in the processor's caches (the CIIN line). All of them set
//! the speed only: no stale data is ever read from a cache.

use crate::dis;
use crate::m68030::fpu::{shown, Fpu};
use crate::m68030::{Area, M68030};
use crate::m68k::M68kBus;
use crate::{Wires, AREGS, DREGS};
use emu_core::debug::{CpuDebug, Insn, Reg};
use emu_core::memory::SpaceId;
use emu_core::{BuildCtx, Ctx, Device, SigId, StateIo};

pub struct M68030Device {
    pub core: M68030,
    wires: Wires,
    /// The address lines connected.
    mask: u32,
    /// Whether there is an FPU, looked at when the machine is reset.
    fpu: SigId,
}

const STACKS: [&str; 3] = ["USP", "ISP", "MSP"];

impl M68030Device {
    pub(crate) fn new(bc: &mut BuildCtx) -> Result<M68030Device, String> {
        let mut core = M68030::new();
        core.reset_base = bc.int("reset_base", 0) as u32;
        let wires = Wires::new(bc)?;
        let mask = bc.w.spaces[wires.space as usize].addr_mask;
        core.area_mask = mask >> 16;
        core.areas = vec![Area::default(); core.area_mask as usize + 1];
        let list = bc.table.get("areas").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        for v in list {
            let bad = |what: &str| format!("device '{}': areas: {}", bc.name, what);
            let t = v.as_table().ok_or_else(|| bad("give tables { range = [first, last], ... }"))?;
            let r: Vec<i64> = t.get("range").and_then(|r| r.as_array()).map(|r| r.iter().filter_map(|v| v.as_integer()).collect()).unwrap_or_default();
            let (first, last) = match r[..] {
                [a, b] if a & 0xFFFF == 0 && b & 0xFFFF == 0xFFFF && 0 <= a && a < b && b <= mask as i64 => ((a >> 16) as usize, (b >> 16) as usize),
                _ => return Err(bad("range: [first, last] in whole 64KB of the space")),
            };
            let int = |k: &str, d: i64| t.get(k).and_then(|v| v.as_integer()).unwrap_or(d);
            let width = match int("width", 32) {
                8 => 0,
                16 => 1,
                32 => 2,
                n => return Err(bad(&format!("width {} is not 8, 16 or 32", n))),
            };
            let cycles = int("cycles", 3);
            if !(2..=255).contains(&cycles) {
                return Err(bad(&format!("cycles {} is not 2-255", cycles)));
            }
            let cache = t.get("cache").and_then(|v| v.as_bool()).unwrap_or(true);
            core.areas[first..=last].fill(Area { cycles: cycles as u8, width, cache });
        }
        Ok(M68030Device { core, wires, mask, fpu: bc.input("fpu", 0) })
    }
}

impl Device for M68030Device {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.core.fpu = (ctx.signal(self.fpu) != 0).then(Fpu::default);
        self.core.reset(&mut self.wires.bus(ctx));
    }

    fn is_cpu(&self) -> bool {
        true
    }

    fn cycles(&self) -> u64 {
        self.core.cycles
    }

    fn run(&mut self, ctx: &mut Ctx) {
        let core = &mut self.core;
        if let Some(r) = &ctx.run {
            core.cycles = r.cycles;
        }
        ctx.wait = 0;
        let dbg = ctx.dbg_active();
        {
            let mut bus = self.wires.bus(ctx);
            if !dbg {
                core.run(&mut bus);
            } else {
                while core.cycles < bus.limit() {
                    if bus.ctx.dbg_insn(core.pc & self.mask, core.a[7]) {
                        break;
                    }
                    core.step(&mut bus);
                    if bus.ctx.dbg_stopped() {
                        break;
                    }
                }
            }
        }
        ctx.sync_cycles(core.cycles);
    }

    fn query(&self, key: &str) -> Option<i64> {
        let c = &self.core;
        match key {
            "pc" => Some((c.pc & self.mask) as i64),
            "sp" => Some(c.a[7] as i64),
            "sr" => Some(c.sr as i64),
            "vbr" => Some(c.vbr as i64),
            "cacr" => Some(c.cacr as i64),
            "stopped" => Some(c.stopped as i64),
            "halted" => Some(c.halted as i64),
            _ => {
                let up = key.to_ascii_uppercase();
                if let Some(i) = DREGS.iter().position(|r| *r == up) {
                    return Some(c.d[i] as i64);
                }
                AREGS.iter().position(|r| *r == up).map(|i| c.a[i] as i64)
            }
        }
    }

    fn cpu_debug(&self) -> Option<&dyn CpuDebug> {
        Some(self)
    }

    fn cpu_debug_mut(&mut self) -> Option<&mut dyn CpuDebug> {
        Some(self)
    }

    fn state(&mut self, s: &mut StateIo) {
        self.core.state(s);
    }

    fn debug_state(&self) -> String {
        let c = &self.core;
        let row = |n: &str, r: &[u32; 8]| (0..8).map(|i| format!("{}{}={:08X} ", n, i, r[i])).collect::<String>();
        let mut s = format!(
            "{}\n{}\nPC={:08X} SR={:04X} USP={:08X} ISP={:08X} MSP={:08X} VBR={:08X} CACR={:04X}{}{}",
            row("D", &c.d),
            row("A", &c.a),
            c.pc,
            c.sr,
            c.sp(0),
            c.sp(1),
            c.sp(2),
            c.vbr,
            c.cacr,
            if c.stopped { " STOP" } else { "" },
            if c.halted { " HALT" } else { "" }
        );
        if let Some(f) = &c.fpu {
            s += &format!("\nFPCR={:04X} FPSR={:08X} FPIAR={:08X}", f.fpcr, f.fpsr, f.fpiar);
            for (i, v) in f.fp.iter().enumerate() {
                s += &format!("{}FP{}={}", if i % 4 == 0 { "\n" } else { " " }, i, shown(*v));
            }
        }
        s
    }
}

impl CpuDebug for M68030Device {
    fn arch(&self) -> &'static str {
        "68030"
    }
    fn addr_bits(&self) -> u32 {
        32 - self.mask.leading_zeros()
    }
    fn space(&self) -> SpaceId {
        self.wires.space
    }
    fn regs(&self) -> Vec<Reg> {
        let c = &self.core;
        let mut v = vec![Reg::pc("PC", c.pc & self.mask, 32)];
        for i in 0..8 {
            v.push(Reg::new(DREGS[i], c.d[i], 32));
        }
        for i in 0..7 {
            v.push(Reg::new(AREGS[i], c.a[i], 32));
        }
        v.push(Reg::sp("A7", c.a[7], 32));
        for (i, n) in STACKS.iter().enumerate() {
            v.push(Reg::new(n, c.sp(i), 32));
        }
        v.push(Reg::new("VBR", c.vbr, 32));
        v.push(Reg::new("CACR", c.cacr, 16));
        if let Some(f) = &c.fpu {
            v.push(Reg::new("FPCR", f.fpcr, 16));
            v.push(Reg::new("FPSR", f.fpsr, 32));
            v.push(Reg::new("FPIAR", f.fpiar, 32));
        }
        v.push(Reg::flags("SR", c.sr as u32, 16, "TTSM-III---XNZVC"));
        v
    }
    fn set_reg(&mut self, name: &str, v: u32) -> bool {
        let c = &mut self.core;
        if let Some(i) = DREGS.iter().position(|r| *r == name) {
            c.d[i] = v;
        } else if let Some(i) = AREGS.iter().position(|r| *r == name) {
            c.a[i] = v;
        } else if let Some(i) = STACKS.iter().position(|r| *r == name) {
            c.set_sp(i, v);
        } else {
            match name {
                "PC" => c.pc = v,
                "SR" => c.set_sr(v as u16),
                "VBR" => c.vbr = v,
                _ => return false,
            }
        }
        true
    }
    fn pc(&self) -> u32 {
        self.core.pc & self.mask
    }
    fn sp(&self) -> u32 {
        self.core.a[7]
    }
    fn halted(&self) -> bool {
        self.core.stopped || self.core.halted
    }
    fn disasm(&self, addr: u32, rd: &mut dyn FnMut(u32) -> u8) -> Insn {
        dis::disasm_030(addr, rd)
    }
    fn max_insn_len(&self) -> u32 {
        22
    }
    fn stack_width(&self) -> u32 {
        4
    }
    fn big_endian(&self) -> bool {
        true
    }
}

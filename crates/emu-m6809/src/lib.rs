//! Motorola MC6809 CPU module.
//!
//! The 6809 has no I/O space: its peripherals sit in the memory map. Interrupt
//! inputs are active-high signals here (1 = the pin is pulled low).
//!
//! ```toml
//! [[device]]
//! name = "maincpu"
//! type = "m6809"
//! clock = "cpu"           # E clock: one cycle per E period
//! space = "main"          # memory address space
//! trace = false           # keep the last 4096 PCs (shown by --dump)
//! inputs = { irq = "main_irq", firq = "main_firq", nmi = 0, halt = "sub_halt" }
//! ```
//!
//! `nmi` is edge-triggered and, as on the chip, ignored until the program has
//! loaded S; `irq` and `firq` are levels; while `halt` is non-zero the processor
//! stops between instructions (its clock keeps running).

pub mod dis;
pub mod m6809;

use emu_core::debug::{CpuDebug, Insn, Reg};
use emu_core::memory::SpaceId;
use emu_core::{BuildCtx, Ctx, Device, Registry, SigId, StateIo};
use m6809::{M6809, M6809Bus};

pub fn register(reg: &mut Registry) {
    reg.add("m6809", "Motorola MC6809 CPU", |bc| Ok(Box::new(M6809Device::new(bc)?)));
}

pub struct M6809Device {
    pub core: M6809,
    space: SpaceId,
    irq: SigId,
    firq: SigId,
    nmi: SigId,
    halt: SigId,
    trace: Vec<u16>,
    trace_pos: usize,
}

impl M6809Device {
    fn new(bc: &mut BuildCtx) -> Result<M6809Device, String> {
        Ok(M6809Device {
            core: M6809::new(),
            space: bc.space("space")?,
            irq: bc.input("irq", 0),
            firq: bc.input("firq", 0),
            nmi: bc.input("nmi", 0),
            halt: bc.input("halt", 0),
            trace: if bc.bool("trace", false) { vec![0; bc.int("trace_len", 4096).max(64) as usize] } else { vec![] },
            trace_pos: 0,
        })
    }
}

struct Bus<'x, 'a> {
    ctx: &'x mut Ctx<'a>,
    space: SpaceId,
    irq: SigId,
    firq: SigId,
    nmi: SigId,
    halt: SigId,
}

impl M6809Bus for Bus<'_, '_> {
    #[inline]
    fn read(&mut self, addr: u16) -> u8 {
        self.ctx.read(self.space, addr as u32)
    }
    #[inline]
    fn write(&mut self, addr: u16, v: u8) {
        self.ctx.write(self.space, addr as u32, v)
    }
    #[inline]
    fn irq_line(&self) -> bool {
        self.ctx.signal(self.irq) != 0
    }
    #[inline]
    fn firq_line(&self) -> bool {
        self.ctx.signal(self.firq) != 0
    }
    #[inline]
    fn nmi_line(&self) -> bool {
        self.ctx.signal(self.nmi) != 0
    }
    #[inline]
    fn halt_line(&self) -> bool {
        self.ctx.signal(self.halt) != 0
    }
    #[inline]
    fn limit(&self) -> u64 {
        self.ctx.limit()
    }
    #[inline]
    fn take_wait(&mut self) -> u32 {
        std::mem::take(&mut self.ctx.wait)
    }
    #[inline]
    fn sync(&mut self, cycles: u64) {
        self.ctx.sync_cycles(cycles);
    }
}

impl Device for M6809Device {
    fn reset(&mut self, _ctx: &mut Ctx) {
        // the vector is fetched when the processor next runs, once the memory
        // map is in place
        self.core.reset();
    }

    fn is_cpu(&self) -> bool {
        true
    }

    fn cycles(&self) -> u64 {
        self.core.cycles
    }

    fn run(&mut self, ctx: &mut Ctx) {
        if let Some(r) = &ctx.run {
            self.core.cycles = r.cycles;
        }
        ctx.wait = 0;
        let dbg = ctx.dbg_active();
        let mut bus = Bus { ctx, space: self.space, irq: self.irq, firq: self.firq, nmi: self.nmi, halt: self.halt };
        if self.trace.is_empty() && !dbg {
            self.core.run(&mut bus);
        } else {
            self.run_stepwise(&mut bus, dbg);
        }
        let c = self.core.cycles;
        ctx.sync_cycles(c);
    }

    fn query(&self, key: &str) -> Option<i64> {
        match key {
            "pc" => Some(self.core.pc as i64),
            "sp" | "s" => Some(self.core.s as i64),
            "halted" => Some(self.core.waiting() as i64),
            _ => None,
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
        let mut s = format!(
            "PC={:04X} S={:04X} U={:04X} X={:04X} Y={:04X} D={:04X} DP={:02X} CC={:02X} {}",
            c.pc,
            c.s,
            c.u,
            c.x,
            c.y,
            c.d(),
            c.dp,
            c.cc,
            if c.cwai {
                "CWAI"
            } else if c.sync {
                "SYNC"
            } else {
                ""
            }
        );
        if !self.trace.is_empty() {
            s.push_str("\nrecent PCs:");
            let n = 32.min(self.trace.len());
            for k in 0..n {
                let i = (self.trace_pos + self.trace.len() - n + k) % self.trace.len();
                s.push_str(&format!(" {:04X}", self.trace[i]));
            }
        }
        s
    }
}

impl M6809Device {
    /// One instruction at a time, so the PC trace and the debugger can look in
    /// between. The core's own `run` is still what executes.
    fn run_stepwise(&mut self, bus: &mut Bus<'_, '_>, dbg: bool) {
        while self.core.cycles < bus.limit() {
            if dbg && bus.ctx.dbg_insn(self.core.pc as u32, self.core.s as u32) {
                break;
            }
            if !self.trace.is_empty() {
                self.trace[self.trace_pos] = self.core.pc;
                self.trace_pos = (self.trace_pos + 1) % self.trace.len();
            }
            let lim = self.core.cycles + 1;
            let saved = bus.ctx.run.as_ref().map(|r| r.limit).unwrap_or(0);
            if let Some(r) = &mut bus.ctx.run {
                r.limit = lim.min(saved);
            }
            self.core.run(&mut *bus);
            if let Some(r) = &mut bus.ctx.run {
                if r.limit == lim.min(saved) {
                    r.limit = saved;
                }
            }
            if dbg && bus.ctx.dbg_stopped() {
                break;
            }
        }
    }
}

/// The debugger's view of the 6809.
impl CpuDebug for M6809Device {
    fn arch(&self) -> &'static str {
        "6809"
    }

    fn space(&self) -> SpaceId {
        self.space
    }

    fn regs(&self) -> Vec<Reg> {
        let c = &self.core;
        vec![
            Reg::pc("PC", c.pc as u32, 16),
            Reg::sp("S", c.s as u32, 16),
            Reg::new("U", c.u as u32, 16),
            Reg::new("X", c.x as u32, 16),
            Reg::new("Y", c.y as u32, 16),
            Reg::new("D", c.d() as u32, 16),
            Reg::new("A", c.a as u32, 8),
            Reg::new("B", c.b as u32, 8),
            Reg::new("DP", c.dp as u32, 8),
            Reg::flags("CC", c.cc as u32, 8, "EFHINZVC"),
        ]
    }

    fn set_reg(&mut self, name: &str, v: u32) -> bool {
        let c = &mut self.core;
        match name {
            "PC" => c.pc = v as u16,
            "S" => c.s = v as u16,
            "U" => c.u = v as u16,
            "X" => c.x = v as u16,
            "Y" => c.y = v as u16,
            "D" => c.set_d(v as u16),
            "A" => c.a = v as u8,
            "B" => c.b = v as u8,
            "DP" => c.dp = v as u8,
            "CC" => c.cc = v as u8,
            _ => return false,
        }
        true
    }

    fn pc(&self) -> u32 {
        self.core.pc as u32
    }

    fn sp(&self) -> u32 {
        self.core.s as u32
    }

    fn halted(&self) -> bool {
        self.core.waiting()
    }

    fn disasm(&self, addr: u32, rd: &mut dyn FnMut(u32) -> u8) -> Insn {
        dis::disasm(addr, rd)
    }

    fn max_insn_len(&self) -> u32 {
        5
    }

    fn stack_width(&self) -> u32 {
        2
    }

    fn big_endian(&self) -> bool {
        true
    }
}

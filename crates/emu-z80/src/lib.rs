//! Z80 CPU module.
//!
//! ```toml
//! [[device]]
//! name = "maincpu"
//! type = "z80"
//! clock = "cpu"
//! space = "main"          # memory address space
//! iospace = "main_io"     # I/O space
//! int_ack = "intc"        # device answering interrupt acknowledge (optional)
//! int_vector = 0xFF       # data bus value on acknowledge when no int_ack device
//! m1_wait = 0             # extra cycles per opcode fetch (or inputs.m1_wait: an expression)
//! trace = false           # keep the last 4096 PCs (shown by --dump)
//! trace_freeze_pc = -1    # with trace: stop recording at the first fetch from this
//! trace_freeze_after = 0  #   address after this many seconds (keeps the path into a crash)
//! inputs = { int = "main_int", nmi = 0 }
//! # inputs.busreq (optional): while it is non-zero the Z80 stops between instructions
//! # and keeps its state, as when another processor holds the bus
//! ```

pub mod dis;
pub mod z80;

use emu_core::debug::{CpuDebug, Insn, Reg};
use emu_core::io::IoId;
use emu_core::memory::SpaceId;
use emu_core::{BuildCtx, Ctx, DevId, Device, Registry, SigId, StateIo};
use z80::{Z80, Z80Bus};

pub fn register(reg: &mut Registry) {
    reg.add("z80", "Zilog Z80 CPU", |bc| Ok(Box::new(Z80Device::new(bc)?)));
}

pub struct Z80Device {
    pub core: Z80,
    space: SpaceId,
    io: IoId,
    int: SigId,
    nmi: SigId,
    busreq: SigId,
    ack: Option<DevId>,
    int_vector: u8,
    reset_pc: u16,
    trace: Vec<u16>,
    trace_pos: usize,
    freeze_pc: i64,
    freeze_after: emu_core::Time,
    frozen: Option<(emu_core::Time, z80::Z80)>,
    /// `inputs.m1_wait`: M1 wait states from a signal (overrides the param)
    m1_wait_in: Option<SigId>,
}

impl Z80Device {
    fn new(bc: &mut BuildCtx) -> Result<Z80Device, String> {
        let mut core = Z80::new();
        core.m1_wait = bc.int("m1_wait", 0) as u8;
        Ok(Z80Device {
            core,
            space: bc.space("space")?,
            io: bc.iospace("iospace")?,
            int: bc.input("int", 0),
            nmi: bc.input("nmi", 0),
            busreq: bc.input("busreq", 0),
            ack: bc.device("int_ack")?,
            int_vector: bc.int("int_vector", 0xFF) as u8,
            reset_pc: bc.int("reset_pc", 0) as u16,
            trace: if bc.bool("trace", false) { vec![0; bc.int("trace_len", 4096).max(64) as usize] } else { vec![] },
            trace_pos: 0,
            freeze_pc: bc.int("trace_freeze_pc", -1),
            freeze_after: (bc.float("trace_freeze_after", 0.0) * emu_core::SEC as f64) as emu_core::Time,
            frozen: None,
            m1_wait_in: if bc.has_input("m1_wait") { Some(bc.input_listen("m1_wait", 0, 0)) } else { None },
        })
    }
}

struct Bus<'x, 'a> {
    ctx: &'x mut Ctx<'a>,
    space: SpaceId,
    io: IoId,
    int: SigId,
    nmi: SigId,
    busreq: SigId,
    ack: Option<DevId>,
    int_vector: u8,
}

impl Z80Bus for Bus<'_, '_> {
    #[inline]
    fn read(&mut self, addr: u16) -> u8 {
        self.ctx.read(self.space, addr as u32)
    }
    #[inline]
    fn write(&mut self, addr: u16, v: u8) {
        self.ctx.write(self.space, addr as u32, v)
    }
    fn input(&mut self, port: u16, cycles: u64) -> u8 {
        self.ctx.sync_cycles(cycles);
        self.ctx.io_read(self.io, port as u32)
    }
    fn output(&mut self, port: u16, v: u8, cycles: u64) {
        self.ctx.sync_cycles(cycles);
        self.ctx.io_write(self.io, port as u32, v)
    }
    fn int_ack(&mut self, cycles: u64) -> u8 {
        self.ctx.sync_cycles(cycles);
        if self.ack.is_none() {
            return self.int_vector;
        }
        self.ctx.int_ack(self.ack)
    }
    fn reti(&mut self) {
        if self.ack.is_some() {
            self.ctx.reti(self.ack);
        }
    }
    #[inline]
    fn int_line(&self) -> bool {
        self.ctx.signal(self.int) != 0
    }
    #[inline]
    fn nmi_line(&self) -> bool {
        self.ctx.signal(self.nmi) != 0
    }
    #[inline]
    fn busreq_line(&self) -> bool {
        self.ctx.signal(self.busreq) != 0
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

impl Device for Z80Device {
    fn reset(&mut self, ctx: &mut Ctx) {
        let c = self.core.cycles;
        let w = self.core.m1_wait;
        self.core.reset();
        self.core.cycles = c;
        self.core.m1_wait = w;
        self.core.pc = self.reset_pc;
        if let Some(s) = self.m1_wait_in {
            self.core.m1_wait = ctx.signal(s) as u8;
        }
    }

    fn on_signal(&mut self, _input: u32, value: u32, _ctx: &mut Ctx) {
        self.core.m1_wait = value as u8;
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
        // the debugger needs to see every instruction before it runs; without it
        // (and without a PC trace) the core runs its own loop at full speed
        let dbg = ctx.dbg_active();
        let mut bus = Bus { ctx, space: self.space, io: self.io, int: self.int, nmi: self.nmi, busreq: self.busreq, ack: self.ack, int_vector: self.int_vector };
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
            "sp" => Some(self.core.sp as i64),
            "halted" => Some(self.core.halted as i64),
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
        let z = &self.core;
        let mut s = format!(
            "PC={:04X} SP={:04X} AF={:04X} BC={:04X} DE={:04X} HL={:04X} IX={:04X} IY={:04X} I={:02X} IM={} IFF={} {}",
            z.pc,
            z.sp,
            z.af(),
            z.bc(),
            z.de(),
            z.hl(),
            z.ix,
            z.iy,
            z.i,
            z.im,
            z.iff1 as u8,
            if z.halted { "HALT" } else { "" }
        );
        if !self.trace.is_empty() {
            let n = if let Some((t, z)) = &self.frozen {
                s.push_str(&format!(
                    "\nfrozen at {:.6}s: PC={:04X} SP={:04X} AF={:04X} BC={:04X} DE={:04X} HL={:04X} IX={:04X} IY={:04X}",
                    *t as f64 / emu_core::SEC as f64,
                    z.pc,
                    z.sp,
                    z.af(),
                    z.bc(),
                    z.de(),
                    z.hl(),
                    z.ix,
                    z.iy
                ));
                self.trace.len()
            } else {
                32
            };
            s.push_str("\nrecent PCs:");
            for k in 0..n {
                let i = (self.trace_pos + self.trace.len() - n + k) % self.trace.len();
                s.push_str(&format!(" {:04X}", self.trace[i]));
            }
        }
        s
    }
}

impl Z80Device {
    /// One instruction at a time, so the PC trace and the debugger can look in
    /// between. The core's own `run` is still what executes, so interrupts, NMI
    /// and HALT behave exactly as they do at full speed.
    fn run_stepwise(&mut self, bus: &mut Bus<'_, '_>, dbg: bool) {
        while self.core.cycles < bus.limit() {
            if dbg && bus.ctx.dbg_insn(self.core.pc as u32, self.core.sp as u32) {
                break;
            }
            if !self.trace.is_empty() && self.frozen.is_none() {
                if self.core.pc as i64 == self.freeze_pc && bus.ctx.now() >= self.freeze_after {
                    self.frozen = Some((bus.ctx.now(), self.core.clone()));
                }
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
            // a watchpoint may have fired inside the instruction
            if dbg && bus.ctx.dbg_stopped() {
                break;
            }
        }
    }
}

/// The debugger's view of the Z80: its registers, and the disassembler.
impl CpuDebug for Z80Device {
    fn arch(&self) -> &'static str {
        "Z80"
    }

    fn space(&self) -> SpaceId {
        self.space
    }

    fn iospace(&self) -> Option<IoId> {
        Some(self.io)
    }

    fn regs(&self) -> Vec<Reg> {
        let z = &self.core;
        vec![
            Reg::pc("PC", z.pc as u32, 16),
            Reg::sp("SP", z.sp as u32, 16),
            Reg::new("AF", z.af() as u32, 16),
            Reg::new("BC", z.bc() as u32, 16),
            Reg::new("DE", z.de() as u32, 16),
            Reg::new("HL", z.hl() as u32, 16),
            Reg::new("IX", z.ix as u32, 16),
            Reg::new("IY", z.iy as u32, 16),
            Reg::flags("F", z.f as u32, 8, "SZYHXPNC"),
            Reg::new("AF'", z.af2 as u32, 16),
            Reg::new("BC'", z.bc2 as u32, 16),
            Reg::new("DE'", z.de2 as u32, 16),
            Reg::new("HL'", z.hl2 as u32, 16),
            Reg::new("I", z.i as u32, 8),
            Reg::new("R", z.r as u32, 8),
            Reg::new("IM", z.im as u32, 8),
            Reg::new("IFF1", z.iff1 as u32, 1),
            Reg::new("IFF2", z.iff2 as u32, 1),
        ]
    }

    fn set_reg(&mut self, name: &str, v: u32) -> bool {
        let z = &mut self.core;
        let [hi, lo] = (v as u16).to_be_bytes();
        match name {
            "PC" => z.pc = v as u16,
            "SP" => z.sp = v as u16,
            "AF" => [z.a, z.f] = [hi, lo],
            "BC" => [z.b, z.c] = [hi, lo],
            "DE" => [z.d, z.e] = [hi, lo],
            "HL" => [z.h, z.l] = [hi, lo],
            "IX" => z.ix = v as u16,
            "IY" => z.iy = v as u16,
            "F" => z.f = v as u8,
            "AF'" => z.af2 = v as u16,
            "BC'" => z.bc2 = v as u16,
            "DE'" => z.de2 = v as u16,
            "HL'" => z.hl2 = v as u16,
            "I" => z.i = v as u8,
            "R" => z.r = v as u8,
            "IM" => z.im = (v as u8) & 3,
            "IFF1" => z.iff1 = v != 0,
            "IFF2" => z.iff2 = v != 0,
            // the 8-bit halves are not in the list above, which shows pairs, but
            // naming one is the obvious thing to try
            "A" => z.a = v as u8,
            "B" => z.b = v as u8,
            "C" => z.c = v as u8,
            "D" => z.d = v as u8,
            "E" => z.e = v as u8,
            "H" => z.h = v as u8,
            "L" => z.l = v as u8,
            _ => return false,
        }
        true
    }

    fn pc(&self) -> u32 {
        self.core.pc as u32
    }

    fn sp(&self) -> u32 {
        self.core.sp as u32
    }

    fn halted(&self) -> bool {
        self.core.halted
    }

    fn disasm(&self, addr: u32, rd: &mut dyn FnMut(u32) -> u8) -> Insn {
        dis::disasm(addr, rd)
    }

    fn max_insn_len(&self) -> u32 {
        4
    }

    fn stack_width(&self) -> u32 {
        2
    }
}

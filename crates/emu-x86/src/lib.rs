//! Intel 8086 / NEC V30 CPU module.
//!
//! ```toml
//! [[device]]
//! name = "cpu"
//! type = "v30"            # or "i8086"
//! clock = "cpu"
//! space = "main"          # memory address space (20 bits)
//! iospace = "io"          # I/O space (16 bits)
//! int_ack = "pic"         # device answering INTA with the vector number
//! int_vector = 0xFF       # vector when there is no int_ack device
//! trace = false           # keep the last 4096 PCs (shown by --dump)
//! inputs = { intr = "pic_int", nmi = 0, fpu = "fpu_fitted" }   # fpu 1 at a reset: there is an 8087
//! outputs = { fpu_int = "fpu_error" }                          # its INT line
//! ```
//!
//! `intr` is a level (taken while IF = 1), `nmi` is taken on its rising edge.
//! The debugger sees CS:IP as a 20-bit physical address.
//!
//! The 486 (`i486sx`, `i486dx`) is a core of its own: see [`dev486`].

pub mod dev486;
pub mod dis;
pub mod dis486;
pub mod fpu;
pub mod i486;
mod i486_sys;
pub mod x86;

use emu_core::debug::{CpuDebug, Insn, Reg};
use emu_core::io::IoId;
use emu_core::memory::SpaceId;
use emu_core::{BuildCtx, Ctx, DevId, Device, Registry, SigId, StateIo};
use x86::{Model, X86, X86Bus};

pub fn register(reg: &mut Registry) {
    reg.add("v30", "NEC V30 (uPD70116) CPU", |bc| Ok(Box::new(X86Device::new(bc, Model::V30)?)));
    reg.add("i8086", "Intel 8086 CPU", |bc| Ok(Box::new(X86Device::new(bc, Model::I8086)?)));
    reg.add("i486sx", "Intel 486SX CPU (no FPU)", |bc| Ok(Box::new(dev486::I486Device::new(bc, false)?)));
    reg.add("i486dx", "Intel 486DX CPU (with its FPU)", |bc| Ok(Box::new(dev486::I486Device::new(bc, true)?)));
}

pub struct X86Device {
    pub core: X86,
    space: SpaceId,
    io: IoId,
    intr: SigId,
    nmi: SigId,
    /// Whether there is an 8087, looked at when the machine is reset.
    fpu: SigId,
    fpu_int: SigId,
    ack: Option<DevId>,
    int_vector: u8,
    trace: Vec<u32>,
    trace_pos: usize,
}

impl X86Device {
    fn new(bc: &mut BuildCtx, model: Model) -> Result<X86Device, String> {
        Ok(X86Device {
            core: X86::new(model),
            space: bc.space("space")?,
            io: bc.iospace("iospace")?,
            intr: bc.input("intr", 0),
            nmi: bc.input("nmi", 0),
            fpu: bc.input("fpu", 0),
            fpu_int: bc.output("fpu_int"),
            ack: bc.device("int_ack")?,
            int_vector: bc.int("int_vector", 0xFF) as u8,
            trace: if bc.bool("trace", false) { vec![0; bc.int("trace_len", 4096).max(64) as usize] } else { vec![] },
            trace_pos: 0,
        })
    }
}

struct Bus<'x, 'a> {
    ctx: &'x mut Ctx<'a>,
    space: SpaceId,
    io: IoId,
    intr: SigId,
    nmi: SigId,
    fpu_int: SigId,
    ack: Option<DevId>,
    int_vector: u8,
}

impl X86Bus for Bus<'_, '_> {
    #[inline]
    fn read(&mut self, addr: u32) -> u8 {
        self.ctx.read(self.space, addr)
    }
    #[inline]
    fn write(&mut self, addr: u32, v: u8) {
        self.ctx.write(self.space, addr, v)
    }
    fn io_read(&mut self, port: u16, cycles: u64) -> u8 {
        self.ctx.sync_cycles(cycles);
        self.ctx.io_read(self.io, port as u32)
    }
    fn io_write(&mut self, port: u16, v: u8, cycles: u64) {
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
    #[inline]
    fn intr_line(&self) -> bool {
        self.ctx.signal(self.intr) != 0
    }
    #[inline]
    fn nmi_line(&self) -> bool {
        self.ctx.signal(self.nmi) != 0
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
    fn fpu_int(&mut self, on: bool) {
        self.ctx.set_signal(self.fpu_int, on as u32);
    }
}

impl Device for X86Device {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.core.ndp = (ctx.signal(self.fpu) != 0).then(Box::default);
        self.core.reset();
        ctx.set_signal(self.fpu_int, 0);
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
        let mut bus = Bus { ctx, space: self.space, io: self.io, intr: self.intr, nmi: self.nmi, fpu_int: self.fpu_int, ack: self.ack, int_vector: self.int_vector };
        if self.trace.is_empty() && !dbg {
            self.core.run(&mut bus);
        } else {
            while self.core.cycles < bus.limit() {
                if dbg && bus.ctx.dbg_insn(self.core.pc(), x86::linear(self.core.s[x86::SS], self.core.r[x86::SP])) {
                    break;
                }
                if !self.trace.is_empty() {
                    self.trace[self.trace_pos] = self.core.pc();
                    self.trace_pos = (self.trace_pos + 1) % self.trace.len();
                }
                self.core.step(&mut bus);
                if dbg && bus.ctx.dbg_stopped() {
                    break;
                }
            }
        }
        let c = self.core.cycles;
        ctx.sync_cycles(c);
    }

    fn query(&self, key: &str) -> Option<i64> {
        let c = &self.core;
        match key {
            "pc" => Some(c.pc() as i64),
            "ip" => Some(c.ip as i64),
            "cs" => Some(c.s[x86::CS] as i64),
            "sp" => Some(c.r[x86::SP] as i64),
            "halted" => Some(c.halted as i64),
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
            "AX={:04X} BX={:04X} CX={:04X} DX={:04X} SP={:04X} BP={:04X} SI={:04X} DI={:04X} CS={:04X} DS={:04X} ES={:04X} SS={:04X} IP={:04X} F={:04X}{}",
            c.r[0], c.r[3], c.r[1], c.r[2], c.r[4], c.r[5], c.r[6], c.r[7], c.s[1], c.s[3], c.s[0], c.s[2], c.ip, c.flags_word(),
            if c.halted { " HLT" } else { "" }
        );
        if let Some(n) = &c.ndp {
            s.push_str("\n8087 ");
            s.push_str(&n.fpu.shown());
        }
        if !self.trace.is_empty() {
            s.push_str("\nrecent PCs:");
            let n = 32.min(self.trace.len());
            for k in 0..n {
                let i = (self.trace_pos + self.trace.len() - n + k) % self.trace.len();
                s.push_str(&format!(" {:05X}", self.trace[i]));
            }
        }
        s
    }
}

const REGS: [&str; 8] = ["AX", "CX", "DX", "BX", "SP", "BP", "SI", "DI"];
const SREGS: [&str; 4] = ["ES", "CS", "SS", "DS"];

impl CpuDebug for X86Device {
    fn arch(&self) -> &'static str {
        match self.core.model {
            Model::V30 => "V30",
            Model::I8086 => "8086",
        }
    }

    fn addr_bits(&self) -> u32 {
        20
    }

    fn space(&self) -> SpaceId {
        self.space
    }

    fn iospace(&self) -> Option<IoId> {
        Some(self.io)
    }

    fn regs(&self) -> Vec<Reg> {
        let c = &self.core;
        vec![
            Reg::pc("PC", c.pc(), 20),
            Reg::new("AX", c.r[0] as u32, 16),
            Reg::new("BX", c.r[3] as u32, 16),
            Reg::new("CX", c.r[1] as u32, 16),
            Reg::new("DX", c.r[2] as u32, 16),
            Reg::sp("SP", c.r[4] as u32, 16),
            Reg::new("BP", c.r[5] as u32, 16),
            Reg::new("SI", c.r[6] as u32, 16),
            Reg::new("DI", c.r[7] as u32, 16),
            Reg::new("CS", c.s[1] as u32, 16),
            Reg::new("DS", c.s[3] as u32, 16),
            Reg::new("ES", c.s[0] as u32, 16),
            Reg::new("SS", c.s[2] as u32, 16),
            Reg::new("IP", c.ip as u32, 16),
            Reg::flags("F", c.flags_word() as u32 & 0x0FFF, 12, "ODITSZ-A-P-C"),
        ]
    }

    fn set_reg(&mut self, name: &str, v: u32) -> bool {
        let c = &mut self.core;
        if let Some(i) = REGS.iter().position(|r| *r == name) {
            c.r[i] = v as u16;
        } else if let Some(i) = SREGS.iter().position(|r| *r == name) {
            c.s[i] = v as u16;
        } else {
            match name {
                "IP" => c.ip = v as u16,
                "PC" => c.ip = (v.wrapping_sub((c.s[x86::CS] as u32) << 4)) as u16,
                "F" => c.flags = (v as u16 & 0x0FD5) | 0xF002,
                _ => return false,
            }
        }
        true
    }

    fn pc(&self) -> u32 {
        self.core.pc()
    }

    fn sp(&self) -> u32 {
        x86::linear(self.core.s[x86::SS], self.core.r[x86::SP])
    }

    fn halted(&self) -> bool {
        self.core.halted
    }

    fn disasm(&self, addr: u32, rd: &mut dyn FnMut(u32) -> u8) -> Insn {
        dis::disasm(addr, rd)
    }

    fn max_insn_len(&self) -> u32 {
        7
    }
}

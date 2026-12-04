//! The debugger's machine-side half: breakpoints, stepping and the CPU-agnostic
//! view of an executing device.
//!
//! The framework knows nothing about any particular processor. A CPU module adds
//! debugging by implementing [`CpuDebug`] (registers, the program counter and a
//! disassembler) and by taking the single-instruction path in its `run` while
//! [`DebugCtl::active`] is set. Everything else — breakpoints, step in/over/out,
//! watchpoints, the stop reason — lives here and works for any processor.
//!
//! Only [`DebugCtl::active`] costs anything on the normal path: a CPU checks it
//! once per slice and otherwise runs its usual loop, so a machine without the
//! debug window open runs at full speed.

use crate::io::IoId;
use crate::memory::SpaceId;
use crate::device::DevId;

/// What a register looks like in the register view.
#[derive(Clone, Debug)]
pub struct Reg {
    pub name: &'static str,
    pub value: u32,
    /// Width in bits (1, 8, 16, 32): decides how it is shown and edited.
    pub bits: u8,
    /// Bit letters from the most significant bit down, for a flag register
    /// (`"SZ5H3PNC"` on a Z80). A '-' marks an unused bit.
    pub flags: Option<&'static str>,
    /// The program counter: the disassembly view follows it.
    pub is_pc: bool,
    /// The stack pointer: the stack view follows it.
    pub is_sp: bool,
}

impl Reg {
    pub fn new(name: &'static str, value: u32, bits: u8) -> Reg {
        Reg { name, value, bits, flags: None, is_pc: false, is_sp: false }
    }
    pub fn pc(name: &'static str, value: u32, bits: u8) -> Reg {
        Reg { is_pc: true, ..Reg::new(name, value, bits) }
    }
    pub fn sp(name: &'static str, value: u32, bits: u8) -> Reg {
        Reg { is_sp: true, ..Reg::new(name, value, bits) }
    }
    pub fn flags(name: &'static str, value: u32, bits: u8, letters: &'static str) -> Reg {
        Reg { flags: Some(letters), ..Reg::new(name, value, bits) }
    }
}

/// What kind of instruction it is, so the debugger can step over calls, step out
/// of them and follow branches without knowing the processor.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum InsnKind {
    #[default]
    Normal,
    /// Unconditional jump.
    Jump,
    /// Conditional jump (execution may also fall through).
    CondJump,
    /// Subroutine call: "step over" runs it to completion.
    Call,
    /// Return from a subroutine.
    Ret,
    /// Stops until an interrupt.
    Halt,
    /// Not a valid opcode.
    Illegal,
}

/// One disassembled instruction.
#[derive(Clone, Debug, Default)]
pub struct Insn {
    pub addr: u32,
    pub len: u32,
    /// Mnemonic and operands, e.g. `"LD A,(HL)"`.
    pub text: String,
    /// The bytes it is made of.
    pub bytes: Vec<u8>,
    pub kind: InsnKind,
    /// Where it branches to, when the address is in the instruction itself.
    pub target: Option<u32>,
}

impl Insn {
    pub fn hex(&self) -> String {
        self.bytes.iter().map(|b| format!("{:02X}", b)).collect::<Vec<_>>().join(" ")
    }
}

/// The debugger's view of an executing device. A CPU module implements this; the
/// debugger needs nothing else to show registers, disassemble and step.
pub trait CpuDebug {
    /// Short name of the processor, e.g. `"Z80"`.
    fn arch(&self) -> &'static str;
    /// Width of its address bus (16 on a Z80): how addresses are shown and wrapped.
    fn addr_bits(&self) -> u32 {
        16
    }
    /// Its memory address space and I/O space, so the debugger looks at the same
    /// memory the processor sees (a sub-CPU usually has its own).
    fn space(&self) -> SpaceId;
    fn iospace(&self) -> Option<IoId> {
        None
    }
    /// Registers in display order.
    fn regs(&self) -> Vec<Reg>;
    /// Change a register (by the name [`regs`](Self::regs) gave it).
    fn set_reg(&mut self, _name: &str, _v: u32) -> bool {
        false
    }
    fn pc(&self) -> u32;
    fn sp(&self) -> u32 {
        0
    }
    /// Stopped waiting for an interrupt (Z80 HALT).
    fn halted(&self) -> bool {
        false
    }
    /// Disassemble the instruction at `addr`, reading its bytes through `rd`.
    fn disasm(&self, addr: u32, rd: &mut dyn FnMut(u32) -> u8) -> Insn;
    /// Longest instruction in bytes: how far back the disassembly view may have to
    /// look to line itself up.
    fn max_insn_len(&self) -> u32 {
        4
    }
    /// Bytes one pushed return address takes (2 on a Z80), for the stack view.
    fn stack_width(&self) -> u32 {
        2
    }
    /// Words are stored high byte first (6809), for the stack view.
    fn big_endian(&self) -> bool {
        false
    }
}

/// What a breakpoint watches.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BpKind {
    /// An instruction is about to be executed at the address.
    Exec,
    /// A memory read of the address.
    Read,
    /// A memory write of the address.
    Write,
    /// An I/O port read.
    IoRead,
    /// An I/O port write.
    IoWrite,
}

impl BpKind {
    pub fn name(self) -> &'static str {
        match self {
            BpKind::Exec => "exec",
            BpKind::Read => "read",
            BpKind::Write => "write",
            BpKind::IoRead => "in",
            BpKind::IoWrite => "out",
        }
    }
    /// Breakpoints that are checked on a bus access rather than at an instruction.
    pub fn is_access(self) -> bool {
        self != BpKind::Exec
    }
    pub fn all() -> [BpKind; 5] {
        [BpKind::Exec, BpKind::Read, BpKind::Write, BpKind::IoRead, BpKind::IoWrite]
    }
}

#[derive(Clone, Debug)]
pub struct Bp {
    pub id: u32,
    pub kind: BpKind,
    /// First address (or port) it covers.
    pub addr: u32,
    /// How many consecutive addresses (1 for a single one).
    pub len: u32,
    /// The space (or I/O space) it belongs to; access breakpoints only fire there.
    pub space: u32,
    pub enabled: bool,
    /// Stop only when the accessed value equals this.
    pub value: Option<u8>,
    /// Skip the first `pass` hits.
    pub pass: u32,
    /// Removed once it has fired (used by "run to cursor").
    pub once: bool,
    pub hits: u64,
}

impl Bp {
    /// A breakpoint on one address, enabled, with no condition.
    pub fn new(kind: BpKind, space: u32, addr: u32) -> Bp {
        Bp { id: 0, kind, addr, len: 1, space, enabled: true, value: None, pass: 0, once: false, hits: 0 }
    }
    /// Stop before the instruction at `addr` is executed.
    pub fn exec(addr: u32) -> Bp {
        Bp::new(BpKind::Exec, 0, addr)
    }
    pub fn covers(&self, addr: u32) -> bool {
        addr.wrapping_sub(self.addr) < self.len.max(1)
    }
    /// A short description, as the breakpoint list shows it.
    pub fn text(&self) -> String {
        let mut s = if self.len > 1 {
            format!("{} {:04X}-{:04X}", self.kind.name(), self.addr, self.addr + self.len - 1)
        } else {
            format!("{} {:04X}", self.kind.name(), self.addr)
        };
        if let Some(v) = self.value {
            s.push_str(&format!(" = {:02X}", v));
        }
        if self.pass > 0 {
            s.push_str(&format!(" after {}", self.pass));
        }
        s
    }
}

/// Why the machine stopped.
#[derive(Clone, Debug)]
pub enum StopReason {
    /// The user asked it to.
    User,
    /// A step request finished.
    Step,
    Breakpoint {
        id: u32,
        kind: BpKind,
        addr: u32,
        /// The value read or written, for an access breakpoint.
        value: Option<u8>,
        /// The device that made the access (a CPU, or a DMA controller).
        dev: Option<DevId>,
    },
    /// A step ran for longer than the debugger was willing to wait.
    StepLimit,
}

impl StopReason {
    pub fn text(&self) -> String {
        match self {
            StopReason::User => "stopped".into(),
            StopReason::Step => "step".into(),
            StopReason::StepLimit => "step gave up (too many instructions)".into(),
            StopReason::Breakpoint { id, kind, addr, value, .. } => match value {
                Some(v) => format!("breakpoint {} ({} {:04X} = {:02X})", id, kind.name(), addr, v),
                None => format!("breakpoint {} ({} {:04X})", id, kind.name(), addr),
            },
        }
    }
}

/// A pending step request for one executing device.
#[derive(Clone, Copy, Debug)]
pub enum Step {
    /// Execute this many instructions, then stop.
    Count(u32),
    /// Run until an instruction boundary where the program counter is `pc` (when
    /// given) and the stack pointer has reached `min_sp` (when given): this is how
    /// "step over" and "step out" are expressed without knowing the processor.
    Until { pc: Option<u32>, min_sp: Option<u32> },
}

/// What the user asked for when they pressed a step button. The machine turns it
/// into a [`Step`] using the disassembler, so the debugger's buttons mean the
/// same thing on any processor.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StepAction {
    /// One instruction, into a subroutine call.
    Into,
    /// One instruction, running a subroutine call to its end.
    Over,
    /// Until the current subroutine returns.
    Out,
    /// That many instructions.
    Count(u32),
}

/// Per-CPU debugger bookkeeping.
#[derive(Clone, Default)]
pub struct CpuDbg {
    pub dev: DevId,
    pub step: Option<Step>,
    /// Instructions executed since the step was requested (a guard against a
    /// "step over" whose subroutine never returns).
    pub step_insns: u64,
    /// Don't fire an execute breakpoint on the very first instruction after a
    /// resume, or the machine could never leave the breakpoint it stopped at.
    pub skip_bp: bool,
    /// Program counters of the instructions last executed (newest last).
    pub history: std::collections::VecDeque<u32>,
}

/// How many instructions a step may run before the debugger gives up.
pub const STEP_LIMIT: u64 = 200_000_000;
/// How many recent program counters each CPU keeps while the debugger is open.
pub const HISTORY: usize = 256;

/// The debugger's control block, part of the [`World`](crate::device::World) so
/// that executing devices can see it from their `run`.
#[derive(Default)]
pub struct DebugCtl {
    /// The debug window is open: CPUs take the single-instruction path.
    pub active: bool,
    /// Emulated time is frozen (the machine hit a breakpoint or was stopped).
    pub stopped: bool,
    pub reason: Option<StopReason>,
    pub bps: Vec<Bp>,
    next_id: u32,
    /// Any enabled access breakpoint: I/O accesses are checked. (Memory accesses
    /// go by each space's own `watched` flag, which costs nothing to look at.)
    pub access_bps: bool,
    /// The breakpoints have changed: the spaces' `watched` flags need redoing.
    pub dirty: bool,
    /// Per executing device, in the order of [`World::cpus`](crate::device::World::cpus).
    pub cpus: Vec<CpuDbg>,
    /// Keep the recent program counters (costs a little, so only while asked).
    pub keep_history: bool,
}

impl DebugCtl {
    /// Switch the debugger on or off. Switching it off resumes the machine.
    pub fn set_active(&mut self, on: bool) {
        self.active = on;
        self.refresh();
        if !on {
            self.stopped = false;
            self.reason = None;
            for c in &mut self.cpus {
                c.step = None;
            }
        }
    }

    pub fn add_bp(&mut self, mut bp: Bp) -> u32 {
        self.next_id += 1;
        bp.id = self.next_id;
        let id = bp.id;
        self.bps.push(bp);
        self.refresh();
        id
    }

    pub fn remove_bp(&mut self, id: u32) {
        self.bps.retain(|b| b.id != id);
        self.refresh();
    }

    pub fn clear_bps(&mut self) {
        self.bps.clear();
        self.refresh();
    }

    pub fn bp_mut(&mut self, id: u32) -> Option<&mut Bp> {
        self.bps.iter_mut().find(|b| b.id == id)
    }

    /// Recompute the cached "are there any access breakpoints" flag. Call after
    /// changing a breakpoint's `kind` or `enabled`.
    pub fn refresh(&mut self) {
        self.access_bps = self.active && self.bps.iter().any(|b| b.enabled && b.kind.is_access());
        self.dirty = true;
    }

    /// Does `space` hold an enabled memory read or write breakpoint?
    pub fn watches_space(&self, space: u32) -> bool {
        self.active && self.bps.iter().any(|b| b.enabled && matches!(b.kind, BpKind::Read | BpKind::Write) && b.space == space)
    }

    /// Stop the machine (the running slice ends after the current instruction).
    pub fn stop(&mut self, reason: StopReason) {
        self.stopped = true;
        self.reason = Some(reason);
        for c in &mut self.cpus {
            c.step = None;
        }
    }

    /// Let the machine run again. `skip_bp` keeps the execute breakpoint under
    /// each program counter from firing straight away.
    pub fn resume(&mut self) {
        self.stopped = false;
        self.reason = None;
        for c in &mut self.cpus {
            c.step = None;
            c.skip_bp = true;
            c.step_insns = 0;
        }
    }

    /// Start a step on one executing device; the others keep running with it.
    pub fn start_step(&mut self, cpu: usize, step: Step) {
        self.stopped = false;
        self.reason = None;
        for (i, c) in self.cpus.iter_mut().enumerate() {
            c.skip_bp = true;
            c.step_insns = 0;
            c.step = if i == cpu { Some(step) } else { None };
        }
    }

    /// The first enabled access breakpoint matching an access, if any.
    pub fn match_access(&self, kind: BpKind, space: u32, addr: u32, value: u8) -> Option<usize> {
        self.bps.iter().position(|b| b.enabled && b.kind == kind && b.space == space && b.covers(addr) && b.value.is_none_or(|v| v == value))
    }
}

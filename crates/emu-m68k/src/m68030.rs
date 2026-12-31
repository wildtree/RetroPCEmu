//! Motorola MC68030 / MC68EC030 interpreter core, generic over the bus.
//!
//! The whole integer instruction set (the 68000's with the 68020's additions:
//! scaled index and memory indirect addressing, bit fields, 32-bit multiply and
//! divide, CAS / CAS2, CHK2 / CMP2, PACK / UNPK, TRAPcc, long branches, MOVEC,
//! MOVES, RTD, ...), the three stack pointers, the vector base, and the exception
//! frames of the 68030 (formats 0, 1, 2, A and B).
//!
//! A bus error stops the instruction where it happens: the registers go back to
//! what they were before it and a format B frame is stacked. RTE runs the
//! instruction again; when the handler has cleared DF in the special status word,
//! the access that failed takes its data from the frame (a read) or is left out
//! (a write), as on the real processor.
//!
//! An MC68882 may be there ([`fpu`]). Line F words of no coprocessor are the line F
//! exception (Human68k's DOS calls, or the FPU emulator's hook). The MMU's
//! registers can be moved but nothing is translated, as on the MC68EC030.
//!
//! Timing is an approximation: the cache case times of the MC68030 user's manual
//! with the instruction and data caches (256 bytes each) modelled by their tags,
//! and a bus that finishes a write while the next instruction runs. The width,
//! speed and cacheability of the bus come from `areas`.

use crate::alu::{self, sext, Sz, SR_C, SR_N, SR_S, SR_V, SR_X, SR_Z};
use crate::m68k::{
    M68kBus, V_ADDRESS_ERROR, V_BUS_ERROR, V_CHK, V_ILLEGAL, V_LINE_A, V_LINE_F, V_PRIVILEGE, V_TRACE, V_TRAP0, V_TRAPV, V_ZERO_DIVIDE,
};

pub mod fpu;

pub const SR_T1: u16 = 0x8000;
pub const SR_T0: u16 = 0x4000;
pub const SR_M: u16 = 0x1000;
const SR_MASK: u16 = 0xF71F;
/// A frame of an unknown format given to RTE.
pub const V_FORMAT: u32 = 14;

// special status word
const SSW_FB: u16 = 0x4000;
const SSW_RB: u16 = 0x1000;
const SSW_DF: u16 = 0x0100;
const SSW_RM: u16 = 0x0080;
const SSW_READ: u16 = 0x0040;

// cache control register
const CACR_EI: u32 = 0x0001;
const CACR_FI: u32 = 0x0002;
const CACR_CEI: u32 = 0x0004;
const CACR_CI: u32 = 0x0008;
const CACR_ED: u32 = 0x0100;
const CACR_FD: u32 = 0x0200;
const CACR_CED: u32 = 0x0400;
const CACR_CD: u32 = 0x0800;
const CACR_WA: u32 = 0x2000;
const CACR_MASK: u32 = 0x3313;

/// The bus in a part of the address space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    /// Clock cycles of one bus cycle.
    pub cycles: u8,
    /// log2 of the port's width in bytes (0, 1, 2).
    pub width: u8,
    /// What is read may go into the caches.
    pub cache: bool,
}

impl Default for Area {
    fn default() -> Area {
        Area { cycles: 3, width: 2, cache: true }
    }
}

/// Why an instruction ended early.
#[derive(Clone, Copy, Debug)]
enum Stop {
    /// A bus or address error (in `fault`): the instruction is undone.
    Fault,
    /// An exception raised by the instruction: vector, frame format, stacked PC.
    Exc(u32, u16, u32),
}

type Res<T> = Result<T, Stop>;

#[derive(Clone, Copy, Default, Debug)]
struct Fault {
    vector: u32,
    addr: u32,
    ssw: u16,
    /// The data being written.
    data: u32,
    /// Which data access of the instruction it was.
    at: u16,
}

/// A decoded effective address.
#[derive(Clone, Copy, Debug)]
enum Ea {
    D(usize),
    A(usize),
    Mem(u32),
    Imm(u32),
}

/// A bit field operand.
struct Field {
    ea: Ea,
    /// The offset as given, for BFFFO.
    offset: u32,
    width: u32,
    /// Memory: the first byte, the bit in it, and the bytes the field touches.
    addr: u32,
    bit: u32,
    bytes: u32,
}

/// The processor at the start of a loop, and when that was. A program that waits goes
/// round a few instructions that only read memory. If one lap has changed no register and
/// nothing outside of the processor, so will all the next ones, until something else
/// happens: they need not be executed (see [`M68030::looped`]).
#[derive(Clone, Default)]
struct Lap {
    /// false: something happened since that cannot be repeated for nothing
    still: bool,
    /// jumps back to other places since
    others: u8,
    d: [u32; 8],
    a: [u32; 8],
    sps: [u32; 3],
    pc: u32,
    sr: u16,
    fetched: u32,
    bus_free: u64,
    cycles: u64,
}

#[derive(Clone)]
pub struct M68030 {
    pub d: [u32; 8],
    /// A0-A7; A7 is the stack pointer in use.
    pub a: [u32; 8],
    /// USP, ISP, MSP; the one in use is in A7 and stale here.
    sps: [u32; 3],
    pub pc: u32,
    pub sr: u16,
    pub vbr: u32,
    pub sfc: u32,
    pub dfc: u32,
    pub cacr: u32,
    pub caar: u32,
    /// TT0, TT1 (AC0, AC1 on the EC030), TC, MMUSR.
    pub mmu: [u32; 4],
    /// SRP, CRP.
    pub root: [u64; 2],
    pub cycles: u64,
    /// STOP: waiting for an interrupt.
    pub stopped: bool,
    /// Double bus fault: the processor has halted until reset.
    pub halted: bool,
    /// Address of the instruction being executed.
    pub insn_pc: u32,
    pub ir: u16,
    nmi_prev: bool,
    fault: Fault,
    cyc: u32,
    /// The instruction changed the flow (for the T0 trace).
    flow: bool,
    /// Data accesses of this instruction so far.
    at: u16,
    /// A data access already completed by a bus error handler: which one of the
    /// instruction to come, and its data.
    resume: bool,
    resume_at: u16,
    resume_data: u32,
    /// When the bus has finished the write it is doing.
    bus_free: u64,
    /// The long word the last instruction fetch came from.
    fetched: u32,
    /// Cached long words: address | 1.
    icache: [u32; 64],
    dcache: [u32; 64],
    /// The last time round a loop.
    lap: Lap,
    /// What `Lap` does not hold may have changed: the caches, a control register, the FPU.
    hidden: bool,
    /// The bus by 64KB of address, `area_mask` + 1 of them.
    pub areas: Vec<Area>,
    pub area_mask: u32,
    /// Where the reset vector is read (see the MC68000 core).
    pub reset_base: u32,
    /// The coprocessor, if there is one.
    pub fpu: Option<fpu::Fpu>,
}

impl Default for M68030 {
    fn default() -> M68030 {
        M68030::new()
    }
}

/// Which of USP / ISP / MSP is A7.
#[inline]
fn stack_of(sr: u16) -> usize {
    match sr & (SR_S | SR_M) {
        SR_S => 1,
        x if x & SR_S != 0 => 2,
        _ => 0,
    }
}

impl M68030 {
    pub fn new() -> M68030 {
        M68030 {
            d: [0; 8],
            a: [0; 8],
            sps: [0; 3],
            pc: 0,
            sr: 0x2700,
            vbr: 0,
            sfc: 0,
            dfc: 0,
            cacr: 0,
            caar: 0,
            mmu: [0; 4],
            root: [0; 2],
            cycles: 0,
            stopped: false,
            halted: false,
            insn_pc: 0,
            ir: 0,
            nmi_prev: false,
            fault: Fault::default(),
            cyc: 0,
            flow: false,
            at: 0,
            resume: false,
            resume_at: 0,
            resume_data: 0,
            bus_free: 0,
            fetched: 1,
            icache: [0; 64],
            dcache: [0; 64],
            lap: Lap::default(),
            hidden: false,
            areas: vec![Area::default()],
            area_mask: 0,
            reset_base: 0,
            fpu: None,
        }
    }

    /// RESET: supervisor mode on the interrupt stack, interrupts masked, caches
    /// and address translation off, ISP and PC from the vector table.
    pub fn reset<B: M68kBus>(&mut self, b: &mut B) {
        self.sr = 0x2700;
        self.stopped = false;
        self.halted = false;
        self.nmi_prev = false;
        self.resume = false;
        self.vbr = 0;
        self.cacr = 0;
        self.mmu = [0; 4];
        self.icache = [0; 64];
        self.dcache = [0; 64];
        self.fetched = 1;
        if self.fpu.is_some() {
            self.fpu = Some(fpu::Fpu::default());
        }
        self.a[7] = b.read32(self.reset_base);
        self.pc = b.read32(self.reset_base.wrapping_add(4));
        self.insn_pc = self.pc;
        let _ = b.take_bus_error();
        self.cycles += 40;
    }

    pub fn state(&mut self, s: &mut emu_core::StateIo) {
        s.slice(&mut self.d);
        s.slice(&mut self.a);
        s.slice(&mut self.sps);
        s.f(&mut self.pc);
        s.f(&mut self.sr);
        s.f(&mut self.vbr);
        s.f(&mut self.sfc);
        s.f(&mut self.dfc);
        s.f(&mut self.cacr);
        s.f(&mut self.caar);
        s.slice(&mut self.mmu);
        s.slice(&mut self.root);
        s.f(&mut self.cycles);
        s.f(&mut self.stopped);
        s.f(&mut self.halted);
        s.f(&mut self.insn_pc);
        s.f(&mut self.ir);
        s.f(&mut self.nmi_prev);
        s.f(&mut self.resume);
        s.f(&mut self.resume_at);
        s.f(&mut self.resume_data);
        s.f(&mut self.bus_free);
        s.f(&mut self.fetched);
        s.slice(&mut self.icache);
        s.slice(&mut self.dcache);
        let mut fpu = self.fpu.is_some();
        s.f(&mut fpu);
        if fpu != self.fpu.is_some() {
            // (a state of a machine with the other setting)
            self.fpu = fpu.then(fpu::Fpu::default);
        }
        if let Some(f) = &mut self.fpu {
            f.state(s);
        }
    }

    #[inline]
    pub fn supervisor(&self) -> bool {
        self.sr & SR_S != 0
    }

    /// USP (0), ISP (1), MSP (2).
    pub fn sp(&self, which: usize) -> u32 {
        if stack_of(self.sr) == which { self.a[7] } else { self.sps[which] }
    }
    pub fn set_sp(&mut self, which: usize, v: u32) {
        if stack_of(self.sr) == which {
            self.a[7] = v;
        } else {
            self.sps[which] = v;
        }
    }

    /// Set the whole status register, changing the stack pointer with the mode.
    pub fn set_sr(&mut self, v: u16) {
        let v = v & SR_MASK;
        let (old, new) = (stack_of(self.sr), stack_of(v));
        if old != new {
            self.sps[old] = self.a[7];
            self.a[7] = self.sps[new];
        }
        self.sr = v;
    }

    #[inline]
    fn flag(&self, m: u16) -> bool {
        self.sr & m != 0
    }
    #[inline]
    fn setf(&mut self, m: u16, on: bool) {
        alu::setf(&mut self.sr, m, on)
    }
    #[inline]
    fn logic_flags(&mut self, v: u32, sz: Sz) {
        alu::logic_flags(&mut self.sr, v, sz)
    }
    #[inline]
    fn add(&mut self, s: u32, d: u32, sz: Sz) -> u32 {
        alu::add(&mut self.sr, s, d, false, sz, false)
    }
    #[inline]
    fn sub(&mut self, s: u32, d: u32, sz: Sz) -> u32 {
        alu::sub(&mut self.sr, s, d, false, sz, true, false)
    }
    #[inline]
    fn cmp(&mut self, s: u32, d: u32, sz: Sz) {
        alu::sub(&mut self.sr, s, d, false, sz, false, false);
    }

    // ------------------------------------------------------------- bus

    #[inline]
    fn area(&self, addr: u32) -> Area {
        self.areas[((addr >> 16) & self.area_mask) as usize]
    }

    /// The bus cycles of `n` bytes at `addr`, once the bus is free; the
    /// processor waits for them (a read) or goes on (a write).
    #[inline]
    fn bus_time(&mut self, addr: u32, n: u32, wait: bool) {
        let ar = self.area(addr);
        let w = ar.width as u32;
        let count = (addr.wrapping_add(n - 1) >> w).wrapping_sub(addr >> w).wrapping_add(1) & 7;
        let now = self.cycles + self.cyc as u64;
        let start = now.max(self.bus_free);
        self.bus_free = start + (count * ar.cycles as u32) as u64;
        // a table time already holds a two clock bus cycle
        self.cyc += if wait { ((self.bus_free - now) as u32).saturating_sub(2) } else { (start - now) as u32 };
    }

    #[inline]
    fn read_time(&mut self, addr: u32, n: u32) {
        if self.cacr & CACR_ED != 0 && self.area(addr).cache {
            let (first, last) = (addr & !3, addr.wrapping_add(n - 1) & !3);
            let hit = |c: &[u32; 64], l: u32| c[((l >> 2) & 63) as usize] == l | 1;
            if hit(&self.dcache, first) && (first == last || hit(&self.dcache, last)) {
                return;
            }
            if self.cacr & CACR_FD == 0 {
                self.hidden = true;
                self.dcache[((first >> 2) & 63) as usize] = first | 1;
                self.dcache[((last >> 2) & 63) as usize] = last | 1;
            }
        }
        self.bus_time(addr, n, true);
    }

    #[inline]
    fn write_time(&mut self, addr: u32, n: u32) {
        if self.cacr & (CACR_WA | CACR_ED) == CACR_WA | CACR_ED && n == 4 && addr & 3 == 0 && self.area(addr).cache && self.cacr & CACR_FD == 0 {
            let tag = &mut self.dcache[((addr >> 2) & 63) as usize];
            self.hidden |= *tag != addr | 1;
            *tag = addr | 1;
        }
        self.bus_time(addr, n, false);
    }

    fn data_fc(&self) -> u16 {
        if self.supervisor() { 5 } else { 1 }
    }

    #[cold]
    fn data_fault<T>(&mut self, addr: u32, sz: Sz, read: bool, data: u32) -> Res<T> {
        let size = match sz {
            Sz::B => 0x10,
            Sz::W => 0x20,
            Sz::L => 0,
        };
        let ssw = SSW_DF | if read { SSW_READ } else { 0 } | size | self.data_fc();
        self.fault = Fault { vector: V_BUS_ERROR, addr, ssw, data, at: self.at };
        Err(Stop::Fault)
    }

    /// A data access starts: true if a bus error handler has already done it.
    #[inline]
    fn done_already(&mut self) -> bool {
        self.at = self.at.wrapping_add(1);
        if self.resume && self.at == self.resume_at {
            self.resume = false;
            return true;
        }
        false
    }

    fn rd<B: M68kBus>(&mut self, b: &mut B, addr: u32, sz: Sz) -> Res<u32> {
        if self.done_already() {
            return Ok(self.resume_data & sz.mask());
        }
        self.read_time(addr, sz.bytes());
        let v = match sz {
            Sz::B => b.read8(addr) as u32,
            Sz::W if addr & 1 == 0 => b.read16(addr) as u32,
            Sz::L if addr & 1 == 0 => b.read32(addr),
            // misaligned: the bytes one by one
            _ => (0..sz.bytes()).fold(0, |v, i| (v << 8) | b.read8(addr.wrapping_add(i)) as u32),
        };
        if b.take_bus_error() {
            return self.data_fault(addr, sz, true, 0);
        }
        Ok(v)
    }

    fn wr<B: M68kBus>(&mut self, b: &mut B, addr: u32, sz: Sz, v: u32) -> Res<()> {
        if self.done_already() {
            return Ok(());
        }
        self.write_time(addr, sz.bytes());
        match sz {
            Sz::B => b.write8(addr, v as u8),
            Sz::W if addr & 1 == 0 => b.write16(addr, v as u16),
            Sz::L if addr & 1 == 0 => b.write32(addr, v),
            _ => {
                let n = sz.bytes();
                for i in 0..n {
                    b.write8(addr.wrapping_add(i), (v >> (8 * (n - 1 - i))) as u8);
                }
            }
        }
        if b.take_bus_error() {
            return self.data_fault(addr, sz, false, v & sz.mask());
        }
        Ok(())
    }

    #[inline]
    fn fetch16<B: M68kBus>(&mut self, b: &mut B) -> Res<u32> {
        let pc = self.pc;
        let long = pc & !3;
        if long != self.fetched {
            self.fetched = long;
            let slot = ((long >> 2) & 63) as usize;
            let on = self.cacr & CACR_EI != 0 && self.area(pc).cache;
            if !(on && self.icache[slot] == long | 1) {
                if on && self.cacr & CACR_FI == 0 {
                    self.hidden = true;
                    self.icache[slot] = long | 1;
                }
                self.bus_time(long, 4, true);
            }
        }
        if pc & 1 != 0 {
            return self.fetch_fault(V_ADDRESS_ERROR, pc);
        }
        let v = b.read16(pc) as u32;
        if b.take_bus_error() {
            return self.fetch_fault(V_BUS_ERROR, pc);
        }
        self.pc = pc.wrapping_add(2);
        Ok(v)
    }

    #[cold]
    fn fetch_fault<T>(&mut self, vector: u32, addr: u32) -> Res<T> {
        self.fetched = 1;
        let ssw = SSW_FB | SSW_RB | SSW_READ | 0x20 | (self.data_fc() + 1);
        self.fault = Fault { vector, addr, ssw, data: 0, at: 0 };
        Err(Stop::Fault)
    }

    #[inline]
    fn fetch32<B: M68kBus>(&mut self, b: &mut B) -> Res<u32> {
        let hi = self.fetch16(b)?;
        Ok((hi << 16) | self.fetch16(b)?)
    }
    /// A 16-bit extension word, sign extended.
    #[inline]
    fn fetch_s16<B: M68kBus>(&mut self, b: &mut B) -> Res<u32> {
        Ok(self.fetch16(b)? as u16 as i16 as i32 as u32)
    }
    fn fetch_imm<B: M68kBus>(&mut self, b: &mut B, sz: Sz) -> Res<u32> {
        match sz {
            Sz::B => Ok(self.fetch16(b)? & 0xFF),
            Sz::W => self.fetch16(b),
            Sz::L => self.fetch32(b),
        }
    }

    fn push<B: M68kBus>(&mut self, b: &mut B, sz: Sz, v: u32) -> Res<()> {
        let sp = self.a[7].wrapping_sub(sz.bytes());
        self.wr(b, sp, sz, v)?;
        self.a[7] = sp;
        Ok(())
    }
    fn pop<B: M68kBus>(&mut self, b: &mut B, sz: Sz) -> Res<u32> {
        let sp = self.a[7];
        let v = self.rd(b, sp, sz)?;
        self.a[7] = sp.wrapping_add(sz.bytes());
        Ok(v)
    }

    fn jump(&mut self, to: u32) {
        self.pc = to;
        self.flow = true;
    }

    // ------------------------------------------------------------- effective addresses

    /// Brief and full extension words: (d8,An,Xn*s), (bd,An,Xn*s), ([bd,An],Xn*s,od),
    /// ([bd,An,Xn*s],od).
    fn index<B: M68kBus>(&mut self, b: &mut B, base: u32) -> Res<u32> {
        let ext = self.fetch16(b)?;
        let r = ((ext >> 12) & 7) as usize;
        let mut x = if ext & 0x8000 != 0 { self.a[r] } else { self.d[r] };
        if ext & 0x0800 == 0 {
            x = x as u16 as i16 as i32 as u32;
        }
        x <<= (ext >> 9) & 3;
        if ext & 0x0100 == 0 {
            self.cyc += 3;
            return Ok(base.wrapping_add(x).wrapping_add(ext as u8 as i8 as i32 as u32));
        }
        let mut base = if ext & 0x80 != 0 { 0 } else { base };
        if ext & 0x40 != 0 {
            x = 0;
        }
        self.cyc += 5;
        match (ext >> 4) & 3 {
            2 => base = base.wrapping_add(self.fetch_s16(b)?),
            3 => base = base.wrapping_add(self.fetch32(b)?),
            _ => {}
        }
        let sel = ext & 7;
        if sel & 3 == 0 {
            // no memory indirection (100 is reserved)
            return Ok(base.wrapping_add(x));
        }
        self.cyc += 4;
        let od = match sel & 3 {
            2 => self.fetch_s16(b)?,
            3 => self.fetch32(b)?,
            _ => 0,
        };
        let p = if sel & 4 == 0 {
            self.rd(b, base.wrapping_add(x), Sz::L)?
        } else {
            self.rd(b, base, Sz::L)?.wrapping_add(x)
        };
        Ok(p.wrapping_add(od))
    }

    /// Decode mode / register into an operand, with the side effects of (An)+ and
    /// -(An), adding the effective address calculation time.
    fn ea<B: M68kBus>(&mut self, b: &mut B, mode: u16, reg: u16, sz: Sz) -> Res<Ea> {
        let r = reg as usize;
        Ok(match mode {
            0 => Ea::D(r),
            1 => Ea::A(r),
            2 => Ea::Mem(self.a[r]),
            3 => {
                let a = self.a[r];
                let inc = if sz == Sz::B && r == 7 { 2 } else { sz.bytes() };
                self.a[r] = a.wrapping_add(inc);
                Ea::Mem(a)
            }
            4 => {
                self.cyc += 1;
                let dec = if sz == Sz::B && r == 7 { 2 } else { sz.bytes() };
                self.a[r] = self.a[r].wrapping_sub(dec);
                Ea::Mem(self.a[r])
            }
            7 if reg == 4 => Ea::Imm(self.fetch_imm(b, sz)?),
            _ => Ea::Mem(self.control_ea(b, mode, reg)?),
        })
    }

    /// The address of a control addressing mode.
    fn control_ea<B: M68kBus>(&mut self, b: &mut B, mode: u16, reg: u16) -> Res<u32> {
        let r = reg as usize;
        match mode {
            2 => Ok(self.a[r]),
            5 => {
                self.cyc += 1;
                let d = self.fetch_s16(b)?;
                Ok(self.a[r].wrapping_add(d))
            }
            6 => {
                let base = self.a[r];
                self.index(b, base)
            }
            7 => match reg {
                0 => {
                    self.cyc += 1;
                    self.fetch_s16(b)
                }
                1 => {
                    self.cyc += 2;
                    self.fetch32(b)
                }
                2 => {
                    self.cyc += 1;
                    let base = self.pc;
                    Ok(base.wrapping_add(self.fetch_s16(b)?))
                }
                3 => {
                    let base = self.pc;
                    self.index(b, base)
                }
                _ => self.illegal(),
            },
            _ => self.illegal(),
        }
    }

    fn read_ea<B: M68kBus>(&mut self, b: &mut B, ea: Ea, sz: Sz) -> Res<u32> {
        match ea {
            Ea::D(r) => Ok(self.d[r] & sz.mask()),
            Ea::A(r) => Ok(self.a[r] & sz.mask()),
            Ea::Mem(a) => {
                self.cyc += 3;
                self.rd(b, a, sz)
            }
            Ea::Imm(v) => Ok(v & sz.mask()),
        }
    }

    fn write_ea<B: M68kBus>(&mut self, b: &mut B, ea: Ea, sz: Sz, v: u32) -> Res<()> {
        match ea {
            Ea::D(r) => self.set_d(r, sz, v),
            Ea::A(r) => self.a[r] = sext(v, sz),
            Ea::Mem(a) => {
                self.cyc += 1;
                self.wr(b, a, sz, v)?
            }
            Ea::Imm(_) => {}
        }
        Ok(())
    }

    #[inline]
    fn set_d(&mut self, r: usize, sz: Sz, v: u32) {
        let m = sz.mask();
        self.d[r] = (self.d[r] & !m) | (v & m);
    }

    fn data_alterable(mode: u16, reg: u16) -> bool {
        mode != 1 && (mode != 7 || reg < 2)
    }
    fn alterable(mode: u16, reg: u16) -> bool {
        mode != 7 || reg < 2
    }
    fn mem_alterable(mode: u16, reg: u16) -> bool {
        mode >= 2 && (mode != 7 || reg < 2)
    }
    fn valid_ea(mode: u16, reg: u16) -> bool {
        mode != 7 || reg <= 4
    }
    fn control(mode: u16, reg: u16) -> bool {
        matches!(mode, 2 | 5 | 6) || (mode == 7 && reg < 4)
    }

    // ------------------------------------------------------------- exceptions

    fn illegal<T>(&self) -> Res<T> {
        let v = match self.ir >> 12 {
            0xA => V_LINE_A,
            0xF => V_LINE_F,
            _ => V_ILLEGAL,
        };
        Err(Stop::Exc(v, 0, self.insn_pc))
    }

    /// A supervisor instruction.
    fn privileged(&self) -> Res<()> {
        if self.supervisor() { Ok(()) } else { Err(Stop::Exc(V_PRIVILEGE, 0, self.insn_pc)) }
    }

    /// A trap taken after the instruction (format 2: with its address).
    fn trap<T>(&self, vector: u32) -> Res<T> {
        Err(Stop::Exc(vector, 2, self.pc))
    }

    fn vector<B: M68kBus>(&mut self, b: &mut B, vector: u32) -> Res<()> {
        self.pc = self.rd(b, self.vbr.wrapping_add(vector * 4), Sz::L)?;
        self.fetched = 1;
        Ok(())
    }

    fn try_exception<B: M68kBus>(&mut self, b: &mut B, vector: u32, format: u16, pc: u32) -> Res<()> {
        let old = self.sr;
        self.set_sr((old | SR_S) & !(SR_T1 | SR_T0));
        if format == 9 {
            // in the middle of a coprocessor's instruction: its internal words
            self.push(b, Sz::L, 0)?;
            self.push(b, Sz::L, 0)?;
        }
        if format == 2 || format == 9 {
            let at = self.insn_pc;
            self.push(b, Sz::L, at)?;
        }
        self.push(b, Sz::W, ((format as u32) << 12) | (vector * 4))?;
        self.push(b, Sz::L, pc)?;
        self.push(b, Sz::W, old as u32)?;
        self.vector(b, vector)
    }

    fn exception<B: M68kBus>(&mut self, b: &mut B, vector: u32, format: u16, pc: u32) {
        self.stopped = false;
        self.resume = false;
        self.cyc += 16;
        if self.try_exception(b, vector, format, pc).is_err() {
            self.bus_error(b);
        }
    }

    /// The bus or address error in `fault`: format A for an instruction fetch,
    /// format B for data.
    fn try_bus_error<B: M68kBus>(&mut self, b: &mut B, f: Fault) -> Res<()> {
        let old = self.sr;
        let pc = self.insn_pc;
        self.set_sr((old | SR_S) & !(SR_T1 | SR_T0));
        let data = f.ssw & SSW_DF != 0;
        let (format, len) = if data { (0xB, 0x5C) } else { (0xA, 0x20) };
        let sp = self.a[7].wrapping_sub(len);
        for i in (0x08..len).step_by(4) {
            // zeros where nothing is told; the words at 14h and 1Ch are internal
            // registers: which access it was, and the instruction's address
            let v = match i {
                0x08 => f.ssw as u32,
                0x10 => f.addr,
                0x14 => f.at as u32,
                0x18 => f.data,
                0x1C if data => pc,
                0x24 => pc.wrapping_add(4),
                _ => 0,
            };
            self.wr(b, sp.wrapping_add(i), Sz::L, v)?;
        }
        self.wr(b, sp.wrapping_add(6), Sz::W, (format << 12) | (f.vector * 4))?;
        self.wr(b, sp.wrapping_add(2), Sz::L, pc)?;
        self.wr(b, sp, Sz::W, old as u32)?;
        self.a[7] = sp;
        self.vector(b, f.vector)
    }

    fn bus_error<B: M68kBus>(&mut self, b: &mut B) {
        self.stopped = false;
        self.resume = false;
        self.cyc += 20;
        let f = self.fault;
        if self.try_bus_error(b, f).is_err() {
            // a fault while stacking the frame: double bus fault
            self.halted = true;
        }
    }

    fn try_interrupt<B: M68kBus>(&mut self, b: &mut B, level: u8, vec: u32) -> Res<()> {
        let old = self.sr;
        let pc = self.pc;
        self.set_sr(((old | SR_S) & !(SR_T1 | SR_T0 | 0x0700)) | ((level as u16) << 8));
        self.push(b, Sz::W, vec * 4)?;
        self.push(b, Sz::L, pc)?;
        self.push(b, Sz::W, old as u32)?;
        if self.sr & SR_M != 0 {
            // from the master stack: a throwaway frame on the interrupt stack
            let sr = old | SR_S;
            self.set_sr(self.sr & !SR_M);
            self.push(b, Sz::W, 0x1000 | (vec * 4))?;
            self.push(b, Sz::L, pc)?;
            self.push(b, Sz::W, sr as u32)?;
        }
        self.vector(b, vec)
    }

    fn interrupt<B: M68kBus>(&mut self, b: &mut B, level: u8) {
        self.stopped = false;
        let vec = b.int_ack(level, self.cycles).map(|v| v as u32).unwrap_or(24 + level as u32);
        self.cyc = 20;
        self.at = 0;
        self.insn_pc = self.pc;
        if self.try_interrupt(b, level, vec).is_err() {
            self.bus_error(b);
        }
        self.cycles += self.cyc as u64 + b.take_wait() as u64;
    }

    // ------------------------------------------------------------- running

    pub fn run<B: M68kBus>(&mut self, b: &mut B) {
        self.lap.still = false;
        while self.cycles < b.limit() {
            let at = self.pc;
            self.step(b);
            if self.pc <= at {
                self.looped(b);
            }
        }
    }

    /// Back at an earlier instruction: if this is the start of the last lap again, with
    /// nothing changed, skip as many laps as there is time for. (Interrupts and what other
    /// devices do come at the limit; before it, only this processor's own accesses to
    /// devices change anything.) The rest of the time is executed as always, so that it
    /// stops at the same instruction, at the same cycle.
    #[inline]
    fn looped<B: M68kBus>(&mut self, b: &mut B) {
        if b.touched() || self.hidden {
            self.hidden = false;
            self.lap.still = false;
            return;
        }
        let l = &mut self.lap;
        if l.still && l.pc != self.pc && l.others < 8 {
            // (a subroutine of the loop, say)
            l.others += 1;
            return;
        }
        if l.still && l.pc == self.pc && l.d == self.d && l.a == self.a && l.sr == self.sr && l.sps == self.sps && l.fetched == self.fetched {
            let one = self.cycles - l.cycles;
            // the bus: used in each lap, or idle all the time
            let moved = self.bus_free.wrapping_sub(l.bus_free);
            if one != 0 && (moved == one || (moved == 0 && self.bus_free <= l.cycles)) {
                let n = b.limit().saturating_sub(self.cycles) / one;
                self.cycles += n * one;
                self.bus_free += n * moved;
            }
        }
        *l = Lap {
            still: true,
            others: 0,
            d: self.d,
            a: self.a,
            sps: self.sps,
            pc: self.pc,
            sr: self.sr,
            fetched: self.fetched,
            bus_free: self.bus_free,
            cycles: self.cycles,
        };
    }

    /// One instruction (or the interrupt taken before it, or a wait while stopped).
    pub fn step<B: M68kBus>(&mut self, b: &mut B) {
        if self.halted {
            self.cycles = self.cycles.max(b.limit());
            return;
        }
        // an instruction going on after a bus error is finished first
        let resumed = self.resume;
        if !resumed {
            let ipl = b.ipl();
            let nmi = ipl == 7;
            let nmi_edge = nmi && !self.nmi_prev;
            self.nmi_prev = nmi;
            let mask = ((self.sr >> 8) & 7) as u8;
            if nmi_edge || (ipl > mask && ipl < 7) {
                self.interrupt(b, ipl);
                return;
            }
        }
        if self.stopped {
            let lim = b.limit();
            self.cycles = self.cycles.max(lim).max(self.cycles + 4);
            return;
        }
        b.sync(self.cycles);
        let old_sr = self.sr;
        let before = (self.d, self.a, self.sps);
        self.insn_pc = self.pc;
        self.cyc = 0;
        self.at = 0;
        self.flow = false;
        match self.one(b) {
            Ok(()) => {
                if resumed {
                    self.resume = false;
                }
                if old_sr & (SR_T1 | SR_T0) != 0 && (old_sr & SR_T1 != 0 || self.flow) {
                    let pc = self.pc;
                    self.exception(b, V_TRACE, 2, pc);
                }
            }
            Err(Stop::Exc(v, format, pc)) => self.exception(b, v, format, pc),
            Err(Stop::Fault) => {
                (self.d, self.a, self.sps) = before;
                self.sr = old_sr;
                self.pc = self.insn_pc;
                self.bus_error(b);
            }
        }
        self.cycles += self.cyc as u64 + b.take_wait() as u64;
    }

    fn one<B: M68kBus>(&mut self, b: &mut B) -> Res<()> {
        let op = self.fetch16(b)? as u16;
        self.ir = op;
        self.cyc += 2;
        match op >> 12 {
            0x0 => self.op_0(b, op),
            0x1 => self.op_move(b, op, Sz::B),
            0x2 => self.op_move(b, op, Sz::L),
            0x3 => self.op_move(b, op, Sz::W),
            0x4 => self.op_4(b, op),
            0x5 => self.op_5(b, op),
            0x6 => self.op_bcc(b, op),
            0x7 => {
                if op & 0x100 != 0 {
                    return self.illegal();
                }
                let v = op as u8 as i8 as i32 as u32;
                self.d[((op >> 9) & 7) as usize] = v;
                self.logic_flags(v, Sz::L);
                Ok(())
            }
            0x8 => self.op_8(b, op),
            0x9 => self.op_addsub(b, op, false),
            0xA => self.illegal(),
            0xB => self.op_b(b, op),
            0xC => self.op_c(b, op),
            0xD => self.op_addsub(b, op, true),
            0xE => self.op_e(b, op),
            _ => self.op_f(b, op),
        }
    }

    // ------------------------------------------------------------- line 0

    fn op_0<B: M68kBus>(&mut self, b: &mut B, op: u16) -> Res<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        if op & 0x100 != 0 {
            if mode == 1 {
                return self.movep(b, op);
            }
            let bit = self.d[((op >> 9) & 7) as usize];
            return self.bitop(b, op, bit, false);
        }
        let kind = (op >> 9) & 7;
        if kind == 4 {
            let bit = self.fetch16(b)? & 0xFF;
            return self.bitop(b, op, bit, true);
        }
        let Some(sz) = Sz::from_bits(op >> 6) else {
            return match kind {
                0..=2 => self.chk2(b, op, Sz::from_bits(kind).unwrap()),
                5..=7 if op & 0x3F == 0x3C && kind != 5 => self.cas2(b, if kind == 6 { Sz::W } else { Sz::L }),
                5..=7 => self.cas(b, op, Sz::from_bits(kind - 5).unwrap()),
                _ => self.illegal(),
            };
        };
        if kind == 7 {
            return self.moves(b, op, sz);
        }
        // ORI / ANDI / EORI to CCR / SR
        if mode == 7 && reg == 4 && matches!(kind, 0 | 1 | 5) {
            if sz == Sz::L {
                return self.illegal();
            }
            if sz == Sz::W {
                self.privileged()?;
            }
            let imm = self.fetch16(b)? as u16 & if sz == Sz::W { 0xFFFF } else { 0x1F };
            let v = match kind {
                0 => self.sr | imm,
                1 => self.sr & (imm | if sz == Sz::W { 0 } else { 0xFF00 }),
                _ => self.sr ^ imm,
            };
            self.set_sr(v);
            self.cyc += 10;
            return Ok(());
        }
        if !Self::data_alterable(mode, reg) && !(kind == 6 && mode == 7 && reg < 4) {
            return self.illegal();
        }
        let imm = self.fetch_imm(b, sz)?;
        let ea = self.ea(b, mode, reg, sz)?;
        let d = self.read_ea(b, ea, sz)?;
        let r = match kind {
            0 | 1 | 5 => {
                let r = match kind {
                    0 => d | imm,
                    1 => d & imm,
                    _ => d ^ imm,
                };
                self.logic_flags(r, sz);
                r
            }
            2 => self.sub(imm, d, sz),
            3 => self.add(imm, d, sz),
            _ => {
                self.cmp(imm, d, sz);
                return Ok(());
            }
        };
        self.write_ea(b, ea, sz, r)
    }

    fn bitop<B: M68kBus>(&mut self, b: &mut B, op: u16, bit: u32, imm: bool) -> Res<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let kind = (op >> 6) & 3;
        if mode == 1 || !Self::valid_ea(mode, reg) || (kind != 0 && !Self::data_alterable(mode, reg)) || (imm && mode == 7 && reg == 4) {
            return self.illegal();
        }
        self.cyc += if kind == 0 { 2 } else { 4 };
        let sz = if mode == 0 { Sz::L } else { Sz::B };
        let ea = self.ea(b, mode, reg, sz)?;
        let v = self.read_ea(b, ea, sz)?;
        let m = 1u32 << (bit & (sz.bytes() * 8 - 1));
        self.setf(SR_Z, v & m == 0);
        let r = match kind {
            1 => v ^ m,
            2 => v & !m,
            3 => v | m,
            _ => return Ok(()),
        };
        self.write_ea(b, ea, sz, r)
    }

    fn movep<B: M68kBus>(&mut self, b: &mut B, op: u16) -> Res<()> {
        let dr = ((op >> 9) & 7) as usize;
        let disp = self.fetch_s16(b)?;
        let addr = self.a[(op & 7) as usize].wrapping_add(disp);
        let sz = if op & 0x40 != 0 { Sz::L } else { Sz::W };
        let n = sz.bytes();
        self.cyc += if sz == Sz::L { 16 } else { 10 };
        if op & 0x80 != 0 {
            let v = self.d[dr];
            for i in 0..n {
                self.wr(b, addr.wrapping_add(2 * i), Sz::B, (v >> (8 * (n - 1 - i))) & 0xFF)?;
            }
        } else {
            let mut v = 0;
            for i in 0..n {
                v = (v << 8) | self.rd(b, addr.wrapping_add(2 * i), Sz::B)?;
            }
            self.set_d(dr, sz, v);
        }
        Ok(())
    }

    /// CHK2 / CMP2: a register against the two bounds in memory.
    fn chk2<B: M68kBus>(&mut self, b: &mut B, op: u16, sz: Sz) -> Res<()> {
        let (mode, reg) = ((op >> 3) & 7, op & 7);
        if !Self::control(mode, reg) {
            return self.illegal();
        }
        let ext = self.fetch16(b)?;
        if ext & 0x07FF != 0 {
            return self.illegal();
        }
        let addr = self.control_ea(b, mode, reg)?;
        let lo = self.rd(b, addr, sz)?;
        let hi = self.rd(b, addr.wrapping_add(sz.bytes()), sz)?;
        let r = ((ext >> 12) & 7) as usize;
        self.cyc += 18;
        // an address register is compared whole with the bounds sign extended
        let (v, lo, hi, m) = if ext & 0x8000 != 0 { (self.a[r], sext(lo, sz), sext(hi, sz), !0) } else { (self.d[r], lo, hi, sz.mask()) };
        let v = v & m;
        self.setf(SR_Z, v == lo || v == hi);
        // right for signed and for unsigned bounds alike
        let out = v.wrapping_sub(lo) & m > hi.wrapping_sub(lo) & m;
        self.setf(SR_C, out);
        if out && ext & 0x0800 != 0 {
            return self.trap(V_CHK);
        }
        Ok(())
    }

    fn cas<B: M68kBus>(&mut self, b: &mut B, op: u16, sz: Sz) -> Res<()> {
        let (mode, reg) = ((op >> 3) & 7, op & 7);
        if !Self::mem_alterable(mode, reg) {
            return self.illegal();
        }
        let ext = self.fetch16(b)?;
        let (du, dc) = (((ext >> 6) & 7) as usize, (ext & 7) as usize);
        let ea = self.ea(b, mode, reg, sz)?;
        self.cyc += 11;
        let v = self.locked(|c| c.read_ea(b, ea, sz))?;
        let c = self.d[dc];
        self.cmp(c, v, sz);
        if self.flag(SR_Z) {
            let u = self.d[du];
            self.locked(|c| c.write_ea(b, ea, sz, u))
        } else {
            self.set_d(dc, sz, v);
            Ok(())
        }
    }

    fn cas2<B: M68kBus>(&mut self, b: &mut B, sz: Sz) -> Res<()> {
        let e = [self.fetch16(b)?, self.fetch16(b)?];
        self.cyc += 20;
        let rn = |c: &Self, e: u32| if e & 0x8000 != 0 { c.a[((e >> 12) & 7) as usize] } else { c.d[((e >> 12) & 7) as usize] };
        let at = [rn(self, e[0]), rn(self, e[1])];
        let v = [self.locked(|c| c.rd(b, at[0], sz))?, self.locked(|c| c.rd(b, at[1], sz))?];
        for i in 0..2 {
            let c = self.d[(e[i] & 7) as usize];
            self.cmp(c, v[i], sz);
            if !self.flag(SR_Z) {
                self.set_d((e[1] & 7) as usize, sz, v[1]);
                self.set_d((e[0] & 7) as usize, sz, v[0]);
                return Ok(());
            }
        }
        for i in 0..2 {
            let u = self.d[((e[i] >> 6) & 7) as usize];
            self.locked(|c| c.wr(b, at[i], sz, u))?;
        }
        Ok(())
    }

    /// Accesses of a read-modify-write cycle: told in the status word of a fault.
    fn locked<T>(&mut self, f: impl FnOnce(&mut Self) -> Res<T>) -> Res<T> {
        let r = f(self);
        if r.is_err() {
            self.fault.ssw |= SSW_RM;
        }
        r
    }

    fn moves<B: M68kBus>(&mut self, b: &mut B, op: u16, sz: Sz) -> Res<()> {
        let (mode, reg) = ((op >> 3) & 7, op & 7);
        if !Self::mem_alterable(mode, reg) {
            return self.illegal();
        }
        self.privileged()?;
        let ext = self.fetch16(b)?;
        let r = ((ext >> 12) & 7) as usize;
        let to_mem = ext & 0x0800 != 0;
        let addr_reg = ext & 0x8000 != 0;
        // the value before a -(An) or (An)+ of the same register
        let v = if addr_reg { self.a[r] } else { self.d[r] };
        let ea = self.ea(b, mode, reg, sz)?;
        self.cyc += 5;
        let fc = if to_mem { self.dfc } else { self.sfc };
        if let (7, Ea::Mem(a)) = (fc, ea) {
            // CPU space: a coprocessor's interface registers (programs look for the
            // FPU there), or nothing answers
            if self.fpu.is_some() && a & 0xF_E000 == 0x2_2000 {
                // the response register: idle; what is written has no effect
                let idle = if a & 0x1F == 0 && sz == Sz::W { 0x0802 } else { 0 };
                match (to_mem, addr_reg) {
                    (true, _) => {}
                    (_, true) => self.a[r] = sext(idle, sz),
                    _ => self.set_d(r, sz, idle),
                }
                return Ok(());
            }
            self.at += 1;
            let r = self.data_fault(a, sz, !to_mem, v);
            self.fault.ssw |= 7;
            return r;
        }
        if to_mem {
            self.write_ea(b, ea, sz, v)
        } else {
            let v = self.read_ea(b, ea, sz)?;
            if addr_reg {
                self.a[r] = sext(v, sz);
            } else {
                self.set_d(r, sz, v);
            }
            Ok(())
        }
    }

    // ------------------------------------------------------------- MOVE

    fn op_move<B: M68kBus>(&mut self, b: &mut B, op: u16, sz: Sz) -> Res<()> {
        let smode = (op >> 3) & 7;
        let sreg = op & 7;
        let dreg = (op >> 9) & 7;
        let dmode = (op >> 6) & 7;
        if !Self::valid_ea(smode, sreg) || (sz == Sz::B && (smode == 1 || dmode == 1)) || !Self::alterable(dmode, dreg) {
            return self.illegal();
        }
        let ea = self.ea(b, smode, sreg, sz)?;
        let v = self.read_ea(b, ea, sz)?;
        if dmode == 1 {
            self.a[dreg as usize] = sext(v, sz);
            return Ok(());
        }
        let dst = self.ea(b, dmode, dreg, sz)?;
        self.write_ea(b, dst, sz, v)?;
        self.logic_flags(v, sz);
        Ok(())
    }

    // ------------------------------------------------------------- line 4

    fn op_4<B: M68kBus>(&mut self, b: &mut B, op: u16) -> Res<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let r = reg as usize;
        let rx = ((op >> 9) & 7) as usize;
        if op & 0x100 != 0 {
            return match (op >> 6) & 3 {
                3 if mode == 0 && rx == 4 => {
                    // EXTB.L
                    self.cyc += 2;
                    let v = self.d[r] as u8 as i8 as i32 as u32;
                    self.d[r] = v;
                    self.logic_flags(v, Sz::L);
                    Ok(())
                }
                3 => {
                    // LEA
                    if !Self::control(mode, reg) {
                        return self.illegal();
                    }
                    self.a[rx] = self.control_ea(b, mode, reg)?;
                    Ok(())
                }
                1 => self.illegal(),
                s => {
                    // CHK.L (0) / CHK.W (2)
                    if mode == 1 || !Self::valid_ea(mode, reg) {
                        return self.illegal();
                    }
                    let sz = if s == 0 { Sz::L } else { Sz::W };
                    let ea = self.ea(b, mode, reg, sz)?;
                    let bound = sext(self.read_ea(b, ea, sz)?, sz) as i32;
                    let v = sext(self.d[rx], sz) as i32;
                    self.cyc += 6;
                    if v < 0 || v > bound {
                        self.setf(SR_N, v < 0);
                        return self.trap(V_CHK);
                    }
                    Ok(())
                }
            };
        }
        let sz = Sz::from_bits(op >> 6);
        match ((op >> 8) & 0xF, sz) {
            (0x0, None) => {
                // MOVE from SR: a supervisor instruction since the 68010
                if !Self::data_alterable(mode, reg) {
                    return self.illegal();
                }
                self.privileged()?;
                let ea = self.ea(b, mode, reg, Sz::W)?;
                self.cyc += 2;
                let sr = self.sr as u32;
                self.write_ea(b, ea, Sz::W, sr)
            }
            (0x2, None) => {
                // MOVE from CCR
                if !Self::data_alterable(mode, reg) {
                    return self.illegal();
                }
                let ea = self.ea(b, mode, reg, Sz::W)?;
                self.cyc += 2;
                let ccr = self.sr as u32 & 0x1F;
                self.write_ea(b, ea, Sz::W, ccr)
            }
            (0x4 | 0x6, None) => {
                // MOVE to CCR / SR
                if mode == 1 || !Self::valid_ea(mode, reg) {
                    return self.illegal();
                }
                let whole = op & 0x200 != 0;
                if whole {
                    self.privileged()?;
                }
                let ea = self.ea(b, mode, reg, Sz::W)?;
                let v = self.read_ea(b, ea, Sz::W)? as u16;
                if whole {
                    self.set_sr(v);
                    self.cyc += 6;
                } else {
                    self.sr = (self.sr & 0xFF00) | (v & 0x1F);
                    self.cyc += 2;
                }
                Ok(())
            }
            (k @ (0x0 | 0x2 | 0x4 | 0x6), Some(sz)) => self.unary(b, op, k, sz),
            (0x8, _) => match (op >> 6) & 3 {
                0 if mode == 1 => {
                    // LINK.L
                    let disp = self.fetch32(b)?;
                    self.link(b, r, disp)
                }
                0 => {
                    // NBCD
                    if !Self::data_alterable(mode, reg) {
                        return self.illegal();
                    }
                    let ea = self.ea(b, mode, reg, Sz::B)?;
                    let v = self.read_ea(b, ea, Sz::B)?;
                    let x = self.flag(SR_X);
                    let res = alu::bcd_sub(&mut self.sr, v, 0, x);
                    self.cyc += 4;
                    self.write_ea(b, ea, Sz::B, res)
                }
                1 if mode == 0 => {
                    // SWAP
                    self.cyc += 2;
                    let v = self.d[r].rotate_left(16);
                    self.d[r] = v;
                    self.logic_flags(v, Sz::L);
                    Ok(())
                }
                1 => {
                    // PEA (BKPT #n, mode 1, is an illegal instruction with no debugger)
                    if !Self::control(mode, reg) {
                        return self.illegal();
                    }
                    let a = self.control_ea(b, mode, reg)?;
                    self.cyc += 2;
                    self.push(b, Sz::L, a)
                }
                s if mode == 0 => {
                    // EXT
                    self.cyc += 2;
                    if s == 2 {
                        let v = self.d[r] as u8 as i8 as u32;
                        self.set_d(r, Sz::W, v);
                        self.logic_flags(v, Sz::W);
                    } else {
                        let v = self.d[r] as u16 as i16 as u32;
                        self.d[r] = v;
                        self.logic_flags(v, Sz::L);
                    }
                    Ok(())
                }
                _ => self.movem(b, op, false),
            },
            (0xA, None) => {
                // TAS (4AFC: ILLEGAL)
                if !Self::data_alterable(mode, reg) {
                    return self.illegal();
                }
                let ea = self.ea(b, mode, reg, Sz::B)?;
                let v = self.locked(|c| c.read_ea(b, ea, Sz::B))?;
                self.cyc += 6;
                self.locked(|c| c.write_ea(b, ea, Sz::B, v | 0x80))?;
                self.logic_flags(v, Sz::B);
                Ok(())
            }
            (0xA, Some(sz)) => {
                // TST: any addressing mode since the 68020
                if !Self::valid_ea(mode, reg) || (sz == Sz::B && mode == 1) {
                    return self.illegal();
                }
                let ea = self.ea(b, mode, reg, sz)?;
                let v = self.read_ea(b, ea, sz)?;
                self.logic_flags(v, sz);
                Ok(())
            }
            (0xC, _) => match (op >> 6) & 3 {
                0 => self.mul_long(b, op),
                1 => self.div_long(b, op),
                _ => self.movem(b, op, true),
            },
            (0xE, _) => self.op_4e(b, op),
            _ => self.illegal(),
        }
    }

    /// NEGX (0), CLR (2), NEG (4), NOT (6).
    fn unary<B: M68kBus>(&mut self, b: &mut B, op: u16, kind: u16, sz: Sz) -> Res<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        if !Self::data_alterable(mode, reg) {
            return self.illegal();
        }
        let ea = self.ea(b, mode, reg, sz)?;
        if kind == 2 {
            // CLR does not read, unlike the 68000's
            self.write_ea(b, ea, sz, 0)?;
            self.sr = (self.sr & !(SR_N | SR_V | SR_C)) | SR_Z;
            return Ok(());
        }
        let v = self.read_ea(b, ea, sz)?;
        let r = match kind {
            0 => {
                let x = self.flag(SR_X);
                alu::sub(&mut self.sr, v, 0, x, sz, true, true)
            }
            4 => self.sub(v, 0, sz),
            _ => {
                let r = !v & sz.mask();
                self.logic_flags(r, sz);
                r
            }
        };
        self.write_ea(b, ea, sz, r)
    }

    fn movem<B: M68kBus>(&mut self, b: &mut B, op: u16, to_regs: bool) -> Res<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let r = reg as usize;
        let sz = if op & 0x40 != 0 { Sz::L } else { Sz::W };
        let ok = if to_regs { mode == 3 || Self::control(mode, reg) } else { mode == 4 || (Self::control(mode, reg) && Self::alterable(mode, reg)) };
        if !ok {
            return self.illegal();
        }
        let mask = self.fetch16(b)?;
        let n = mask.count_ones();
        let step = sz.bytes();
        if to_regs {
            let mut addr = if mode == 3 { self.a[r] } else { self.control_ea(b, mode, reg)? };
            self.cyc += 6 + 4 * n;
            for i in 0..16 {
                if mask & (1 << i) != 0 {
                    let v = sext(self.rd(b, addr, sz)?, sz);
                    if i < 8 {
                        self.d[i] = v;
                    } else {
                        self.a[i - 8] = v;
                    }
                    addr = addr.wrapping_add(step);
                }
            }
            if mode == 3 {
                self.a[r] = addr;
            }
            return Ok(());
        }
        let mut addr = if mode == 4 { self.a[r] } else { self.control_ea(b, mode, reg)? };
        self.cyc += 2 + 2 * n;
        if mode == 4 {
            // the mask runs A7..D0, stored downwards; the address register itself
            // is stored less one operand (the 68000 stores it as it was)
            let own = addr.wrapping_sub(step);
            for i in 0..16 {
                if mask & (1 << i) != 0 {
                    let k = 15 - i;
                    addr = addr.wrapping_sub(step);
                    let v = if k < 8 { self.d[k] } else if k - 8 == r { own } else { self.a[k - 8] };
                    self.wr(b, addr, sz, v & sz.mask())?;
                }
            }
            self.a[r] = addr;
        } else {
            for i in 0..16 {
                if mask & (1 << i) != 0 {
                    let v = if i < 8 { self.d[i] } else { self.a[i - 8] };
                    self.wr(b, addr, sz, v & sz.mask())?;
                    addr = addr.wrapping_add(step);
                }
            }
        }
        Ok(())
    }

    /// MULU.L / MULS.L: 32 x 32 to 32 or 64 bits.
    fn mul_long<B: M68kBus>(&mut self, b: &mut B, op: u16) -> Res<()> {
        let (mode, reg) = ((op >> 3) & 7, op & 7);
        if mode == 1 || !Self::valid_ea(mode, reg) {
            return self.illegal();
        }
        let ext = self.fetch16(b)?;
        let (dl, dh) = (((ext >> 12) & 7) as usize, (ext & 7) as usize);
        let ea = self.ea(b, mode, reg, Sz::L)?;
        let s = self.read_ea(b, ea, Sz::L)?;
        let d = self.d[dl];
        let signed = ext & 0x0800 != 0;
        let r = if signed { (s as i32 as i64 * d as i32 as i64) as u64 } else { s as u64 * d as u64 };
        self.cyc += 42;
        self.sr &= !(SR_N | SR_Z | SR_V | SR_C);
        if ext & 0x0400 != 0 {
            self.d[dh] = (r >> 32) as u32;
            self.d[dl] = r as u32;
            self.setf(SR_N, r >> 63 != 0);
            self.setf(SR_Z, r == 0);
        } else {
            self.d[dl] = r as u32;
            self.setf(SR_N, r as u32 >> 31 != 0);
            self.setf(SR_Z, r as u32 == 0);
            let fits = if signed { r as i64 == r as u32 as i32 as i64 } else { r >> 32 == 0 };
            self.setf(SR_V, !fits);
        }
        Ok(())
    }

    /// DIVU.L / DIVS.L / DIVUL.L / DIVSL.L.
    fn div_long<B: M68kBus>(&mut self, b: &mut B, op: u16) -> Res<()> {
        let (mode, reg) = ((op >> 3) & 7, op & 7);
        if mode == 1 || !Self::valid_ea(mode, reg) {
            return self.illegal();
        }
        let ext = self.fetch16(b)?;
        let (dq, dr) = (((ext >> 12) & 7) as usize, (ext & 7) as usize);
        let ea = self.ea(b, mode, reg, Sz::L)?;
        let s = self.read_ea(b, ea, Sz::L)?;
        let (signed, wide) = (ext & 0x0800 != 0, ext & 0x0400 != 0);
        self.sr &= !SR_C;
        if s == 0 {
            return self.trap(V_ZERO_DIVIDE);
        }
        let long = ((self.d[dr] as u64) << 32) | self.d[dq] as u64;
        let qr = if signed {
            self.cyc += 88;
            let n = if wide { long as i64 } else { self.d[dq] as i32 as i64 };
            let s = s as i32 as i64;
            n.checked_div(s).filter(|q| i32::try_from(*q).is_ok()).map(|q| (q as u32, n.wrapping_rem(s) as u32))
        } else {
            self.cyc += 76;
            let n = if wide { long } else { self.d[dq] as u64 };
            let q = n / s as u64;
            u32::try_from(q).ok().map(|q| (q, (n % s as u64) as u32))
        };
        match qr {
            Some((q, r)) => {
                self.d[dr] = r;
                self.d[dq] = q;
                self.logic_flags(q, Sz::L);
            }
            None => {
                self.sr |= SR_V | SR_N;
                self.sr &= !SR_Z;
            }
        }
        Ok(())
    }

    fn link<B: M68kBus>(&mut self, b: &mut B, r: usize, disp: u32) -> Res<()> {
        let v = if r == 7 { self.a[7].wrapping_sub(4) } else { self.a[r] };
        self.push(b, Sz::L, v)?;
        self.a[r] = self.a[7];
        self.a[7] = self.a[7].wrapping_add(disp);
        self.cyc += 2;
        Ok(())
    }

    fn op_4e<B: M68kBus>(&mut self, b: &mut B, op: u16) -> Res<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let r = reg as usize;
        match (op >> 6) & 3 {
            0 => self.illegal(),
            1 => match mode {
                0 | 1 => Err(Stop::Exc(V_TRAP0 + (op & 15) as u32, 0, self.pc)),
                2 => {
                    let disp = self.fetch_s16(b)?;
                    self.link(b, r, disp)
                }
                3 => {
                    // UNLK
                    self.a[7] = self.a[r];
                    let v = self.pop(b, Sz::L)?;
                    self.a[r] = v;
                    self.cyc += 3;
                    Ok(())
                }
                4 | 5 => {
                    // MOVE USP
                    self.privileged()?;
                    if op & 8 == 0 {
                        self.sps[0] = self.a[r];
                    } else {
                        self.a[r] = self.sps[0];
                    }
                    self.cyc += 2;
                    Ok(())
                }
                6 => match reg {
                    0 => {
                        // RESET
                        self.privileged()?;
                        b.reset_devices();
                        self.cyc += 516;
                        Ok(())
                    }
                    1 => Ok(()), // NOP
                    2 => {
                        // STOP
                        self.privileged()?;
                        let v = self.fetch16(b)? as u16;
                        self.set_sr(v);
                        self.stopped = true;
                        self.cyc += 6;
                        Ok(())
                    }
                    3 => self.rte(b),
                    4 => {
                        // RTD
                        let disp = self.fetch_s16(b)?;
                        let to = self.pop(b, Sz::L)?;
                        self.a[7] = self.a[7].wrapping_add(disp);
                        self.jump(to);
                        self.cyc += 8;
                        Ok(())
                    }
                    5 => {
                        // RTS
                        let to = self.pop(b, Sz::L)?;
                        self.jump(to);
                        self.cyc += 7;
                        Ok(())
                    }
                    6 => {
                        if self.flag(SR_V) {
                            return self.trap(V_TRAPV);
                        }
                        self.cyc += 2;
                        Ok(())
                    }
                    _ => {
                        // RTR
                        let sp = self.a[7];
                        let ccr = self.rd(b, sp, Sz::W)? as u16;
                        let to = self.rd(b, sp.wrapping_add(2), Sz::L)?;
                        self.a[7] = sp.wrapping_add(6);
                        self.sr = (self.sr & 0xFF00) | (ccr & 0x1F);
                        self.jump(to);
                        self.cyc += 10;
                        Ok(())
                    }
                },
                _ if op & 0xE == 0xA => self.movec(b, op & 1 != 0),
                _ => self.illegal(),
            },
            k => {
                // JSR (2) / JMP (3)
                if !Self::control(mode, reg) {
                    return self.illegal();
                }
                let to = self.control_ea(b, mode, reg)?;
                if k == 2 {
                    let pc = self.pc;
                    self.push(b, Sz::L, pc)?;
                }
                self.jump(to);
                self.cyc += 3;
                Ok(())
            }
        }
    }

    fn rte<B: M68kBus>(&mut self, b: &mut B) -> Res<()> {
        self.privileged()?;
        self.cyc += 16;
        self.flow = true;
        loop {
            let sp = self.a[7];
            let sr = self.rd(b, sp, Sz::W)? as u16;
            let pc = self.rd(b, sp.wrapping_add(2), Sz::L)?;
            let format = self.rd(b, sp.wrapping_add(6), Sz::W)? >> 12;
            let len = match format {
                0 | 1 => 8,
                2 => 12,
                9 => 20,
                0xA => 32,
                0xB => 92,
                _ => return Err(Stop::Exc(V_FORMAT, 0, self.insn_pc)),
            };
            if format == 0xB {
                // was the failed access completed by the handler?
                let ssw = self.rd(b, sp.wrapping_add(0x0A), Sz::W)? as u16;
                let at = self.rd(b, sp.wrapping_add(0x14), Sz::L)? as u16;
                let insn = self.rd(b, sp.wrapping_add(0x1C), Sz::L)?;
                if ssw & SSW_DF == 0 && at != 0 && insn == pc {
                    self.resume_data = self.rd(b, sp.wrapping_add(0x2C), Sz::L)?;
                    self.resume_at = at;
                    self.resume = true;
                }
            }
            self.a[7] = sp.wrapping_add(len);
            self.set_sr(sr);
            if format != 1 {
                self.pc = pc;
                return Ok(());
            }
        }
    }

    fn movec<B: M68kBus>(&mut self, b: &mut B, to_ctl: bool) -> Res<()> {
        self.hidden = true;
        self.privileged()?;
        let ext = self.fetch16(b)?;
        let r = ((ext >> 12) & 7) as usize;
        let addr_reg = ext & 0x8000 != 0;
        self.cyc += 6;
        let v = if addr_reg { self.a[r] } else { self.d[r] };
        let out = match (ext & 0xFFF, to_ctl) {
            (0x000, false) => self.sfc,
            (0x000, true) => {
                self.sfc = v & 7;
                return Ok(());
            }
            (0x001, false) => self.dfc,
            (0x001, true) => {
                self.dfc = v & 7;
                return Ok(());
            }
            (0x002, false) => self.cacr,
            (0x002, true) => {
                self.set_cacr(v);
                return Ok(());
            }
            (0x800, false) => self.sp(0),
            (0x801, false) => self.vbr,
            (0x801, true) => {
                self.vbr = v;
                return Ok(());
            }
            (0x802, false) => self.caar,
            (0x802, true) => {
                self.caar = v;
                return Ok(());
            }
            (0x803, false) => self.sp(2),
            (0x804, false) => self.sp(1),
            (0x800, true) => {
                self.set_sp(0, v);
                return Ok(());
            }
            (0x803, true) => {
                self.set_sp(2, v);
                return Ok(());
            }
            (0x804, true) => {
                self.set_sp(1, v);
                return Ok(());
            }
            _ => return self.illegal(),
        };
        if addr_reg {
            self.a[r] = out;
        } else {
            self.d[r] = out;
        }
        Ok(())
    }

    fn set_cacr(&mut self, v: u32) {
        let slot = ((self.caar >> 2) & 63) as usize;
        if v & CACR_CI != 0 {
            self.icache = [0; 64];
        } else if v & CACR_CEI != 0 {
            self.icache[slot] = 0;
        }
        if v & CACR_CD != 0 {
            self.dcache = [0; 64];
        } else if v & CACR_CED != 0 {
            self.dcache[slot] = 0;
        }
        self.cacr = v & CACR_MASK;
    }

    // ------------------------------------------------------------- line 5, 6

    fn op_5<B: M68kBus>(&mut self, b: &mut B, op: u16) -> Res<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let r = reg as usize;
        let Some(sz) = Sz::from_bits(op >> 6) else {
            let t = alu::cond(self.sr, (op >> 8) & 15);
            if mode == 1 {
                // DBcc
                let base = self.pc;
                let disp = self.fetch_s16(b)?;
                self.cyc += 4;
                if t {
                    return Ok(());
                }
                let cnt = (self.d[r] as u16).wrapping_sub(1);
                self.set_d(r, Sz::W, cnt as u32);
                if cnt != 0xFFFF {
                    self.jump(base.wrapping_add(disp));
                } else {
                    self.cyc += 4;
                }
                return Ok(());
            }
            if mode == 7 && (2..=4).contains(&reg) {
                // TRAPcc, with a word, a long or nothing after it
                match reg {
                    2 => drop(self.fetch16(b)?),
                    3 => drop(self.fetch32(b)?),
                    _ => {}
                }
                self.cyc += 2;
                return if t { self.trap(V_TRAPV) } else { Ok(()) };
            }
            // Scc
            if !Self::data_alterable(mode, reg) {
                return self.illegal();
            }
            let ea = self.ea(b, mode, reg, Sz::B)?;
            self.cyc += 2;
            return self.write_ea(b, ea, Sz::B, if t { 0xFF } else { 0 });
        };
        // ADDQ / SUBQ
        if !Self::alterable(mode, reg) || (mode == 1 && sz == Sz::B) {
            return self.illegal();
        }
        let q = match ((op >> 9) & 7) as u32 {
            0 => 8,
            q => q,
        };
        let sub = op & 0x100 != 0;
        if mode == 1 {
            self.a[r] = if sub { self.a[r].wrapping_sub(q) } else { self.a[r].wrapping_add(q) };
            return Ok(());
        }
        let ea = self.ea(b, mode, reg, sz)?;
        let d = self.read_ea(b, ea, sz)?;
        let v = if sub { self.sub(q, d, sz) } else { self.add(q, d, sz) };
        self.write_ea(b, ea, sz, v)
    }

    fn op_bcc<B: M68kBus>(&mut self, b: &mut B, op: u16) -> Res<()> {
        let cc = (op >> 8) & 15;
        let base = self.pc;
        let disp = match op as u8 {
            0 => self.fetch_s16(b)?,
            0xFF => self.fetch32(b)?,
            d => d as i8 as i32 as u32,
        };
        if cc == 1 {
            // BSR
            let ret = self.pc;
            self.push(b, Sz::L, ret)?;
        } else if !alu::cond(self.sr, cc) {
            self.cyc += 2;
            return Ok(());
        }
        self.jump(base.wrapping_add(disp));
        self.cyc += 4;
        Ok(())
    }

    // ------------------------------------------------------------- 8, 9, B, C, D

    fn op_8<B: M68kBus>(&mut self, b: &mut B, op: u16) -> Res<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let dr = ((op >> 9) & 7) as usize;
        match (op >> 6) & 7 {
            3 | 7 => {
                // DIVU.W / DIVS.W
                if mode == 1 || !Self::valid_ea(mode, reg) {
                    return self.illegal();
                }
                let ea = self.ea(b, mode, reg, Sz::W)?;
                let s = self.read_ea(b, ea, Sz::W)?;
                self.sr &= !SR_C;
                if s == 0 {
                    return self.trap(V_ZERO_DIVIDE);
                }
                let n = self.d[dr];
                let qr = if op & 0x100 != 0 {
                    self.cyc += 54;
                    let (n, s) = (n as i32 as i64, s as u16 as i16 as i64);
                    i16::try_from(n / s).ok().map(|q| (q as u32, (n % s) as u32))
                } else {
                    self.cyc += 42;
                    u16::try_from(n / s).ok().map(|q| (q as u32, n % s))
                };
                match qr {
                    Some((q, r)) => {
                        self.d[dr] = (r << 16) | (q & 0xFFFF);
                        self.logic_flags(q, Sz::W);
                    }
                    None => {
                        self.sr |= SR_V | SR_N;
                        self.sr &= !SR_Z;
                    }
                }
                Ok(())
            }
            4 if mode < 2 => self.bcd_op(b, op, false),
            5 if mode < 2 => {
                // PACK
                let (rs, rd) = (reg as usize, dr);
                let adj = self.fetch16(b)?;
                self.cyc += 4;
                let pack = |v: u32| {
                    let v = v.wrapping_add(adj);
                    ((v >> 4) & 0xF0) | (v & 0xF)
                };
                if mode == 0 {
                    let v = pack(self.d[rs]);
                    self.set_d(rd, Sz::B, v);
                } else {
                    let s = self.ea(b, 4, reg, Sz::W)?;
                    let v = pack(self.read_ea(b, s, Sz::W)?);
                    let d = self.ea(b, 4, dr as u16, Sz::B)?;
                    self.write_ea(b, d, Sz::B, v)?;
                }
                Ok(())
            }
            6 if mode < 2 => {
                // UNPK
                let (rs, rd) = (reg as usize, dr);
                let adj = self.fetch16(b)?;
                self.cyc += 6;
                let unpk = |v: u32| (((v & 0xF0) << 4) | (v & 0xF)).wrapping_add(adj) & 0xFFFF;
                if mode == 0 {
                    let v = unpk(self.d[rs]);
                    self.set_d(rd, Sz::W, v);
                } else {
                    let s = self.ea(b, 4, reg, Sz::B)?;
                    let v = unpk(self.read_ea(b, s, Sz::B)?);
                    let d = self.ea(b, 4, dr as u16, Sz::W)?;
                    self.write_ea(b, d, Sz::W, v)?;
                }
                Ok(())
            }
            _ => self.logic_op(b, op, true),
        }
    }

    fn op_c<B: M68kBus>(&mut self, b: &mut B, op: u16) -> Res<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let ry = reg as usize;
        let dr = ((op >> 9) & 7) as usize;
        match (op >> 6) & 7 {
            3 | 7 => {
                // MULU.W / MULS.W
                if mode == 1 || !Self::valid_ea(mode, reg) {
                    return self.illegal();
                }
                let ea = self.ea(b, mode, reg, Sz::W)?;
                let s = self.read_ea(b, ea, Sz::W)?;
                let d = self.d[dr];
                let r = if op & 0x100 != 0 { (s as u16 as i16 as i32 * d as u16 as i16 as i32) as u32 } else { s * (d & 0xFFFF) };
                self.cyc += 26;
                self.d[dr] = r;
                self.logic_flags(r, Sz::L);
                Ok(())
            }
            4 if mode < 2 => self.bcd_op(b, op, true),
            5 if mode < 2 => {
                if mode == 0 {
                    self.d.swap(dr, ry);
                } else {
                    self.a.swap(dr, ry);
                }
                self.cyc += 2;
                Ok(())
            }
            6 if mode == 1 => {
                std::mem::swap(&mut self.d[dr], &mut self.a[ry]);
                self.cyc += 2;
                Ok(())
            }
            _ => self.logic_op(b, op, false),
        }
    }

    /// OR (line 8) / AND (line C).
    fn logic_op<B: M68kBus>(&mut self, b: &mut B, op: u16, or: bool) -> Res<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let dr = ((op >> 9) & 7) as usize;
        let Some(sz) = Sz::from_bits(op >> 6) else { return self.illegal() };
        let to_mem = op & 0x100 != 0;
        if mode == 1 || !Self::valid_ea(mode, reg) || (to_mem && !Self::mem_alterable(mode, reg)) {
            return self.illegal();
        }
        let ea = self.ea(b, mode, reg, sz)?;
        let s = self.read_ea(b, ea, sz)?;
        let d = self.d[dr];
        let r = if or { s | d } else { s & d };
        if to_mem {
            self.write_ea(b, ea, sz, r)?;
        } else {
            self.set_d(dr, sz, r);
        }
        self.logic_flags(r, sz);
        Ok(())
    }

    /// ABCD (line C) / SBCD (line 8).
    fn bcd_op<B: M68kBus>(&mut self, b: &mut B, op: u16, add: bool) -> Res<()> {
        let rx = (op >> 9) & 7;
        let ry = op & 7;
        let mode = if op & 8 == 0 { 0 } else { 4 };
        let src = self.ea(b, mode, ry, Sz::B)?;
        let s = self.read_ea(b, src, Sz::B)?;
        let dst = self.ea(b, mode, rx, Sz::B)?;
        let d = self.read_ea(b, dst, Sz::B)?;
        let x = self.flag(SR_X);
        let r = if add { alu::bcd_add(&mut self.sr, s, d, x) } else { alu::bcd_sub(&mut self.sr, s, d, x) };
        self.cyc += 2;
        self.write_ea(b, dst, Sz::B, r)
    }

    /// ADD / ADDA / ADDX (line D) and SUB / SUBA / SUBX (line 9).
    fn op_addsub<B: M68kBus>(&mut self, b: &mut B, op: u16, add: bool) -> Res<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let dr = ((op >> 9) & 7) as usize;
        let opm = (op >> 6) & 7;
        let Some(sz) = Sz::from_bits(opm) else {
            // ADDA / SUBA
            if !Self::valid_ea(mode, reg) {
                return self.illegal();
            }
            let sz = if opm == 7 { Sz::L } else { Sz::W };
            let ea = self.ea(b, mode, reg, sz)?;
            let s = sext(self.read_ea(b, ea, sz)?, sz);
            self.a[dr] = if add { self.a[dr].wrapping_add(s) } else { self.a[dr].wrapping_sub(s) };
            return Ok(());
        };
        if opm >= 4 && mode < 2 {
            // ADDX / SUBX
            let m = if mode == 0 { 0 } else { 4 };
            let src = self.ea(b, m, reg, sz)?;
            let s = self.read_ea(b, src, sz)?;
            let dst = self.ea(b, m, dr as u16, sz)?;
            let d = self.read_ea(b, dst, sz)?;
            let x = self.flag(SR_X);
            let r = if add { alu::add(&mut self.sr, s, d, x, sz, true) } else { alu::sub(&mut self.sr, s, d, x, sz, true, true) };
            return self.write_ea(b, dst, sz, r);
        }
        if !Self::valid_ea(mode, reg) || (sz == Sz::B && mode == 1) || (opm >= 4 && !Self::mem_alterable(mode, reg)) {
            return self.illegal();
        }
        let ea = self.ea(b, mode, reg, sz)?;
        let v = self.read_ea(b, ea, sz)?;
        let dn = self.d[dr];
        let (s, d) = if opm >= 4 { (dn, v) } else { (v, dn) };
        let r = if add { self.add(s, d, sz) } else { self.sub(s, d, sz) };
        if opm >= 4 {
            self.write_ea(b, ea, sz, r)
        } else {
            self.set_d(dr, sz, r);
            Ok(())
        }
    }

    /// CMP / CMPA / CMPM / EOR.
    fn op_b<B: M68kBus>(&mut self, b: &mut B, op: u16) -> Res<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let dr = ((op >> 9) & 7) as usize;
        let opm = (op >> 6) & 7;
        let Some(sz) = Sz::from_bits(opm) else {
            // CMPA
            if !Self::valid_ea(mode, reg) {
                return self.illegal();
            }
            let sz = if opm == 7 { Sz::L } else { Sz::W };
            let ea = self.ea(b, mode, reg, sz)?;
            let s = sext(self.read_ea(b, ea, sz)?, sz);
            let d = self.a[dr];
            self.cmp(s, d, Sz::L);
            self.cyc += 2;
            return Ok(());
        };
        if opm < 4 {
            if !Self::valid_ea(mode, reg) || (sz == Sz::B && mode == 1) {
                return self.illegal();
            }
            let ea = self.ea(b, mode, reg, sz)?;
            let s = self.read_ea(b, ea, sz)?;
            let d = self.d[dr];
            self.cmp(s, d, sz);
            return Ok(());
        }
        if mode == 1 {
            // CMPM (Ay)+,(Ax)+
            let src = self.ea(b, 3, reg, sz)?;
            let s = self.read_ea(b, src, sz)?;
            let dst = self.ea(b, 3, dr as u16, sz)?;
            let d = self.read_ea(b, dst, sz)?;
            self.cmp(s, d, sz);
            return Ok(());
        }
        if !Self::data_alterable(mode, reg) {
            return self.illegal();
        }
        let ea = self.ea(b, mode, reg, sz)?;
        let r = self.read_ea(b, ea, sz)? ^ (self.d[dr] & sz.mask());
        self.write_ea(b, ea, sz, r)?;
        self.logic_flags(r, sz);
        Ok(())
    }

    // ------------------------------------------------------------- line E: shifts, bit fields

    fn op_e<B: M68kBus>(&mut self, b: &mut B, op: u16) -> Res<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let left = op & 0x100 != 0;
        let Some(sz) = Sz::from_bits(op >> 6) else {
            if op & 0x800 != 0 {
                return self.bitfield(b, op);
            }
            // memory shift by one, word
            if !Self::mem_alterable(mode, reg) {
                return self.illegal();
            }
            let ea = self.ea(b, mode, reg, Sz::W)?;
            let v = self.read_ea(b, ea, Sz::W)?;
            let r = alu::shift(&mut self.sr, (op >> 9) & 3, left, v, 1, Sz::W);
            self.cyc += 2;
            return self.write_ea(b, ea, Sz::W, r);
        };
        let kind = (op >> 3) & 3;
        let field = ((op >> 9) & 7) as u32;
        let by_reg = op & 0x20 != 0;
        let count = if by_reg { self.d[field as usize] & 63 } else if field == 0 { 8 } else { field };
        let r = reg as usize;
        let v = alu::shift(&mut self.sr, kind, left, self.d[r], count, sz);
        self.set_d(r, sz, v);
        self.cyc += match kind {
            2 => 10,
            0 if left => 6,
            _ if by_reg => 4,
            _ => 2,
        };
        Ok(())
    }

    /// The field's offset and width, and where it is.
    fn field<B: M68kBus>(&mut self, b: &mut B, mode: u16, reg: u16, ext: u32) -> Res<Field> {
        let offset = if ext & 0x0800 != 0 { self.d[((ext >> 6) & 7) as usize] } else { (ext >> 6) & 31 };
        let width = if ext & 0x20 != 0 { self.d[(ext & 7) as usize] } else { ext };
        let width = (width.wrapping_sub(1) & 31) + 1;
        if mode == 0 {
            return Ok(Field { ea: Ea::D(reg as usize), offset, width, addr: 0, bit: 0, bytes: 0 });
        }
        let a = self.control_ea(b, mode, reg)?;
        let bit = offset & 7;
        Ok(Field { ea: Ea::Mem(a), offset, width, addr: a.wrapping_add(((offset as i32) >> 3) as u32), bit, bytes: (bit + width).div_ceil(8) })
    }

    /// The bytes of a field in memory, in the high end of a 40-bit number.
    fn field_bytes<B: M68kBus>(&mut self, b: &mut B, f: &Field) -> Res<u64> {
        let a = f.addr;
        self.cyc += 3;
        let v = match f.bytes {
            1 => self.rd(b, a, Sz::B)? as u64,
            2 => self.rd(b, a, Sz::W)? as u64,
            3 => ((self.rd(b, a, Sz::W)? as u64) << 8) | self.rd(b, a.wrapping_add(2), Sz::B)? as u64,
            n => {
                let v = self.rd(b, a, Sz::L)? as u64;
                if n == 4 { v } else { (v << 8) | self.rd(b, a.wrapping_add(4), Sz::B)? as u64 }
            }
        };
        Ok(v << (40 - 8 * f.bytes))
    }

    fn put_field_bytes<B: M68kBus>(&mut self, b: &mut B, f: &Field, v: u64) -> Res<()> {
        let a = f.addr;
        let v = v >> (40 - 8 * f.bytes);
        self.cyc += 1;
        match f.bytes {
            1 => self.wr(b, a, Sz::B, v as u32),
            2 => self.wr(b, a, Sz::W, v as u32),
            3 => {
                self.wr(b, a, Sz::W, (v >> 8) as u32)?;
                self.wr(b, a.wrapping_add(2), Sz::B, v as u32 & 0xFF)
            }
            4 => self.wr(b, a, Sz::L, v as u32),
            _ => {
                self.wr(b, a, Sz::L, (v >> 8) as u32)?;
                self.wr(b, a.wrapping_add(4), Sz::B, v as u32 & 0xFF)
            }
        }
    }

    fn bitfield<B: M68kBus>(&mut self, b: &mut B, op: u16) -> Res<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let kind = (op >> 8) & 7;
        // BFTST, BFEXTU, BFEXTS and BFFFO only read
        let reads = matches!(kind, 0 | 1 | 3 | 5);
        if mode != 0 && !(Self::control(mode, reg) && (reads || Self::alterable(mode, reg))) {
            return self.illegal();
        }
        let ext = self.fetch16(b)?;
        let dn = ((ext >> 12) & 7) as usize;
        let f = self.field(b, mode, reg, ext)?;
        self.cyc += 6 + if kind == 5 { 10 } else { 0 };
        let ones = (u32::MAX >> (32 - f.width)) as u64;
        // the field's place in the 32 bits of the register, or the 40 of memory
        let (whole, at) = match f.ea {
            Ea::D(r) => (self.d[r].rotate_left(f.offset & 31) as u64, 32 - f.width),
            _ => (self.field_bytes(b, &f)?, 40 - f.bit - f.width),
        };
        let v = ((whole >> at) & ones) as u32;
        let msb = 1u32 << (f.width - 1);
        let flags = if kind == 7 { self.d[dn] & ones as u32 } else { v };
        let new = match kind {
            1 => {
                self.d[dn] = v;
                None
            }
            3 => {
                self.d[dn] = if v & msb != 0 { v | !(ones as u32) } else { v };
                None
            }
            5 => {
                let n = if v == 0 { f.width } else { v.leading_zeros() - (32 - f.width) };
                self.d[dn] = f.offset.wrapping_add(n);
                None
            }
            2 => Some(!v),
            4 => Some(0),
            6 => Some(u32::MAX),
            7 => Some(self.d[dn]),
            _ => None,
        };
        if let Some(n) = new {
            let w = (whole & !(ones << at)) | ((n as u64 & ones) << at);
            match f.ea {
                Ea::D(r) => self.d[r] = (w as u32).rotate_right(f.offset & 31),
                _ => self.put_field_bytes(b, &f, w)?,
            }
        }
        self.sr &= !(SR_N | SR_Z | SR_V | SR_C);
        self.setf(SR_N, flags & msb != 0);
        self.setf(SR_Z, flags == 0);
        Ok(())
    }

    // ------------------------------------------------------------- line F: the MMU

    /// PMOVE, PFLUSH, PLOAD, PTEST: the registers hold what is moved to them, and
    /// nothing is translated.
    fn op_f<B: M68kBus>(&mut self, b: &mut B, op: u16) -> Res<()> {
        self.hidden = true;
        if op & 0x0E00 == 0x0200 {
            return self.op_fpu(b, op);
        }
        if op & 0x0FC0 != 0 {
            return self.illegal();
        }
        let (mode, reg) = ((op >> 3) & 7, op & 7);
        self.privileged()?;
        let ext = self.fetch16(b)?;
        self.cyc += 10;
        let to_mem = ext & 0x0200 != 0;
        let preg = (ext >> 10) & 7;
        // index into `mmu`, or 4 + index into `root`
        let which = match (ext >> 13, preg) {
            (0, 2) => 0,
            (0, 3) => 1,
            (2, 0) => 2,
            (2, 2) => 4,
            (2, 3) => 5,
            (3, 0) => 3,
            (1, _) => {
                // PFLUSH / PLOAD: with an address or without
                if preg == 6 || preg == 0 {
                    self.control_ea(b, mode, reg)?;
                }
                return Ok(());
            }
            (4, _) => {
                // PTEST: nothing found, nothing wrong
                self.control_ea(b, mode, reg)?;
                self.mmu[3] = 0;
                return Ok(());
            }
            _ => return self.illegal(),
        };
        if !Self::control(mode, reg) || !Self::alterable(mode, reg) {
            return self.illegal();
        }
        let a = self.control_ea(b, mode, reg)?;
        if which >= 4 {
            let r = which - 4;
            if to_mem {
                let v = self.root[r];
                self.wr(b, a, Sz::L, (v >> 32) as u32)?;
                self.wr(b, a.wrapping_add(4), Sz::L, v as u32)?;
            } else {
                let hi = self.rd(b, a, Sz::L)? as u64;
                self.root[r] = (hi << 32) | self.rd(b, a.wrapping_add(4), Sz::L)? as u64;
            }
            return Ok(());
        }
        let sz = if which == 3 { Sz::W } else { Sz::L };
        if to_mem {
            let v = self.mmu[which];
            self.wr(b, a, sz, v)
        } else {
            self.mmu[which] = self.rd(b, a, sz)?;
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests;

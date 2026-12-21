//! Motorola MC68000 interpreter core, generic over the bus.
//!
//! The whole 68000 instruction set with its exceptions: bus and address errors
//! (group 0, the 14-byte frame), illegal instructions, line A / line F, privilege
//! violations, trace, TRAP / TRAPV / CHK / division by zero, and the seven
//! interrupt levels (level 7 non-maskable on its rising edge) with vectored or
//! autovectored acknowledge. STOP waits for an interrupt. Cycle counts follow the
//! MC68000 user's manual (instruction tables plus effective address times);
//! MULU / MULS / DIVU / DIVS take their documented data-dependent times. The
//! prefetch queue is not modelled.
//!
//! A bus or address error does not unwind the instruction: the access returns
//! open bus, the rest of the instruction runs, and the exception is taken right
//! after it (the stacked PC points past the instruction). Software that probes for
//! hardware by catching bus errors (as the X68000's IPL does) sees the exception
//! with the faulting address.

pub trait M68kBus {
    fn read8(&mut self, addr: u32) -> u8;
    fn write8(&mut self, addr: u32, v: u8);
    /// A 16-bit access at an even address (big-endian).
    fn read16(&mut self, addr: u32) -> u16 {
        u16::from_be_bytes([self.read8(addr), self.read8(addr | 1)])
    }
    fn write16(&mut self, addr: u32, v: u16) {
        self.write8(addr, (v >> 8) as u8);
        self.write8(addr | 1, v as u8);
    }
    /// The last access hit nothing on the bus (no DTACK): a bus error. Cleared by reading.
    fn take_bus_error(&mut self) -> bool {
        false
    }
    /// The interrupt priority level on IPL2-0 (0 = none, 7 = NMI).
    fn ipl(&self) -> u8;
    /// Interrupt acknowledge for `level`: the vector number, or None for an
    /// autovector (24 + level).
    fn int_ack(&mut self, level: u8, cycles: u64) -> Option<u8>;
    /// The RESET instruction pulses the reset line of the other devices.
    fn reset_devices(&mut self) {}
    /// Stop executing once `cycles >= limit()`; re-read every instruction.
    fn limit(&self) -> u64;
    /// Extra wait states accumulated by bus accesses since the last call.
    fn take_wait(&mut self) -> u32 {
        0
    }
    /// The cycle counter at the start of an instruction.
    #[inline]
    fn sync(&mut self, _cycles: u64) {}
}

pub const SR_C: u16 = 0x0001;
pub const SR_V: u16 = 0x0002;
pub const SR_Z: u16 = 0x0004;
pub const SR_N: u16 = 0x0008;
pub const SR_X: u16 = 0x0010;
pub const SR_S: u16 = 0x2000;
pub const SR_T: u16 = 0x8000;
const SR_MASK: u16 = 0xA71F;

/// Exception vectors.
pub const V_BUS_ERROR: u32 = 2;
pub const V_ADDRESS_ERROR: u32 = 3;
pub const V_ILLEGAL: u32 = 4;
pub const V_ZERO_DIVIDE: u32 = 5;
pub const V_CHK: u32 = 6;
pub const V_TRAPV: u32 = 7;
pub const V_PRIVILEGE: u32 = 8;
pub const V_TRACE: u32 = 9;
pub const V_LINE_A: u32 = 10;
pub const V_LINE_F: u32 = 11;
pub const V_SPURIOUS: u32 = 24;
pub const V_TRAP0: u32 = 32;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Sz {
    B,
    W,
    L,
}

impl Sz {
    #[inline]
    fn bytes(self) -> u32 {
        match self {
            Sz::B => 1,
            Sz::W => 2,
            Sz::L => 4,
        }
    }
    #[inline]
    fn mask(self) -> u32 {
        match self {
            Sz::B => 0xFF,
            Sz::W => 0xFFFF,
            Sz::L => 0xFFFF_FFFF,
        }
    }
    #[inline]
    fn msb(self) -> u32 {
        match self {
            Sz::B => 0x80,
            Sz::W => 0x8000,
            Sz::L => 0x8000_0000,
        }
    }
    /// Bits 7-6 of most instructions: 00 byte, 01 word, 10 long.
    fn from_bits(b: u16) -> Option<Sz> {
        match b & 3 {
            0 => Some(Sz::B),
            1 => Some(Sz::W),
            2 => Some(Sz::L),
            _ => None,
        }
    }
}

#[inline]
fn sext(v: u32, sz: Sz) -> u32 {
    match sz {
        Sz::B => v as u8 as i8 as i32 as u32,
        Sz::W => v as u16 as i16 as i32 as u32,
        Sz::L => v,
    }
}

/// A decoded effective address.
#[derive(Clone, Copy, Debug)]
enum Ea {
    D(usize),
    A(usize),
    Mem(u32),
    Imm(u32),
}

/// A pending group 0 exception (bus / address error) found during an instruction.
#[derive(Clone, Copy, Debug)]
struct Fault {
    vector: u32,
    addr: u32,
    read: bool,
    insn: bool,
}

#[derive(Clone, Default)]
pub struct M68k {
    pub d: [u32; 8],
    /// A0-A7; A7 is the stack pointer of the current mode.
    pub a: [u32; 8],
    /// The other mode's stack pointer (USP in supervisor mode, SSP in user mode).
    pub other_sp: u32,
    pub pc: u32,
    pub sr: u16,
    pub cycles: u64,
    /// STOP: waiting for an interrupt.
    pub stopped: bool,
    /// Double bus fault: the processor has halted until reset.
    pub halted: bool,
    /// Address of the instruction being executed (for the debugger and exceptions).
    pub insn_pc: u32,
    pub ir: u16,
    nmi_prev: bool,
    fault: Option<Fault>,
    /// The current instruction's own cycles (added to `cycles` after it).
    cyc: u32,
    /// Set by an exception taken during the instruction (no trace after it).
    excepted: bool,
    /// 24-bit address bus.
    pub addr_mask: u32,
    /// Where the reset vector is read: 0, or a ROM that the hardware shows at 0
    /// for the first reads after reset (the X68000's IPL at FF0000h).
    pub reset_base: u32,
}

impl M68k {
    pub fn new() -> M68k {
        let mut c = M68k { addr_mask: 0x00FF_FFFF, ..Default::default() };
        c.sr = 0x2700;
        c
    }

    /// RESET: supervisor mode, interrupts masked, SSP and PC from the vector table.
    pub fn reset<B: M68kBus>(&mut self, b: &mut B) {
        self.sr = 0x2700;
        self.stopped = false;
        self.halted = false;
        self.fault = None;
        self.nmi_prev = false;
        let base = self.reset_base;
        let ssp = self.rd32_raw(b, base);
        let pc = self.rd32_raw(b, base + 4);
        self.a[7] = ssp;
        self.pc = pc & self.addr_mask;
        self.insn_pc = self.pc;
        let _ = b.take_bus_error();
        self.cycles += 40;
    }

    pub fn state(&mut self, s: &mut emu_core::StateIo) {
        s.slice(&mut self.d);
        s.slice(&mut self.a);
        s.f(&mut self.other_sp);
        s.f(&mut self.pc);
        s.f(&mut self.sr);
        s.f(&mut self.cycles);
        s.f(&mut self.stopped);
        s.f(&mut self.halted);
        s.f(&mut self.insn_pc);
        s.f(&mut self.ir);
        s.f(&mut self.nmi_prev);
    }

    #[inline]
    pub fn supervisor(&self) -> bool {
        self.sr & SR_S != 0
    }

    pub fn usp(&self) -> u32 {
        if self.supervisor() { self.other_sp } else { self.a[7] }
    }
    pub fn ssp(&self) -> u32 {
        if self.supervisor() { self.a[7] } else { self.other_sp }
    }

    /// Set the whole status register, swapping the stack pointers on a mode change.
    pub fn set_sr(&mut self, v: u16) {
        let v = v & SR_MASK;
        if (v ^ self.sr) & SR_S != 0 {
            std::mem::swap(&mut self.a[7], &mut self.other_sp);
        }
        self.sr = v;
    }

    #[inline]
    fn flag(&self, m: u16) -> bool {
        self.sr & m != 0
    }
    #[inline]
    fn setf(&mut self, m: u16, on: bool) {
        if on {
            self.sr |= m;
        } else {
            self.sr &= !m;
        }
    }

    // ------------------------------------------------------------- bus

    fn note_fault<B: M68kBus>(&mut self, b: &mut B, addr: u32, read: bool, insn: bool) {
        if b.take_bus_error() && self.fault.is_none() {
            self.fault = Some(Fault { vector: V_BUS_ERROR, addr, read, insn });
        }
    }

    fn rd32_raw<B: M68kBus>(&mut self, b: &mut B, addr: u32) -> u32 {
        let addr = addr & self.addr_mask;
        let hi = b.read16(addr) as u32;
        let lo = b.read16((addr + 2) & self.addr_mask) as u32;
        (hi << 16) | lo
    }

    #[inline]
    fn rd8<B: M68kBus>(&mut self, b: &mut B, addr: u32) -> u32 {
        let addr = addr & self.addr_mask;
        let v = b.read8(addr) as u32;
        self.note_fault(b, addr, true, false);
        v
    }
    #[inline]
    fn rd16<B: M68kBus>(&mut self, b: &mut B, addr: u32) -> u32 {
        let addr = addr & self.addr_mask;
        if addr & 1 != 0 {
            self.address_error(addr, true, false);
            return 0xFFFF;
        }
        let v = b.read16(addr) as u32;
        self.note_fault(b, addr, true, false);
        v
    }
    #[inline]
    fn rd32<B: M68kBus>(&mut self, b: &mut B, addr: u32) -> u32 {
        let hi = self.rd16(b, addr);
        let lo = self.rd16(b, addr.wrapping_add(2));
        (hi << 16) | lo
    }
    #[inline]
    fn wr8<B: M68kBus>(&mut self, b: &mut B, addr: u32, v: u32) {
        let addr = addr & self.addr_mask;
        b.write8(addr, v as u8);
        self.note_fault(b, addr, false, false);
    }
    #[inline]
    fn wr16<B: M68kBus>(&mut self, b: &mut B, addr: u32, v: u32) {
        let addr = addr & self.addr_mask;
        if addr & 1 != 0 {
            self.address_error(addr, false, false);
            return;
        }
        b.write16(addr, v as u16);
        self.note_fault(b, addr, false, false);
    }
    #[inline]
    fn wr32<B: M68kBus>(&mut self, b: &mut B, addr: u32, v: u32) {
        self.wr16(b, addr, v >> 16);
        self.wr16(b, addr.wrapping_add(2), v & 0xFFFF);
    }
    fn rd<B: M68kBus>(&mut self, b: &mut B, addr: u32, sz: Sz) -> u32 {
        match sz {
            Sz::B => self.rd8(b, addr),
            Sz::W => self.rd16(b, addr),
            Sz::L => self.rd32(b, addr),
        }
    }
    fn wr<B: M68kBus>(&mut self, b: &mut B, addr: u32, sz: Sz, v: u32) {
        match sz {
            Sz::B => self.wr8(b, addr, v),
            Sz::W => self.wr16(b, addr, v),
            Sz::L => self.wr32(b, addr, v),
        }
    }

    fn address_error(&mut self, addr: u32, read: bool, insn: bool) {
        if self.fault.is_none() {
            self.fault = Some(Fault { vector: V_ADDRESS_ERROR, addr, read, insn });
        }
    }

    #[inline]
    fn fetch16<B: M68kBus>(&mut self, b: &mut B) -> u32 {
        let pc = self.pc & self.addr_mask;
        if pc & 1 != 0 {
            self.address_error(pc, true, true);
            self.pc = self.pc.wrapping_add(2);
            return 0x4E71;
        }
        let v = b.read16(pc) as u32;
        if b.take_bus_error() && self.fault.is_none() {
            self.fault = Some(Fault { vector: V_BUS_ERROR, addr: pc, read: true, insn: true });
        }
        self.pc = self.pc.wrapping_add(2);
        v
    }
    #[inline]
    fn fetch32<B: M68kBus>(&mut self, b: &mut B) -> u32 {
        let hi = self.fetch16(b);
        (hi << 16) | self.fetch16(b)
    }

    fn push16<B: M68kBus>(&mut self, b: &mut B, v: u32) {
        self.a[7] = self.a[7].wrapping_sub(2);
        let sp = self.a[7];
        self.wr16(b, sp, v);
    }
    fn push32<B: M68kBus>(&mut self, b: &mut B, v: u32) {
        self.a[7] = self.a[7].wrapping_sub(4);
        let sp = self.a[7];
        self.wr32(b, sp, v);
    }
    fn pop16<B: M68kBus>(&mut self, b: &mut B) -> u32 {
        let sp = self.a[7];
        let v = self.rd16(b, sp);
        self.a[7] = sp.wrapping_add(2);
        v
    }
    fn pop32<B: M68kBus>(&mut self, b: &mut B) -> u32 {
        let sp = self.a[7];
        let v = self.rd32(b, sp);
        self.a[7] = sp.wrapping_add(4);
        v
    }

    // ------------------------------------------------------------- effective addresses

    /// Brief extension word: d8(An,Xn) / d8(PC,Xn).
    fn index<B: M68kBus>(&mut self, b: &mut B, base: u32) -> u32 {
        let ext = self.fetch16(b);
        let r = ((ext >> 12) & 7) as usize;
        let mut x = if ext & 0x8000 != 0 { self.a[r] } else { self.d[r] };
        if ext & 0x0800 == 0 {
            x = x as u16 as i16 as i32 as u32;
        }
        base.wrapping_add(x).wrapping_add(ext as u8 as i8 as i32 as u32)
    }

    /// Decode mode / register into an operand, with the side effects of (An)+ and
    /// -(An), adding the effective address calculation time.
    fn ea<B: M68kBus>(&mut self, b: &mut B, mode: u16, reg: u16, sz: Sz) -> Ea {
        let r = reg as usize;
        let long = sz == Sz::L;
        match mode {
            0 => Ea::D(r),
            1 => Ea::A(r),
            2 => {
                self.cyc += if long { 8 } else { 4 };
                Ea::Mem(self.a[r])
            }
            3 => {
                self.cyc += if long { 8 } else { 4 };
                let a = self.a[r];
                let inc = if sz == Sz::B && r == 7 { 2 } else { sz.bytes() };
                self.a[r] = a.wrapping_add(inc);
                Ea::Mem(a)
            }
            4 => {
                self.cyc += if long { 10 } else { 6 };
                let dec = if sz == Sz::B && r == 7 { 2 } else { sz.bytes() };
                self.a[r] = self.a[r].wrapping_sub(dec);
                Ea::Mem(self.a[r])
            }
            5 => {
                self.cyc += if long { 12 } else { 8 };
                let d = self.fetch16(b) as u16 as i16 as i32 as u32;
                Ea::Mem(self.a[r].wrapping_add(d))
            }
            6 => {
                self.cyc += if long { 14 } else { 10 };
                let base = self.a[r];
                Ea::Mem(self.index(b, base))
            }
            _ => match reg {
                0 => {
                    self.cyc += if long { 12 } else { 8 };
                    Ea::Mem(self.fetch16(b) as u16 as i16 as i32 as u32)
                }
                1 => {
                    self.cyc += if long { 16 } else { 12 };
                    Ea::Mem(self.fetch32(b))
                }
                2 => {
                    self.cyc += if long { 12 } else { 8 };
                    let base = self.pc;
                    let d = self.fetch16(b) as u16 as i16 as i32 as u32;
                    Ea::Mem(base.wrapping_add(d))
                }
                3 => {
                    self.cyc += if long { 14 } else { 10 };
                    let base = self.pc;
                    Ea::Mem(self.index(b, base))
                }
                4 => {
                    self.cyc += if long { 8 } else { 4 };
                    let v = match sz {
                        Sz::B => self.fetch16(b) & 0xFF,
                        Sz::W => self.fetch16(b),
                        Sz::L => self.fetch32(b),
                    };
                    Ea::Imm(v)
                }
                _ => Ea::Imm(0),
            },
        }
    }

    /// The address of a control addressing mode (LEA, PEA, JMP, JSR, MOVEM),
    /// without the read timing.
    fn control_ea<B: M68kBus>(&mut self, b: &mut B, mode: u16, reg: u16) -> Option<u32> {
        let r = reg as usize;
        Some(match mode {
            2 => self.a[r],
            5 => {
                let d = self.fetch16(b) as u16 as i16 as i32 as u32;
                self.a[r].wrapping_add(d)
            }
            6 => {
                let base = self.a[r];
                self.index(b, base)
            }
            7 => match reg {
                0 => self.fetch16(b) as u16 as i16 as i32 as u32,
                1 => self.fetch32(b),
                2 => {
                    let base = self.pc;
                    let d = self.fetch16(b) as u16 as i16 as i32 as u32;
                    base.wrapping_add(d)
                }
                3 => {
                    let base = self.pc;
                    self.index(b, base)
                }
                _ => return None,
            },
            _ => return None,
        })
    }

    fn read_ea<B: M68kBus>(&mut self, b: &mut B, ea: Ea, sz: Sz) -> u32 {
        match ea {
            Ea::D(r) => self.d[r] & sz.mask(),
            Ea::A(r) => self.a[r] & sz.mask(),
            Ea::Mem(a) => self.rd(b, a, sz),
            Ea::Imm(v) => v & sz.mask(),
        }
    }

    fn write_ea<B: M68kBus>(&mut self, b: &mut B, ea: Ea, sz: Sz, v: u32) {
        match ea {
            Ea::D(r) => {
                let m = sz.mask();
                self.d[r] = (self.d[r] & !m) | (v & m);
            }
            Ea::A(r) => self.a[r] = sext(v, sz),
            Ea::Mem(a) => self.wr(b, a, sz, v),
            Ea::Imm(_) => {}
        }
    }

    /// Valid modes: data alterable (no An, no PC-relative, no immediate).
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

    // ------------------------------------------------------------- flags

    fn set_nz(&mut self, v: u32, sz: Sz) {
        let v = v & sz.mask();
        self.setf(SR_N, v & sz.msb() != 0);
        self.setf(SR_Z, v == 0);
    }
    fn logic_flags(&mut self, v: u32, sz: Sz) {
        self.set_nz(v, sz);
        self.sr &= !(SR_V | SR_C);
    }

    fn add(&mut self, s: u32, d: u32, x: bool, sz: Sz, addx: bool) -> u32 {
        let m = sz.mask();
        let (s, d) = (s & m, d & m);
        let r64 = s as u64 + d as u64 + x as u64;
        let r = (r64 as u32) & m;
        let msb = sz.msb();
        let c = r64 > m as u64;
        let v = ((s ^ r) & (d ^ r) & msb) != 0;
        self.setf(SR_C, c);
        self.setf(SR_X, c);
        self.setf(SR_V, v);
        self.setf(SR_N, r & msb != 0);
        if addx {
            if r != 0 {
                self.sr &= !SR_Z;
            }
        } else {
            self.setf(SR_Z, r == 0);
        }
        r
    }

    /// d - s - x, with X set (except for CMP).
    fn sub(&mut self, s: u32, d: u32, x: bool, sz: Sz, setx: bool, subx: bool) -> u32 {
        let m = sz.mask();
        let (s, d) = (s & m, d & m);
        let r = d.wrapping_sub(s).wrapping_sub(x as u32) & m;
        let msb = sz.msb();
        let c = (s as u64 + x as u64) > d as u64;
        let v = ((s ^ d) & (r ^ d) & msb) != 0;
        self.setf(SR_C, c);
        if setx {
            self.setf(SR_X, c);
        }
        self.setf(SR_V, v);
        self.setf(SR_N, r & msb != 0);
        if subx {
            if r != 0 {
                self.sr &= !SR_Z;
            }
        } else {
            self.setf(SR_Z, r == 0);
        }
        r
    }

    fn cond(&self, cc: u16) -> bool {
        let c = self.flag(SR_C);
        let v = self.flag(SR_V);
        let z = self.flag(SR_Z);
        let n = self.flag(SR_N);
        match cc & 15 {
            0 => true,
            1 => false,
            2 => !c && !z,
            3 => c || z,
            4 => !c,
            5 => c,
            6 => !z,
            7 => z,
            8 => !v,
            9 => v,
            10 => !n,
            11 => n,
            12 => n == v,
            13 => n != v,
            14 => !z && n == v,
            _ => z || n != v,
        }
    }

    // ------------------------------------------------------------- exceptions

    /// Group 1 / 2 exception: push PC and SR, jump through the vector.
    fn exception<B: M68kBus>(&mut self, b: &mut B, vector: u32, pc: u32) {
        let old = self.sr;
        self.set_sr((self.sr | SR_S) & !SR_T);
        self.push32(b, pc);
        self.push16(b, old as u32);
        let v = self.rd32(b, vector * 4);
        self.pc = v;
        self.excepted = true;
        self.stopped = false;
    }

    fn group0<B: M68kBus>(&mut self, b: &mut B, f: Fault) {
        let old = self.sr;
        self.fault = None;
        self.set_sr((self.sr | SR_S) & !SR_T);
        let pc = self.pc;
        self.push32(b, pc);
        self.push16(b, old as u32);
        self.push16(b, self.ir as u32);
        self.push32(b, f.addr);
        let fc: u32 = if old & SR_S != 0 { if f.insn { 6 } else { 5 } } else if f.insn { 2 } else { 1 };
        let status = (if f.read { 0x10 } else { 0 }) | (if f.insn { 0 } else { 0x08 }) | fc;
        self.push16(b, status);
        let v = self.rd32(b, f.vector * 4);
        self.pc = v;
        self.cycles += 50;
        self.excepted = true;
        if self.fault.take().is_some() {
            // a fault while stacking the frame: double bus fault
            self.halted = true;
        }
    }

    fn privilege<B: M68kBus>(&mut self, b: &mut B) {
        let pc = self.insn_pc;
        self.exception(b, V_PRIVILEGE, pc);
        self.cyc += 34;
    }

    fn illegal<B: M68kBus>(&mut self, b: &mut B) {
        let pc = self.insn_pc;
        let v = match self.ir >> 12 {
            0xA => V_LINE_A,
            0xF => V_LINE_F,
            _ => V_ILLEGAL,
        };
        self.exception(b, v, pc);
        self.cyc += 34;
    }

    fn interrupt<B: M68kBus>(&mut self, b: &mut B, level: u8) {
        self.stopped = false;
        let vec = b.int_ack(level, self.cycles).map(|v| v as u32).unwrap_or(24 + level as u32);
        let old = self.sr;
        self.set_sr(((self.sr | SR_S) & !SR_T & !0x0700) | ((level as u16) << 8));
        let pc = self.pc;
        self.push32(b, pc);
        self.push16(b, old as u32);
        let v = self.rd32(b, vec * 4);
        self.pc = v;
        self.cycles += 44;
        if let Some(f) = self.fault.take() {
            self.group0(b, f);
        }
    }

    // ------------------------------------------------------------- running

    pub fn run<B: M68kBus>(&mut self, b: &mut B) {
        while self.cycles < b.limit() {
            self.step(b);
        }
    }

    /// One instruction (or the interrupt taken before it, or a wait while stopped).
    pub fn step<B: M68kBus>(&mut self, b: &mut B) {
        if self.halted {
            self.cycles = self.cycles.max(b.limit());
            return;
        }
        // interrupts
        let ipl = b.ipl();
        let nmi = ipl == 7;
        let nmi_edge = nmi && !self.nmi_prev;
        self.nmi_prev = nmi;
        let mask = ((self.sr >> 8) & 7) as u8;
        if nmi_edge || (ipl > mask && ipl < 7) {
            self.interrupt(b, ipl);
            return;
        }
        if self.stopped {
            let lim = b.limit();
            self.cycles = self.cycles.max(lim).max(self.cycles + 4);
            return;
        }
        b.sync(self.cycles);
        let trace = self.sr & SR_T != 0;
        self.excepted = false;
        self.insn_pc = self.pc;
        self.cyc = 0;
        let op = self.fetch16(b) as u16;
        self.ir = op;
        self.execute(b, op);
        self.cycles += self.cyc as u64 + b.take_wait() as u64;
        if let Some(f) = self.fault.take() {
            self.group0(b, f);
        } else if trace && !self.excepted {
            let pc = self.pc;
            self.exception(b, V_TRACE, pc);
            self.cycles += 34;
        }
    }

    fn execute<B: M68kBus>(&mut self, b: &mut B, op: u16) {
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
                    return self.illegal(b);
                }
                let r = ((op >> 9) & 7) as usize;
                let v = op as u8 as i8 as i32 as u32;
                self.d[r] = v;
                self.logic_flags(v, Sz::L);
                self.cyc += 4;
            }
            0x8 => self.op_8(b, op),
            0x9 => self.op_addsub(b, op, false),
            0xA => self.illegal(b),
            0xB => self.op_b(b, op),
            0xC => self.op_c(b, op),
            0xD => self.op_addsub(b, op, true),
            0xE => self.op_e(b, op),
            _ => self.illegal(b),
        }
    }

    // ------------------------------------------------------------- line 0

    fn op_0<B: M68kBus>(&mut self, b: &mut B, op: u16) {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        if op & 0x100 != 0 {
            if mode == 1 {
                return self.movep(b, op);
            }
            // dynamic bit operation: bit number in Dn
            let bit = self.d[((op >> 9) & 7) as usize];
            return self.bitop(b, op, bit, false);
        }
        let kind = (op >> 9) & 7;
        if kind == 4 {
            // static bit operation
            let bit = self.fetch16(b) & 0xFF;
            return self.bitop(b, op, bit, true);
        }
        if kind == 7 {
            return self.illegal(b);
        }
        let Some(sz) = Sz::from_bits(op >> 6) else { return self.illegal(b) };
        // ORI / ANDI / EORI to CCR / SR
        if mode == 7 && reg == 4 && matches!(kind, 0 | 1 | 5) {
            if sz == Sz::L {
                return self.illegal(b);
            }
            let imm = self.fetch16(b) as u16;
            self.cyc += 20;
            if sz == Sz::W {
                if !self.supervisor() {
                    self.pc = self.insn_pc;
                    return self.privilege(b);
                }
                let v = match kind {
                    0 => self.sr | imm,
                    1 => self.sr & imm,
                    _ => self.sr ^ imm,
                };
                self.set_sr(v);
            } else {
                let ccr = self.sr & 0xFF;
                let imm = imm & 0x1F;
                let v = match kind {
                    0 => ccr | imm,
                    1 => ccr & imm,
                    _ => ccr ^ imm,
                } & 0x1F;
                self.sr = (self.sr & 0xFF00) | v;
            }
            return;
        }
        if !Self::data_alterable(mode, reg) && !(kind == 6 && mode == 7 && reg < 4) {
            return self.illegal(b);
        }
        let imm = match sz {
            Sz::B => self.fetch16(b) & 0xFF,
            Sz::W => self.fetch16(b),
            Sz::L => self.fetch32(b),
        };
        let ea = self.ea(b, mode, reg, sz);
        let d = self.read_ea(b, ea, sz);
        let is_reg = matches!(ea, Ea::D(_));
        self.cyc += match (sz == Sz::L, is_reg, kind == 6) {
            (false, true, _) => 8,
            (true, true, false) => 16,
            (true, true, true) => 14,
            (false, false, false) => 12,
            (false, false, true) => 8,
            (true, false, false) => 20,
            (true, false, true) => 12,
        };
        let r = match kind {
            0 => {
                let r = d | imm;
                self.logic_flags(r, sz);
                r
            }
            1 => {
                let r = d & imm;
                self.logic_flags(r, sz);
                r
            }
            2 => self.sub(imm, d, false, sz, true, false),
            3 => self.add(imm, d, false, sz, false),
            5 => {
                let r = d ^ imm;
                self.logic_flags(r, sz);
                r
            }
            _ => {
                self.sub(imm, d, false, sz, false, false);
                return;
            }
        };
        self.write_ea(b, ea, sz, r);
    }

    fn bitop<B: M68kBus>(&mut self, b: &mut B, op: u16, bit: u32, imm: bool) {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let kind = (op >> 6) & 3;
        if mode == 1 || !Self::valid_ea(mode, reg) || (kind != 0 && !Self::data_alterable(mode, reg)) || (imm && mode == 7 && reg == 4) {
            return self.illegal(b);
        }
        if mode == 0 {
            let r = reg as usize;
            let m = 1u32 << (bit & 31);
            self.setf(SR_Z, self.d[r] & m == 0);
            self.cyc += match kind {
                0 => 6,
                2 => 10,
                _ => 8,
            } + if imm { 4 } else { 0 };
            match kind {
                1 => self.d[r] ^= m,
                2 => self.d[r] &= !m,
                3 => self.d[r] |= m,
                _ => {}
            }
        } else {
            let ea = self.ea(b, mode, reg, Sz::B);
            let v = self.read_ea(b, ea, Sz::B);
            let m = 1u32 << (bit & 7);
            self.setf(SR_Z, v & m == 0);
            self.cyc += if kind == 0 { 4 } else { 8 } + if imm { 4 } else { 0 };
            let r = match kind {
                1 => v ^ m,
                2 => v & !m,
                3 => v | m,
                _ => return,
            };
            self.write_ea(b, ea, Sz::B, r);
        }
    }

    fn movep<B: M68kBus>(&mut self, b: &mut B, op: u16) {
        let dr = ((op >> 9) & 7) as usize;
        let ar = (op & 7) as usize;
        let disp = self.fetch16(b) as u16 as i16 as i32 as u32;
        let addr = self.a[ar].wrapping_add(disp);
        let long = op & 0x40 != 0;
        let n = if long { 4 } else { 2 };
        if op & 0x80 != 0 {
            // register to memory
            let v = self.d[dr];
            for i in 0..n {
                let byte = v >> (8 * (n - 1 - i));
                self.wr8(b, addr.wrapping_add(2 * i), byte);
            }
        } else {
            let mut v = 0u32;
            for i in 0..n {
                v = (v << 8) | self.rd8(b, addr.wrapping_add(2 * i));
            }
            if long {
                self.d[dr] = v;
            } else {
                self.d[dr] = (self.d[dr] & 0xFFFF_0000) | v;
            }
        }
        self.cyc += if long { 24 } else { 16 };
    }

    // ------------------------------------------------------------- MOVE

    fn op_move<B: M68kBus>(&mut self, b: &mut B, op: u16, sz: Sz) {
        let smode = (op >> 3) & 7;
        let sreg = op & 7;
        let dreg = (op >> 9) & 7;
        let dmode = (op >> 6) & 7;
        if !Self::valid_ea(smode, sreg) || (sz == Sz::B && smode == 1) {
            return self.illegal(b);
        }
        if dmode == 1 {
            // MOVEA
            if sz == Sz::B {
                return self.illegal(b);
            }
            let ea = self.ea(b, smode, sreg, sz);
            let v = self.read_ea(b, ea, sz);
            self.a[dreg as usize] = sext(v, sz);
            self.cyc += 4;
            return;
        }
        if !Self::data_alterable(dmode, dreg) {
            return self.illegal(b);
        }
        let ea = self.ea(b, smode, sreg, sz);
        let v = self.read_ea(b, ea, sz);
        // the destination's own time: as for a read, but -(An) costs no more than (An)
        let before = self.cyc;
        let dst = self.ea(b, dmode, dreg, sz);
        if dmode == 4 {
            self.cyc = before + if sz == Sz::L { 8 } else { 4 };
        }
        self.logic_flags(v, sz);
        self.write_ea(b, dst, sz, v);
        self.cyc += 4;
    }

    // ------------------------------------------------------------- line 4

    fn op_4<B: M68kBus>(&mut self, b: &mut B, op: u16) {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        if op & 0x100 != 0 {
            if op & 0x40 != 0 {
                // LEA
                if !matches!(mode, 2 | 5 | 6 | 7) || (mode == 7 && reg > 3) {
                    return self.illegal(b);
                }
                let a = self.control_ea(b, mode, reg).unwrap_or(0);
                self.a[((op >> 9) & 7) as usize] = a;
                self.cyc += lea_time(mode, reg);
            } else {
                // CHK.W
                if mode == 1 || !Self::valid_ea(mode, reg) {
                    return self.illegal(b);
                }
                let ea = self.ea(b, mode, reg, Sz::W);
                let bound = self.read_ea(b, ea, Sz::W) as u16 as i16;
                let v = self.d[((op >> 9) & 7) as usize] as u16 as i16;
                self.cyc += 10;
                if v < 0 || v > bound {
                    self.setf(SR_N, v < 0);
                    let pc = self.pc;
                    self.exception(b, V_CHK, pc);
                    self.cyc += 30;
                }
            }
            return;
        }
        match (op >> 8) & 0xF {
            0x0 => {
                if op & 0xC0 == 0xC0 {
                    // MOVE from SR
                    if !Self::data_alterable(mode, reg) {
                        return self.illegal(b);
                    }
                    let ea = self.ea(b, mode, reg, Sz::W);
                    if let Ea::Mem(_) = ea {
                        self.read_ea(b, ea, Sz::W);
                        self.cyc += 8;
                    } else {
                        self.cyc += 6;
                    }
                    let sr = self.sr as u32;
                    self.write_ea(b, ea, Sz::W, sr);
                } else {
                    self.unary(b, op, 0)
                }
            }
            0x2 => {
                if op & 0xC0 == 0xC0 {
                    self.illegal(b)
                } else {
                    self.unary(b, op, 2)
                }
            }
            0x4 => {
                if op & 0xC0 == 0xC0 {
                    // MOVE to CCR
                    if mode == 1 || !Self::valid_ea(mode, reg) {
                        return self.illegal(b);
                    }
                    let ea = self.ea(b, mode, reg, Sz::W);
                    let v = self.read_ea(b, ea, Sz::W) as u16;
                    self.sr = (self.sr & 0xFF00) | (v & 0x1F);
                    self.cyc += 12;
                } else {
                    self.unary(b, op, 4)
                }
            }
            0x6 => {
                if op & 0xC0 == 0xC0 {
                    // MOVE to SR
                    if !self.supervisor() {
                        return self.privilege(b);
                    }
                    if mode == 1 || !Self::valid_ea(mode, reg) {
                        return self.illegal(b);
                    }
                    let ea = self.ea(b, mode, reg, Sz::W);
                    let v = self.read_ea(b, ea, Sz::W) as u16;
                    self.set_sr(v);
                    self.cyc += 12;
                } else {
                    self.unary(b, op, 6)
                }
            }
            0x8 => match (op >> 6) & 3 {
                0 => {
                    // NBCD
                    if !Self::data_alterable(mode, reg) {
                        return self.illegal(b);
                    }
                    let ea = self.ea(b, mode, reg, Sz::B);
                    let v = self.read_ea(b, ea, Sz::B);
                    let x = self.flag(SR_X);
                    let r = self.bcd_sub(v, 0, x);
                    self.write_ea(b, ea, Sz::B, r);
                    self.cyc += if mode == 0 { 6 } else { 8 };
                }
                1 => {
                    if mode == 0 {
                        // SWAP
                        let r = reg as usize;
                        let v = self.d[r].rotate_left(16);
                        self.d[r] = v;
                        self.logic_flags(v, Sz::L);
                        self.cyc += 4;
                    } else {
                        // PEA
                        if !matches!(mode, 2 | 5 | 6 | 7) || (mode == 7 && reg > 3) {
                            return self.illegal(b);
                        }
                        let a = self.control_ea(b, mode, reg).unwrap_or(0);
                        self.push32(b, a);
                        self.cyc += lea_time(mode, reg) + 8;
                    }
                }
                s => {
                    if mode == 0 {
                        // EXT
                        let r = reg as usize;
                        if s == 2 {
                            let v = self.d[r] as u8 as i8 as i16 as u16 as u32;
                            self.d[r] = (self.d[r] & 0xFFFF_0000) | v;
                            self.logic_flags(v, Sz::W);
                        } else {
                            let v = self.d[r] as u16 as i16 as i32 as u32;
                            self.d[r] = v;
                            self.logic_flags(v, Sz::L);
                        }
                        self.cyc += 4;
                    } else {
                        self.movem(b, op, false);
                    }
                }
            },
            0xA => {
                if op == 0x4AFC {
                    return self.illegal(b);
                }
                if op & 0xC0 == 0xC0 {
                    // TAS
                    if !Self::data_alterable(mode, reg) {
                        return self.illegal(b);
                    }
                    let ea = self.ea(b, mode, reg, Sz::B);
                    let v = self.read_ea(b, ea, Sz::B);
                    self.logic_flags(v, Sz::B);
                    self.write_ea(b, ea, Sz::B, v | 0x80);
                    self.cyc += if mode == 0 { 4 } else { 10 };
                } else {
                    // TST
                    let sz = Sz::from_bits(op >> 6).unwrap();
                    if !Self::data_alterable(mode, reg) {
                        return self.illegal(b);
                    }
                    let ea = self.ea(b, mode, reg, sz);
                    let v = self.read_ea(b, ea, sz);
                    self.logic_flags(v, sz);
                    self.cyc += 4;
                }
            }
            0xC => {
                if op & 0x80 != 0 {
                    self.movem(b, op, true);
                } else {
                    self.illegal(b);
                }
            }
            0xE => self.op_4e(b, op),
            _ => self.illegal(b),
        }
    }

    /// NEGX (0), CLR (2), NEG (4), NOT (6).
    fn unary<B: M68kBus>(&mut self, b: &mut B, op: u16, kind: u16) {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let sz = Sz::from_bits(op >> 6).unwrap();
        if !Self::data_alterable(mode, reg) {
            return self.illegal(b);
        }
        let ea = self.ea(b, mode, reg, sz);
        let v = self.read_ea(b, ea, sz);
        let r = match kind {
            0 => {
                let x = self.flag(SR_X);
                self.sub(v, 0, x, sz, true, true)
            }
            2 => {
                self.sr = (self.sr & !(SR_N | SR_V | SR_C)) | SR_Z;
                0
            }
            4 => self.sub(v, 0, false, sz, true, false),
            _ => {
                let r = !v & sz.mask();
                self.logic_flags(r, sz);
                r
            }
        };
        self.write_ea(b, ea, sz, r);
        self.cyc += match (sz == Sz::L, mode == 0) {
            (false, true) => 4,
            (true, true) => 6,
            (false, false) => 8,
            (true, false) => 12,
        };
    }

    fn movem<B: M68kBus>(&mut self, b: &mut B, op: u16, to_regs: bool) {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let sz = if op & 0x40 != 0 { Sz::L } else { Sz::W };
        let mask = self.fetch16(b);
        let n = mask.count_ones();
        let per = if sz == Sz::L { 8 } else { 4 };
        if to_regs {
            if !matches!(mode, 2 | 3 | 5 | 6 | 7) || (mode == 7 && reg > 3) {
                return self.illegal(b);
            }
            let mut addr = if mode == 3 { self.a[reg as usize] } else { self.control_ea(b, mode, reg).unwrap_or(0) };
            for i in 0..16 {
                if mask & (1 << i) != 0 {
                    let v = sext(self.rd(b, addr, sz), sz);
                    if i < 8 {
                        self.d[i] = v;
                    } else {
                        self.a[i - 8] = v;
                    }
                    addr = addr.wrapping_add(sz.bytes());
                }
            }
            if mode == 3 {
                self.a[reg as usize] = addr;
            }
            self.cyc += 12 + per * n + movem_ea_time(mode, reg);
        } else {
            if mode == 4 {
                // -(An): the mask runs A7..D0, stored downwards
                let r = reg as usize;
                let start = self.a[r];
                let mut addr = start;
                for i in 0..16 {
                    if mask & (1 << i) != 0 {
                        let k = 15 - i;
                        addr = addr.wrapping_sub(sz.bytes());
                        let v = if k < 8 { self.d[k] } else if k - 8 == r { start } else { self.a[k - 8] };
                        self.wr(b, addr, sz, v);
                    }
                }
                self.a[r] = addr;
                self.cyc += 8 + per * n;
            } else {
                if !matches!(mode, 2 | 5 | 6 | 7) || (mode == 7 && reg > 1) {
                    return self.illegal(b);
                }
                let mut addr = self.control_ea(b, mode, reg).unwrap_or(0);
                for i in 0..16 {
                    if mask & (1 << i) != 0 {
                        let v = if i < 8 { self.d[i] } else { self.a[i - 8] };
                        self.wr(b, addr, sz, v);
                        addr = addr.wrapping_add(sz.bytes());
                    }
                }
                self.cyc += 8 + per * n + movem_ea_time(mode, reg);
            }
        }
    }

    fn op_4e<B: M68kBus>(&mut self, b: &mut B, op: u16) {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        match (op >> 6) & 3 {
            1 => match (op >> 3) & 7 {
                0 | 1 => {
                    // TRAP #n
                    let pc = self.pc;
                    self.exception(b, V_TRAP0 + (op & 15) as u32, pc);
                    self.cyc += 34;
                }
                2 => {
                    // LINK An,#d
                    let r = reg as usize;
                    let disp = self.fetch16(b) as u16 as i16 as i32 as u32;
                    let v = if r == 7 { self.a[7].wrapping_sub(4) } else { self.a[r] };
                    self.push32(b, v);
                    self.a[r] = self.a[7];
                    self.a[7] = self.a[7].wrapping_add(disp);
                    self.cyc += 16;
                }
                3 => {
                    // UNLK An
                    let r = reg as usize;
                    self.a[7] = self.a[r];
                    let v = self.pop32(b);
                    self.a[r] = v;
                    self.cyc += 12;
                }
                4 | 5 => {
                    // MOVE An,USP / MOVE USP,An
                    if !self.supervisor() {
                        return self.privilege(b);
                    }
                    let r = reg as usize;
                    if op & 8 == 0 {
                        self.other_sp = self.a[r];
                    } else {
                        self.a[r] = self.other_sp;
                    }
                    self.cyc += 4;
                }
                6 => match op & 7 {
                    0 => {
                        // RESET
                        if !self.supervisor() {
                            return self.privilege(b);
                        }
                        b.reset_devices();
                        self.cyc += 132;
                    }
                    1 => self.cyc += 4, // NOP
                    2 => {
                        // STOP #imm
                        if !self.supervisor() {
                            return self.privilege(b);
                        }
                        let v = self.fetch16(b) as u16;
                        self.set_sr(v);
                        self.stopped = true;
                        self.cyc += 4;
                    }
                    3 => {
                        // RTE
                        if !self.supervisor() {
                            return self.privilege(b);
                        }
                        let sr = self.pop16(b) as u16;
                        let pc = self.pop32(b);
                        self.pc = pc;
                        self.set_sr(sr);
                        self.cyc += 20;
                    }
                    5 => {
                        // RTS
                        self.pc = self.pop32(b);
                        self.cyc += 16;
                    }
                    6 => {
                        // TRAPV
                        self.cyc += 4;
                        if self.flag(SR_V) {
                            let pc = self.pc;
                            self.exception(b, V_TRAPV, pc);
                            self.cyc += 30;
                        }
                    }
                    7 => {
                        // RTR
                        let ccr = self.pop16(b) as u16;
                        self.sr = (self.sr & 0xFF00) | (ccr & 0x1F);
                        self.pc = self.pop32(b);
                        self.cyc += 20;
                    }
                    _ => self.illegal(b),
                },
                _ => self.illegal(b),
            },
            2 | 3 => {
                // JSR (2) / JMP (3)
                if !matches!(mode, 2 | 5 | 6 | 7) || (mode == 7 && reg > 3) {
                    return self.illegal(b);
                }
                let target = self.control_ea(b, mode, reg).unwrap_or(0);
                let jt = jmp_time(mode, reg);
                if op & 0x40 == 0 {
                    let pc = self.pc;
                    self.push32(b, pc);
                    self.cyc += jt + 8;
                } else {
                    self.cyc += jt;
                }
                self.pc = target;
            }
            _ => self.illegal(b),
        }
    }

    // ------------------------------------------------------------- line 5, 6

    fn op_5<B: M68kBus>(&mut self, b: &mut B, op: u16) {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        if op & 0xC0 == 0xC0 {
            let cc = (op >> 8) & 15;
            if mode == 1 {
                // DBcc
                let disp = self.fetch16(b) as u16 as i16 as i32 as u32;
                if self.cond(cc) {
                    self.cyc += 12;
                    return;
                }
                let r = reg as usize;
                let cnt = (self.d[r] as u16).wrapping_sub(1);
                self.d[r] = (self.d[r] & 0xFFFF_0000) | cnt as u32;
                if cnt != 0xFFFF {
                    self.pc = self.insn_pc.wrapping_add(2).wrapping_add(disp);
                    self.cyc += 10;
                } else {
                    self.cyc += 14;
                }
                return;
            }
            // Scc
            if !Self::data_alterable(mode, reg) {
                return self.illegal(b);
            }
            let ea = self.ea(b, mode, reg, Sz::B);
            let t = self.cond(cc);
            if let Ea::Mem(_) = ea {
                self.read_ea(b, ea, Sz::B);
                self.cyc += 8;
            } else {
                self.cyc += if t { 6 } else { 4 };
            }
            self.write_ea(b, ea, Sz::B, if t { 0xFF } else { 0 });
            return;
        }
        // ADDQ / SUBQ
        let sz = Sz::from_bits(op >> 6).unwrap();
        if !Self::alterable(mode, reg) || (mode == 1 && sz == Sz::B) {
            return self.illegal(b);
        }
        let mut q = ((op >> 9) & 7) as u32;
        if q == 0 {
            q = 8;
        }
        let sub = op & 0x100 != 0;
        if mode == 1 {
            let r = reg as usize;
            self.a[r] = if sub { self.a[r].wrapping_sub(q) } else { self.a[r].wrapping_add(q) };
            self.cyc += 8;
            return;
        }
        let ea = self.ea(b, mode, reg, sz);
        let d = self.read_ea(b, ea, sz);
        let r = if sub { self.sub(q, d, false, sz, true, false) } else { self.add(q, d, false, sz, false) };
        self.write_ea(b, ea, sz, r);
        self.cyc += match (sz == Sz::L, mode == 0) {
            (false, true) => 4,
            (true, true) => 8,
            (false, false) => 8,
            (true, false) => 12,
        };
    }

    fn op_bcc<B: M68kBus>(&mut self, b: &mut B, op: u16) {
        let cc = (op >> 8) & 15;
        let base = self.pc;
        let mut disp = op as u8 as i8 as i32 as u32;
        let word = disp == 0;
        if word {
            disp = self.fetch16(b) as u16 as i16 as i32 as u32;
        }
        if cc == 1 {
            // BSR
            let ret = self.pc;
            self.push32(b, ret);
            self.pc = base.wrapping_add(disp);
            self.cyc += 18;
            return;
        }
        if self.cond(cc) {
            self.pc = base.wrapping_add(disp);
            self.cyc += 10;
        } else {
            self.cyc += if word { 12 } else { 8 };
        }
    }

    // ------------------------------------------------------------- 8, 9, B, C, D

    fn op_8<B: M68kBus>(&mut self, b: &mut B, op: u16) {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let dr = ((op >> 9) & 7) as usize;
        match (op >> 6) & 7 {
            3 | 7 => {
                // DIVU / DIVS
                if mode == 1 || !Self::valid_ea(mode, reg) {
                    return self.illegal(b);
                }
                let ea = self.ea(b, mode, reg, Sz::W);
                let s = self.read_ea(b, ea, Sz::W);
                let signed = op & 0x100 != 0;
                if s == 0 {
                    self.sr &= !SR_C;
                    let pc = self.pc;
                    self.exception(b, V_ZERO_DIVIDE, pc);
                    self.cyc += 38;
                    return;
                }
                let dv = self.d[dr];
                if signed {
                    let (n, dd) = (dv as i32 as i64, s as u16 as i16 as i64);
                    let q = n / dd;
                    let r = n % dd;
                    self.cyc += 158;
                    if q < -32768 || q > 32767 {
                        self.sr |= SR_V | SR_N;
                        self.sr &= !(SR_C | SR_Z);
                    } else {
                        self.d[dr] = ((r as u32 & 0xFFFF) << 16) | (q as u32 & 0xFFFF);
                        self.logic_flags(q as u32, Sz::W);
                    }
                } else {
                    let q = dv / s;
                    let r = dv % s;
                    self.cyc += 140;
                    if q > 0xFFFF {
                        self.sr |= SR_V | SR_N;
                        self.sr &= !(SR_C | SR_Z);
                    } else {
                        self.d[dr] = (r << 16) | q;
                        self.logic_flags(q, Sz::W);
                    }
                }
            }
            4 if mode < 2 => self.bcd_op(b, op, false),
            _ => self.logic_op(b, op, true),
        }
    }

    fn op_c<B: M68kBus>(&mut self, b: &mut B, op: u16) {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let dr = ((op >> 9) & 7) as usize;
        match (op >> 6) & 7 {
            3 | 7 => {
                // MULU / MULS
                if mode == 1 || !Self::valid_ea(mode, reg) {
                    return self.illegal(b);
                }
                let ea = self.ea(b, mode, reg, Sz::W);
                let s = self.read_ea(b, ea, Sz::W);
                let r = if op & 0x100 != 0 {
                    let pat = (s << 1) ^ s;
                    self.cyc += 38 + 2 * (pat & 0xFFFF).count_ones();
                    (s as u16 as i16 as i32).wrapping_mul(self.d[dr] as u16 as i16 as i32) as u32
                } else {
                    self.cyc += 38 + 2 * s.count_ones();
                    s * (self.d[dr] & 0xFFFF)
                };
                self.d[dr] = r;
                self.logic_flags(r, Sz::L);
            }
            4 if mode < 2 => self.bcd_op(b, op, true),
            5 if mode < 2 => {
                // EXG Dx,Dy / Ax,Ay
                let ry = reg as usize;
                if mode == 0 {
                    self.d.swap(dr, ry);
                } else {
                    self.a.swap(dr, ry);
                }
                self.cyc += 6;
            }
            6 if mode == 1 => {
                // EXG Dx,Ay
                let ry = reg as usize;
                std::mem::swap(&mut self.d[dr], &mut self.a[ry]);
                self.cyc += 6;
            }
            _ => self.logic_op(b, op, false),
        }
    }

    /// OR (line 8) / AND (line C).
    fn logic_op<B: M68kBus>(&mut self, b: &mut B, op: u16, or: bool) {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let dr = ((op >> 9) & 7) as usize;
        let Some(sz) = Sz::from_bits(op >> 6) else { return self.illegal(b) };
        let to_mem = op & 0x100 != 0;
        if mode == 1 || !Self::valid_ea(mode, reg) || (to_mem && !Self::mem_alterable(mode, reg)) {
            return self.illegal(b);
        }
        let ea = self.ea(b, mode, reg, sz);
        let s = self.read_ea(b, ea, sz);
        let d = self.d[dr];
        let r = if or { s | d } else { s & d };
        self.logic_flags(r, sz);
        if to_mem {
            self.write_ea(b, ea, sz, r);
            self.cyc += if sz == Sz::L { 12 } else { 8 };
        } else {
            let m = sz.mask();
            self.d[dr] = (self.d[dr] & !m) | (r & m);
            self.cyc += std_time(sz, ea);
        }
    }

    fn bcd_add(&mut self, s: u32, d: u32, x: bool) -> u32 {
        let mut lo = (s & 0xF) + (d & 0xF) + x as u32;
        let mut r = (s & 0xF0) + (d & 0xF0);
        if lo > 9 {
            lo += 6;
        }
        r += lo;
        let c = r > 0x99;
        if c {
            r += 0x60;
        }
        let r = r & 0xFF;
        self.setf(SR_C, c);
        self.setf(SR_X, c);
        if r != 0 {
            self.sr &= !SR_Z;
        }
        self.setf(SR_N, r & 0x80 != 0);
        r
    }

    /// d - s - x in BCD.
    fn bcd_sub(&mut self, s: u32, d: u32, x: bool) -> u32 {
        let mut lo = (d & 0xF) as i32 - (s & 0xF) as i32 - x as i32;
        let mut hi = (d >> 4) as i32 - (s >> 4) as i32;
        if lo < 0 {
            lo += 10;
            hi -= 1;
        }
        let c = hi < 0;
        if c {
            hi += 10;
        }
        let r = (((hi as u32) << 4) | (lo as u32 & 0xF)) & 0xFF;
        self.setf(SR_C, c);
        self.setf(SR_X, c);
        if r != 0 {
            self.sr &= !SR_Z;
        }
        self.setf(SR_N, r & 0x80 != 0);
        r
    }

    /// ABCD (line C) / SBCD (line 8).
    fn bcd_op<B: M68kBus>(&mut self, b: &mut B, op: u16, add: bool) {
        let rx = ((op >> 9) & 7) as usize;
        let ry = (op & 7) as usize;
        let x = self.flag(SR_X);
        if op & 8 == 0 {
            let (s, d) = (self.d[ry] & 0xFF, self.d[rx] & 0xFF);
            let r = if add { self.bcd_add(s, d, x) } else { self.bcd_sub(s, d, x) };
            self.d[rx] = (self.d[rx] & !0xFF) | r;
            self.cyc += 6;
        } else {
            self.a[ry] = self.a[ry].wrapping_sub(if ry == 7 { 2 } else { 1 });
            let s = self.rd8(b, self.a[ry]);
            self.a[rx] = self.a[rx].wrapping_sub(if rx == 7 { 2 } else { 1 });
            let d = self.rd8(b, self.a[rx]);
            let r = if add { self.bcd_add(s, d, x) } else { self.bcd_sub(s, d, x) };
            let a = self.a[rx];
            self.wr8(b, a, r);
            self.cyc += 18;
        }
    }

    /// ADD / ADDA / ADDX (line D) and SUB / SUBA / SUBX (line 9).
    fn op_addsub<B: M68kBus>(&mut self, b: &mut B, op: u16, add: bool) {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let dr = ((op >> 9) & 7) as usize;
        let opm = (op >> 6) & 7;
        if opm == 3 || opm == 7 {
            // ADDA / SUBA
            if !Self::valid_ea(mode, reg) {
                return self.illegal(b);
            }
            let sz = if opm == 7 { Sz::L } else { Sz::W };
            let ea = self.ea(b, mode, reg, sz);
            let s = sext(self.read_ea(b, ea, sz), sz);
            self.a[dr] = if add { self.a[dr].wrapping_add(s) } else { self.a[dr].wrapping_sub(s) };
            self.cyc += if sz == Sz::L && !matches!(ea, Ea::Mem(_)) { 8 } else if sz == Sz::L { 6 } else { 8 };
            return;
        }
        let sz = Sz::from_bits(opm).unwrap();
        if opm >= 4 && mode < 2 {
            // ADDX / SUBX
            let ry = reg as usize;
            let x = self.flag(SR_X);
            if mode == 0 {
                let (s, d) = (self.d[ry], self.d[dr]);
                let r = if add { self.add(s, d, x, sz, true) } else { self.sub(s, d, x, sz, true, true) };
                let m = sz.mask();
                self.d[dr] = (self.d[dr] & !m) | (r & m);
                self.cyc += if sz == Sz::L { 8 } else { 4 };
            } else {
                let step = |r: usize| if sz == Sz::B && r == 7 { 2 } else { sz.bytes() };
                self.a[ry] = self.a[ry].wrapping_sub(step(ry));
                let s = self.rd(b, self.a[ry], sz);
                self.a[dr] = self.a[dr].wrapping_sub(step(dr));
                let d = self.rd(b, self.a[dr], sz);
                let r = if add { self.add(s, d, x, sz, true) } else { self.sub(s, d, x, sz, true, true) };
                let a = self.a[dr];
                self.wr(b, a, sz, r);
                self.cyc += if sz == Sz::L { 30 } else { 18 };
            }
            return;
        }
        if !Self::valid_ea(mode, reg) || (sz == Sz::B && mode == 1) {
            return self.illegal(b);
        }
        if opm >= 4 {
            // Dn op <ea> -> <ea>
            if !Self::mem_alterable(mode, reg) {
                return self.illegal(b);
            }
            let ea = self.ea(b, mode, reg, sz);
            let d = self.read_ea(b, ea, sz);
            let s = self.d[dr];
            let r = if add { self.add(s, d, false, sz, false) } else { self.sub(s, d, false, sz, true, false) };
            self.write_ea(b, ea, sz, r);
            self.cyc += if sz == Sz::L { 12 } else { 8 };
        } else {
            let ea = self.ea(b, mode, reg, sz);
            let s = self.read_ea(b, ea, sz);
            let d = self.d[dr];
            let r = if add { self.add(s, d, false, sz, false) } else { self.sub(s, d, false, sz, true, false) };
            let m = sz.mask();
            self.d[dr] = (self.d[dr] & !m) | (r & m);
            self.cyc += std_time(sz, ea);
        }
    }

    /// CMP / CMPA / CMPM / EOR.
    fn op_b<B: M68kBus>(&mut self, b: &mut B, op: u16) {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let dr = ((op >> 9) & 7) as usize;
        let opm = (op >> 6) & 7;
        if opm == 3 || opm == 7 {
            // CMPA
            if !Self::valid_ea(mode, reg) {
                return self.illegal(b);
            }
            let sz = if opm == 7 { Sz::L } else { Sz::W };
            let ea = self.ea(b, mode, reg, sz);
            let s = sext(self.read_ea(b, ea, sz), sz);
            let d = self.a[dr];
            self.sub(s, d, false, Sz::L, false, false);
            self.cyc += 6;
            return;
        }
        let sz = Sz::from_bits(opm).unwrap();
        if opm < 4 {
            // CMP <ea>,Dn
            if !Self::valid_ea(mode, reg) || (sz == Sz::B && mode == 1) {
                return self.illegal(b);
            }
            let ea = self.ea(b, mode, reg, sz);
            let s = self.read_ea(b, ea, sz);
            let d = self.d[dr];
            self.sub(s, d, false, sz, false, false);
            self.cyc += if sz == Sz::L { 6 } else { 4 };
            return;
        }
        if mode == 1 {
            // CMPM (Ay)+,(Ax)+
            let ry = reg as usize;
            let step = |r: usize| if sz == Sz::B && r == 7 { 2 } else { sz.bytes() };
            let s = self.rd(b, self.a[ry], sz);
            self.a[ry] = self.a[ry].wrapping_add(step(ry));
            let d = self.rd(b, self.a[dr], sz);
            self.a[dr] = self.a[dr].wrapping_add(step(dr));
            self.sub(s, d, false, sz, false, false);
            self.cyc += if sz == Sz::L { 20 } else { 12 };
            return;
        }
        // EOR Dn,<ea>
        if !Self::data_alterable(mode, reg) {
            return self.illegal(b);
        }
        let ea = self.ea(b, mode, reg, sz);
        let d = self.read_ea(b, ea, sz);
        let r = d ^ self.d[dr];
        self.logic_flags(r, sz);
        self.write_ea(b, ea, sz, r);
        self.cyc += match (sz == Sz::L, mode == 0) {
            (false, true) => 4,
            (true, true) => 8,
            (false, false) => 8,
            (true, false) => 12,
        };
    }

    // ------------------------------------------------------------- line E: shifts

    fn op_e<B: M68kBus>(&mut self, b: &mut B, op: u16) {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let left = op & 0x100 != 0;
        if op & 0xC0 == 0xC0 {
            // memory shift by one, word
            if (op >> 11) & 1 != 0 || !Self::mem_alterable(mode, reg) {
                return self.illegal(b);
            }
            let kind = (op >> 9) & 3;
            let ea = self.ea(b, mode, reg, Sz::W);
            let v = self.read_ea(b, ea, Sz::W);
            let r = self.shift(kind, left, v, 1, Sz::W);
            self.write_ea(b, ea, Sz::W, r);
            self.cyc += 8;
            return;
        }
        let sz = Sz::from_bits(op >> 6).unwrap();
        let kind = (op >> 3) & 3;
        let cnt_field = ((op >> 9) & 7) as u32;
        let count = if op & 0x20 != 0 { self.d[cnt_field as usize] & 63 } else if cnt_field == 0 { 8 } else { cnt_field };
        let r = reg as usize;
        let v = self.d[r] & sz.mask();
        let res = self.shift(kind, left, v, count, sz);
        let m = sz.mask();
        self.d[r] = (self.d[r] & !m) | (res & m);
        self.cyc += if sz == Sz::L { 8 } else { 6 } + 2 * count;
    }

    /// kind: 0 arithmetic, 1 logical, 2 rotate with X, 3 rotate.
    fn shift(&mut self, kind: u16, left: bool, v: u32, count: u32, sz: Sz) -> u32 {
        let bits = sz.bytes() * 8;
        let m = sz.mask();
        let msb = sz.msb();
        let mut v = v & m;
        let mut c = false;
        let mut x = self.flag(SR_X);
        let mut ovf = false;
        if count == 0 {
            self.sr &= !(SR_V | SR_C);
            if kind == 2 {
                self.setf(SR_C, x);
            }
            self.set_nz(v, sz);
            return v;
        }
        match kind {
            0 | 1 => {
                for _ in 0..count {
                    if left {
                        c = v & msb != 0;
                        let nv = (v << 1) & m;
                        if (nv ^ v) & msb != 0 {
                            ovf = true;
                        }
                        v = nv;
                    } else {
                        c = v & 1 != 0;
                        v = if kind == 0 { (v >> 1) | (v & msb) } else { v >> 1 };
                    }
                }
                x = c;
                self.setf(SR_X, x);
                self.setf(SR_V, kind == 0 && left && ovf);
            }
            2 => {
                for _ in 0..count {
                    if left {
                        c = v & msb != 0;
                        v = ((v << 1) | x as u32) & m;
                    } else {
                        c = v & 1 != 0;
                        v = (v >> 1) | if x { msb } else { 0 };
                    }
                    x = c;
                }
                self.setf(SR_X, x);
                self.sr &= !SR_V;
            }
            _ => {
                let n = count % bits;
                if left {
                    v = ((v << n) | (v >> ((bits - n) % bits))) & m;
                    if n == 0 {
                        v &= m;
                    }
                    c = v & 1 != 0;
                } else {
                    v = ((v >> n) | (v << ((bits - n) % bits))) & m;
                    c = v & msb != 0;
                }
                self.sr &= !SR_V;
            }
        }
        self.setf(SR_C, c);
        self.set_nz(v, sz);
        v
    }
}

/// <ea>,Dn time of ADD / SUB / AND / OR: 4 + ea (byte / word), 6 + ea (long; 8
/// from a register or an immediate).
fn std_time(sz: Sz, ea: Ea) -> u32 {
    match (sz == Sz::L, ea) {
        (false, _) => 4,
        (true, Ea::Mem(_)) => 6,
        (true, _) => 8,
    }
}

fn lea_time(mode: u16, reg: u16) -> u32 {
    match (mode, reg) {
        (2, _) => 4,
        (5, _) => 8,
        (6, _) => 12,
        (7, 0) => 8,
        (7, 1) => 12,
        (7, 2) => 8,
        _ => 12,
    }
}

fn jmp_time(mode: u16, reg: u16) -> u32 {
    match (mode, reg) {
        (2, _) => 8,
        (5, _) => 10,
        (6, _) => 14,
        (7, 0) => 10,
        (7, 1) => 12,
        (7, 2) => 10,
        _ => 14,
    }
}

fn movem_ea_time(mode: u16, reg: u16) -> u32 {
    match (mode, reg) {
        (2, _) | (3, _) | (4, _) => 0,
        (5, _) => 4,
        (6, _) => 6,
        (7, 0) => 4,
        (7, 1) => 8,
        (7, 2) => 4,
        _ => 6,
    }
}

#[cfg(test)]
mod tests;

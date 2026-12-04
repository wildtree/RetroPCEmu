//! Motorola MC6809 interpreter core, generic over the bus.
//!
//! Covers the whole documented instruction set with the datasheet's cycle counts
//! (E cycles, indexed-mode extras included), NMI/FIRQ/IRQ, SWI/SWI2/SWI3, CWAI,
//! SYNC and the HALT pin. The commonly relied-on undocumented opcodes behave as
//! the real part does: the gaps in the read-modify-write rows (01, 05, 0B, 41,
//! 4E ...) run as their neighbours, an unknown opcode after a 10/11 prefix runs
//! as the page-0 opcode, and TFR/EXG between 8- and 16-bit registers move the
//! low byte with FF above it.

pub trait M6809Bus {
    fn read(&mut self, addr: u16) -> u8;
    fn write(&mut self, addr: u16, v: u8);
    /// Opcode fetch. Defaults to a normal read.
    fn fetch(&mut self, addr: u16) -> u8 {
        self.read(addr)
    }
    fn irq_line(&self) -> bool;
    fn firq_line(&self) -> bool;
    fn nmi_line(&self) -> bool;
    /// The HALT pin: the processor stops between instructions while it is low.
    fn halt_line(&self) -> bool {
        false
    }
    /// Stop executing once `cycles >= limit()`; re-read every instruction.
    fn limit(&self) -> u64;
    /// Extra wait states accumulated by memory accesses since the last call.
    fn take_wait(&mut self) -> u32 {
        0
    }
    /// The cycle counter at the start of an instruction (so devices see the
    /// current time during memory accesses).
    #[inline]
    fn sync(&mut self, _cycles: u64) {}
}

pub const CC_C: u8 = 0x01;
pub const CC_V: u8 = 0x02;
pub const CC_Z: u8 = 0x04;
pub const CC_N: u8 = 0x08;
pub const CC_I: u8 = 0x10;
pub const CC_H: u8 = 0x20;
pub const CC_F: u8 = 0x40;
pub const CC_E: u8 = 0x80;

pub const VEC_SWI3: u16 = 0xFFF2;
pub const VEC_SWI2: u16 = 0xFFF4;
pub const VEC_FIRQ: u16 = 0xFFF6;
pub const VEC_IRQ: u16 = 0xFFF8;
pub const VEC_SWI: u16 = 0xFFFA;
pub const VEC_NMI: u16 = 0xFFFC;
pub const VEC_RESET: u16 = 0xFFFE;

/// Base cycles of the page-0 opcodes. Indexed forms are the figure without the
/// postbyte's extra cycles; PSHx/PULx without the per-byte cycle; RTI is the
/// short (FIRQ) frame. Page-2/3 opcodes take one more than their page-0 twin.
#[rustfmt::skip]
pub static CYCLES: [u8; 256] = [
    6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 3, 6,
    1, 1, 2, 4, 2, 2, 5, 9, 2, 2, 3, 2, 3, 2, 8, 6,
    3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3,
    4, 4, 4, 4, 5, 5, 5, 5, 2, 5, 3, 6,20,11, 2,19,
    2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2,
    2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2,
    6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 3, 6,
    7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 4, 7,
    2, 2, 2, 4, 2, 2, 2, 2, 2, 2, 2, 2, 4, 7, 3, 2,
    4, 4, 4, 6, 4, 4, 4, 4, 4, 4, 4, 4, 6, 7, 5, 5,
    4, 4, 4, 6, 4, 4, 4, 4, 4, 4, 4, 4, 6, 7, 5, 5,
    5, 5, 5, 7, 5, 5, 5, 5, 5, 5, 5, 5, 7, 8, 6, 6,
    2, 2, 2, 4, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 3, 2,
    4, 4, 4, 6, 4, 4, 4, 4, 4, 4, 4, 4, 5, 5, 5, 5,
    4, 4, 4, 6, 4, 4, 4, 4, 4, 4, 4, 4, 5, 5, 5, 5,
    5, 5, 5, 7, 5, 5, 5, 5, 5, 5, 5, 5, 6, 6, 6, 6,
];

/// What [`M6809::check_interrupts`] found before an instruction.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pre {
    /// Nothing pending: execute the next instruction.
    Execute,
    /// An interrupt was taken (PC is at its handler).
    Interrupted,
    /// Halted, or waiting in CWAI/SYNC.
    Wait,
}

#[derive(Clone, Default)]
pub struct M6809 {
    pub a: u8,
    pub b: u8,
    pub dp: u8,
    pub cc: u8,
    pub x: u16,
    pub y: u16,
    pub u: u16,
    pub s: u16,
    pub pc: u16,
    pub cycles: u64,
    /// Waiting in CWAI: the whole state is already on the stack.
    pub cwai: bool,
    /// Waiting in SYNC for any interrupt line.
    pub sync: bool,
    /// NMI is only recognised once the program has loaded S.
    pub nmi_armed: bool,
    /// A falling edge of NMI was seen and not yet served.
    pub nmi_pending: bool,
    nmi_prev: bool,
    /// RESET was asserted: the next `run` fetches the reset vector first.
    pub reset_pending: bool,
}

impl M6809 {
    pub fn new() -> M6809 {
        let mut c = M6809::default();
        c.reset();
        c
    }

    /// Save or restore every register (see [`emu_core::state`]).
    pub fn state(&mut self, s: &mut emu_core::StateIo) {
        s.f(&mut self.a);
        s.f(&mut self.b);
        s.f(&mut self.dp);
        s.f(&mut self.cc);
        s.f(&mut self.x);
        s.f(&mut self.y);
        s.f(&mut self.u);
        s.f(&mut self.s);
        s.f(&mut self.pc);
        s.f(&mut self.cycles);
        s.f(&mut self.cwai);
        s.f(&mut self.sync);
        s.f(&mut self.nmi_armed);
        s.f(&mut self.nmi_pending);
        s.f(&mut self.nmi_prev);
        s.f(&mut self.reset_pending);
    }

    /// The RESET sequence: masks FIRQ and IRQ, clears DP and disarms NMI. PC is
    /// loaded from the reset vector when the processor next runs (the memory map
    /// may not be in place while the machine is being reset).
    pub fn reset(&mut self) {
        self.reset_pending = true;
        self.dp = 0;
        self.cc |= CC_I | CC_F;
        self.cwai = false;
        self.sync = false;
        self.nmi_armed = false;
        self.nmi_pending = false;
        self.nmi_prev = false;
    }

    // ---------------------------------------------------------------- registers
    #[inline]
    pub fn d(&self) -> u16 {
        u16::from_be_bytes([self.a, self.b])
    }
    #[inline]
    pub fn set_d(&mut self, v: u16) {
        [self.a, self.b] = v.to_be_bytes();
    }
    /// Waiting for an interrupt (CWAI or SYNC).
    pub fn waiting(&self) -> bool {
        self.cwai || self.sync
    }

    /// A register by its TFR/EXG code, widened to 16 bits.
    fn reg_get(&self, code: u8) -> u16 {
        match code {
            0 => self.d(),
            1 => self.x,
            2 => self.y,
            3 => self.u,
            4 => self.s,
            5 => self.pc,
            8 => 0xFF00 | self.a as u16,
            9 => 0xFF00 | self.b as u16,
            10 => u16::from_be_bytes([self.cc, self.cc]),
            11 => u16::from_be_bytes([self.dp, self.dp]),
            _ => 0xFFFF,
        }
    }

    fn reg_set(&mut self, code: u8, v: u16) {
        match code {
            0 => self.set_d(v),
            1 => self.x = v,
            2 => self.y = v,
            3 => self.u = v,
            4 => {
                self.s = v;
                self.nmi_armed = true;
            }
            5 => self.pc = v,
            8 => self.a = v as u8,
            9 => self.b = v as u8,
            10 => self.cc = v as u8,
            11 => self.dp = v as u8,
            _ => {}
        }
    }

    // ---------------------------------------------------------------- bus helpers
    #[inline]
    fn rd<B: M6809Bus>(&mut self, bus: &mut B, a: u16) -> u8 {
        bus.read(a)
    }
    #[inline]
    fn wr<B: M6809Bus>(&mut self, bus: &mut B, a: u16, v: u8) {
        bus.write(a, v)
    }
    fn rd16<B: M6809Bus>(&mut self, bus: &mut B, a: u16) -> u16 {
        let hi = bus.read(a);
        let lo = bus.read(a.wrapping_add(1));
        u16::from_be_bytes([hi, lo])
    }
    fn wr16<B: M6809Bus>(&mut self, bus: &mut B, a: u16, v: u16) {
        let [hi, lo] = v.to_be_bytes();
        bus.write(a, hi);
        bus.write(a.wrapping_add(1), lo);
    }
    #[inline]
    fn imm8<B: M6809Bus>(&mut self, bus: &mut B) -> u8 {
        let v = bus.read(self.pc);
        self.pc = self.pc.wrapping_add(1);
        v
    }
    fn imm16<B: M6809Bus>(&mut self, bus: &mut B) -> u16 {
        let v = self.rd16(bus, self.pc);
        self.pc = self.pc.wrapping_add(2);
        v
    }

    fn push_s8<B: M6809Bus>(&mut self, bus: &mut B, v: u8) {
        self.s = self.s.wrapping_sub(1);
        bus.write(self.s, v);
    }
    fn push_s16<B: M6809Bus>(&mut self, bus: &mut B, v: u16) {
        let [hi, lo] = v.to_be_bytes();
        self.push_s8(bus, lo);
        self.push_s8(bus, hi);
    }
    fn pull_s8<B: M6809Bus>(&mut self, bus: &mut B) -> u8 {
        let v = bus.read(self.s);
        self.s = self.s.wrapping_add(1);
        v
    }
    fn pull_s16<B: M6809Bus>(&mut self, bus: &mut B) -> u16 {
        let hi = self.pull_s8(bus);
        let lo = self.pull_s8(bus);
        u16::from_be_bytes([hi, lo])
    }

    /// PSHS/PSHU (`user`: onto U, with S as the "other" stack register).
    fn push_regs<B: M6809Bus>(&mut self, bus: &mut B, mask: u8, user: bool) {
        let mut sp = if user { self.u } else { self.s };
        let mut put = |bus: &mut B, v: u8| {
            sp = sp.wrapping_sub(1);
            bus.write(sp, v);
        };
        let mut n = 0;
        if mask & 0x80 != 0 {
            put(bus, self.pc as u8);
            put(bus, (self.pc >> 8) as u8);
            n += 2;
        }
        if mask & 0x40 != 0 {
            let o = if user { self.s } else { self.u };
            put(bus, o as u8);
            put(bus, (o >> 8) as u8);
            n += 2;
        }
        if mask & 0x20 != 0 {
            put(bus, self.y as u8);
            put(bus, (self.y >> 8) as u8);
            n += 2;
        }
        if mask & 0x10 != 0 {
            put(bus, self.x as u8);
            put(bus, (self.x >> 8) as u8);
            n += 2;
        }
        if mask & 0x08 != 0 {
            put(bus, self.dp);
            n += 1;
        }
        if mask & 0x04 != 0 {
            put(bus, self.b);
            n += 1;
        }
        if mask & 0x02 != 0 {
            put(bus, self.a);
            n += 1;
        }
        if mask & 0x01 != 0 {
            put(bus, self.cc);
            n += 1;
        }
        if user {
            self.u = sp;
        } else {
            self.s = sp;
        }
        self.cycles += n;
    }

    /// PULS/PULU.
    fn pull_regs<B: M6809Bus>(&mut self, bus: &mut B, mask: u8, user: bool) {
        let mut sp = if user { self.u } else { self.s };
        let mut get = |bus: &mut B| {
            let v = bus.read(sp);
            sp = sp.wrapping_add(1);
            v
        };
        let mut n = 0;
        if mask & 0x01 != 0 {
            self.cc = get(bus);
            n += 1;
        }
        if mask & 0x02 != 0 {
            self.a = get(bus);
            n += 1;
        }
        if mask & 0x04 != 0 {
            self.b = get(bus);
            n += 1;
        }
        if mask & 0x08 != 0 {
            self.dp = get(bus);
            n += 1;
        }
        if mask & 0x10 != 0 {
            self.x = u16::from_be_bytes([get(bus), get(bus)]);
            n += 2;
        }
        if mask & 0x20 != 0 {
            self.y = u16::from_be_bytes([get(bus), get(bus)]);
            n += 2;
        }
        let mut other = None;
        if mask & 0x40 != 0 {
            other = Some(u16::from_be_bytes([get(bus), get(bus)]));
            n += 2;
        }
        if mask & 0x80 != 0 {
            self.pc = u16::from_be_bytes([get(bus), get(bus)]);
            n += 2;
        }
        if user {
            self.u = sp;
            if let Some(o) = other {
                self.s = o;
                self.nmi_armed = true;
            }
        } else {
            self.s = sp;
            if let Some(o) = other {
                self.u = o;
            }
        }
        self.cycles += n;
    }

    /// Stack the whole machine state (E set), as IRQ, NMI, SWI and CWAI do.
    fn push_all<B: M6809Bus>(&mut self, bus: &mut B) {
        self.cc |= CC_E;
        let pc = self.pc;
        self.push_s16(bus, pc);
        let u = self.u;
        self.push_s16(bus, u);
        let y = self.y;
        self.push_s16(bus, y);
        let x = self.x;
        self.push_s16(bus, x);
        let (dp, b, a, cc) = (self.dp, self.b, self.a, self.cc);
        self.push_s8(bus, dp);
        self.push_s8(bus, b);
        self.push_s8(bus, a);
        self.push_s8(bus, cc);
    }

    // ---------------------------------------------------------------- addressing

    #[inline]
    fn ea_dir<B: M6809Bus>(&mut self, bus: &mut B) -> u16 {
        u16::from_be_bytes([self.dp, self.imm8(bus)])
    }

    /// Indexed addressing: decode the postbyte, apply auto-increment/decrement and
    /// add the mode's extra cycles.
    fn ea_idx<B: M6809Bus>(&mut self, bus: &mut B) -> u16 {
        let pb = self.imm8(bus);
        let rsel = (pb >> 5) & 3;
        let r = match rsel {
            0 => self.x,
            1 => self.y,
            2 => self.u,
            _ => self.s,
        };
        if pb & 0x80 == 0 {
            // 5-bit signed offset
            let off = ((pb << 3) as i8 >> 3) as i16 as u16;
            self.cycles += 1;
            return r.wrapping_add(off);
        }
        let mut set = None;
        let (mut ea, extra) = match pb & 0x0F {
            0x0 => {
                set = Some(r.wrapping_add(1));
                (r, 2)
            }
            0x1 => {
                set = Some(r.wrapping_add(2));
                (r, 3)
            }
            0x2 => {
                let n = r.wrapping_sub(1);
                set = Some(n);
                (n, 2)
            }
            0x3 => {
                let n = r.wrapping_sub(2);
                set = Some(n);
                (n, 3)
            }
            0x4 => (r, 0),
            0x5 => (r.wrapping_add(self.b as i8 as i16 as u16), 1),
            0x6 | 0x7 => (r.wrapping_add(self.a as i8 as i16 as u16), 1),
            0x8 => {
                let o = self.imm8(bus) as i8 as i16 as u16;
                (r.wrapping_add(o), 1)
            }
            0x9 => {
                let o = self.imm16(bus);
                (r.wrapping_add(o), 4)
            }
            0xB | 0xA => (r.wrapping_add(self.d()), 4),
            0xC => {
                let o = self.imm8(bus) as i8 as i16 as u16;
                (self.pc.wrapping_add(o), 1)
            }
            0xD => {
                let o = self.imm16(bus);
                (self.pc.wrapping_add(o), 5)
            }
            0xE => (0xFFFF, 4),
            _ => (self.imm16(bus), 2),
        };
        if let Some(n) = set {
            match rsel {
                0 => self.x = n,
                1 => self.y = n,
                2 => self.u = n,
                _ => self.s = n,
            }
        }
        self.cycles += extra;
        if pb & 0x10 != 0 {
            ea = self.rd16(bus, ea);
            self.cycles += 3;
        }
        ea
    }

    /// Effective address for mode 1 (direct), 2 (indexed) or 3 (extended).
    #[inline]
    fn ea<B: M6809Bus>(&mut self, bus: &mut B, mode: u8) -> u16 {
        match mode {
            1 => self.ea_dir(bus),
            2 => self.ea_idx(bus),
            _ => self.imm16(bus),
        }
    }

    /// 8-bit operand for mode 0 (immediate) .. 3.
    #[inline]
    fn op8<B: M6809Bus>(&mut self, bus: &mut B, mode: u8) -> u8 {
        if mode == 0 {
            self.imm8(bus)
        } else {
            let a = self.ea(bus, mode);
            self.rd(bus, a)
        }
    }

    #[inline]
    fn op16<B: M6809Bus>(&mut self, bus: &mut B, mode: u8) -> u16 {
        if mode == 0 {
            self.imm16(bus)
        } else {
            let a = self.ea(bus, mode);
            self.rd16(bus, a)
        }
    }

    // ---------------------------------------------------------------- flags / ALU
    #[inline]
    fn nz8(&mut self, r: u8) {
        self.cc &= !(CC_N | CC_Z);
        if r & 0x80 != 0 {
            self.cc |= CC_N;
        }
        if r == 0 {
            self.cc |= CC_Z;
        }
    }
    #[inline]
    fn nz16(&mut self, r: u16) {
        self.cc &= !(CC_N | CC_Z);
        if r & 0x8000 != 0 {
            self.cc |= CC_N;
        }
        if r == 0 {
            self.cc |= CC_Z;
        }
    }
    /// N and Z from the value, V cleared (loads, stores, logic).
    #[inline]
    fn nz8v(&mut self, r: u8) {
        self.nz8(r);
        self.cc &= !CC_V;
    }
    #[inline]
    fn nz16v(&mut self, r: u16) {
        self.nz16(r);
        self.cc &= !CC_V;
    }

    fn add8(&mut self, a: u8, b: u8, c: u8) -> u8 {
        let t = a as u16 + b as u16 + c as u16;
        let r = t as u8;
        self.cc &= !(CC_H | CC_N | CC_Z | CC_V | CC_C);
        if (a ^ b ^ r) & 0x10 != 0 {
            self.cc |= CC_H;
        }
        if !(a ^ b) & (a ^ r) & 0x80 != 0 {
            self.cc |= CC_V;
        }
        if t & 0x100 != 0 {
            self.cc |= CC_C;
        }
        self.nz8(r);
        r
    }

    fn sub8(&mut self, a: u8, b: u8, c: u8) -> u8 {
        let t = (a as u16).wrapping_sub(b as u16).wrapping_sub(c as u16);
        let r = t as u8;
        self.cc &= !(CC_N | CC_Z | CC_V | CC_C);
        if (a ^ b) & (a ^ r) & 0x80 != 0 {
            self.cc |= CC_V;
        }
        if t & 0x100 != 0 {
            self.cc |= CC_C;
        }
        self.nz8(r);
        r
    }

    fn add16(&mut self, a: u16, b: u16) -> u16 {
        let t = a as u32 + b as u32;
        let r = t as u16;
        self.cc &= !(CC_N | CC_Z | CC_V | CC_C);
        if !(a ^ b) & (a ^ r) & 0x8000 != 0 {
            self.cc |= CC_V;
        }
        if t & 0x10000 != 0 {
            self.cc |= CC_C;
        }
        self.nz16(r);
        r
    }

    fn sub16(&mut self, a: u16, b: u16) -> u16 {
        let t = (a as u32).wrapping_sub(b as u32);
        let r = t as u16;
        self.cc &= !(CC_N | CC_Z | CC_V | CC_C);
        if (a ^ b) & (a ^ r) & 0x8000 != 0 {
            self.cc |= CC_V;
        }
        if t & 0x10000 != 0 {
            self.cc |= CC_C;
        }
        self.nz16(r);
        r
    }

    /// The accumulator operations of the 8x-Fx rows (low nibble `n`). Returns
    /// the result, or None for CMP and BIT, which only set flags.
    fn alu8(&mut self, n: u8, r: u8, m: u8) -> Option<u8> {
        let c = self.cc & CC_C;
        Some(match n {
            0x0 => self.sub8(r, m, 0),
            0x1 => {
                self.sub8(r, m, 0);
                return None;
            }
            0x2 => self.sub8(r, m, c),
            0x4 => {
                let v = r & m;
                self.nz8v(v);
                v
            }
            0x5 => {
                self.nz8v(r & m);
                return None;
            }
            0x8 => {
                let v = r ^ m;
                self.nz8v(v);
                v
            }
            0x9 => self.add8(r, m, c),
            0xA => {
                let v = r | m;
                self.nz8v(v);
                v
            }
            0xB => self.add8(r, m, 0),
            _ => unreachable!(),
        })
    }

    /// The read-modify-write operations of rows 0x, 4x-7x (low nibble `n`).
    /// Returns the value to write back (None for TST).
    fn rmw(&mut self, n: u8, v: u8) -> Option<u8> {
        let c = self.cc & CC_C;
        let r = match n {
            0x0 | 0x1 => self.sub8(0, v, 0),
            // undocumented: NEG with C clear, COM with C set
            0x2 => {
                if c != 0 {
                    self.com(v)
                } else {
                    self.sub8(0, v, 0)
                }
            }
            0x3 => self.com(v),
            0x4 | 0x5 => {
                let r = v >> 1;
                self.cc = (self.cc & !(CC_N | CC_Z | CC_C)) | (v & 1);
                self.nz8(r);
                r
            }
            0x6 => {
                let r = (v >> 1) | (c << 7);
                self.cc = (self.cc & !CC_C) | (v & 1);
                self.nz8(r);
                r
            }
            0x7 => {
                let r = (v >> 1) | (v & 0x80);
                self.cc = (self.cc & !CC_C) | (v & 1);
                self.nz8(r);
                r
            }
            0x8 => {
                let r = v << 1;
                self.cc &= !(CC_V | CC_C);
                self.cc |= v >> 7;
                if (v ^ r) & 0x80 != 0 {
                    self.cc |= CC_V;
                }
                self.nz8(r);
                r
            }
            0x9 => {
                let r = (v << 1) | c;
                self.cc &= !(CC_V | CC_C);
                self.cc |= v >> 7;
                if (v ^ r) & 0x80 != 0 {
                    self.cc |= CC_V;
                }
                self.nz8(r);
                r
            }
            0xA | 0xB => {
                let r = v.wrapping_sub(1);
                self.cc &= !CC_V;
                if v == 0x80 {
                    self.cc |= CC_V;
                }
                self.nz8(r);
                r
            }
            0xC => {
                let r = v.wrapping_add(1);
                self.cc &= !CC_V;
                if v == 0x7F {
                    self.cc |= CC_V;
                }
                self.nz8(r);
                r
            }
            0xD => {
                self.nz8v(v);
                return None;
            }
            // 0xE: JMP (handled by the caller); 0xF: CLR
            _ => {
                self.cc = (self.cc & !(CC_N | CC_V | CC_C)) | CC_Z;
                0
            }
        };
        Some(r)
    }

    fn com(&mut self, v: u8) -> u8 {
        let r = !v;
        self.nz8v(r);
        self.cc |= CC_C;
        r
    }

    /// Branch condition of opcode 2x / 10 2x (low nibble).
    fn cond(&self, n: u8) -> bool {
        let cc = self.cc;
        let c = cc & CC_C != 0;
        let v = cc & CC_V != 0;
        let z = cc & CC_Z != 0;
        let nf = cc & CC_N != 0;
        match n {
            0x0 => true,
            0x1 => false,
            0x2 => !(c || z),
            0x3 => c || z,
            0x4 => !c,
            0x5 => c,
            0x6 => !z,
            0x7 => z,
            0x8 => !v,
            0x9 => v,
            0xA => !nf,
            0xB => nf,
            0xC => nf == v,
            0xD => nf != v,
            0xE => !z && nf == v,
            _ => z || nf != v,
        }
    }

    // ---------------------------------------------------------------- execution

    /// Run until the bus limit is reached.
    pub fn run<B: M6809Bus>(&mut self, bus: &mut B) {
        loop {
            let limit = bus.limit();
            if self.cycles >= limit {
                break;
            }
            if self.reset_pending {
                self.reset_pending = false;
                self.pc = self.rd16(bus, VEC_RESET);
                self.cycles += 7;
                continue;
            }
            match self.check_interrupts(bus) {
                Pre::Execute => {}
                Pre::Interrupted => continue,
                Pre::Wait => {
                    // halted, or waiting in CWAI/SYNC: nothing happens until a
                    // line changes, which only an event between slices can do
                    self.cycles = limit;
                    continue;
                }
            }
            bus.sync(self.cycles);
            self.step(bus);
            self.cycles += bus.take_wait() as u64;
        }
    }

    /// Before an instruction: latch NMI edges and take a pending interrupt.
    pub fn check_interrupts<B: M6809Bus>(&mut self, bus: &mut B) -> Pre {
        let nmi = bus.nmi_line();
        if nmi && !self.nmi_prev && self.nmi_armed {
            self.nmi_pending = true;
        }
        self.nmi_prev = nmi;
        if bus.halt_line() {
            return Pre::Wait;
        }
        if self.nmi_pending {
            self.nmi_pending = false;
            self.interrupt(bus, VEC_NMI, CC_I | CC_F, true);
            return Pre::Interrupted;
        }
        let firq = bus.firq_line();
        if firq && self.cc & CC_F == 0 {
            self.interrupt(bus, VEC_FIRQ, CC_I | CC_F, false);
            return Pre::Interrupted;
        }
        let irq = bus.irq_line();
        if irq && self.cc & CC_I == 0 {
            self.interrupt(bus, VEC_IRQ, CC_I, true);
            return Pre::Interrupted;
        }
        if self.sync {
            // a masked interrupt ends SYNC too: execution goes on after it
            if irq || firq || nmi {
                self.sync = false;
            } else {
                return Pre::Wait;
            }
        }
        if self.cwai { Pre::Wait } else { Pre::Execute }
    }

    fn interrupt<B: M6809Bus>(&mut self, bus: &mut B, vector: u16, mask: u8, entire: bool) {
        self.sync = false;
        if self.cwai {
            // CWAI stacked everything already: only the vector fetch is left
            self.cwai = false;
            self.cycles += 3;
        } else if entire {
            self.push_all(bus);
            self.cycles += 19;
        } else {
            self.cc &= !CC_E;
            let pc = self.pc;
            self.push_s16(bus, pc);
            let cc = self.cc;
            self.push_s8(bus, cc);
            self.cycles += 10;
        }
        self.cc |= mask;
        self.pc = self.rd16(bus, vector);
    }

    /// Execute one instruction.
    pub fn step<B: M6809Bus>(&mut self, bus: &mut B) {
        let op = bus.fetch(self.pc);
        self.pc = self.pc.wrapping_add(1);
        match op {
            0x10 | 0x11 => {
                // further prefixes are ignored
                let mut op2 = self.imm8(bus);
                while op2 == 0x10 || op2 == 0x11 {
                    self.cycles += 1;
                    op2 = self.imm8(bus);
                }
                self.exec_page23(op == 0x11, op2, bus);
            }
            _ => {
                self.cycles += CYCLES[op as usize] as u64;
                self.exec(op, bus);
            }
        }
    }

    fn exec<B: M6809Bus>(&mut self, op: u8, bus: &mut B) {
        let lo = op & 0x0F;
        match op {
            // ---------------------------------------------- read-modify-write
            0x00..=0x0F | 0x60..=0x7F => {
                let mode = match op >> 4 {
                    0 => 1,
                    6 => 2,
                    _ => 3,
                };
                let ea = self.ea(bus, mode);
                if lo == 0xE {
                    self.pc = ea;
                    return;
                }
                let v = self.rd(bus, ea);
                if let Some(r) = self.rmw(lo, v) {
                    self.wr(bus, ea, r);
                }
            }
            0x40..=0x4F => {
                let a = self.a;
                if let Some(r) = self.rmw(if lo == 0xE { 0xF } else { lo }, a) {
                    self.a = r;
                }
            }
            0x50..=0x5F => {
                let b = self.b;
                if let Some(r) = self.rmw(if lo == 0xE { 0xF } else { lo }, b) {
                    self.b = r;
                }
            }

            // ---------------------------------------------- row 1x
            0x12 => {}
            0x13 => self.sync = true,
            0x14 | 0x15 | 0x18 | 0x1B => {}
            0x16 => {
                let o = self.imm16(bus);
                self.pc = self.pc.wrapping_add(o);
            }
            0x17 => {
                let o = self.imm16(bus);
                let pc = self.pc;
                self.push_s16(bus, pc);
                self.pc = pc.wrapping_add(o);
            }
            0x19 => self.daa(),
            0x1A => {
                let m = self.imm8(bus);
                self.cc |= m;
            }
            0x1C => {
                let m = self.imm8(bus);
                self.cc &= m;
            }
            0x1D => {
                self.a = if self.b & 0x80 != 0 { 0xFF } else { 0 };
                let d = self.d();
                self.nz16(d);
            }
            0x1E => {
                let pb = self.imm8(bus);
                let (r1, r2) = (pb >> 4, pb & 0x0F);
                let v1 = self.reg_get(r1);
                let v2 = self.reg_get(r2);
                self.reg_set(r1, v2);
                self.reg_set(r2, v1);
            }
            0x1F => {
                let pb = self.imm8(bus);
                let v = self.reg_get(pb >> 4);
                self.reg_set(pb & 0x0F, v);
            }

            // ---------------------------------------------- short branches
            0x20..=0x2F => {
                let o = self.imm8(bus) as i8 as i16 as u16;
                if self.cond(lo) {
                    self.pc = self.pc.wrapping_add(o);
                }
            }

            // ---------------------------------------------- row 3x
            0x30 => {
                self.x = self.ea_idx(bus);
                self.cc = (self.cc & !CC_Z) | if self.x == 0 { CC_Z } else { 0 };
            }
            0x31 => {
                self.y = self.ea_idx(bus);
                self.cc = (self.cc & !CC_Z) | if self.y == 0 { CC_Z } else { 0 };
            }
            0x32 => {
                self.s = self.ea_idx(bus);
                self.nmi_armed = true;
            }
            0x33 => self.u = self.ea_idx(bus),
            0x34 => {
                let m = self.imm8(bus);
                self.push_regs(bus, m, false);
            }
            0x35 => {
                let m = self.imm8(bus);
                self.pull_regs(bus, m, false);
            }
            0x36 => {
                let m = self.imm8(bus);
                self.push_regs(bus, m, true);
            }
            0x37 => {
                let m = self.imm8(bus);
                self.pull_regs(bus, m, true);
            }
            0x38 | 0x3E => {}
            0x39 => self.pc = self.pull_s16(bus),
            0x3A => self.x = self.x.wrapping_add(self.b as u16),
            0x3B => {
                self.cc = self.pull_s8(bus);
                if self.cc & CC_E != 0 {
                    self.a = self.pull_s8(bus);
                    self.b = self.pull_s8(bus);
                    self.dp = self.pull_s8(bus);
                    self.x = self.pull_s16(bus);
                    self.y = self.pull_s16(bus);
                    self.u = self.pull_s16(bus);
                    self.cycles += 9;
                }
                self.pc = self.pull_s16(bus);
            }
            0x3C => {
                let m = self.imm8(bus);
                self.cc &= m;
                self.push_all(bus);
                self.cwai = true;
            }
            0x3D => {
                let d = self.a as u16 * self.b as u16;
                self.set_d(d);
                self.cc &= !(CC_Z | CC_C);
                if d == 0 {
                    self.cc |= CC_Z;
                }
                if d & 0x80 != 0 {
                    self.cc |= CC_C;
                }
            }
            0x3F => self.swi(bus, VEC_SWI, CC_I | CC_F),

            // ---------------------------------------------- accumulator rows
            0x80..=0xFF => {
                let mode = (op >> 4) & 3;
                let is_b = op >= 0xC0;
                match lo {
                    0x0 | 0x1 | 0x2 | 0x4 | 0x5 | 0x8 | 0x9 | 0xA | 0xB => {
                        let m = self.op8(bus, mode);
                        let r = if is_b { self.b } else { self.a };
                        if let Some(v) = self.alu8(lo, r, m) {
                            if is_b {
                                self.b = v;
                            } else {
                                self.a = v;
                            }
                        }
                    }
                    0x3 => {
                        let m = self.op16(bus, mode);
                        let d = self.d();
                        let r = if is_b { self.add16(d, m) } else { self.sub16(d, m) };
                        self.set_d(r);
                    }
                    0x6 => {
                        let m = self.op8(bus, mode);
                        self.nz8v(m);
                        if is_b {
                            self.b = m;
                        } else {
                            self.a = m;
                        }
                    }
                    0x7 => {
                        let v = if is_b { self.b } else { self.a };
                        self.nz8v(v);
                        if mode == 0 {
                            // undocumented store-immediate: writes over the operand
                            let a = self.pc;
                            self.pc = self.pc.wrapping_add(1);
                            self.wr(bus, a, v);
                        } else {
                            let a = self.ea(bus, mode);
                            self.wr(bus, a, v);
                        }
                    }
                    0xC => {
                        let m = self.op16(bus, mode);
                        if is_b {
                            self.nz16v(m);
                            self.set_d(m);
                        } else {
                            let x = self.x;
                            self.sub16(x, m);
                        }
                    }
                    0xD => {
                        if is_b {
                            let d = self.d();
                            self.nz16v(d);
                            self.st16(bus, mode, d);
                        } else if mode == 0 {
                            let o = self.imm8(bus) as i8 as i16 as u16;
                            let pc = self.pc;
                            self.push_s16(bus, pc);
                            self.pc = pc.wrapping_add(o);
                        } else {
                            let a = self.ea(bus, mode);
                            let pc = self.pc;
                            self.push_s16(bus, pc);
                            self.pc = a;
                        }
                    }
                    0xE => {
                        let m = self.op16(bus, mode);
                        self.nz16v(m);
                        if is_b {
                            self.u = m;
                        } else {
                            self.x = m;
                        }
                    }
                    _ => {
                        let v = if is_b { self.u } else { self.x };
                        self.nz16v(v);
                        self.st16(bus, mode, v);
                    }
                }
            }
            // 0x10/0x11 never get here
            _ => {}
        }
    }

    /// A 16-bit store in mode 1..3 (mode 0, the undocumented immediate form,
    /// writes over the operand bytes).
    fn st16<B: M6809Bus>(&mut self, bus: &mut B, mode: u8, v: u16) {
        let a = if mode == 0 {
            let a = self.pc;
            self.pc = self.pc.wrapping_add(2);
            a
        } else {
            self.ea(bus, mode)
        };
        self.wr16(bus, a, v);
    }

    fn swi<B: M6809Bus>(&mut self, bus: &mut B, vector: u16, mask: u8) {
        self.push_all(bus);
        self.cc |= mask;
        self.pc = self.rd16(bus, vector);
    }

    fn daa(&mut self) {
        let a = self.a;
        let (msn, lsn) = (a & 0xF0, a & 0x0F);
        let mut cf: u16 = 0;
        if lsn > 9 || self.cc & CC_H != 0 {
            cf |= 0x06;
        }
        if (msn > 0x80 && lsn > 9) || msn > 0x90 || self.cc & CC_C != 0 {
            cf |= 0x60;
        }
        let t = a as u16 + cf;
        self.a = t as u8;
        self.nz8v(self.a);
        if t & 0x100 != 0 {
            self.cc |= CC_C;
        }
    }

    /// Opcodes after a 10 (`page3` false) or 11 prefix.
    fn exec_page23<B: M6809Bus>(&mut self, page3: bool, op: u8, bus: &mut B) {
        let lo = op & 0x0F;
        let mode = (op >> 4) & 3;
        let cyc = CYCLES[op as usize] as u64 + 1;
        match (page3, op) {
            (false, 0x20..=0x2F) => {
                let o = self.imm16(bus);
                self.cycles += 5;
                if self.cond(lo) {
                    self.pc = self.pc.wrapping_add(o);
                    if lo != 0 {
                        self.cycles += 1;
                    }
                }
            }
            (false, 0x3F) => {
                self.cycles += 20;
                self.swi(bus, VEC_SWI2, 0);
            }
            (true, 0x3F) => {
                self.cycles += 20;
                self.swi(bus, VEC_SWI3, 0);
            }
            // CMPD / CMPU
            (_, 0x83 | 0x93 | 0xA3 | 0xB3) => {
                self.cycles += cyc;
                let m = self.op16(bus, mode);
                let r = if page3 { self.u } else { self.d() };
                self.sub16(r, m);
            }
            // CMPY / CMPS
            (_, 0x8C | 0x9C | 0xAC | 0xBC) => {
                self.cycles += cyc;
                let m = self.op16(bus, mode);
                let r = if page3 { self.s } else { self.y };
                self.sub16(r, m);
            }
            (false, 0x8E | 0x9E | 0xAE | 0xBE) => {
                self.cycles += cyc;
                self.y = self.op16(bus, mode);
                let y = self.y;
                self.nz16v(y);
            }
            (false, 0x9F | 0xAF | 0xBF) => {
                self.cycles += cyc;
                let y = self.y;
                self.nz16v(y);
                self.st16(bus, mode, y);
            }
            (false, 0xCE | 0xDE | 0xEE | 0xFE) => {
                self.cycles += cyc;
                self.s = self.op16(bus, mode);
                self.nmi_armed = true;
                let s = self.s;
                self.nz16v(s);
            }
            (false, 0xDF | 0xEF | 0xFF) => {
                self.cycles += cyc;
                let s = self.s;
                self.nz16v(s);
                self.st16(bus, mode, s);
            }
            // anything else runs as the page-0 opcode
            _ => {
                self.cycles += cyc;
                self.exec(op, bus);
            }
        }
    }
}

#[cfg(test)]
mod tests;

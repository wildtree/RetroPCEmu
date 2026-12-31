//! Intel 8086 / NEC V30 interpreter core, generic over the bus.
//!
//! The whole 8086 instruction set, the 80186 additions the V30 also has (PUSHA /
//! POPA, BOUND, PUSH and IMUL with immediates, INS / OUTS, shifts by an immediate,
//! ENTER / LEAVE) and the V30's own: the 0Fh page (TEST1 / CLR1 / SET1 / NOT1,
//! ADD4S / SUB4S / CMP4S, ROL4 / ROR4, INS / EXT bit fields) and the REPC / REPNC
//! prefixes (65h / 64h). As on the V30, AAM / AAD ignore their operand (always
//! base 10), shift counts are not masked and PUSH SP pushes the decremented SP.
//! With [`Model::I8086`] instead, 60h-6Fh are the 8086's mirrors of the
//! conditional jumps, 0Fh is POP CS, C0h / C1h / C8h / C9h mirror C2h / C3h / CAh /
//! CBh, and AAM / AAD take their operand.
//!
//! A REP-prefixed string instruction runs one element per step and steps back to
//! its first prefix while CX is not 0, so interrupts and the scheduler can come in
//! between elements as on the chip. The x87 escapes (D8h-DFh) go to an 8087 when there
//! is one ([`X86::ndp`]), else they only decode their operand. Cycle counts are the V30's, rounded (memory operands as one figure).

use crate::fpu::i8087::I8087;

pub trait X86Bus {
    /// 20-bit physical address.
    fn read(&mut self, addr: u32) -> u8;
    fn write(&mut self, addr: u32, v: u8);
    fn io_read(&mut self, port: u16, cycles: u64) -> u8;
    fn io_write(&mut self, port: u16, v: u8, cycles: u64);
    /// Interrupt acknowledge: the vector number on the data bus.
    fn int_ack(&mut self, cycles: u64) -> u8;
    /// INTR (level).
    fn intr_line(&self) -> bool;
    /// NMI (taken on its rising edge).
    fn nmi_line(&self) -> bool;
    /// Stop executing once `cycles >= limit()`; re-read every instruction.
    fn limit(&self) -> u64;
    /// Extra wait states accumulated by bus accesses since the last call.
    fn take_wait(&mut self) -> u32 {
        0
    }
    /// The cycle counter at the start of an instruction.
    #[inline]
    fn sync(&mut self, _cycles: u64) {}
    /// The 8087's INT line has changed.
    fn fpu_int(&mut self, _on: bool) {}
}

pub const CF: u16 = 0x0001;
pub const PF: u16 = 0x0004;
pub const AF: u16 = 0x0010;
pub const ZF: u16 = 0x0040;
pub const SF: u16 = 0x0080;
pub const TF: u16 = 0x0100;
pub const IF: u16 = 0x0200;
pub const DF: u16 = 0x0400;
pub const OF: u16 = 0x0800;
const FLAG_MASK: u16 = 0x0FD5;
/// Bits 12-15 read as 1 (on the V30 bit 15 is MD, 1 in native mode).
const FLAG_ONES: u16 = 0xF002;

pub const AX: usize = 0;
pub const CX: usize = 1;
pub const DX: usize = 2;
pub const BX: usize = 3;
pub const SP: usize = 4;
pub const BP: usize = 5;
pub const SI: usize = 6;
pub const DI: usize = 7;

pub const ES: usize = 0;
pub const CS: usize = 1;
pub const SS: usize = 2;
pub const DS: usize = 3;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Model {
    I8086,
    #[default]
    V30,
}

#[inline]
pub fn linear(seg: u16, off: u16) -> u32 {
    (((seg as u32) << 4) + off as u32) & 0xF_FFFF
}

#[derive(Clone, Default)]
pub struct X86 {
    /// AX, CX, DX, BX, SP, BP, SI, DI
    pub r: [u16; 8],
    /// ES, CS, SS, DS
    pub s: [u16; 4],
    pub ip: u16,
    pub flags: u16,
    pub cycles: u64,
    pub halted: bool,
    pub model: Model,
    /// The 8087, if there is one.
    pub ndp: Option<Box<I8087>>,
    nmi_prev: bool,
    nmi_pending: bool,
    /// The previous instruction holds off interrupts for one instruction (MOV SS,
    /// POP SS, STI).
    inhibit: bool,
    // decode state of the current instruction
    seg: Option<usize>,
    rep: u8,
    start_ip: u16,
    modrm: u8,
    ea_seg: usize,
    ea_off: u16,
}

impl X86 {
    pub fn new(model: Model) -> X86 {
        let mut c = X86 { model, ..Default::default() };
        c.reset();
        c
    }

    /// RESET: CS = FFFFh, IP = 0, flags and the other segments clear.
    pub fn reset(&mut self) {
        self.s = [0, 0xFFFF, 0, 0];
        self.ip = 0;
        self.flags = FLAG_ONES;
        self.halted = false;
        self.inhibit = false;
        self.nmi_pending = false;
        self.nmi_prev = false;
    }

    pub fn state(&mut self, s: &mut emu_core::StateIo) {
        s.slice(&mut self.r);
        s.slice(&mut self.s);
        s.f(&mut self.ip);
        s.f(&mut self.flags);
        s.f(&mut self.cycles);
        s.f(&mut self.halted);
        s.f(&mut self.nmi_prev);
        s.f(&mut self.nmi_pending);
        s.f(&mut self.inhibit);
        let mut ndp = self.ndp.is_some();
        s.f(&mut ndp);
        if ndp != self.ndp.is_some() {
            // (a state of a machine with the other setting)
            self.ndp = ndp.then(Box::default);
        }
        if let Some(n) = &mut self.ndp {
            n.state(s);
        }
    }

    /// Physical address of CS:IP.
    pub fn pc(&self) -> u32 {
        linear(self.s[CS], self.ip)
    }

    /// The flags as PUSHF stores them.
    pub fn flags_word(&self) -> u16 {
        (self.flags & FLAG_MASK) | FLAG_ONES
    }

    #[inline]
    fn f(&self, m: u16) -> bool {
        self.flags & m != 0
    }
    #[inline]
    fn setf(&mut self, m: u16, on: bool) {
        if on {
            self.flags |= m
        } else {
            self.flags &= !m
        }
    }

    // ------------------------------------------------------------- registers

    #[inline]
    pub fn get8(&self, i: u8) -> u8 {
        let r = self.r[(i & 3) as usize];
        if i & 4 != 0 { (r >> 8) as u8 } else { r as u8 }
    }
    #[inline]
    pub fn set8(&mut self, i: u8, v: u8) {
        let r = &mut self.r[(i & 3) as usize];
        if i & 4 != 0 {
            *r = (*r & 0x00FF) | ((v as u16) << 8)
        } else {
            *r = (*r & 0xFF00) | v as u16
        }
    }

    // ------------------------------------------------------------- memory

    #[inline]
    fn rb<B: X86Bus>(&mut self, b: &mut B, seg: usize, off: u16) -> u8 {
        b.read(linear(self.s[seg], off))
    }
    #[inline]
    fn rw<B: X86Bus>(&mut self, b: &mut B, seg: usize, off: u16) -> u16 {
        let lo = self.rb(b, seg, off);
        let hi = self.rb(b, seg, off.wrapping_add(1));
        u16::from_le_bytes([lo, hi])
    }
    #[inline]
    fn wb<B: X86Bus>(&mut self, b: &mut B, seg: usize, off: u16, v: u8) {
        b.write(linear(self.s[seg], off), v)
    }
    #[inline]
    fn ww<B: X86Bus>(&mut self, b: &mut B, seg: usize, off: u16, v: u16) {
        self.wb(b, seg, off, v as u8);
        self.wb(b, seg, off.wrapping_add(1), (v >> 8) as u8);
    }
    #[inline]
    fn fetch8<B: X86Bus>(&mut self, b: &mut B) -> u8 {
        let v = b.read(linear(self.s[CS], self.ip));
        self.ip = self.ip.wrapping_add(1);
        v
    }
    #[inline]
    fn fetch16<B: X86Bus>(&mut self, b: &mut B) -> u16 {
        let lo = self.fetch8(b);
        let hi = self.fetch8(b);
        u16::from_le_bytes([lo, hi])
    }
    fn push<B: X86Bus>(&mut self, b: &mut B, v: u16) {
        self.r[SP] = self.r[SP].wrapping_sub(2);
        let sp = self.r[SP];
        self.ww(b, SS, sp, v);
    }
    fn pop<B: X86Bus>(&mut self, b: &mut B) -> u16 {
        let sp = self.r[SP];
        let v = self.rw(b, SS, sp);
        self.r[SP] = sp.wrapping_add(2);
        v
    }
    /// The data segment: DS or the override.
    #[inline]
    fn dseg(&self) -> usize {
        self.seg.unwrap_or(DS)
    }

    // ------------------------------------------------------------- ModR/M

    fn decode_modrm<B: X86Bus>(&mut self, b: &mut B) {
        let m = self.fetch8(b);
        self.modrm = m;
        if m >= 0xC0 {
            return;
        }
        let md = m >> 6;
        let rm = m & 7;
        let (base, ss) = match rm {
            0 => (self.r[BX].wrapping_add(self.r[SI]), false),
            1 => (self.r[BX].wrapping_add(self.r[DI]), false),
            2 => (self.r[BP].wrapping_add(self.r[SI]), true),
            3 => (self.r[BP].wrapping_add(self.r[DI]), true),
            4 => (self.r[SI], false),
            5 => (self.r[DI], false),
            6 => {
                if md == 0 {
                    (self.fetch16(b), false)
                } else {
                    (self.r[BP], true)
                }
            }
            _ => (self.r[BX], false),
        };
        let disp = match md {
            1 => self.fetch8(b) as i8 as u16,
            2 => self.fetch16(b),
            _ => 0,
        };
        self.ea_off = base.wrapping_add(disp);
        self.ea_seg = self.seg.unwrap_or(if ss { SS } else { DS });
    }
    #[inline]
    fn reg_field(&self) -> u8 {
        (self.modrm >> 3) & 7
    }
    #[inline]
    fn is_reg(&self) -> bool {
        self.modrm >= 0xC0
    }
    fn rm8<B: X86Bus>(&mut self, b: &mut B) -> u8 {
        if self.is_reg() { self.get8(self.modrm & 7) } else { self.rb(b, self.ea_seg, self.ea_off) }
    }
    fn set_rm8<B: X86Bus>(&mut self, b: &mut B, v: u8) {
        if self.is_reg() { self.set8(self.modrm & 7, v) } else { self.wb(b, self.ea_seg, self.ea_off, v) }
    }
    fn rm16<B: X86Bus>(&mut self, b: &mut B) -> u16 {
        if self.is_reg() { self.r[(self.modrm & 7) as usize] } else { self.rw(b, self.ea_seg, self.ea_off) }
    }
    fn set_rm16<B: X86Bus>(&mut self, b: &mut B, v: u16) {
        if self.is_reg() { self.r[(self.modrm & 7) as usize] = v } else { self.ww(b, self.ea_seg, self.ea_off, v) }
    }
    fn rmw<B: X86Bus>(&mut self, b: &mut B, w: bool) -> u32 {
        if w { self.rm16(b) as u32 } else { self.rm8(b) as u32 }
    }
    fn set_rmw<B: X86Bus>(&mut self, b: &mut B, w: bool, v: u32) {
        if w { self.set_rm16(b, v as u16) } else { self.set_rm8(b, v as u8) }
    }
    fn regw(&self, i: u8, w: bool) -> u32 {
        if w { self.r[i as usize] as u32 } else { self.get8(i) as u32 }
    }
    fn set_regw(&mut self, i: u8, w: bool, v: u32) {
        if w { self.r[i as usize] = v as u16 } else { self.set8(i, v as u8) }
    }
    /// Cycles for an r/m operand: `reg` when it is a register, `mem` otherwise.
    #[inline]
    fn rmc(&self, reg: u32, mem: u32) -> u32 {
        if self.is_reg() { reg } else { mem }
    }

    // ------------------------------------------------------------- ALU

    fn szp(&mut self, r: u32, w: bool) {
        let (mask, sign) = if w { (0xFFFF, 0x8000) } else { (0xFF, 0x80) };
        let r = r & mask;
        self.setf(ZF, r == 0);
        self.setf(SF, r & sign != 0);
        self.setf(PF, (r as u8).count_ones() & 1 == 0);
    }
    fn add(&mut self, a: u32, b: u32, c: u32, w: bool) -> u32 {
        let (mask, sign) = if w { (0xFFFF, 0x8000) } else { (0xFF, 0x80) };
        let r = a + b + c;
        self.setf(CF, r > mask);
        self.setf(OF, (r ^ a) & (r ^ b) & sign != 0);
        self.setf(AF, (a ^ b ^ r) & 0x10 != 0);
        self.szp(r, w);
        r & mask
    }
    fn sub(&mut self, a: u32, b: u32, c: u32, w: bool) -> u32 {
        let (mask, sign) = if w { (0xFFFF, 0x8000) } else { (0xFF, 0x80) };
        let r = a.wrapping_sub(b).wrapping_sub(c) & mask;
        self.setf(CF, a < b + c);
        self.setf(OF, (a ^ b) & (a ^ r) & sign != 0);
        self.setf(AF, (a ^ b ^ r) & 0x10 != 0);
        self.szp(r, w);
        r
    }
    fn logic(&mut self, r: u32, w: bool) -> u32 {
        self.flags &= !(CF | OF | AF);
        self.szp(r, w);
        r
    }
    /// ADD OR ADC SBB AND SUB XOR CMP
    fn alu(&mut self, op: u8, a: u32, b: u32, w: bool) -> u32 {
        let c = self.f(CF) as u32;
        match op & 7 {
            0 => self.add(a, b, 0, w),
            1 => self.logic(a | b, w),
            2 => self.add(a, b, c, w),
            3 => self.sub(a, b, c, w),
            4 => self.logic(a & b, w),
            5 | 7 => self.sub(a, b, 0, w),
            _ => self.logic(a ^ b, w),
        }
    }
    fn inc(&mut self, a: u32, w: bool) -> u32 {
        let c = self.f(CF);
        let r = self.add(a, 1, 0, w);
        self.setf(CF, c);
        r
    }
    fn dec(&mut self, a: u32, w: bool) -> u32 {
        let c = self.f(CF);
        let r = self.sub(a, 1, 0, w);
        self.setf(CF, c);
        r
    }

    /// ROL ROR RCL RCR SHL SHR SAL SAR by `n` (not masked).
    fn shift(&mut self, op: u8, v: u32, n: u32, w: bool) -> u32 {
        if n == 0 {
            return v;
        }
        let (bits, mask, sign) = if w { (16u32, 0xFFFFu32, 0x8000u32) } else { (8, 0xFF, 0x80) };
        match op & 7 {
            0 => {
                let k = n % bits;
                let r = ((v << k) | (v >> ((bits - k) % bits))) & mask;
                let r = if k == 0 { v } else { r };
                self.setf(CF, r & 1 != 0);
                self.setf(OF, (r & sign != 0) ^ (r & 1 != 0));
                r
            }
            1 => {
                let k = n % bits;
                let r = if k == 0 { v } else { ((v >> k) | (v << (bits - k))) & mask };
                self.setf(CF, r & sign != 0);
                self.setf(OF, (r ^ (r << 1)) & sign != 0);
                r
            }
            2 => {
                let mut r = v;
                let mut c = self.f(CF);
                for _ in 0..n % (bits + 1) {
                    let nc = r & sign != 0;
                    r = ((r << 1) | c as u32) & mask;
                    c = nc;
                }
                self.setf(CF, c);
                self.setf(OF, (r & sign != 0) ^ c);
                r
            }
            3 => {
                let mut r = v;
                let mut c = self.f(CF);
                for _ in 0..n % (bits + 1) {
                    let nc = r & 1 != 0;
                    r = (r >> 1) | if c { sign } else { 0 };
                    c = nc;
                }
                self.setf(CF, c);
                self.setf(OF, (r ^ (r << 1)) & sign != 0);
                r
            }
            4 | 6 => {
                let c = n <= bits && (v >> (bits - n)) & 1 != 0;
                let r = if n >= bits { 0 } else { (v << n) & mask };
                self.setf(CF, c);
                self.setf(OF, (r & sign != 0) ^ c);
                self.flags &= !AF;
                self.szp(r, w);
                r
            }
            5 => {
                let c = n <= bits && (v >> (n - 1)) & 1 != 0;
                let r = if n >= bits { 0 } else { v >> n };
                self.setf(CF, c);
                self.setf(OF, n == 1 && v & sign != 0);
                self.flags &= !AF;
                self.szp(r, w);
                r
            }
            _ => {
                let sv = if w { v as u16 as i16 as i32 } else { v as u8 as i8 as i32 };
                let k = n.min(bits);
                let c = (sv >> (k - 1)) & 1 != 0;
                let r = ((sv >> k.min(31)) as u32) & mask;
                self.setf(CF, c);
                self.flags &= !(OF | AF);
                self.szp(r, w);
                r
            }
        }
    }

    // ------------------------------------------------------------- interrupts

    /// Enter interrupt `n` (software or hardware): push FLAGS, CS, IP.
    pub fn interrupt<B: X86Bus>(&mut self, b: &mut B, n: u8) {
        let f = self.flags_word();
        self.push(b, f);
        self.flags &= !(IF | TF);
        let cs = self.s[CS];
        self.push(b, cs);
        let ip = self.ip;
        self.push(b, ip);
        let v = (n as u16) * 4;
        self.ip = u16::from_le_bytes([b.read(v as u32), b.read(v as u32 + 1)]);
        self.s[CS] = u16::from_le_bytes([b.read(v as u32 + 2), b.read(v as u32 + 3)]);
    }

    /// Run until `cycles >= bus.limit()`.
    pub fn run<B: X86Bus>(&mut self, b: &mut B) {
        while self.cycles < b.limit() {
            self.step(b);
        }
    }

    /// One instruction (one element of a REP string instruction), or an interrupt
    /// entry, or (halted) idle up to the limit.
    pub fn step<B: X86Bus>(&mut self, b: &mut B) {
        b.sync(self.cycles);
        let nmi = b.nmi_line();
        if nmi && !self.nmi_prev {
            self.nmi_pending = true;
        }
        self.nmi_prev = nmi;
        if !self.inhibit {
            if self.nmi_pending {
                self.nmi_pending = false;
                self.halted = false;
                self.interrupt(b, 2);
                self.cycles += 50 + b.take_wait() as u64;
                return;
            }
            if self.f(IF) && b.intr_line() {
                self.halted = false;
                let v = b.int_ack(self.cycles);
                self.interrupt(b, v);
                self.cycles += 56 + b.take_wait() as u64;
                return;
            }
        }
        if self.halted {
            self.cycles = self.cycles.max(b.limit());
            return;
        }
        self.inhibit = false;
        let trap = self.f(TF);
        let c = self.exec(b);
        self.cycles += c as u64 + b.take_wait() as u64;
        if trap && self.f(TF) && !self.inhibit {
            self.interrupt(b, 1);
            self.cycles += 50;
        }
    }

    // ------------------------------------------------------------- execution

    fn jcc(&self, cc: u8) -> bool {
        let r = match cc >> 1 {
            0 => self.f(OF),
            1 => self.f(CF),
            2 => self.f(ZF),
            3 => self.f(CF) || self.f(ZF),
            4 => self.f(SF),
            5 => self.f(PF),
            6 => self.f(SF) != self.f(OF),
            _ => self.f(ZF) || (self.f(SF) != self.f(OF)),
        };
        r ^ (cc & 1 != 0)
    }

    fn rel8<B: X86Bus>(&mut self, b: &mut B, take: bool) -> u32 {
        let d = self.fetch8(b) as i8 as u16;
        if take {
            self.ip = self.ip.wrapping_add(d);
            14
        } else {
            4
        }
    }

    /// Execute one instruction; returns its cycles.
    fn exec<B: X86Bus>(&mut self, b: &mut B) -> u32 {
        self.seg = None;
        self.rep = 0;
        self.start_ip = self.ip;
        let mut pre = 0;
        let op = loop {
            let op = self.fetch8(b);
            match op {
                0x26 | 0x2E | 0x36 | 0x3E => self.seg = Some(((op >> 3) & 3) as usize),
                0xF0 => {}
                0xF2 | 0xF3 => self.rep = op,
                0x64 | 0x65 if self.model == Model::V30 => self.rep = op,
                _ => break op,
            }
            pre += 2;
            if pre > 30 {
                // a run of prefixes: interrupts may come in between
                return pre;
            }
        };
        pre + self.exec_op(b, op)
    }

    fn exec_op<B: X86Bus>(&mut self, b: &mut B, op: u8) -> u32 {
        let v30 = self.model == Model::V30;
        match op {
            // ALU r/m, reg / reg, r/m / acc, imm
            0x00..=0x3F if op & 7 < 6 => {
                let alu = op >> 3;
                let w = op & 1 != 0;
                match op & 7 {
                    0 | 1 => {
                        self.decode_modrm(b);
                        let a = self.rmw(b, w);
                        let s = self.regw(self.reg_field(), w);
                        let r = self.alu(alu, a, s, w);
                        if alu != 7 {
                            self.set_rmw(b, w, r);
                        }
                        self.rmc(2, if alu == 7 { 11 } else { 16 })
                    }
                    2 | 3 => {
                        self.decode_modrm(b);
                        let s = self.rmw(b, w);
                        let reg = self.reg_field();
                        let a = self.regw(reg, w);
                        let r = self.alu(alu, a, s, w);
                        if alu != 7 {
                            self.set_regw(reg, w, r);
                        }
                        self.rmc(2, 11)
                    }
                    4 => {
                        let s = self.fetch8(b) as u32;
                        let a = self.get8(0) as u32;
                        let r = self.alu(alu, a, s, false);
                        if alu != 7 {
                            self.set8(0, r as u8);
                        }
                        4
                    }
                    _ => {
                        let s = self.fetch16(b) as u32;
                        let a = self.r[AX] as u32;
                        let r = self.alu(alu, a, s, true);
                        if alu != 7 {
                            self.r[AX] = r as u16;
                        }
                        4
                    }
                }
            }
            0x06 | 0x0E | 0x16 | 0x1E => {
                let v = self.s[(op >> 3) as usize];
                self.push(b, v);
                8
            }
            0x07 | 0x17 | 0x1F => {
                let v = self.pop(b);
                self.s[(op >> 3) as usize] = v;
                if op == 0x17 {
                    self.inhibit = true;
                }
                8
            }
            0x0F => {
                if v30 {
                    self.exec_0f(b)
                } else {
                    let v = self.pop(b);
                    self.s[CS] = v;
                    8
                }
            }
            0x27 | 0x2F => {
                let al = self.get8(0) as u32;
                let c = self.f(CF);
                let mut r = al;
                let sub = op == 0x2F;
                if al & 0xF > 9 || self.f(AF) {
                    r = if sub { r.wrapping_sub(6) } else { r + 6 };
                    self.flags |= AF;
                } else {
                    self.flags &= !AF;
                }
                if al > 0x99 || c {
                    r = if sub { r.wrapping_sub(0x60) } else { r + 0x60 };
                    self.flags |= CF;
                } else {
                    self.flags &= !CF;
                }
                self.set8(0, r as u8);
                self.szp(r, false);
                3
            }
            0x37 | 0x3F => {
                let al = self.get8(0);
                if al & 0xF > 9 || self.f(AF) {
                    if op == 0x37 {
                        self.set8(0, al.wrapping_add(6));
                        self.set8(4, self.get8(4).wrapping_add(1));
                    } else {
                        self.set8(0, al.wrapping_sub(6));
                        self.set8(4, self.get8(4).wrapping_sub(1));
                    }
                    self.flags |= AF | CF;
                } else {
                    self.flags &= !(AF | CF);
                }
                self.set8(0, self.get8(0) & 0x0F);
                3
            }
            0x40..=0x47 => {
                let i = (op & 7) as usize;
                self.r[i] = self.inc(self.r[i] as u32, true) as u16;
                2
            }
            0x48..=0x4F => {
                let i = (op & 7) as usize;
                self.r[i] = self.dec(self.r[i] as u32, true) as u16;
                2
            }
            0x50..=0x57 => {
                // PUSH SP stores the decremented value (8086 and V30)
                let i = (op & 7) as usize;
                self.r[SP] = self.r[SP].wrapping_sub(2);
                let (sp, v) = (self.r[SP], self.r[i]);
                self.ww(b, SS, sp, v);
                8
            }
            0x58..=0x5F => {
                let v = self.pop(b);
                self.r[(op & 7) as usize] = v;
                8
            }
            0x60..=0x6F if !v30 => {
                let t = self.jcc(op & 0xF);
                self.rel8(b, t)
            }
            0x60 => {
                let sp = self.r[SP];
                for i in 0..8 {
                    let v = if i == SP { sp } else { self.r[i] };
                    self.push(b, v);
                }
                35
            }
            0x61 => {
                for i in (0..8).rev() {
                    let v = self.pop(b);
                    if i != SP {
                        self.r[i] = v;
                    }
                }
                43
            }
            0x62 => {
                self.decode_modrm(b);
                let (seg, off) = (self.ea_seg, self.ea_off);
                let lo = self.rw(b, seg, off) as i16;
                let hi = self.rw(b, seg, off.wrapping_add(2)) as i16;
                let v = self.r[self.reg_field() as usize] as i16;
                if v < lo || v > hi {
                    self.ip = self.start_ip;
                    self.interrupt(b, 5);
                    return 50;
                }
                18
            }
            0x68 => {
                let v = self.fetch16(b);
                self.push(b, v);
                8
            }
            0x6A => {
                let v = self.fetch8(b) as i8 as u16;
                self.push(b, v);
                7
            }
            0x69 | 0x6B => {
                self.decode_modrm(b);
                let a = self.rm16(b) as i16 as i32;
                let k = if op == 0x69 { self.fetch16(b) as i16 as i32 } else { self.fetch8(b) as i8 as i32 };
                let r = a * k;
                self.r[self.reg_field() as usize] = r as u16;
                let ov = r != r as i16 as i32;
                self.setf(CF, ov);
                self.setf(OF, ov);
                self.rmc(28, 34)
            }
            0x6C..=0x6F => self.string(b, op),
            0x63 | 0x66 | 0x67 => 2,
            0x70..=0x7F => {
                let t = self.jcc(op & 0xF);
                self.rel8(b, t)
            }
            0x80..=0x83 => {
                self.decode_modrm(b);
                let w = op & 1 != 0;
                let a = self.rmw(b, w);
                let s = match op {
                    0x81 => self.fetch16(b) as u32,
                    0x83 => self.fetch8(b) as i8 as u16 as u32,
                    _ => self.fetch8(b) as u32,
                };
                let alu = self.reg_field();
                let r = self.alu(alu, a, s, w);
                if alu != 7 {
                    self.set_rmw(b, w, r);
                }
                self.rmc(4, if alu == 7 { 13 } else { 18 })
            }
            0x84 | 0x85 => {
                self.decode_modrm(b);
                let w = op & 1 != 0;
                let a = self.rmw(b, w);
                let s = self.regw(self.reg_field(), w);
                self.logic(a & s, w);
                self.rmc(2, 10)
            }
            0x86 | 0x87 => {
                self.decode_modrm(b);
                let w = op & 1 != 0;
                let a = self.rmw(b, w);
                let reg = self.reg_field();
                let s = self.regw(reg, w);
                self.set_rmw(b, w, s);
                self.set_regw(reg, w, a);
                self.rmc(3, 16)
            }
            0x88..=0x8B => {
                self.decode_modrm(b);
                let w = op & 1 != 0;
                let reg = self.reg_field();
                if op & 2 == 0 {
                    let v = self.regw(reg, w);
                    self.set_rmw(b, w, v);
                    self.rmc(2, 9)
                } else {
                    let v = self.rmw(b, w);
                    self.set_regw(reg, w, v);
                    self.rmc(2, 11)
                }
            }
            0x8C => {
                self.decode_modrm(b);
                let v = self.s[(self.reg_field() & 3) as usize];
                self.set_rm16(b, v);
                self.rmc(2, 10)
            }
            0x8D => {
                self.decode_modrm(b);
                if !self.is_reg() {
                    self.r[self.reg_field() as usize] = self.ea_off;
                }
                4
            }
            0x8E => {
                self.decode_modrm(b);
                let v = self.rm16(b);
                let sr = (self.reg_field() & 3) as usize;
                self.s[sr] = v;
                if sr == SS {
                    self.inhibit = true;
                }
                self.rmc(2, 11)
            }
            0x8F => {
                // the effective address uses SP after the pop
                let v = self.pop(b);
                self.decode_modrm(b);
                self.set_rm16(b, v);
                self.rmc(8, 17)
            }
            0x90 => 3,
            0x91..=0x97 => {
                let i = (op & 7) as usize;
                self.r.swap(AX, i);
                3
            }
            0x98 => {
                self.r[AX] = self.get8(0) as i8 as u16;
                2
            }
            0x99 => {
                self.r[DX] = if self.r[AX] & 0x8000 != 0 { 0xFFFF } else { 0 };
                4
            }
            0x9A => {
                let ip = self.fetch16(b);
                let cs = self.fetch16(b);
                let (ocs, oip) = (self.s[CS], self.ip);
                self.push(b, ocs);
                self.push(b, oip);
                self.s[CS] = cs;
                self.ip = ip;
                29
            }
            0x9B => {
                if let Some(n) = self.ndp.as_ref().and_then(|n| n.busy(self.cycles)) {
                    // (an interrupt can come in between)
                    self.ip = self.start_ip;
                    return n.min(b.limit().saturating_sub(self.cycles)).max(1) as u32;
                }
                2
            }
            0x9C => {
                let f = self.flags_word();
                self.push(b, f);
                8
            }
            0x9D => {
                let f = self.pop(b);
                self.flags = (f & FLAG_MASK) | FLAG_ONES;
                8
            }
            0x9E => {
                let ah = self.get8(4) as u16;
                self.flags = (self.flags & 0xFF00) | (ah & 0xD5) | FLAG_ONES;
                3
            }
            0x9F => {
                self.set8(4, self.flags_word() as u8);
                2
            }
            0xA0..=0xA3 => {
                let off = self.fetch16(b);
                let seg = self.dseg();
                match op {
                    0xA0 => {
                        let v = self.rb(b, seg, off);
                        self.set8(0, v);
                    }
                    0xA1 => self.r[AX] = self.rw(b, seg, off),
                    0xA2 => {
                        let v = self.get8(0);
                        self.wb(b, seg, off, v);
                    }
                    _ => {
                        let v = self.r[AX];
                        self.ww(b, seg, off, v);
                    }
                }
                10
            }
            0xA4..=0xA7 | 0xAA..=0xAF => self.string(b, op),
            0xA8 => {
                let v = self.fetch8(b) as u32;
                let a = self.get8(0) as u32;
                self.logic(a & v, false);
                4
            }
            0xA9 => {
                let v = self.fetch16(b) as u32;
                let a = self.r[AX] as u32;
                self.logic(a & v, true);
                4
            }
            0xB0..=0xB7 => {
                let v = self.fetch8(b);
                self.set8(op & 7, v);
                4
            }
            0xB8..=0xBF => {
                let v = self.fetch16(b);
                self.r[(op & 7) as usize] = v;
                4
            }
            0xC0 | 0xC1 if v30 => {
                self.decode_modrm(b);
                let w = op & 1 != 0;
                let v = self.rmw(b, w);
                let n = self.fetch8(b) as u32;
                let r = self.shift(self.reg_field(), v, n, w);
                self.set_rmw(b, w, r);
                self.rmc(7, 19) + n
            }
            0xC2 | 0xC0 => {
                let n = self.fetch16(b);
                self.ip = self.pop(b);
                self.r[SP] = self.r[SP].wrapping_add(n);
                20
            }
            0xC3 | 0xC1 => {
                self.ip = self.pop(b);
                16
            }
            0xC4 | 0xC5 => {
                self.decode_modrm(b);
                let (seg, off) = (self.ea_seg, self.ea_off);
                let v = self.rw(b, seg, off);
                let s = self.rw(b, seg, off.wrapping_add(2));
                self.r[self.reg_field() as usize] = v;
                self.s[if op == 0xC4 { ES } else { DS }] = s;
                18
            }
            0xC6 | 0xC7 => {
                self.decode_modrm(b);
                let w = op & 1 != 0;
                let v = if w { self.fetch16(b) as u32 } else { self.fetch8(b) as u32 };
                self.set_rmw(b, w, v);
                self.rmc(4, 11)
            }
            0xC8 if v30 => {
                let size = self.fetch16(b);
                let level = self.fetch8(b) & 0x1F;
                let bp = self.r[BP];
                self.push(b, bp);
                let frame = self.r[SP];
                if level > 0 {
                    let mut p = bp;
                    for _ in 1..level {
                        p = p.wrapping_sub(2);
                        let v = self.rw(b, SS, p);
                        self.push(b, v);
                    }
                    self.push(b, frame);
                }
                self.r[BP] = frame;
                self.r[SP] = self.r[SP].wrapping_sub(size);
                16 + 16 * level as u32
            }
            0xC9 if v30 => {
                self.r[SP] = self.r[BP];
                self.r[BP] = self.pop(b);
                8
            }
            0xCA | 0xC8 => {
                let n = self.fetch16(b);
                self.ip = self.pop(b);
                self.s[CS] = self.pop(b);
                self.r[SP] = self.r[SP].wrapping_add(n);
                25
            }
            0xCB | 0xC9 => {
                self.ip = self.pop(b);
                self.s[CS] = self.pop(b);
                21
            }
            0xCC => {
                self.interrupt(b, 3);
                50
            }
            0xCD => {
                let n = self.fetch8(b);
                self.interrupt(b, n);
                50
            }
            0xCE => {
                if self.f(OF) {
                    self.interrupt(b, 4);
                    52
                } else {
                    3
                }
            }
            0xCF => {
                self.ip = self.pop(b);
                self.s[CS] = self.pop(b);
                let f = self.pop(b);
                self.flags = (f & FLAG_MASK) | FLAG_ONES;
                27
            }
            0xD0..=0xD3 => {
                self.decode_modrm(b);
                let w = op & 1 != 0;
                let v = self.rmw(b, w);
                let n = if op & 2 != 0 { self.get8(1) as u32 } else { 1 };
                let r = self.shift(self.reg_field(), v, n, w);
                self.set_rmw(b, w, r);
                if op & 2 != 0 { self.rmc(7, 19) + n } else { self.rmc(2, 16) }
            }
            0xD4 => {
                let k = self.fetch8(b);
                let base = if v30 { 10 } else { k };
                if base == 0 {
                    self.interrupt(b, 0);
                    return 50;
                }
                let al = self.get8(0);
                self.set8(4, al / base);
                self.set8(0, al % base);
                self.szp(self.get8(0) as u32, false);
                15
            }
            0xD5 => {
                let k = self.fetch8(b);
                let base = if v30 { 10 } else { k };
                let al = self.get8(0).wrapping_add(self.get8(4).wrapping_mul(base));
                self.r[AX] = al as u16;
                self.szp(al as u32, false);
                7
            }
            0xD6 => {
                self.set8(0, if self.f(CF) { 0xFF } else { 0 });
                3
            }
            0xD7 => {
                let off = self.r[BX].wrapping_add(self.get8(0) as u16);
                let seg = self.dseg();
                let v = self.rb(b, seg, off);
                self.set8(0, v);
                9
            }
            0xD8..=0xDF => {
                let at = linear(self.s[CS], self.ip.wrapping_sub(1));
                self.decode_modrm(b);
                let Some(n) = &mut self.ndp else { return 2 };
                let ea = linear(self.s[self.ea_seg], self.ea_off);
                let wait = n.esc(b, op, self.modrm, at, ea, self.cycles);
                wait + self.rmc(2, 11)
            }
            0xE0..=0xE2 => {
                self.r[CX] = self.r[CX].wrapping_sub(1);
                let nz = self.r[CX] != 0;
                let t = match op {
                    0xE0 => nz && !self.f(ZF),
                    0xE1 => nz && self.f(ZF),
                    _ => nz,
                };
                self.rel8(b, t) + 1
            }
            0xE3 => {
                let t = self.r[CX] == 0;
                self.rel8(b, t) + 1
            }
            0xE4 | 0xE5 => {
                let p = self.fetch8(b) as u16;
                self.inp(b, p, op & 1 != 0);
                9
            }
            0xE6 | 0xE7 => {
                let p = self.fetch8(b) as u16;
                self.outp(b, p, op & 1 != 0);
                8
            }
            0xEC | 0xED => {
                let p = self.r[DX];
                self.inp(b, p, op & 1 != 0);
                8
            }
            0xEE | 0xEF => {
                let p = self.r[DX];
                self.outp(b, p, op & 1 != 0);
                8
            }
            0xE8 => {
                let d = self.fetch16(b);
                let ip = self.ip;
                self.push(b, ip);
                self.ip = ip.wrapping_add(d);
                16
            }
            0xE9 => {
                let d = self.fetch16(b);
                self.ip = self.ip.wrapping_add(d);
                13
            }
            0xEA => {
                let ip = self.fetch16(b);
                let cs = self.fetch16(b);
                self.ip = ip;
                self.s[CS] = cs;
                15
            }
            0xEB => self.rel8(b, true) - 2,
            0xF4 => {
                self.halted = true;
                2
            }
            0xF5 => {
                self.flags ^= CF;
                2
            }
            0xF6 | 0xF7 => self.group3(b, op & 1 != 0),
            0xF8 => {
                self.flags &= !CF;
                2
            }
            0xF9 => {
                self.flags |= CF;
                2
            }
            0xFA => {
                self.flags &= !IF;
                2
            }
            0xFB => {
                if !self.f(IF) {
                    self.inhibit = true;
                }
                self.flags |= IF;
                2
            }
            0xFC => {
                self.flags &= !DF;
                2
            }
            0xFD => {
                self.flags |= DF;
                2
            }
            0xFE => {
                self.decode_modrm(b);
                let v = self.rm8(b) as u32;
                let r = match self.reg_field() {
                    0 => self.inc(v, false),
                    1 => self.dec(v, false),
                    _ => return 2,
                };
                self.set_rm8(b, r as u8);
                self.rmc(2, 16)
            }
            0xFF => self.group5(b),
            // F1h and anything else: no operation
            _ => 2,
        }
    }

    fn inp<B: X86Bus>(&mut self, b: &mut B, p: u16, w: bool) {
        let c = self.cycles;
        let lo = b.io_read(p, c);
        if w {
            let hi = b.io_read(p.wrapping_add(1), c);
            self.r[AX] = u16::from_le_bytes([lo, hi]);
        } else {
            self.set8(0, lo);
        }
    }
    fn outp<B: X86Bus>(&mut self, b: &mut B, p: u16, w: bool) {
        let c = self.cycles;
        let v = self.r[AX];
        b.io_write(p, v as u8, c);
        if w {
            b.io_write(p.wrapping_add(1), (v >> 8) as u8, c);
        }
    }

    fn group3<B: X86Bus>(&mut self, b: &mut B, w: bool) -> u32 {
        self.decode_modrm(b);
        let v = self.rmw(b, w);
        match self.reg_field() {
            0 | 1 => {
                let k = if w { self.fetch16(b) as u32 } else { self.fetch8(b) as u32 };
                self.logic(v & k, w);
                self.rmc(4, 11)
            }
            2 => {
                self.set_rmw(b, w, !v);
                self.rmc(2, 16)
            }
            3 => {
                let r = self.sub(0, v, 0, w);
                self.set_rmw(b, w, r);
                self.rmc(2, 16)
            }
            4 => {
                if w {
                    let r = self.r[AX] as u32 * v;
                    self.r[AX] = r as u16;
                    self.r[DX] = (r >> 16) as u16;
                    self.setf(CF, r >> 16 != 0);
                    self.setf(OF, r >> 16 != 0);
                    self.rmc(30, 36)
                } else {
                    let r = self.get8(0) as u32 * v;
                    self.r[AX] = r as u16;
                    self.setf(CF, r >> 8 != 0);
                    self.setf(OF, r >> 8 != 0);
                    self.rmc(22, 28)
                }
            }
            5 => {
                if w {
                    let r = self.r[AX] as i16 as i32 * v as u16 as i16 as i32;
                    self.r[AX] = r as u16;
                    self.r[DX] = (r >> 16) as u16;
                    let ov = r != r as i16 as i32;
                    self.setf(CF, ov);
                    self.setf(OF, ov);
                    self.rmc(36, 42)
                } else {
                    let r = self.get8(0) as i8 as i32 * v as u8 as i8 as i32;
                    self.r[AX] = r as u16;
                    let ov = r != r as i8 as i32;
                    self.setf(CF, ov);
                    self.setf(OF, ov);
                    self.rmc(30, 36)
                }
            }
            6 => {
                if v == 0 {
                    return self.div_error(b);
                }
                if w {
                    let n = ((self.r[DX] as u32) << 16) | self.r[AX] as u32;
                    let q = n / v;
                    if q > 0xFFFF {
                        return self.div_error(b);
                    }
                    self.r[AX] = q as u16;
                    self.r[DX] = (n % v) as u16;
                    self.rmc(25, 31)
                } else {
                    let n = self.r[AX] as u32;
                    let q = n / v;
                    if q > 0xFF {
                        return self.div_error(b);
                    }
                    self.set8(0, q as u8);
                    self.set8(4, (n % v) as u8);
                    self.rmc(19, 25)
                }
            }
            _ => {
                if v == 0 {
                    return self.div_error(b);
                }
                if w {
                    let n = (((self.r[DX] as u32) << 16) | self.r[AX] as u32) as i32 as i64;
                    let d = v as u16 as i16 as i64;
                    let q = n / d;
                    if q > 0x7FFF || q < -0x8000 {
                        return self.div_error(b);
                    }
                    self.r[AX] = q as u16;
                    self.r[DX] = (n % d) as u16;
                    self.rmc(43, 49)
                } else {
                    let n = self.r[AX] as i16 as i32;
                    let d = v as u8 as i8 as i32;
                    let q = n / d;
                    if q > 0x7F || q < -0x80 {
                        return self.div_error(b);
                    }
                    self.set8(0, q as u8);
                    self.set8(4, (n % d) as u8);
                    self.rmc(29, 35)
                }
            }
        }
    }

    fn div_error<B: X86Bus>(&mut self, b: &mut B) -> u32 {
        self.interrupt(b, 0);
        50
    }

    fn group5<B: X86Bus>(&mut self, b: &mut B) -> u32 {
        self.decode_modrm(b);
        match self.reg_field() {
            0 | 1 => {
                let v = self.rm16(b) as u32;
                let r = if self.reg_field() == 0 { self.inc(v, true) } else { self.dec(v, true) };
                self.set_rm16(b, r as u16);
                self.rmc(2, 16)
            }
            2 => {
                let t = self.rm16(b);
                let ip = self.ip;
                self.push(b, ip);
                self.ip = t;
                self.rmc(14, 23)
            }
            3 => {
                let (seg, off) = (self.ea_seg, self.ea_off);
                let ip = self.rw(b, seg, off);
                let cs = self.rw(b, seg, off.wrapping_add(2));
                let (ocs, oip) = (self.s[CS], self.ip);
                self.push(b, ocs);
                self.push(b, oip);
                self.ip = ip;
                self.s[CS] = cs;
                31
            }
            4 => {
                self.ip = self.rm16(b);
                self.rmc(11, 20)
            }
            5 => {
                let (seg, off) = (self.ea_seg, self.ea_off);
                self.ip = self.rw(b, seg, off);
                self.s[CS] = self.rw(b, seg, off.wrapping_add(2));
                24
            }
            6 => {
                // PUSH SP pushes the decremented value here too
                let v = if self.is_reg() && self.modrm & 7 == SP as u8 { self.r[SP].wrapping_sub(2) } else { self.rm16(b) };
                self.push(b, v);
                self.rmc(8, 18)
            }
            _ => 2,
        }
    }

    // ------------------------------------------------------------- strings

    /// MOVS CMPS STOS LODS SCAS INS OUTS, one element (with a REP prefix: one
    /// element and back to the prefix while it is not finished).
    fn string<B: X86Bus>(&mut self, b: &mut B, op: u8) -> u32 {
        if self.rep != 0 && self.r[CX] == 0 {
            return 5;
        }
        let w = op & 1 != 0;
        let d: u16 = match (w, self.f(DF)) {
            (false, false) => 1,
            (false, true) => 0xFFFF,
            (true, false) => 2,
            (true, true) => 0xFFFE,
        };
        let src = self.dseg();
        let (si, di) = (self.r[SI], self.r[DI]);
        let mut compare = false;
        let cyc;
        match op {
            0xA4 | 0xA5 => {
                if w {
                    let v = self.rw(b, src, si);
                    self.ww(b, ES, di, v);
                } else {
                    let v = self.rb(b, src, si);
                    self.wb(b, ES, di, v);
                }
                self.r[SI] = si.wrapping_add(d);
                self.r[DI] = di.wrapping_add(d);
                cyc = 11;
            }
            0xA6 | 0xA7 => {
                let a = if w { self.rw(b, src, si) as u32 } else { self.rb(b, src, si) as u32 };
                let c = if w { self.rw(b, ES, di) as u32 } else { self.rb(b, ES, di) as u32 };
                self.sub(a, c, 0, w);
                self.r[SI] = si.wrapping_add(d);
                self.r[DI] = di.wrapping_add(d);
                compare = true;
                cyc = 14;
            }
            0xAA | 0xAB => {
                if w {
                    let v = self.r[AX];
                    self.ww(b, ES, di, v);
                } else {
                    let v = self.get8(0);
                    self.wb(b, ES, di, v);
                }
                self.r[DI] = di.wrapping_add(d);
                cyc = 7;
            }
            0xAC | 0xAD => {
                if w {
                    self.r[AX] = self.rw(b, src, si);
                } else {
                    let v = self.rb(b, src, si);
                    self.set8(0, v);
                }
                self.r[SI] = si.wrapping_add(d);
                cyc = 7;
            }
            0xAE | 0xAF => {
                let a = self.regw(0, w);
                let c = if w { self.rw(b, ES, di) as u32 } else { self.rb(b, ES, di) as u32 };
                self.sub(a, c, 0, w);
                self.r[DI] = di.wrapping_add(d);
                compare = true;
                cyc = 10;
            }
            0x6C | 0x6D => {
                let p = self.r[DX];
                let c = self.cycles;
                let lo = b.io_read(p, c);
                self.wb(b, ES, di, lo);
                if w {
                    let hi = b.io_read(p.wrapping_add(1), c);
                    self.wb(b, ES, di.wrapping_add(1), hi);
                }
                self.r[DI] = di.wrapping_add(d);
                cyc = 9;
            }
            _ => {
                let p = self.r[DX];
                let c = self.cycles;
                let lo = self.rb(b, src, si);
                b.io_write(p, lo, c);
                if w {
                    let hi = self.rb(b, src, si.wrapping_add(1));
                    b.io_write(p.wrapping_add(1), hi, c);
                }
                self.r[SI] = si.wrapping_add(d);
                cyc = 9;
            }
        }
        if self.rep != 0 {
            self.r[CX] = self.r[CX].wrapping_sub(1);
            let mut more = self.r[CX] != 0;
            if compare {
                more &= match self.rep {
                    0xF3 => self.f(ZF),
                    0xF2 => !self.f(ZF),
                    0x65 => self.f(CF),
                    _ => !self.f(CF),
                };
            }
            if more {
                self.ip = self.start_ip;
            }
        }
        cyc
    }

    // ------------------------------------------------------------- V30 0Fh page

    fn exec_0f<B: X86Bus>(&mut self, b: &mut B) -> u32 {
        let op = self.fetch8(b);
        match op {
            0x10..=0x1F => {
                self.decode_modrm(b);
                let w = op & 1 != 0;
                let v = self.rmw(b, w);
                let n = if op & 8 != 0 { self.fetch8(b) } else { self.get8(1) } as u32 & if w { 15 } else { 7 };
                let bit = 1u32 << n;
                match (op >> 1) & 3 {
                    0 => {
                        self.flags &= !(CF | OF);
                        self.setf(ZF, v & bit == 0);
                        return self.rmc(3, 12);
                    }
                    1 => self.set_rmw(b, w, v & !bit),
                    2 => self.set_rmw(b, w, v | bit),
                    _ => self.set_rmw(b, w, v ^ bit),
                }
                self.rmc(5, 14)
            }
            0x20 | 0x22 | 0x26 => self.bcd_string(b, op),
            0x28 | 0x2A => {
                self.decode_modrm(b);
                let m = self.rm8(b);
                let al = self.get8(0);
                if op == 0x28 {
                    self.set_rm8(b, (m << 4) | (al & 0x0F));
                    self.set8(0, (al & 0xF0) | (m >> 4));
                } else {
                    self.set_rm8(b, (al << 4) | (m >> 4));
                    self.set8(0, (al & 0xF0) | (m & 0x0F));
                }
                self.rmc(25, 28)
            }
            0x31 | 0x39 => {
                // INS: bit field from AX to ES:DI at bit offset reg8a, length reg8b + 1
                self.decode_modrm(b);
                let ofs_reg = self.modrm & 7;
                let len = if op == 0x39 { self.fetch8(b) } else { self.get8(self.reg_field()) } as u32 & 15;
                let ofs = self.get8(ofs_reg) as u32 & 15;
                let di = self.r[DI];
                let mut word = self.rw(b, ES, di) as u32 | (self.rw(b, ES, di.wrapping_add(2)) as u32) << 16;
                let mask = ((1u32 << (len + 1)) - 1) << ofs;
                word = (word & !mask) | (((self.r[AX] as u32) << ofs) & mask);
                self.ww(b, ES, di, word as u16);
                self.ww(b, ES, di.wrapping_add(2), (word >> 16) as u16);
                let end = ofs + len + 1;
                self.set8(ofs_reg, (end & 15) as u8);
                if end >= 16 {
                    self.r[DI] = di.wrapping_add(2);
                }
                40
            }
            0x33 | 0x3B => {
                // EXT: bit field from DS:SI into AX
                self.decode_modrm(b);
                let ofs_reg = self.modrm & 7;
                let len = if op == 0x3B { self.fetch8(b) } else { self.get8(self.reg_field()) } as u32 & 15;
                let ofs = self.get8(ofs_reg) as u32 & 15;
                let si = self.r[SI];
                let word = self.rw(b, DS, si) as u32 | (self.rw(b, DS, si.wrapping_add(2)) as u32) << 16;
                self.r[AX] = ((word >> ofs) & ((1u32 << (len + 1)) - 1)) as u16;
                let end = ofs + len + 1;
                self.set8(ofs_reg, (end & 15) as u8);
                if end >= 16 {
                    self.r[SI] = si.wrapping_add(2);
                }
                40
            }
            0xFF => {
                // BRKEM (8080 emulation mode): not supported, taken as INT n
                let n = self.fetch8(b);
                self.interrupt(b, n);
                50
            }
            _ => 2,
        }
    }

    /// ADD4S / SUB4S / CMP4S: packed BCD strings of CL digits, DS:SI op ES:DI.
    fn bcd_string<B: X86Bus>(&mut self, b: &mut B, op: u8) -> u32 {
        let n = (self.get8(1) as u16).div_ceil(2);
        let mut carry = 0u8;
        let mut zero = true;
        let src = self.seg.unwrap_or(DS);
        for i in 0..n {
            let si = self.r[SI].wrapping_add(i);
            let di = self.r[DI].wrapping_add(i);
            let s = self.rb(b, src, si);
            let d = self.rb(b, ES, di);
            let (lo, hi);
            if op == 0x20 {
                let mut l = (d & 15) + (s & 15) + carry;
                let mut c = 0;
                if l > 9 {
                    l -= 10;
                    c = 1;
                }
                let mut h = (d >> 4) + (s >> 4) + c;
                carry = 0;
                if h > 9 {
                    h -= 10;
                    carry = 1;
                }
                lo = l;
                hi = h;
            } else {
                let mut l = (d & 15) as i8 - (s & 15) as i8 - carry as i8;
                let mut c = 0;
                if l < 0 {
                    l += 10;
                    c = 1;
                }
                let mut h = (d >> 4) as i8 - (s >> 4) as i8 - c;
                carry = 0;
                if h < 0 {
                    h += 10;
                    carry = 1;
                }
                lo = l as u8;
                hi = h as u8;
            }
            let r = (hi << 4) | lo;
            if r != 0 {
                zero = false;
            }
            if op != 0x26 {
                self.wb(b, ES, di, r);
            }
        }
        self.setf(CF, carry != 0);
        self.setf(ZF, zero);
        7 + 19 * n as u32
    }
}

#[cfg(test)]
mod tests;

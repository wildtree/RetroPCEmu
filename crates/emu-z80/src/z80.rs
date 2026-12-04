//! Zilog Z80 interpreter core, generic over the bus.
//!
//! Covers the full documented instruction set, the undocumented IXH/IXL forms,
//! SLL, DDCB register copies, and the X/Y flag behaviour of the common cases.

pub trait Z80Bus {
    fn read(&mut self, addr: u16) -> u8;
    fn write(&mut self, addr: u16, v: u8);
    /// Opcode fetch (M1). Defaults to a normal read.
    fn fetch(&mut self, addr: u16) -> u8 {
        self.read(addr)
    }
    fn input(&mut self, port: u16, cycles: u64) -> u8;
    fn output(&mut self, port: u16, v: u8, cycles: u64);
    fn int_ack(&mut self, cycles: u64) -> u8;
    /// A RETI (ED 4D) was executed: the daisy chain's peripherals watch for it to
    /// end the interrupt they are serving.
    fn reti(&mut self) {}
    fn int_line(&self) -> bool;
    fn nmi_line(&self) -> bool;
    /// BUSREQ: while it is set the processor stops between instructions and keeps
    /// its state (another processor has the bus).
    fn busreq_line(&self) -> bool {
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

pub const CF: u8 = 0x01;
pub const NF: u8 = 0x02;
pub const PF: u8 = 0x04;
pub const XF: u8 = 0x08;
pub const HF: u8 = 0x10;
pub const YF: u8 = 0x20;
pub const ZF: u8 = 0x40;
pub const SF: u8 = 0x80;

const fn make_sz(parity: bool) -> [u8; 256] {
    let mut t = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        let v = i as u8;
        let mut f = v & (SF | YF | XF);
        if v == 0 {
            f |= ZF;
        }
        if parity && v.count_ones() % 2 == 0 {
            f |= PF;
        }
        t[i] = f;
        i += 1;
    }
    t
}
static SZ: [u8; 256] = make_sz(false);
static SZP: [u8; 256] = make_sz(true);

#[rustfmt::skip]
static CC_OP: [u8; 256] = [
     4,10, 7, 6, 4, 4, 7, 4, 4,11, 7, 6, 4, 4, 7, 4,
     8,10, 7, 6, 4, 4, 7, 4,12,11, 7, 6, 4, 4, 7, 4,
     7,10,16, 6, 4, 4, 7, 4, 7,11,16, 6, 4, 4, 7, 4,
     7,10,13, 6,11,11,10, 4, 7,11,13, 6, 4, 4, 7, 4,
     4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
     4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
     4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
     7, 7, 7, 7, 7, 7, 4, 7, 4, 4, 4, 4, 4, 4, 7, 4,
     4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
     4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
     4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
     4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
     5,10,10,10,10,11, 7,11, 5,10,10, 0,10,17, 7,11,
     5,10,10,11,10,11, 7,11, 5, 4,10,11,10, 0, 7,11,
     5,10,10,19,10,11, 7,11, 5, 4,10, 4,10, 0, 7,11,
     5,10,10, 4,10,11, 7,11, 5, 6,10, 4,10, 0, 7,11,
];

#[derive(Clone, Default)]
pub struct Z80 {
    pub a: u8,
    pub f: u8,
    pub b: u8,
    pub c: u8,
    pub d: u8,
    pub e: u8,
    pub h: u8,
    pub l: u8,
    pub af2: u16,
    pub bc2: u16,
    pub de2: u16,
    pub hl2: u16,
    pub ix: u16,
    pub iy: u16,
    pub sp: u16,
    pub pc: u16,
    pub i: u8,
    pub r: u8,
    pub iff1: bool,
    pub iff2: bool,
    pub im: u8,
    pub halted: bool,
    pub ei_pending: bool,
    pub memptr: u16,
    pub cycles: u64,
    /// Extra cycles added to every opcode fetch (machine-specific M1 wait).
    pub m1_wait: u8,
    nmi_prev: bool,
    idx: u8, // 0 = HL, 1 = IX, 2 = IY
}

impl Z80 {
    pub fn new() -> Z80 {
        let mut z = Z80::default();
        z.reset();
        z
    }

    /// Save or restore every register (see [`emu_core::state`]). `idx` is left
    /// out: it only has a meaning part-way through an instruction.
    pub fn state(&mut self, s: &mut emu_core::StateIo) {
        s.f(&mut self.a);
        s.f(&mut self.f);
        s.f(&mut self.b);
        s.f(&mut self.c);
        s.f(&mut self.d);
        s.f(&mut self.e);
        s.f(&mut self.h);
        s.f(&mut self.l);
        s.f(&mut self.af2);
        s.f(&mut self.bc2);
        s.f(&mut self.de2);
        s.f(&mut self.hl2);
        s.f(&mut self.ix);
        s.f(&mut self.iy);
        s.f(&mut self.sp);
        s.f(&mut self.pc);
        s.f(&mut self.i);
        s.f(&mut self.r);
        s.f(&mut self.iff1);
        s.f(&mut self.iff2);
        s.f(&mut self.im);
        s.f(&mut self.halted);
        s.f(&mut self.ei_pending);
        s.f(&mut self.memptr);
        s.f(&mut self.cycles);
        s.f(&mut self.m1_wait);
        s.f(&mut self.nmi_prev);
    }

    pub fn reset(&mut self) {
        self.pc = 0;
        self.i = 0;
        self.r = 0;
        self.iff1 = false;
        self.iff2 = false;
        self.im = 0;
        self.halted = false;
        self.ei_pending = false;
        self.a = 0xFF;
        self.f = 0xFF;
        self.sp = 0xFFFF;
        self.nmi_prev = false;
    }

    // ---------------------------------------------------------------- registers
    #[inline]
    pub fn bc(&self) -> u16 {
        u16::from_be_bytes([self.b, self.c])
    }
    #[inline]
    pub fn de(&self) -> u16 {
        u16::from_be_bytes([self.d, self.e])
    }
    #[inline]
    pub fn hl(&self) -> u16 {
        u16::from_be_bytes([self.h, self.l])
    }
    #[inline]
    pub fn af(&self) -> u16 {
        u16::from_be_bytes([self.a, self.f])
    }
    #[inline]
    fn set_bc(&mut self, v: u16) {
        [self.b, self.c] = v.to_be_bytes();
    }
    #[inline]
    fn set_de(&mut self, v: u16) {
        [self.d, self.e] = v.to_be_bytes();
    }
    #[inline]
    fn set_hl(&mut self, v: u16) {
        [self.h, self.l] = v.to_be_bytes();
    }
    #[inline]
    fn set_af(&mut self, v: u16) {
        [self.a, self.f] = v.to_be_bytes();
    }
    #[inline]
    fn xhl(&self) -> u16 {
        match self.idx {
            0 => self.hl(),
            1 => self.ix,
            _ => self.iy,
        }
    }
    #[inline]
    fn set_xhl(&mut self, v: u16) {
        match self.idx {
            0 => self.set_hl(v),
            1 => self.ix = v,
            _ => self.iy = v,
        }
    }
    #[inline]
    fn reg(&self, i: u8) -> u8 {
        match i {
            0 => self.b,
            1 => self.c,
            2 => self.d,
            3 => self.e,
            4 => (self.xhl() >> 8) as u8,
            5 => self.xhl() as u8,
            _ => self.a,
        }
    }
    #[inline]
    fn set_reg(&mut self, i: u8, v: u8) {
        match i {
            0 => self.b = v,
            1 => self.c = v,
            2 => self.d = v,
            3 => self.e = v,
            4 => {
                let x = self.xhl();
                self.set_xhl((x & 0x00FF) | ((v as u16) << 8))
            }
            5 => {
                let x = self.xhl();
                self.set_xhl((x & 0xFF00) | v as u16)
            }
            _ => self.a = v,
        }
    }
    /// Register ignoring the index prefix (used alongside (IX+d) operands).
    #[inline]
    fn reg_plain(&self, i: u8) -> u8 {
        match i {
            4 => self.h,
            5 => self.l,
            _ => self.reg(i),
        }
    }
    #[inline]
    fn set_reg_plain(&mut self, i: u8, v: u8) {
        match i {
            4 => self.h = v,
            5 => self.l = v,
            _ => self.set_reg(i, v),
        }
    }
    fn rp(&self, p: u8) -> u16 {
        match p {
            0 => self.bc(),
            1 => self.de(),
            2 => self.xhl(),
            _ => self.sp,
        }
    }
    fn set_rp(&mut self, p: u8, v: u16) {
        match p {
            0 => self.set_bc(v),
            1 => self.set_de(v),
            2 => self.set_xhl(v),
            _ => self.sp = v,
        }
    }
    fn rp2(&self, p: u8) -> u16 {
        if p == 3 { self.af() } else { self.rp(p) }
    }
    fn set_rp2(&mut self, p: u8, v: u16) {
        if p == 3 { self.set_af(v) } else { self.set_rp(p, v) }
    }
    #[inline]
    fn inc_r(&mut self) {
        self.r = (self.r & 0x80) | (self.r.wrapping_add(1) & 0x7F);
    }

    // ---------------------------------------------------------------- bus helpers
    #[inline]
    fn fetch_op<B: Z80Bus>(&mut self, bus: &mut B) -> u8 {
        let v = bus.fetch(self.pc);
        self.pc = self.pc.wrapping_add(1);
        self.inc_r();
        self.cycles += self.m1_wait as u64;
        v
    }
    #[inline]
    fn imm8<B: Z80Bus>(&mut self, bus: &mut B) -> u8 {
        let v = bus.read(self.pc);
        self.pc = self.pc.wrapping_add(1);
        v
    }
    #[inline]
    fn imm16<B: Z80Bus>(&mut self, bus: &mut B) -> u16 {
        let lo = self.imm8(bus) as u16;
        let hi = self.imm8(bus) as u16;
        lo | (hi << 8)
    }
    #[inline]
    fn rd16<B: Z80Bus>(&mut self, bus: &mut B, a: u16) -> u16 {
        let lo = bus.read(a) as u16;
        let hi = bus.read(a.wrapping_add(1)) as u16;
        lo | (hi << 8)
    }
    #[inline]
    fn wr16<B: Z80Bus>(&mut self, bus: &mut B, a: u16, v: u16) {
        bus.write(a, v as u8);
        bus.write(a.wrapping_add(1), (v >> 8) as u8);
    }
    #[inline]
    fn push<B: Z80Bus>(&mut self, bus: &mut B, v: u16) {
        self.sp = self.sp.wrapping_sub(1);
        bus.write(self.sp, (v >> 8) as u8);
        self.sp = self.sp.wrapping_sub(1);
        bus.write(self.sp, v as u8);
    }
    #[inline]
    fn pop<B: Z80Bus>(&mut self, bus: &mut B) -> u16 {
        let lo = bus.read(self.sp) as u16;
        self.sp = self.sp.wrapping_add(1);
        let hi = bus.read(self.sp) as u16;
        self.sp = self.sp.wrapping_add(1);
        lo | (hi << 8)
    }
    /// Effective address of the (HL) / (IX+d) operand.
    #[inline]
    fn ea<B: Z80Bus>(&mut self, bus: &mut B) -> u16 {
        if self.idx == 0 {
            self.hl()
        } else {
            let d = self.imm8(bus) as i8;
            self.cycles += 8;
            let a = self.xhl().wrapping_add(d as i16 as u16);
            self.memptr = a;
            a
        }
    }
    fn cond(&self, y: u8) -> bool {
        match y {
            0 => self.f & ZF == 0,
            1 => self.f & ZF != 0,
            2 => self.f & CF == 0,
            3 => self.f & CF != 0,
            4 => self.f & PF == 0,
            5 => self.f & PF != 0,
            6 => self.f & SF == 0,
            _ => self.f & SF != 0,
        }
    }

    // ---------------------------------------------------------------- ALU
    fn add8(&mut self, v: u8, c: u8) {
        let a = self.a as u32;
        let r = a + v as u32 + c as u32;
        let r8 = r as u8;
        self.f = SZ[r8 as usize]
            | ((a ^ v as u32 ^ r) as u8 & HF)
            | ((((v as u32 ^ a ^ 0x80) & (v as u32 ^ r) & 0x80) >> 5) as u8)
            | ((r >> 8) as u8 & CF);
        self.a = r8;
    }
    fn sub8(&mut self, v: u8, c: u8) -> u8 {
        let a = self.a as u32;
        let r = a.wrapping_sub(v as u32).wrapping_sub(c as u32);
        let r8 = r as u8;
        self.f = SZ[r8 as usize]
            | NF
            | ((a ^ v as u32 ^ r) as u8 & HF)
            | ((((v as u32 ^ a) & (a ^ r) & 0x80) >> 5) as u8)
            | ((r >> 8) as u8 & CF);
        r8
    }
    fn alu(&mut self, op: u8, v: u8) {
        match op {
            0 => self.add8(v, 0),
            1 => {
                let c = self.f & CF;
                self.add8(v, c)
            }
            2 => self.a = self.sub8(v, 0),
            3 => {
                let c = self.f & CF;
                self.a = self.sub8(v, c)
            }
            4 => {
                self.a &= v;
                self.f = SZP[self.a as usize] | HF
            }
            5 => {
                self.a ^= v;
                self.f = SZP[self.a as usize]
            }
            6 => {
                self.a |= v;
                self.f = SZP[self.a as usize]
            }
            _ => {
                self.sub8(v, 0);
                self.f = (self.f & !(YF | XF)) | (v & (YF | XF));
            }
        }
    }
    fn inc8(&mut self, v: u8) -> u8 {
        let r = v.wrapping_add(1);
        self.f = (self.f & CF) | SZ[r as usize] | if r & 0x0F == 0 { HF } else { 0 } | if r == 0x80 { PF } else { 0 };
        r
    }
    fn dec8(&mut self, v: u8) -> u8 {
        let r = v.wrapping_sub(1);
        self.f = (self.f & CF) | NF | SZ[r as usize] | if r & 0x0F == 0x0F { HF } else { 0 } | if r == 0x7F { PF } else { 0 };
        r
    }
    fn add16(&mut self, a: u16, v: u16) -> u16 {
        let r = a as u32 + v as u32;
        self.memptr = a.wrapping_add(1);
        self.f = (self.f & (SF | ZF | PF))
            | (((a as u32 ^ v as u32 ^ r) >> 8) as u8 & HF)
            | ((r >> 8) as u8 & (YF | XF))
            | ((r >> 16) as u8 & CF);
        r as u16
    }
    fn adc16(&mut self, v: u16) {
        let a = self.hl() as u32;
        let c = (self.f & CF) as u32;
        let r = a + v as u32 + c;
        self.memptr = (a as u16).wrapping_add(1);
        self.f = ((r >> 8) as u8 & (SF | YF | XF))
            | if r & 0xFFFF == 0 { ZF } else { 0 }
            | (((a ^ v as u32 ^ r) >> 8) as u8 & HF)
            | ((((v as u32 ^ a ^ 0x8000) & (v as u32 ^ r) & 0x8000) >> 13) as u8)
            | ((r >> 16) as u8 & CF);
        self.set_hl(r as u16);
    }
    fn sbc16(&mut self, v: u16) {
        let a = self.hl() as u32;
        let c = (self.f & CF) as u32;
        let r = a.wrapping_sub(v as u32).wrapping_sub(c);
        self.memptr = (a as u16).wrapping_add(1);
        self.f = ((r >> 8) as u8 & (SF | YF | XF))
            | NF
            | if r & 0xFFFF == 0 { ZF } else { 0 }
            | (((a ^ v as u32 ^ r) >> 8) as u8 & HF)
            | ((((v as u32 ^ a) & (a ^ r) & 0x8000) >> 13) as u8)
            | ((r >> 16) as u8 & CF);
        self.set_hl(r as u16);
    }
    fn rot(&mut self, op: u8, v: u8) -> u8 {
        let (r, c) = match op {
            0 => (v.rotate_left(1), v >> 7),
            1 => (v.rotate_right(1), v & 1),
            2 => ((v << 1) | (self.f & CF), v >> 7),
            3 => ((v >> 1) | ((self.f & CF) << 7), v & 1),
            4 => (v << 1, v >> 7),
            5 => ((v >> 1) | (v & 0x80), v & 1),
            6 => ((v << 1) | 1, v >> 7),
            _ => (v >> 1, v & 1),
        };
        self.f = SZP[r as usize] | c;
        r
    }
    fn bit(&mut self, b: u8, v: u8, xy: u8) {
        let t = v & (1 << b);
        self.f = (self.f & CF) | HF | if t == 0 { ZF | PF } else { 0 } | (t & SF) | (xy & (YF | XF));
    }
    fn daa(&mut self) {
        let a = self.a;
        let n = self.f & NF;
        let mut c = self.f & CF;
        let h = self.f & HF != 0;
        let mut diff = 0u8;
        if h || (a & 0x0F) > 9 {
            diff |= 0x06;
        }
        if c != 0 || a > 0x99 {
            diff |= 0x60;
            c = CF;
        }
        let nh = if n != 0 { h && (a & 0x0F) < 6 } else { (a & 0x0F) > 9 };
        let r = if n != 0 { a.wrapping_sub(diff) } else { a.wrapping_add(diff) };
        self.a = r;
        self.f = SZP[r as usize] | c | n | if nh { HF } else { 0 };
    }

    // ---------------------------------------------------------------- execution

    /// Run until the bus limit is reached.
    pub fn run<B: Z80Bus>(&mut self, bus: &mut B) {
        loop {
            let limit = bus.limit();
            if self.cycles >= limit {
                break;
            }
            if bus.busreq_line() {
                // nothing happens until the line changes, which only an event
                // between slices can do
                self.cycles = limit;
                continue;
            }
            let nmi = bus.nmi_line();
            if nmi && !self.nmi_prev {
                self.nmi_prev = true;
                self.take_nmi(bus);
                continue;
            }
            self.nmi_prev = nmi;
            if self.iff1 && !self.ei_pending && bus.int_line() {
                self.take_int(bus);
                self.cycles += bus.take_wait() as u64;
                continue;
            }
            self.ei_pending = false;
            if self.halted {
                // HALT executes NOPs; skip straight to the end of the slice
                let n = (limit - self.cycles).div_ceil(4);
                self.cycles += n * 4;
                self.r = (self.r & 0x80) | ((self.r as u64 + n) as u8 & 0x7F);
                continue;
            }
            bus.sync(self.cycles);
            self.step(bus);
            self.cycles += bus.take_wait() as u64;
        }
    }

    fn take_nmi<B: Z80Bus>(&mut self, bus: &mut B) {
        self.halted = false;
        self.iff1 = false;
        self.inc_r();
        let pc = self.pc;
        self.push(bus, pc);
        self.pc = 0x66;
        self.memptr = 0x66;
        self.cycles += 11;
    }

    fn take_int<B: Z80Bus>(&mut self, bus: &mut B) {
        let v = bus.int_ack(self.cycles);
        self.halted = false;
        self.iff1 = false;
        self.iff2 = false;
        self.inc_r();
        match self.im {
            2 => {
                let pc = self.pc;
                self.push(bus, pc);
                let vec = ((self.i as u16) << 8) | v as u16;
                self.pc = self.rd16(bus, vec);
                self.memptr = self.pc;
                self.cycles += 19;
            }
            1 => {
                let pc = self.pc;
                self.push(bus, pc);
                self.pc = 0x38;
                self.memptr = 0x38;
                self.cycles += 13;
            }
            _ => {
                if v & 0xC7 == 0xC7 {
                    let pc = self.pc;
                    self.push(bus, pc);
                    self.pc = (v & 0x38) as u16;
                    self.memptr = self.pc;
                    self.cycles += 13;
                } else {
                    // execute the byte on the data bus as an opcode
                    self.cycles += 2;
                    self.idx = 0;
                    self.exec_main(v, bus);
                }
            }
        }
    }

    /// Execute one instruction.
    pub fn step<B: Z80Bus>(&mut self, bus: &mut B) {
        let mut op = self.fetch_op(bus);
        self.idx = 0;
        loop {
            match op {
                0xDD | 0xFD => {
                    self.idx = if op == 0xDD { 1 } else { 2 };
                    self.cycles += 4;
                    op = self.fetch_op(bus);
                }
                _ => break,
            }
        }
        match op {
            0xCB => self.exec_cb(bus),
            0xED => {
                self.idx = 0;
                self.exec_ed(bus)
            }
            _ => self.exec_main(op, bus),
        }
    }

    fn exec_main<B: Z80Bus>(&mut self, op: u8, bus: &mut B) {
        self.cycles += CC_OP[op as usize] as u64;
        let x = op >> 6;
        let y = (op >> 3) & 7;
        let z = op & 7;
        let p = y >> 1;
        let q = y & 1;
        match x {
            0 => match z {
                0 => match y {
                    0 => {}
                    1 => {
                        let t = self.af();
                        self.set_af(self.af2);
                        self.af2 = t;
                    }
                    2 => {
                        let d = self.imm8(bus) as i8;
                        self.b = self.b.wrapping_sub(1);
                        if self.b != 0 {
                            self.pc = self.pc.wrapping_add(d as i16 as u16);
                            self.memptr = self.pc;
                            self.cycles += 5;
                        }
                    }
                    3 => {
                        let d = self.imm8(bus) as i8;
                        self.pc = self.pc.wrapping_add(d as i16 as u16);
                        self.memptr = self.pc;
                    }
                    _ => {
                        let d = self.imm8(bus) as i8;
                        if self.cond(y - 4) {
                            self.pc = self.pc.wrapping_add(d as i16 as u16);
                            self.memptr = self.pc;
                            self.cycles += 5;
                        }
                    }
                },
                1 => {
                    if q == 0 {
                        let v = self.imm16(bus);
                        self.set_rp(p, v);
                    } else {
                        let a = self.xhl();
                        let v = self.rp(p);
                        let r = self.add16(a, v);
                        self.set_xhl(r);
                    }
                }
                2 => match (q, p) {
                    (0, 0) => {
                        let a = self.bc();
                        bus.write(a, self.a);
                        self.memptr = ((a.wrapping_add(1)) & 0xFF) | ((self.a as u16) << 8);
                    }
                    (0, 1) => {
                        let a = self.de();
                        bus.write(a, self.a);
                        self.memptr = ((a.wrapping_add(1)) & 0xFF) | ((self.a as u16) << 8);
                    }
                    (0, 2) => {
                        let a = self.imm16(bus);
                        let v = self.xhl();
                        self.wr16(bus, a, v);
                        self.memptr = a.wrapping_add(1);
                    }
                    (0, _) => {
                        let a = self.imm16(bus);
                        bus.write(a, self.a);
                        self.memptr = ((a.wrapping_add(1)) & 0xFF) | ((self.a as u16) << 8);
                    }
                    (_, 0) => {
                        let a = self.bc();
                        self.a = bus.read(a);
                        self.memptr = a.wrapping_add(1);
                    }
                    (_, 1) => {
                        let a = self.de();
                        self.a = bus.read(a);
                        self.memptr = a.wrapping_add(1);
                    }
                    (_, 2) => {
                        let a = self.imm16(bus);
                        let v = self.rd16(bus, a);
                        self.set_xhl(v);
                        self.memptr = a.wrapping_add(1);
                    }
                    _ => {
                        let a = self.imm16(bus);
                        self.a = bus.read(a);
                        self.memptr = a.wrapping_add(1);
                    }
                },
                3 => {
                    let v = self.rp(p);
                    self.set_rp(p, if q == 0 { v.wrapping_add(1) } else { v.wrapping_sub(1) });
                }
                4 | 5 => {
                    if y == 6 {
                        let a = self.ea(bus);
                        let v = bus.read(a);
                        let r = if z == 4 { self.inc8(v) } else { self.dec8(v) };
                        bus.write(a, r);
                    } else {
                        let v = self.reg(y);
                        let r = if z == 4 { self.inc8(v) } else { self.dec8(v) };
                        self.set_reg(y, r);
                    }
                }
                6 => {
                    if y == 6 {
                        let a = self.ea(bus);
                        if self.idx != 0 {
                            self.cycles -= 3; // LD (IX+d),n = 19
                        }
                        let n = self.imm8(bus);
                        bus.write(a, n);
                    } else {
                        let n = self.imm8(bus);
                        self.set_reg(y, n);
                    }
                }
                _ => match y {
                    0 => {
                        self.a = self.a.rotate_left(1);
                        self.f = (self.f & (SF | ZF | PF)) | (self.a & (YF | XF | CF));
                    }
                    1 => {
                        let c = self.a & 1;
                        self.a = self.a.rotate_right(1);
                        self.f = (self.f & (SF | ZF | PF)) | (self.a & (YF | XF)) | c;
                    }
                    2 => {
                        let c = self.a >> 7;
                        self.a = (self.a << 1) | (self.f & CF);
                        self.f = (self.f & (SF | ZF | PF)) | (self.a & (YF | XF)) | c;
                    }
                    3 => {
                        let c = self.a & 1;
                        self.a = (self.a >> 1) | ((self.f & CF) << 7);
                        self.f = (self.f & (SF | ZF | PF)) | (self.a & (YF | XF)) | c;
                    }
                    4 => self.daa(),
                    5 => {
                        self.a = !self.a;
                        self.f = (self.f & (SF | ZF | PF | CF)) | HF | NF | (self.a & (YF | XF));
                    }
                    6 => self.f = (self.f & (SF | ZF | PF)) | CF | (self.a & (YF | XF)),
                    _ => {
                        self.f = ((self.f & (SF | ZF | PF | CF)) | ((self.f & CF) << 4) | (self.a & (YF | XF))) ^ CF;
                    }
                },
            },
            1 => {
                if op == 0x76 {
                    self.halted = true;
                } else if y == 6 {
                    let a = self.ea(bus);
                    let v = self.reg_plain(z);
                    bus.write(a, v);
                } else if z == 6 {
                    let a = self.ea(bus);
                    let v = bus.read(a);
                    self.set_reg_plain(y, v);
                } else {
                    let v = self.reg(z);
                    self.set_reg(y, v);
                }
            }
            2 => {
                let v = if z == 6 {
                    let a = self.ea(bus);
                    bus.read(a)
                } else {
                    self.reg(z)
                };
                self.alu(y, v);
            }
            _ => match z {
                0 => {
                    if self.cond(y) {
                        self.pc = self.pop(bus);
                        self.memptr = self.pc;
                        self.cycles += 6;
                    }
                }
                1 => {
                    if q == 0 {
                        let v = self.pop(bus);
                        self.set_rp2(p, v);
                    } else {
                        match p {
                            0 => {
                                self.pc = self.pop(bus);
                                self.memptr = self.pc;
                            }
                            1 => {
                                let (bc, de, hl) = (self.bc(), self.de(), self.hl());
                                self.set_bc(self.bc2);
                                self.set_de(self.de2);
                                self.set_hl(self.hl2);
                                self.bc2 = bc;
                                self.de2 = de;
                                self.hl2 = hl;
                            }
                            2 => self.pc = self.xhl(),
                            _ => self.sp = self.xhl(),
                        }
                    }
                }
                2 => {
                    let a = self.imm16(bus);
                    self.memptr = a;
                    if self.cond(y) {
                        self.pc = a;
                    }
                }
                3 => match y {
                    0 => {
                        let a = self.imm16(bus);
                        self.pc = a;
                        self.memptr = a;
                    }
                    1 => {} // CB prefix: only reachable via IM0 data bus
                    2 => {
                        let n = self.imm8(bus);
                        let port = ((self.a as u16) << 8) | n as u16;
                        bus.output(port, self.a, self.cycles);
                        self.memptr = ((n.wrapping_add(1)) as u16) | ((self.a as u16) << 8);
                    }
                    3 => {
                        let n = self.imm8(bus);
                        let port = ((self.a as u16) << 8) | n as u16;
                        self.a = bus.input(port, self.cycles);
                        self.memptr = port.wrapping_add(1);
                    }
                    4 => {
                        let sp = self.sp;
                        let v = self.rd16(bus, sp);
                        let x = self.xhl();
                        self.wr16(bus, sp, x);
                        self.set_xhl(v);
                        self.memptr = v;
                    }
                    5 => {
                        let (de, hl) = (self.de(), self.hl());
                        self.set_de(hl);
                        self.set_hl(de);
                    }
                    6 => {
                        self.iff1 = false;
                        self.iff2 = false;
                    }
                    _ => {
                        self.iff1 = true;
                        self.iff2 = true;
                        self.ei_pending = true;
                    }
                },
                4 => {
                    let a = self.imm16(bus);
                    self.memptr = a;
                    if self.cond(y) {
                        let pc = self.pc;
                        self.push(bus, pc);
                        self.pc = a;
                        self.cycles += 7;
                    }
                }
                5 => {
                    if q == 0 {
                        let v = self.rp2(p);
                        self.push(bus, v);
                    } else {
                        // p == 0: CALL nn (DD/ED/FD prefixes are handled in step)
                        let a = self.imm16(bus);
                        let pc = self.pc;
                        self.push(bus, pc);
                        self.pc = a;
                        self.memptr = a;
                    }
                }
                6 => {
                    let n = self.imm8(bus);
                    self.alu(y, n);
                }
                _ => {
                    let pc = self.pc;
                    self.push(bus, pc);
                    self.pc = (y * 8) as u16;
                    self.memptr = self.pc;
                }
            },
        }
    }

    fn exec_cb<B: Z80Bus>(&mut self, bus: &mut B) {
        if self.idx != 0 {
            // DD CB d op
            let d = self.imm8(bus) as i8;
            let op = self.imm8(bus);
            let a = self.xhl().wrapping_add(d as i16 as u16);
            self.memptr = a;
            let x = op >> 6;
            let y = (op >> 3) & 7;
            let z = op & 7;
            let v = bus.read(a);
            if x == 1 {
                self.cycles += 16; // 4 (prefix) + 16 = 20
                self.bit(y, v, (a >> 8) as u8);
                return;
            }
            self.cycles += 19; // 23 total
            let r = match x {
                0 => self.rot(y, v),
                2 => v & !(1 << y),
                _ => v | (1 << y),
            };
            bus.write(a, r);
            if z != 6 {
                self.set_reg_plain(z, r);
            }
            return;
        }
        let op = self.fetch_op(bus);
        let x = op >> 6;
        let y = (op >> 3) & 7;
        let z = op & 7;
        if z == 6 {
            let a = self.hl();
            let v = bus.read(a);
            if x == 1 {
                self.cycles += 12;
                let xy = (self.memptr >> 8) as u8;
                self.bit(y, v, xy);
                return;
            }
            self.cycles += 15;
            let r = match x {
                0 => self.rot(y, v),
                2 => v & !(1 << y),
                _ => v | (1 << y),
            };
            bus.write(a, r);
        } else {
            self.cycles += 8;
            let v = self.reg(z);
            match x {
                0 => {
                    let r = self.rot(y, v);
                    self.set_reg(z, r)
                }
                1 => self.bit(y, v, v),
                2 => self.set_reg(z, v & !(1 << y)),
                _ => self.set_reg(z, v | (1 << y)),
            }
        }
    }

    fn exec_ed<B: Z80Bus>(&mut self, bus: &mut B) {
        let op = self.fetch_op(bus);
        let x = op >> 6;
        let y = (op >> 3) & 7;
        let z = op & 7;
        let p = y >> 1;
        let q = y & 1;
        if x == 1 {
            match z {
                0 => {
                    self.cycles += 12;
                    let port = self.bc();
                    let v = bus.input(port, self.cycles);
                    self.memptr = port.wrapping_add(1);
                    self.f = (self.f & CF) | SZP[v as usize];
                    if y != 6 {
                        self.set_reg(y, v);
                    }
                }
                1 => {
                    self.cycles += 12;
                    let port = self.bc();
                    let v = if y == 6 { 0 } else { self.reg(y) };
                    bus.output(port, v, self.cycles);
                    self.memptr = port.wrapping_add(1);
                }
                2 => {
                    self.cycles += 15;
                    let v = self.rp(p);
                    if q == 0 { self.sbc16(v) } else { self.adc16(v) }
                }
                3 => {
                    self.cycles += 20;
                    let a = self.imm16(bus);
                    if q == 0 {
                        let v = self.rp(p);
                        self.wr16(bus, a, v);
                    } else {
                        let v = self.rd16(bus, a);
                        self.set_rp(p, v);
                    }
                    self.memptr = a.wrapping_add(1);
                }
                4 => {
                    self.cycles += 8;
                    let v = self.a;
                    self.a = 0;
                    self.a = self.sub8(v, 0);
                }
                5 => {
                    self.cycles += 14;
                    self.iff1 = self.iff2;
                    self.pc = self.pop(bus);
                    self.memptr = self.pc;
                    if y == 1 {
                        bus.reti();
                    }
                }
                6 => {
                    self.cycles += 8;
                    self.im = [0, 0, 1, 2, 0, 0, 1, 2][y as usize];
                }
                _ => match y {
                    0 => {
                        self.cycles += 9;
                        self.i = self.a;
                    }
                    1 => {
                        self.cycles += 9;
                        self.r = self.a;
                    }
                    2 | 3 => {
                        self.cycles += 9;
                        self.a = if y == 2 { self.i } else { self.r };
                        self.f = (self.f & CF) | SZ[self.a as usize] | if self.iff2 { PF } else { 0 };
                    }
                    4 | 5 => {
                        self.cycles += 18;
                        let a = self.hl();
                        let v = bus.read(a);
                        let nv = if y == 4 {
                            let n = (self.a << 4) | (v >> 4);
                            self.a = (self.a & 0xF0) | (v & 0x0F);
                            n
                        } else {
                            let n = (v << 4) | (self.a & 0x0F);
                            self.a = (self.a & 0xF0) | (v >> 4);
                            n
                        };
                        bus.write(a, nv);
                        self.memptr = a.wrapping_add(1);
                        self.f = (self.f & CF) | SZP[self.a as usize];
                    }
                    _ => self.cycles += 8,
                },
            }
            return;
        }
        if x == 2 && z <= 3 && y >= 4 {
            self.block(y, z, bus);
            return;
        }
        self.cycles += 8; // undefined ED xx acts as a 2-byte NOP
    }

    fn block<B: Z80Bus>(&mut self, y: u8, z: u8, bus: &mut B) {
        self.cycles += 16;
        let dec = y & 1 == 1;
        let rep = y >= 6;
        let step = |v: u16| if dec { v.wrapping_sub(1) } else { v.wrapping_add(1) };
        match z {
            0 => {
                // LDI/LDD/LDIR/LDDR
                let v = bus.read(self.hl());
                bus.write(self.de(), v);
                self.set_hl(step(self.hl()));
                self.set_de(step(self.de()));
                let bc = self.bc().wrapping_sub(1);
                self.set_bc(bc);
                let n = v.wrapping_add(self.a);
                self.f = (self.f & (SF | ZF | CF)) | (n & XF) | ((n << 4) & YF) | if bc != 0 { PF } else { 0 };
                if rep && bc != 0 {
                    self.pc = self.pc.wrapping_sub(2);
                    self.memptr = self.pc.wrapping_add(1);
                    self.cycles += 5;
                }
            }
            1 => {
                // CPI/CPD/CPIR/CPDR
                let v = bus.read(self.hl());
                let r = self.a.wrapping_sub(v);
                self.set_hl(step(self.hl()));
                let bc = self.bc().wrapping_sub(1);
                self.set_bc(bc);
                self.memptr = step(self.memptr);
                let h = (self.a ^ v ^ r) & HF;
                let n = r.wrapping_sub(if h != 0 { 1 } else { 0 });
                self.f = (self.f & CF)
                    | NF
                    | (SZ[r as usize] & (SF | ZF))
                    | h
                    | (n & XF)
                    | ((n << 4) & YF)
                    | if bc != 0 { PF } else { 0 };
                if rep && bc != 0 && r != 0 {
                    self.pc = self.pc.wrapping_sub(2);
                    self.memptr = self.pc.wrapping_add(1);
                    self.cycles += 5;
                }
            }
            2 => {
                // INI/IND/INIR/INDR
                let port = self.bc();
                let v = bus.input(port, self.cycles);
                bus.write(self.hl(), v);
                self.memptr = if dec { port.wrapping_sub(1) } else { port.wrapping_add(1) };
                self.set_hl(step(self.hl()));
                self.b = self.b.wrapping_sub(1);
                let cc = if dec { self.c.wrapping_sub(1) } else { self.c.wrapping_add(1) };
                self.io_block_flags(v, cc);
                if rep && self.b != 0 {
                    self.pc = self.pc.wrapping_sub(2);
                    self.cycles += 5;
                }
            }
            _ => {
                // OUTI/OUTD/OTIR/OTDR
                let v = bus.read(self.hl());
                self.b = self.b.wrapping_sub(1);
                let port = self.bc();
                bus.output(port, v, self.cycles);
                self.set_hl(step(self.hl()));
                self.memptr = if dec { port.wrapping_sub(1) } else { port.wrapping_add(1) };
                let l = self.l;
                self.io_block_flags(v, l);
                if rep && self.b != 0 {
                    self.pc = self.pc.wrapping_sub(2);
                    self.cycles += 5;
                }
            }
        }
    }

    fn io_block_flags(&mut self, v: u8, k8: u8) {
        let k = v as u16 + k8 as u16;
        self.f = SZ[self.b as usize]
            | if v & 0x80 != 0 { NF } else { 0 }
            | if k > 255 { HF | CF } else { 0 }
            | (SZP[((k as u8 & 7) ^ self.b) as usize] & PF);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestBus {
        mem: Vec<u8>,
        out: Vec<(u16, u8)>,
        limit: u64,
    }
    impl Z80Bus for TestBus {
        fn read(&mut self, a: u16) -> u8 {
            self.mem[a as usize]
        }
        fn write(&mut self, a: u16, v: u8) {
            self.mem[a as usize] = v
        }
        fn input(&mut self, _p: u16, _c: u64) -> u8 {
            0xFF
        }
        fn output(&mut self, p: u16, v: u8, _c: u64) {
            self.out.push((p, v))
        }
        fn int_ack(&mut self, _c: u64) -> u8 {
            0xFF
        }
        fn int_line(&self) -> bool {
            false
        }
        fn nmi_line(&self) -> bool {
            false
        }
        fn limit(&self) -> u64 {
            self.limit
        }
    }

    fn run(prog: &[u8], cycles: u64) -> (Z80, TestBus) {
        let mut bus = TestBus { mem: vec![0; 65536], out: vec![], limit: cycles };
        bus.mem[..prog.len()].copy_from_slice(prog);
        let mut z = Z80::new();
        z.sp = 0xF000;
        z.run(&mut bus);
        (z, bus)
    }

    #[test]
    fn arithmetic_and_flags() {
        // LD A,0x7F ; ADD A,1 ; HALT
        let (z, _) = run(&[0x3E, 0x7F, 0xC6, 0x01, 0x76], 20);
        assert_eq!(z.a, 0x80);
        assert_eq!(z.f & (SF | PF | HF | ZF | CF), SF | PF | HF);
        // LD A,0x15 ; ADD A,0x27 ; DAA
        let (z, _) = run(&[0x3E, 0x15, 0xC6, 0x27, 0x27, 0x76], 30);
        assert_eq!(z.a, 0x42);
        // SUB borrow: LD A,0 ; SUB 1
        let (z, _) = run(&[0x3E, 0x00, 0xD6, 0x01, 0x76], 20);
        assert_eq!(z.a, 0xFF);
        assert!(z.f & CF != 0 && z.f & NF != 0);
    }

    #[test]
    fn loops_and_calls() {
        // LD B,10 ; LD A,0 ; loop: INC A ; DJNZ loop ; OUT (0x55),A ; HALT
        let (z, bus) = run(&[0x06, 10, 0x3E, 0, 0x3C, 0x10, 0xFD, 0xD3, 0x55, 0x76], 1000);
        assert_eq!(z.a, 10);
        assert_eq!(bus.out, vec![(0x0A55, 10)]);
        // CALL 0x10 ; HALT ... at 0x10: LD A,0x42 ; RET
        let mut p = vec![0xCD, 0x10, 0x00, 0x76];
        p.resize(0x10, 0);
        p.extend_from_slice(&[0x3E, 0x42, 0xC9]);
        let (z, _) = run(&p, 100);
        assert_eq!(z.a, 0x42);
        assert_eq!(z.pc, 4);
        assert_eq!(z.sp, 0xF000);
    }

    #[test]
    fn index_and_block() {
        // LD IX,0x2000 ; LD (IX+5),0x99 ; LD A,(IX+5) ; HALT
        let (z, bus) = run(&[0xDD, 0x21, 0x00, 0x20, 0xDD, 0x36, 0x05, 0x99, 0xDD, 0x7E, 0x05, 0x76], 100);
        assert_eq!(bus.mem[0x2005], 0x99);
        assert_eq!(z.a, 0x99);
        // LDIR 4 bytes from 0x100 to 0x200
        let mut p = vec![0x21, 0x00, 0x01, 0x11, 0x00, 0x02, 0x01, 0x04, 0x00, 0xED, 0xB0, 0x76];
        p.resize(0x100, 0);
        p.extend_from_slice(&[1, 2, 3, 4]);
        let (z, bus) = run(&p, 200);
        assert_eq!(&bus.mem[0x200..0x204], &[1, 2, 3, 4]);
        assert_eq!(z.bc(), 0);
        // timing: LD HL,nn(10)+LD DE,nn(10)+LD BC,nn(10)+3*21+16 = 109, then HALT
        assert!(z.halted);
    }

    #[test]
    fn cycle_counts() {
        let (z, _) = run(&[0x00], 4); // NOP
        assert_eq!(z.cycles, 4);
        let (z, _) = run(&[0xDD, 0x7E, 0x00], 1); // LD A,(IX+0)
        assert_eq!(z.cycles, 19);
        let (z, _) = run(&[0xDD, 0xCB, 0x00, 0x46], 1); // BIT 0,(IX+0)
        assert_eq!(z.cycles, 20);
        let (z, _) = run(&[0xDD, 0xCB, 0x00, 0x06], 1); // RLC (IX+0)
        assert_eq!(z.cycles, 23);
        let (z, _) = run(&[0xDD, 0x34, 0x00], 1); // INC (IX+0)
        assert_eq!(z.cycles, 23);
        let (z, _) = run(&[0xDD, 0x36, 0x00, 0x00], 1); // LD (IX+0),n
        assert_eq!(z.cycles, 19);
        let (z, _) = run(&[0xED, 0xB0], 1); // LDIR with BC=0 -> wraps (21)
        assert_eq!(z.cycles, 21);
    }
}

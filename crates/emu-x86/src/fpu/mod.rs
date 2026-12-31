//! The FPU of the 486DX: the registers, and the x87 instructions. ([`i8087`] is the 8087
//! next to an 8086 or V30, with the same registers and arithmetic.)
//!
//! The arithmetic is in [`float`]. As on the chip, an exception that is not masked
//! only sets the error summary; the next FPU instruction that waits (or FWAIT) meets it
//! as exception 16 (CR0.NE = 1) or, as MS-DOS has it, as an interrupt from outside
//! (`ferr`), until which the CPU stands still.

pub mod dis;
pub mod float;
pub mod i8087;
#[cfg(test)]
mod tests;

use crate::i486::*;
use float::{Big, Class, Cx, F80, IE, OE, Op, Order, PE, UE};

const SF: u16 = 0x40;
const ES: u16 = 0x80;
const C0: u16 = 0x100;
const C1: u16 = 0x200;
const C2: u16 = 0x400;
const C3: u16 = 0x4000;
const BUSY: u16 = 0x8000;

/// An x87 error with nobody to take it as an exception (CR0.NE = 0): not a real vector,
/// the instruction waits for the interrupt.
pub(crate) const WAIT_FERR: Fault = Fault::plain(0xFF);
const MF: Fault = Fault::plain(16);

#[derive(Clone)]
pub struct Fpu {
    /// the registers in their places (not from the top of the stack)
    pub r: [F80; 8],
    /// a bit for each register that is empty
    pub empty: u8,
    pub top: u8,
    /// status word but for the top of the stack
    sw: u16,
    pub cw: u16,
    /// the last instruction and its operand
    ip: u32,
    cs: u16,
    op: u16,
    dp: u32,
    ds: u16,
    /// an 8087
    old: bool,
}

impl Default for Fpu {
    fn default() -> Self {
        Fpu { r: [F80::ZERO; 8], empty: 0xFF, top: 0, sw: 0, cw: 0x37F, ip: 0, cs: 0, op: 0, dp: 0, ds: 0, old: false }
    }
}

/// What an instruction does with the stack when it is through.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pop {
    No,
    One,
    Two,
}

impl Fpu {
    pub fn state(&mut self, s: &mut emu_core::StateIo) {
        for r in &mut self.r {
            s.f(&mut r.se);
            s.f(&mut r.m);
        }
        s.f(&mut self.empty);
        s.f(&mut self.top);
        s.f(&mut self.sw);
        s.f(&mut self.cw);
        s.f(&mut self.ip);
        s.f(&mut self.cs);
        s.f(&mut self.op);
        s.f(&mut self.dp);
        s.f(&mut self.ds);
        self.top &= 7;
    }

    /// FNINIT (the registers' contents stay; the 8087's condition codes too)
    fn init(&mut self) {
        let r = self.r;
        *self = if self.old {
            Fpu { r, old: true, cw: i8087::INIT_CW, sw: self.sw & (C0 | C1 | C2 | C3), ..Fpu::default() }
        } else {
            Fpu { r, ..Fpu::default() }
        };
    }

    pub fn status(&self) -> u16 {
        self.sw | (self.top as u16) << 11
    }
    fn set_status(&mut self, v: u16) {
        self.top = (v >> 11) as u8 & 7;
        self.sw = v & !0x3800;
        self.summary();
    }
    /// The error summary follows the flags and the masks.
    fn summary(&mut self) {
        let on = self.sw & !self.cw & 0x3F != 0;
        self.sw = self.sw & !(ES | BUSY) | if on { ES | BUSY } else { 0 };
    }
    /// An exception that is not masked waits to be taken.
    pub fn pending(&self) -> bool {
        self.sw & ES != 0
    }

    /// The tag word FNSTENV shows.
    fn tags(&self) -> u16 {
        (0..8).fold(0, |t, i| {
            let v = if self.empty >> i & 1 != 0 {
                3
            } else {
                match self.r[i].class() {
                    Class::Normal => 0,
                    Class::Zero => 1,
                    _ => 2,
                }
            };
            t | v << (i * 2)
        })
    }
    fn set_tags(&mut self, v: u16) {
        self.empty = (0..8).fold(0, |e, i| e | ((v >> (i * 2) & 3 == 3) as u8) << i);
    }

    fn at(&self, i: u8) -> usize {
        ((self.top + i) & 7) as usize
    }
    /// ST(i)
    pub fn st(&self, i: u8) -> F80 {
        self.r[self.at(i)]
    }
    pub fn is_empty(&self, i: u8) -> bool {
        self.empty >> self.at(i) & 1 != 0
    }
    fn set_st(&mut self, i: u8, v: F80) {
        let k = self.at(i);
        self.r[k] = v;
        self.empty &= !(1 << k);
    }
    fn free(&mut self, i: u8) {
        self.empty |= 1 << self.at(i);
    }
    fn pop(&mut self, p: Pop) {
        for _ in 0..p as u8 {
            self.free(0);
            self.top = (self.top + 1) & 7;
        }
    }
    fn push(&mut self, v: F80) {
        self.top = (self.top + 7) & 7;
        self.set_st(0, v);
    }

    fn cx(&self) -> Cx {
        let prec = match self.cw >> 8 & 3 {
            0 => 24,
            2 => 53,
            _ => 64,
        };
        Cx { rc: (self.cw >> 10) as u8 & 3, prec, mask: self.cw as u8 & 0x3F, ex: 0, up: false, small: false, old: self.old, projective: self.old && self.cw & 0x1000 == 0 }
    }
    fn set_cc(&mut self, cc: u16) {
        self.sw = self.sw & !(C0 | C1 | C2 | C3) | cc;
    }

    /// Takes over the exceptions; false: one of them (invalid, denormal, zero divide)
    /// leaves the operands as they are.
    fn note(&mut self, c: &Cx) -> bool {
        self.sw = self.sw & !C1 | c.ex as u16 | if c.up && c.ex & PE != 0 { C1 } else { 0 };
        self.summary();
        c.ex & !c.mask & 7 == 0
    }
    /// A register to read is empty (or one to fill is not: `over`). True: masked, go on
    /// with the default NaN.
    fn stack_fault(&mut self, over: bool) -> bool {
        self.sw = if self.old {
            // (it does not tell the stack from other invalid operations)
            self.sw | IE as u16
        } else {
            self.sw & !C1 | SF | IE as u16 | if over { C1 } else { 0 }
        };
        self.summary();
        self.cw & 1 != 0
    }
    /// ST(0) and ST(i) are there; else what an instruction with a result in ST(`to`)
    /// does about it.
    fn need(&mut self, i: u8, to: u8, p: Pop) -> bool {
        if !self.is_empty(0) && !self.is_empty(i) {
            return true;
        }
        if self.stack_fault(false) {
            self.set_st(to, F80::DEFAULT_NAN);
            self.pop(p);
        }
        false
    }

    /// Pushes a number that has just been made.
    fn load(&mut self, v: F80, c: &Cx) {
        if !self.is_empty(7) {
            if self.stack_fault(true) {
                self.push(F80::DEFAULT_NAN);
            }
        } else if self.note(c) {
            self.push(v);
        }
    }

    /// ST(to) = ST(0) op ST(i)
    fn arith(&mut self, op: Op, i: u8, to: u8, p: Pop) {
        if self.need(i, to, p) {
            let mut c = self.cx();
            let v = c.arith(op, self.st(0), self.st(i));
            if self.note(&c) {
                self.set_st(to, v);
                self.pop(p);
            }
        }
    }
    /// ST(0) = ST(0) op v
    fn arith_mem(&mut self, op: Op, v: F80, small: bool) {
        if self.need(0, 0, Pop::No) {
            let mut c = Cx { small, ..self.cx() };
            let v = c.arith(op, self.st(0), v);
            if self.note(&c) {
                self.set_st(0, v);
            }
        }
    }

    fn set_order(&mut self, o: Order) {
        self.set_cc(match o {
            Order::Greater => 0,
            Order::Less => C0,
            Order::Equal => C3,
            Order::Unordered => C0 | C2 | C3,
        });
    }
    /// Compares ST(0) with `v` (None: an empty register).
    fn compare(&mut self, v: Option<F80>, small: bool, quiet: bool, p: Pop) {
        let Some(v) = v.filter(|_| !self.is_empty(0)) else {
            let go = self.stack_fault(false);
            self.set_order(Order::Unordered);
            if go {
                self.pop(p);
            }
            return;
        };
        let mut c = Cx { small, ..self.cx() };
        let o = c.compare(self.st(0), v, quiet);
        let go = self.note(&c);
        self.set_order(o);
        if go {
            self.pop(p);
        }
    }
    fn reg(&self, i: u8) -> Option<F80> {
        if self.is_empty(i) { None } else { Some(self.st(i)) }
    }

    /// ST(0) = f(ST(0))
    fn unary(&mut self, f: impl Fn(&mut Cx, F80) -> F80) {
        if self.need(0, 0, Pop::No) {
            let mut c = self.cx();
            let v = f(&mut c, self.st(0));
            if self.note(&c) {
                self.set_st(0, v);
            }
        }
    }
    /// A trigonometric function: with C2 set the argument was too large.
    fn trig(&mut self, f: impl Fn(&mut Cx, F80) -> Option<(F80, Option<F80>)>, two: bool) {
        self.sw &= !C2;
        if self.is_empty(0) || (two && !self.is_empty(7)) {
            if self.stack_fault(!self.is_empty(0)) {
                self.set_st(0, F80::DEFAULT_NAN);
                if two {
                    self.push(F80::DEFAULT_NAN);
                }
            }
            return;
        }
        let mut c = self.cx();
        match f(&mut c, self.st(0)) {
            None => self.sw = self.sw & !C1 | C2,
            Some((v, w)) => {
                if self.note(&c) {
                    self.set_st(0, v);
                    if let Some(w) = w {
                        self.push(w);
                    }
                }
            }
        }
    }
    /// ST(1) = f(ST(0), ST(1)), and one off the stack.
    fn binary(&mut self, f: impl Fn(&mut Cx, F80, F80) -> F80) {
        if self.need(1, 1, Pop::One) {
            let mut c = self.cx();
            let v = f(&mut c, self.st(0), self.st(1));
            if self.note(&c) {
                self.set_st(1, v);
                self.pop(Pop::One);
            }
        }
    }

    fn examine(&mut self) {
        let v = self.st(0);
        let k = if self.is_empty(0) {
            C3 | C0
        } else {
            match v.class() {
                Class::Unsupported => 0,
                Class::Nan => C0,
                Class::Normal => C2,
                Class::Infinity => C2 | C0,
                Class::Zero => C3,
                Class::Denormal => C3 | C2,
            }
        };
        self.set_cc(k | if v.sign() { C1 } else { 0 });
    }

    fn rem(&mut self, nearest: bool) {
        self.sw &= !C2;
        if self.need(1, 0, Pop::No) {
            let mut c = self.cx();
            let (v, q) = c.rem(self.st(0), self.st(1), nearest);
            c.up = false;
            if self.note(&c) {
                self.set_st(0, v);
                if v.class() == Class::Nan {
                    return;
                }
                if self.old && q.is_none() {
                    // (the others are left as they are)
                    self.sw |= C2;
                    return;
                }
                let q = q.map_or(C2, |q| if q & 4 != 0 { C0 } else { 0 } | if q & 2 != 0 { C3 } else { 0 } | if q & 1 != 0 { C1 } else { 0 });
                self.set_cc(q);
            }
        }
    }

    fn extract(&mut self) {
        if self.is_empty(0) || !self.is_empty(7) {
            if self.stack_fault(!self.is_empty(0)) {
                self.set_st(0, F80::DEFAULT_NAN);
                self.push(F80::DEFAULT_NAN);
            }
            return;
        }
        let mut c = self.cx();
        let (e, m) = c.extract(self.st(0));
        if self.note(&c) {
            self.set_st(0, e);
            self.push(m);
        }
    }

    fn exchange(&mut self, i: u8) {
        if self.is_empty(0) || self.is_empty(i) {
            if !self.stack_fault(false) {
                return;
            }
            for k in [0, i] {
                if self.is_empty(k) {
                    self.set_st(k, F80::DEFAULT_NAN);
                }
            }
        } else {
            self.sw &= !C1;
        }
        let (a, b) = (self.st(0), self.st(i));
        self.set_st(0, b);
        self.set_st(i, a);
    }

    /// The instructions without a memory operand but for FNSTSW AX: the cycles, or None
    /// for a code that is none.
    fn register_op(&mut self, op: u8, m: u8) -> Option<u32> {
        let i = m & 7;
        let k = (m >> 3) & 7;
        let mut cyc = 4;
        match (op, k) {
            (0xD8 | 0xDC | 0xDE, 0 | 1 | 4..=7) => {
                let (o, n) = arith_op(k);
                let (to, p) = (if op == 0xD8 { 0 } else { i }, if op == 0xDE { Pop::One } else { Pop::No });
                self.arith(o, i, to, p);
                cyc = n;
            }
            (0xD8 | 0xDC, 2) => self.compare(self.reg(i), false, false, Pop::No),
            (0xD8 | 0xDC, 3) | (0xDE, 2) => self.compare(self.reg(i), false, false, Pop::One),
            (0xDE, 3) if i == 1 => {
                self.compare(self.reg(1), false, false, Pop::Two);
                cyc = 5;
            }
            (0xD9, 0) => match self.reg(i) {
                Some(v) => {
                    let c = self.cx();
                    self.load(v, &c);
                }
                None => {
                    // (nothing to load goes before no room for it)
                    if self.stack_fault(false) {
                        self.push(F80::DEFAULT_NAN);
                    }
                }
            },
            (0xD9 | 0xDD | 0xDF, 1) => self.exchange(i),
            (0xD9, 2) if i == 0 => cyc = 1,
            (0xD9, 4..=7) => return self.d9(m),
            (0xDA, 5) if i == 1 => {
                self.compare(self.reg(1), false, true, Pop::Two);
                cyc = 5;
            }
            (0xDB, 4) => match i {
                // FENI, FDISI and FSETPM of the older ones do nothing
                0 | 1 | 4 => cyc = 3,
                2 => {
                    self.sw &= !(0x3F | SF | ES | BUSY);
                    cyc = 7;
                }
                3 => {
                    self.init();
                    cyc = 17;
                }
                _ => return None,
            },
            (0xDD, 0) => {
                self.sw &= !C1;
                self.free(i);
                cyc = 3;
            }
            (0xDF, 0) => {
                self.sw &= !C1;
                self.free(i);
                self.pop(Pop::One);
                cyc = 3;
            }
            (0xDD | 0xD9, 2 | 3) | (0xDF, 2 | 3) => {
                let p = if op == 0xDD && k == 2 { Pop::No } else { Pop::One };
                if self.need(0, i, p) {
                    self.sw &= !C1;
                    self.set_st(i, self.st(0));
                    self.pop(p);
                }
                cyc = 3;
            }
            (0xDD, 4) => self.compare(self.reg(i), false, true, Pop::No),
            (0xDD, 5) => self.compare(self.reg(i), false, true, Pop::One),
            _ => return None,
        }
        Some(cyc)
    }

    fn d9(&mut self, m: u8) -> Option<u32> {
        let constant = |f: &mut Fpu, x: Big| {
            let mut c = f.cx();
            let v = c.constant(x);
            f.load(v, &c);
        };
        Some(match m {
            0xE0 | 0xE1 => {
                if self.need(0, 0, Pop::No) {
                    self.sw &= !C1;
                    let v = self.st(0);
                    self.set_st(0, if m == 0xE0 { v.neg() } else { v.abs() });
                }
                if m == 0xE0 { 6 } else { 3 }
            }
            0xE4 => {
                self.compare(Some(F80::ZERO), false, false, Pop::No);
                4
            }
            0xE5 => {
                self.examine();
                8
            }
            0xE8 | 0xEE => {
                let c = self.cx();
                self.load(if m == 0xE8 { F80::ONE } else { F80::ZERO }, &c);
                4
            }
            0xE9 => {
                constant(self, Big::LOG2T);
                8
            }
            0xEA => {
                constant(self, Big::LOG2E);
                8
            }
            0xEB => {
                constant(self, Big::PI);
                8
            }
            0xEC => {
                constant(self, Big::LOG10_2);
                8
            }
            0xED => {
                constant(self, Big::LN2);
                8
            }
            0xF0 => {
                self.unary(|c, v| c.exp2m1(v));
                200
            }
            0xF1 => {
                self.binary(|c, x, y| c.log2(x, y, false));
                250
            }
            0xF2 => {
                self.trig(|c, v| c.tan(v).map(|t| (t, Some(if t.class() == Class::Nan { t } else { F80::ONE }))), true);
                240
            }
            0xF3 => {
                self.binary(|c, x, y| c.atan2(y, x));
                260
            }
            0xF4 => {
                self.extract();
                18
            }
            0xF5 => {
                self.rem(true);
                85
            }
            0xF6 | 0xF7 => {
                self.sw &= !C1;
                self.top = if m == 0xF6 { self.top + 7 } else { self.top + 1 } & 7;
                3
            }
            0xF8 => {
                self.rem(false);
                85
            }
            0xF9 => {
                self.binary(|c, x, y| c.log2(x, y, true));
                280
            }
            0xFA => {
                self.unary(|c, v| c.sqrt(v));
                85
            }
            0xFB => {
                self.trig(|c, v| c.sincos(v).map(|(s, o)| (s, Some(o))), true);
                300
            }
            0xFC => {
                self.unary(|c, v| c.round_int(v));
                25
            }
            0xFD => {
                if self.need(1, 0, Pop::No) {
                    let mut c = self.cx();
                    let v = c.scale(self.st(0), self.st(1));
                    if self.note(&c) {
                        self.set_st(0, v);
                    }
                }
                31
            }
            0xFE => {
                self.trig(|c, v| c.sin(v).map(|s| (s, None)), false);
                260
            }
            0xFF => {
                self.trig(|c, v| c.cos(v).map(|s| (s, None)), false);
                260
            }
            _ => return None,
        })
    }
}

/// What an instruction with a memory operand reads there, in bytes; 0: it stores. (Without
/// the control words and the images of FSAVE and FSTENV.)
fn mem_reads(op: u8, k: u8) -> u32 {
    match (op, k) {
        (0xDB, 5) | (0xDF, 4) => 10,
        (0xDF, 5) => 8,
        _ if op & 1 == 0 || k == 0 => [4, 4, 8, 2][(op >> 1 & 3) as usize],
        _ => 0,
    }
}

/// The 486's cycles for one.
fn mem_cycles(op: u8, k: u8) -> u32 {
    let int = op & 2 != 0;
    match (op, k) {
        _ if op & 1 == 0 => (if int { 13 } else { 1 }) + if k & 6 == 2 { 4 } else { arith_op(k).1 },
        (_, 0) => if int { 13 } else { 3 },
        (0xDB, 5 | 7) => 6,
        (0xDF, 4) => 75,
        (0xDF, 5) => 14,
        (0xDF, 6) => 175,
        (0xD9 | 0xDD, _) => 7,
        _ => 30,
    }
}

/// What a store writes, and what it does then.
struct Stored {
    v: u128,
    n: u32,
    /// it is written (not with some of the exceptions not masked)
    store: bool,
    /// there was nothing in ST(0)
    empty: bool,
    pop: Pop,
    c: Cx,
}

impl Fpu {
    /// A number in memory: 32 bit real, 32 bit integer, 64 bit real, 16 bit integer (and
    /// whether it was denormal).
    fn number(kind: u8, v: u128) -> (F80, bool) {
        match kind & 3 {
            0 => F80::from_f32(v as u32),
            1 => (F80::from_i64(v as i32 as i64), false),
            2 => F80::from_f64(v as u64),
            _ => (F80::from_i64(v as i16 as i64), false),
        }
    }

    /// An instruction with the operand `v` out of memory.
    fn mem_in(&mut self, op: u8, k: u8, v: u128) {
        let kind = (op >> 1) & 3;
        if op & 1 == 0 {
            let (v, small) = Fpu::number(kind, v);
            match k {
                2 | 3 => self.compare(Some(v), small, false, if k == 2 { Pop::No } else { Pop::One }),
                _ => self.arith_mem(arith_op(k).0, v, small),
            }
            return;
        }
        let mut c = self.cx();
        match (op, k) {
            (0xDB, 5) => self.load(F80::from_bits(v), &c),
            (0xDF, 4) => self.load(Cx::from_bcd(v.to_le_bytes()[..10].try_into().unwrap()), &c),
            (0xDF, 5) => self.load(F80::from_i64(v as i64), &c),
            _ => {
                let (v, small) = Fpu::number(kind, v);
                // a real number is made fit for 80 bits: a signalling NaN is not taken, a
                // denormal one always is
                let v = c.widened(v);
                let room = self.is_empty(7);
                self.load(v, &c);
                if small && room {
                    self.sw |= float::DE as u16;
                    self.summary();
                }
            }
        }
    }

    /// One that stores: what goes to memory. [`Fpu::mem_stored`] ends it.
    fn mem_out(&self, op: u8, k: u8) -> Stored {
        let kind = (op >> 1) & 3;
        let (n, pop) = match (op, k) {
            (0xDB, 7) | (0xDF, 6) => (10, Pop::One),
            (0xDF, 7) => (8, Pop::One),
            _ => ([4, 4, 8, 2][kind as usize], if k == 3 { Pop::One } else { Pop::No }),
        };
        let empty = self.is_empty(0);
        let a = if empty { F80::DEFAULT_NAN } else { self.st(0) };
        let mut c = self.cx();
        let v: u128 = match (op, k) {
            (0xDB, 7) => a.bits(),
            (0xDF, 6) => {
                let mut w = [0; 16];
                w[..10].copy_from_slice(&c.to_bcd(a));
                u128::from_le_bytes(w)
            }
            (0xD9, _) => c.to_f32(a) as u128,
            (0xDD, _) => c.to_f64(a) as u128,
            _ => c.to_int(a, n * 8) as u128,
        };
        // nothing is stored with these not masked
        let store = if empty { self.cw & 1 != 0 } else { c.ex & !c.mask & (IE | OE | UE) == 0 };
        Stored { v, n, store, empty, pop, c }
    }
    fn mem_stored(&mut self, o: &Stored) {
        if o.empty {
            if self.stack_fault(false) {
                self.pop(o.pop);
            }
            return;
        }
        self.note(&o.c);
        if o.store {
            self.pop(o.pop);
        }
    }

    /// The registers, for the debugger.
    pub fn shown(&self) -> String {
        let mut s = format!("CW={:04X} SW={:04X}", self.cw, self.status());
        for i in (0..8).filter(|i| !self.is_empty(*i)) {
            let v = self.st(i);
            s.push_str(&format!(" ST{}={:?} ({:e})", i, v, v.to_f64_lossy()));
        }
        s
    }
}

fn arith_op(k: u8) -> (Op, u32) {
    match k {
        0 => (Op::Add, 10),
        1 => (Op::Mul, 16),
        4 => (Op::Sub, 10),
        5 => (Op::SubR, 10),
        6 => (Op::Div, 73),
        _ => (Op::DivR, 73),
    }
}

impl I486 {
    /// FWAIT, and what the instructions that wait do first.
    pub(crate) fn fpu_wait(&mut self) -> R<()> {
        if self.fpu.pending() {
            if self.cr0 & CR0_NE != 0 {
                return Err(MF);
            }
            if !self.ignne {
                return Err(WAIT_FERR);
            }
        }
        Ok(())
    }
    /// The FERR# pin.
    pub fn ferr(&self) -> bool {
        self.has_fpu && self.cr0 & CR0_NE == 0 && self.fpu.pending() && !self.ignne
    }
    /// (After a reset of the machine, which takes the line back itself.)
    pub(crate) fn clear_ferr(&mut self) {
        self.ferr_was = false;
    }
    pub(crate) fn tell_ferr<B: Bus486>(&mut self, b: &mut B) {
        self.ignne &= self.fpu.pending();
        let on = self.ferr();
        if on != self.ferr_was {
            self.ferr_was = on;
            b.ferr(on);
        }
    }

    fn mem80<B: Bus486>(&mut self, b: &mut B, off: u32) -> R<F80> {
        let lo = self.mem_at(b, off, 4)?;
        let hi = self.mem_at(b, off + 4, 4)?;
        let se = self.mem_at(b, off + 8, 2)? as u16;
        Ok(F80 { se, m: (hi as u64) << 32 | lo as u64 })
    }
    fn mem64<B: Bus486>(&mut self, b: &mut B) -> R<u64> {
        let lo = self.mem_at(b, 0, 4)?;
        Ok((self.mem_at(b, 4, 4)? as u64) << 32 | lo as u64)
    }
    fn put_mem<B: Bus486>(&mut self, b: &mut B, off: u32, v: u32, n: u32) -> R<()> {
        let ea = self.ea.wrapping_add(off);
        self.wr(b, self.ea_seg, if self.a32 { ea } else { ea & 0xFFFF }, v, n)
    }
    /// The bytes of `v`, `n` of them.
    fn put_wide<B: Bus486>(&mut self, b: &mut B, off: u32, v: u128, n: u32) -> R<()> {
        // the far end first, so that a fault comes before anything is written
        let mut at = n;
        while at > 0 {
            let k = if at & 3 != 0 { 2 } else { 4 };
            at -= k;
            self.put_mem(b, off + at, (v >> (at * 8)) as u32 & mask(k), k)?;
        }
        Ok(())
    }

    /// D8h-DFh with the FPU there.
    pub(crate) fn esc<B: Bus486>(&mut self, b: &mut B, op: u8) -> R<()> {
        let m = self.modrm;
        if m >= 0xC0 {
            if (op, m) == (0xDF, 0xE0) {
                let v = self.fpu.status() as u32;
                self.set(0, 2, v);
                self.cyc += 3;
                return Ok(());
            }
            let control = matches!((op, m), (0xDB, 0xE0..=0xE4));
            if !control {
                self.fpu_wait()?;
                // (also a code that is none leaves its trace nowhere)
                let old = (self.fpu.ip, self.fpu.cs, self.fpu.op);
                self.fpu_note(op);
                if let Some(n) = self.fpu.register_op(op, m) {
                    self.cyc += n;
                    return Ok(());
                }
                (self.fpu.ip, self.fpu.cs, self.fpu.op) = old;
                return Err(UD);
            }
            self.cyc += self.fpu.register_op(op, m).ok_or(UD)?;
            return Ok(());
        }
        let k = (m >> 3) & 7;
        match (op, k) {
            (0xD9, 4) => {
                self.fpu_wait()?;
                self.load_env(b)?;
                self.cyc += 44;
            }
            (0xD9, 5) => {
                self.fpu_wait()?;
                self.fpu.cw = self.mem_at(b, 0, 2)? as u16 & 0x1F3F | 0x40;
                self.fpu.summary();
                self.cyc += 4;
            }
            (0xD9, 6) => {
                self.store_env(b)?;
                // all masked from now on
                self.fpu.cw |= 0x3F;
                self.fpu.summary();
                self.cyc += 67;
            }
            (0xD9, 7) => {
                let v = self.fpu.cw as u32;
                self.put_mem(b, 0, v, 2)?;
                self.cyc += 3;
            }
            (0xDD, 4) => {
                self.fpu_wait()?;
                let at = if self.o32 { 28 } else { 14 };
                let mut r = [F80::ZERO; 8];
                for (i, r) in r.iter_mut().enumerate() {
                    *r = self.mem80(b, at + i as u32 * 10)?;
                }
                self.load_env(b)?;
                for (i, r) in r.into_iter().enumerate() {
                    let k = self.fpu.at(i as u8);
                    self.fpu.r[k] = r;
                }
                self.cyc += 131;
            }
            (0xDD, 6) => {
                let at = if self.o32 { 28 } else { 14 };
                for i in 0..8 {
                    let r = self.fpu.st(i);
                    self.put_wide(b, at + i as u32 * 10, r.bits(), 10)?;
                }
                self.store_env(b)?;
                self.fpu.init();
                self.cyc += 154;
            }
            (0xDD, 7) => {
                let v = self.fpu.status() as u32;
                self.put_mem(b, 0, v, 2)?;
                self.cyc += 3;
            }
            (0xD9 | 0xDB | 0xDD | 0xDF, 1) | (0xDB, 4 | 6) | (0xDD, 5) => return Err(UD),
            _ => {
                self.fpu_wait()?;
                self.fpu_mem(b, op, k)?;
                self.fpu_note(op);
                self.fpu.dp = self.ea;
                self.fpu.ds = self.seg[self.ea_seg].sel;
            }
        }
        Ok(())
    }

    /// Where the last instruction was, for FNSTENV.
    fn fpu_note(&mut self, op: u8) {
        self.fpu.ip = self.start_eip();
        self.fpu.cs = self.seg[CS].sel;
        self.fpu.op = (op as u16 & 7) << 8 | self.modrm as u16;
    }

    fn fpu_mem<B: Bus486>(&mut self, b: &mut B, op: u8, k: u8) -> R<()> {
        self.cyc += mem_cycles(op, k);
        let n = mem_reads(op, k);
        if n != 0 {
            let v = match n {
                8 => self.mem64(b)? as u128,
                10 => self.mem80(b, 0)?.bits(),
                _ => self.mem_at(b, 0, n)? as u128,
            };
            self.fpu.mem_in(op, k, v);
            return Ok(());
        }
        let o = self.fpu.mem_out(op, k);
        if o.store {
            self.put_wide(b, 0, o.v, o.n)?;
        }
        self.fpu.mem_stored(&o);
        Ok(())
    }

    fn store_env<B: Bus486>(&mut self, b: &mut B) -> R<()> {
        let f = &self.fpu;
        let (cw, sw, tw) = (f.cw as u32, f.status() as u32, f.tags() as u32);
        let (ip, cs, op, dp, ds) = (f.ip, f.cs as u32, f.op as u32, f.dp, f.ds as u32);
        let prot = self.prot();
        let (lip, ldp) = (ip.wrapping_add(cs << 4), dp.wrapping_add(ds << 4));
        if self.o32 {
            let v = if prot {
                [ip, cs | op << 16, dp, ds | 0xFFFF_0000]
            } else {
                [lip & 0xFFFF, (lip >> 16) << 12 | op, ldp & 0xFFFF, (ldp >> 16) << 12]
            };
            let h = 0xFFFF_0000;
            let v = [cw | h, sw | h, tw | h, v[0], v[1], v[2], v[3]];
            for (i, w) in v.into_iter().enumerate().rev() {
                self.put_mem(b, i as u32 * 4, w, 4)?;
            }
        } else {
            let v = if prot { [ip, cs, dp, ds] } else { [lip, (lip >> 4) & 0xF000 | op, ldp, (ldp >> 4) & 0xF000] };
            for (i, w) in [cw, sw, tw, v[0], v[1], v[2], v[3]].into_iter().enumerate().rev() {
                self.put_mem(b, i as u32 * 2, w & 0xFFFF, 2)?;
            }
        }
        Ok(())
    }

    fn load_env<B: Bus486>(&mut self, b: &mut B) -> R<()> {
        let n = if self.o32 { 4 } else { 2 };
        let mut v = [0; 7];
        for (i, v) in v.iter_mut().enumerate() {
            *v = self.mem_at(b, i as u32 * n, n)?;
        }
        let prot = self.prot();
        let f = &mut self.fpu;
        f.cw = v[0] as u16 & 0x1F3F | 0x40;
        f.set_tags(v[2] as u16);
        f.set_status(v[1] as u16);
        if prot {
            f.ip = v[3];
            f.cs = v[4] as u16;
            f.dp = v[5];
            f.ds = v[6] as u16;
            if n == 4 {
                f.op = (v[4] >> 16) as u16 & 0x7FF;
            }
        } else {
            // linear addresses
            let high = |w: u32| if n == 4 { (w >> 12 & 0xFFFF) << 16 } else { (w >> 12) << 16 };
            f.ip = v[3] & 0xFFFF | high(v[4]);
            f.dp = v[5] & 0xFFFF | high(v[6]);
            (f.cs, f.ds) = (0, 0);
            f.op = v[4] as u16 & 0x7FF;
        }
        Ok(())
    }
}

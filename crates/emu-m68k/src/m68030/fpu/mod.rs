//! The MC68882 floating point coprocessor, as coprocessor 1 of the MC68030.
//!
//! All its instructions, data formats (packed decimal too), rounding modes and
//! precisions, condition codes and exceptions. An exception that is enabled is taken,
//! as on the chip, before the next instruction of the FPU (after the instruction
//! itself for FMOVE to memory).
//!
//! What the chip rounds exactly is exact here. The transcendental functions are
//! rounded from more digits than the chip has, so their last bits can differ from it.
//!
//! The times are the MC68882's by its manual, without the finer overlaps: the
//! processor goes on while the FPU works, and waits for it at the next instruction.

pub mod decimal;
pub mod float;
pub mod func;
#[cfg(test)]
mod tests;

use super::*;
use float::{Env, Fp, Kind, Round, BSUN, DOUBLE, DZ, EXTENDED, INEX1, INEX2, OPERR, OVFL, SHORT, SINGLE, SNAN, UNFL};
use func::Fun;

// condition codes in the FPSR
const CC_N: u32 = 1 << 27;
const CC_Z: u32 = 1 << 26;
const CC_I: u32 = 1 << 25;
const CC_NAN: u32 = 1 << 24;

const V_BSUN: u32 = 48;
const V_TRAPCC: u32 = 7;

/// The state frame of FSAVE: version 1Fh, 38h bytes after the format word.
const IDLE: u32 = 0x1F38_0000;
const IDLE_LEN: u32 = 0x3C;
/// In its last long word: no exception waits.
const NO_PENDING: u32 = 1 << 27;

#[derive(Clone)]
pub struct Fpu {
    pub fp: [Fp; 8],
    pub fpcr: u32,
    pub fpsr: u32,
    pub fpiar: u32,
    /// Nothing has been done since the reset: FSAVE makes a null frame.
    fresh: bool,
    /// An exception waits for the next instruction.
    pending: bool,
    /// The operand of the last one.
    operand: Fp,
    /// When the FPU is through with what it is doing.
    free: u64,
}

impl Default for Fpu {
    fn default() -> Fpu {
        Fpu { fp: [Fp::NAN; 8], fpcr: 0, fpsr: 0, fpiar: 0, fresh: true, pending: false, operand: Fp::zero(false), free: 0 }
    }
}

impl Fpu {
    pub fn state(&mut self, s: &mut emu_core::StateIo) {
        for r in self.fp.iter_mut().chain([&mut self.operand]) {
            s.f(&mut r.se);
            s.f(&mut r.m);
        }
        s.f(&mut self.fpcr);
        s.f(&mut self.fpsr);
        s.f(&mut self.fpiar);
        s.f(&mut self.fresh);
        s.f(&mut self.pending);
        s.f(&mut self.free);
    }

    fn env(&self) -> Env {
        let mode = [Round::Nearest, Round::Zero, Round::Minus, Round::Plus][(self.fpcr >> 4 & 3) as usize];
        let prec = [EXTENDED, SINGLE, DOUBLE, EXTENDED][(self.fpcr >> 6 & 3) as usize];
        Env { mode, prec, exc: 0 }
    }

    /// The exceptions of an instruction into the FPSR; whether one is enabled.
    fn note(&mut self, exc: u32) -> bool {
        self.fpsr = self.fpsr & !0xFF00 | exc;
        self.accrue(exc);
        exc & self.fpcr & 0xFF00 != 0
    }
    fn accrue(&mut self, exc: u32) {
        let mut a = 0;
        if exc & (BSUN | SNAN | OPERR) != 0 {
            a |= 0x80;
        }
        if exc & OVFL != 0 {
            a |= 0x40;
        }
        if exc & UNFL != 0 && exc & INEX2 != 0 {
            a |= 0x20;
        }
        if exc & DZ != 0 {
            a |= 0x10;
        }
        if exc & (INEX1 | INEX2 | OVFL) != 0 {
            a |= 0x08;
        }
        self.fpsr |= a;
    }

    /// The vector of the most urgent exception enabled.
    fn vector(&self) -> u32 {
        const BY: [(u32, u32); 7] = [(SNAN, 54), (OPERR, 52), (OVFL, 53), (UNFL, 51), (DZ, 50), (INEX2, 49), (INEX1, 49)];
        let e = self.fpsr & self.fpcr;
        BY.iter().find(|x| e & x.0 != 0).map_or(V_BSUN, |x| x.1)
    }

    fn set_cc(&mut self, r: Fp) {
        let cc = match r.kind() {
            Kind::Zero => CC_Z,
            Kind::Inf => CC_I,
            Kind::Nan => CC_NAN,
            Kind::Num(_) => 0,
        };
        self.fpsr = self.fpsr & 0x00FF_FFFF | cc | if r.sign() { CC_N } else { 0 };
    }

    fn test(&self, cond: u32) -> bool {
        let f = |m: u32| self.fpsr & m != 0;
        let (n, z, nan) = (f(CC_N), f(CC_Z), f(CC_NAN));
        let r = match cond & 7 {
            0 => false,
            1 => z,
            2 => !(nan || z || n),
            3 => z || !(nan || n),
            4 => n && !(nan || z),
            5 => z || (n && !nan),
            6 => !(nan || z),
            _ => !nan,
        };
        // the other eight are the opposites, from the end
        if cond & 8 == 0 { r } else { !Fpu::test(self, 15 - (cond & 15)) }
    }
}

/// The data formats, as instructions number them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Fmt {
    L,
    S,
    X,
    P,
    W,
    D,
    B,
}

impl Fmt {
    fn new(n: u32) -> Option<Fmt> {
        [Fmt::L, Fmt::S, Fmt::X, Fmt::P, Fmt::W, Fmt::D, Fmt::B].get(n as usize).copied()
    }
    fn bytes(self) -> u32 {
        match self {
            Fmt::B => 1,
            Fmt::W => 2,
            Fmt::L | Fmt::S => 4,
            Fmt::D => 8,
            Fmt::X | Fmt::P => 12,
        }
    }
}

/// The instructions of one or two operands, by the lowest bits of the command word.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Op {
    Move,
    Int,
    Intrz,
    Sqrt,
    Fun(Fun),
    Abs,
    Neg,
    Getexp,
    Getman,
    Div,
    Mod,
    Add,
    Mul,
    Sgldiv,
    Rem,
    Scale,
    Sglmul,
    Sub,
    Sincos(usize),
    Cmp,
    Tst,
}

impl Op {
    /// With the MC68882's cycles from register to register.
    fn decode(n: u32) -> Option<(Op, u32)> {
        Some(match n {
            0x00 => (Op::Move, 21),
            0x01 => (Op::Int, 58),
            0x02 => (Op::Fun(Fun::Sinh), 690),
            0x03 => (Op::Intrz, 58),
            0x04 => (Op::Sqrt, 110),
            0x06 => (Op::Fun(Fun::Lognp1), 574),
            0x08 => (Op::Fun(Fun::Etoxm1), 548),
            0x09 => (Op::Fun(Fun::Tanh), 664),
            0x0A => (Op::Fun(Fun::Atan), 406),
            0x0C => (Op::Fun(Fun::Asin), 584),
            0x0D => (Op::Fun(Fun::Atanh), 696),
            0x0E => (Op::Fun(Fun::Sin), 394),
            0x0F => (Op::Fun(Fun::Tan), 476),
            0x10 => (Op::Fun(Fun::Etox), 500),
            0x11 => (Op::Fun(Fun::Twotox), 570),
            0x12 => (Op::Fun(Fun::Tentox), 570),
            0x14 => (Op::Fun(Fun::Logn), 528),
            0x15 => (Op::Fun(Fun::Log10), 584),
            0x16 => (Op::Fun(Fun::Log2), 584),
            0x18 => (Op::Abs, 38),
            0x19 => (Op::Fun(Fun::Cosh), 610),
            0x1A => (Op::Neg, 38),
            0x1C => (Op::Fun(Fun::Acos), 628),
            0x1D => (Op::Fun(Fun::Cos), 394),
            0x1E => (Op::Getexp, 48),
            0x1F => (Op::Getman, 34),
            0x20 => (Op::Div, 108),
            0x21 => (Op::Mod, 72),
            0x22 => (Op::Add, 56),
            0x23 => (Op::Mul, 76),
            0x24 => (Op::Sgldiv, 74),
            0x25 => (Op::Rem, 102),
            0x26 => (Op::Scale, 44),
            0x27 => (Op::Sglmul, 64),
            0x28 => (Op::Sub, 56),
            0x30..=0x37 => (Op::Sincos((n & 7) as usize), 454),
            0x38 => (Op::Cmp, 38),
            0x3A => (Op::Tst, 36),
            _ => return None,
        })
    }
    fn dyadic(self) -> bool {
        matches!(self, Op::Div | Op::Mod | Op::Add | Op::Mul | Op::Sgldiv | Op::Rem | Op::Scale | Op::Sglmul | Op::Sub | Op::Cmp)
    }
}

impl Fpu {
    /// An instruction on a source operand and register `dn`. `exc`: what loading the
    /// operand met.
    fn operate(&mut self, op: Op, src: Fp, dn: usize, exc: u32) {
        let dst = self.fp[dn];
        let mut env = Env { exc, ..self.env() };
        let mut cos = None;
        let snan = src.is_snan() || (op.dyadic() && dst.is_snan());
        if snan {
            env.exc |= SNAN;
        }
        let nan = if op.dyadic() && dst.is_nan() { Some(dst.quiet()) } else if src.is_nan() { Some(src.quiet()) } else { None };
        let r = if let Some(n) = nan {
            cos = Some(n);
            n
        } else {
            match op {
                Op::Move => env.fit(src),
                Op::Int => env.int(src, env.mode),
                Op::Intrz => env.int(src, Round::Zero),
                Op::Sqrt => env.sqrt(src),
                Op::Fun(f) => env.fun(f, src),
                Op::Abs => env.fit(src.abs()),
                Op::Neg => env.fit(src.neg()),
                Op::Getexp | Op::Getman => match src.kind() {
                    Kind::Num(n) if op == Op::Getexp => Fp::from_int(n.e as i64),
                    Kind::Num(n) => env.pack(n.s, 0, (n.m as u128) << 64),
                    Kind::Zero => src,
                    _ => env.operr(),
                },
                Op::Div => env.div(dst, src, env.prec),
                Op::Sgldiv => env.div(dst, src, SHORT),
                Op::Mul => env.mul(dst, src, env.prec),
                Op::Sglmul => {
                    let cut = |a: Fp| match a.kind() {
                        Kind::Num(n) => {
                            let mut t = Env { mode: Round::Zero, prec: SHORT, exc: 0 };
                            t.pack(n.s, n.e, (n.m as u128) << 64)
                        }
                        _ => a,
                    };
                    env.mul(cut(dst), cut(src), SHORT)
                }
                Op::Add => env.add(dst, src),
                Op::Sub => env.add(dst, src.neg()),
                Op::Mod | Op::Rem => {
                    let (r, q) = env.rem(dst, src, op == Op::Rem);
                    self.fpsr = self.fpsr & !0x00FF_0000 | (q as u32) << 16;
                    r
                }
                Op::Scale => env.scale(dst, src),
                Op::Sincos(_) => {
                    let (s, c) = env.sin_cos(src);
                    cos = Some(c);
                    s
                }
                Op::Cmp => compare(dst, src),
                Op::Tst => src,
            }
        };
        self.set_cc(r);
        if self.note(env.exc) {
            self.pending = true;
            self.operand = src;
        }
        // these leave the register as it was when they are enabled
        if env.exc & self.fpcr & (SNAN | OPERR | DZ) != 0 || matches!(op, Op::Cmp | Op::Tst) {
            return;
        }
        if let (Op::Sincos(c), Some(v)) = (op, cos) {
            self.fp[c] = v;
        }
        self.fp[dn] = r;
    }
}

/// d - s for its sign alone (equal: a zero with d's sign).
fn compare(d: Fp, s: Fp) -> Fp {
    // a number of the order of the value
    let key = |a: Fp| -> i128 {
        let v = match a.kind() {
            Kind::Num(n) => ((n.e + 40000) as i128) << 64 | n.m as i128,
            Kind::Inf => i128::MAX,
            _ => 0,
        };
        if a.sign() { -v } else { v }
    };
    match key(d).cmp(&key(s)) {
        std::cmp::Ordering::Equal => Fp::zero(d.sign()),
        std::cmp::Ordering::Less => Fp::ONE.neg(),
        std::cmp::Ordering::Greater => Fp::ONE,
    }
}

impl M68030 {
    /// Wait until the FPU is through, and take an exception it has waiting.
    fn fpu_sync(&mut self) -> Res<()> {
        let now = self.cycles + self.cyc as u64;
        let f = self.fpu.as_mut().unwrap();
        self.cyc += f.free.saturating_sub(now) as u32;
        f.fresh = false;
        if std::mem::take(&mut f.pending) {
            return Err(Stop::Exc(f.vector(), 0, self.insn_pc));
        }
        Ok(())
    }

    /// The FPU works for so long; the processor goes on.
    fn fpu_busy(&mut self, cycles: u32) {
        self.fpu.as_mut().unwrap().free = self.cycles + (self.cyc + cycles) as u64;
    }

    /// Coprocessor 1's instructions, if there is one.
    pub(super) fn op_fpu<B: M68kBus>(&mut self, b: &mut B, op: u16) -> Res<()> {
        let Some(before) = self.fpu.clone() else { return self.illegal() };
        let r = match (op >> 6) & 7 {
            0 => self.fpu_general(b, op),
            1 => self.fpu_cond(b, op),
            2 | 3 => self.fpu_branch(b, op),
            4 => self.fsave(b, op),
            5 => self.frestore(b, op),
            _ => self.illegal(),
        };
        if let Err(Stop::Fault) = r {
            self.fpu = Some(before);
        }
        r
    }

    /// The address of an operand of `n` bytes in memory, moving the register.
    fn fpu_ea<B: M68kBus>(&mut self, b: &mut B, mode: u16, reg: u16, n: u32) -> Res<u32> {
        let r = reg as usize;
        let step = if n == 1 && r == 7 { 2 } else { n };
        match mode {
            3 => {
                let a = self.a[r];
                self.a[r] = a.wrapping_add(step);
                Ok(a)
            }
            4 => {
                self.a[r] = self.a[r].wrapping_sub(step);
                Ok(self.a[r])
            }
            _ => self.control_ea(b, mode, reg),
        }
    }

    /// Long words from memory, or from the instruction itself.
    fn fpu_read<B: M68kBus, const N: usize>(&mut self, b: &mut B, mode: u16, reg: u16) -> Res<[u32; N]> {
        let mut v = [0; N];
        if (mode, reg) == (7, 4) {
            for x in &mut v {
                *x = self.fetch32(b)?;
            }
            return Ok(v);
        }
        let a = self.fpu_ea(b, mode, reg, 4 * N as u32)?;
        for (i, x) in v.iter_mut().enumerate() {
            self.cyc += 3;
            *x = self.rd(b, a.wrapping_add(4 * i as u32), Sz::L)?;
        }
        Ok(v)
    }

    fn fpu_write<B: M68kBus>(&mut self, b: &mut B, mode: u16, reg: u16, v: &[u32]) -> Res<()> {
        let a = self.fpu_ea(b, mode, reg, 4 * v.len() as u32)?;
        for (i, x) in v.iter().enumerate() {
            self.cyc += 3;
            self.wr(b, a.wrapping_add(4 * i as u32), Sz::L, *x)?;
        }
        Ok(())
    }

    fn fpu_general<B: M68kBus>(&mut self, b: &mut B, op: u16) -> Res<()> {
        let (mode, reg) = ((op >> 3) & 7, op & 7);
        let cmd = self.fetch16(b)?;
        self.cyc += 8;
        let (rx, ry) = ((cmd >> 10) & 7, ((cmd >> 7) & 7) as usize);
        match cmd >> 13 {
            0 => {
                let Some((o, time)) = Op::decode(cmd & 0x7F) else { return self.illegal() };
                self.fpu_sync()?;
                let f = self.fpu.as_mut().unwrap();
                f.fpiar = self.insn_pc;
                f.operate(o, f.fp[rx as usize], ry, 0);
                self.fpu_busy(time);
                Ok(())
            }
            2 if rx == 7 => {
                // FMOVECR
                self.fpu_sync()?;
                let f = self.fpu.as_mut().unwrap();
                f.fpiar = self.insn_pc;
                let mut env = f.env();
                let r = env.constant(cmd as u16 & 0x7F);
                f.set_cc(r);
                f.pending = f.note(env.exc);
                f.fp[ry] = r;
                self.fpu_busy(32);
                Ok(())
            }
            2 => {
                let Some((o, time)) = Op::decode(cmd & 0x7F) else { return self.illegal() };
                let fmt = Fmt::new(rx).unwrap();
                if !Self::valid_ea(mode, reg) || mode == 1 || (mode == 0 && fmt.bytes() > 4) {
                    return self.illegal();
                }
                self.fpu_sync()?;
                let mut env = self.fpu.as_ref().unwrap().env();
                let (v, more) = match fmt {
                    Fmt::B | Fmt::W | Fmt::L => {
                        let sz = [Sz::B, Sz::W, Sz::L][fmt.bytes().trailing_zeros() as usize];
                        let ea = self.ea(b, mode, reg, sz)?;
                        (Fp::from_int(sext(self.read_ea(b, ea, sz)?, sz) as i32 as i64), 26)
                    }
                    Fmt::S => {
                        let ea = self.ea(b, mode, reg, Sz::L)?;
                        (Fp::from_f32(self.read_ea(b, ea, Sz::L)?), 16)
                    }
                    Fmt::D => {
                        let [h, l] = self.fpu_read(b, mode, reg)?;
                        (Fp::from_f64((h as u64) << 32 | l as u64), 16)
                    }
                    Fmt::X => {
                        let [e, h, l] = self.fpu_read(b, mode, reg)?;
                        (Fp { se: (e >> 16) as u16, m: (h as u64) << 32 | l as u64 }, 12)
                    }
                    Fmt::P => (decimal::unpack(&mut env, self.fpu_read(b, mode, reg)?), 830),
                };
                let f = self.fpu.as_mut().unwrap();
                f.fpiar = self.insn_pc;
                f.operate(o, v, ry, env.exc);
                self.fpu_busy(time + more);
                Ok(())
            }
            3 => self.fpu_store(b, mode, reg, cmd),
            4 | 5 => self.fpu_control(b, mode, reg, cmd),
            6 | 7 => self.fmovem(b, mode, reg, cmd),
            _ => self.illegal(),
        }
    }

    /// FMOVE from a register to memory or a data register.
    fn fpu_store<B: M68kBus>(&mut self, b: &mut B, mode: u16, reg: u16, cmd: u32) -> Res<()> {
        let rx = (cmd >> 10) & 7;
        let fmt = if rx == 7 { Fmt::P } else { Fmt::new(rx).unwrap() };
        if !Self::data_alterable(mode, reg) || (mode == 0 && fmt.bytes() > 4) {
            return self.illegal();
        }
        self.fpu_sync()?;
        let f = self.fpu.as_ref().unwrap();
        let v = f.fp[((cmd >> 7) & 7) as usize];
        let mut env = f.env();
        match fmt {
            Fmt::B | Fmt::W | Fmt::L => {
                let sz = [Sz::B, Sz::W, Sz::L][fmt.bytes().trailing_zeros() as usize];
                let r = env.to_int(v, 8 * fmt.bytes()) as u32;
                self.cyc += 74;
                let ea = self.ea(b, mode, reg, sz)?;
                self.write_ea(b, ea, sz, r & sz.mask())?;
            }
            Fmt::S => {
                let r = env.to_f32(v);
                self.cyc += 40;
                let ea = self.ea(b, mode, reg, Sz::L)?;
                self.write_ea(b, ea, Sz::L, r)?;
            }
            Fmt::D => {
                let r = env.to_f64(v);
                self.cyc += 40;
                self.fpu_write(b, mode, reg, &[(r >> 32) as u32, r as u32])?;
            }
            Fmt::X => {
                let v = if v.is_snan() {
                    env.exc |= SNAN;
                    v.quiet()
                } else {
                    v
                };
                self.cyc += 20;
                self.fpu_write(b, mode, reg, &[(v.se as u32) << 16, (v.m >> 32) as u32, v.m as u32])?;
            }
            Fmt::P => {
                let k = if rx == 7 { self.d[((cmd >> 4) & 7) as usize] } else { cmd };
                let k = ((k << 25) as i32) >> 25;
                let r = decimal::pack(&mut env, v, k);
                self.cyc += 1940;
                self.fpu_write(b, mode, reg, &r)?;
            }
        }
        let f = self.fpu.as_mut().unwrap();
        f.fpiar = self.insn_pc;
        if f.note(env.exc) {
            f.operand = v;
            return Err(Stop::Exc(f.vector(), 9, self.pc));
        }
        Ok(())
    }

    /// FMOVE and FMOVEM of FPCR, FPSR and FPIAR.
    fn fpu_control<B: M68kBus>(&mut self, b: &mut B, mode: u16, reg: u16, cmd: u32) -> Res<()> {
        let to_mem = cmd & 0x2000 != 0;
        let list = if cmd & 0x1C00 == 0 { 1 } else { (cmd >> 10) & 7 };
        let n = list.count_ones();
        let ok = match mode {
            0 => n == 1,
            1 => list == 1,
            _ => if to_mem { Self::alterable(mode, reg) } else { Self::valid_ea(mode, reg) },
        };
        if !ok {
            return self.illegal();
        }
        self.fpu_wait();
        let imm = (mode, reg) == (7, 4);
        let mut a = if mode < 2 || imm { 0 } else { self.fpu_ea(b, mode, reg, 4 * n)? };
        for (bit, i) in [(4, 0), (2, 1), (1, 2)] {
            if list & bit == 0 {
                continue;
            }
            self.cyc += 5;
            let ea = match mode {
                0 => Ea::D(reg as usize),
                1 => Ea::A(reg as usize),
                _ => Ea::Mem(a),
            };
            a = a.wrapping_add(4);
            if to_mem {
                let f = self.fpu.as_ref().unwrap();
                let v = [f.fpcr, f.fpsr, f.fpiar][i];
                self.write_ea(b, ea, Sz::L, v)?;
            } else {
                let v = if imm { self.fetch32(b)? } else { self.read_ea(b, ea, Sz::L)? };
                let f = self.fpu.as_mut().unwrap();
                match i {
                    0 => f.fpcr = v & 0xFFF0,
                    1 => f.fpsr = v & 0x0FFF_FFF8,
                    _ => f.fpiar = v,
                }
            }
        }
        Ok(())
    }

    /// Wait only: what does not take exceptions.
    fn fpu_wait(&mut self) {
        let now = self.cycles + self.cyc as u64;
        let f = self.fpu.as_mut().unwrap();
        self.cyc += f.free.saturating_sub(now) as u32;
        f.fresh = false;
    }

    /// FMOVEM of the data registers: 96 bits each, as they are.
    fn fmovem<B: M68kBus>(&mut self, b: &mut B, mode: u16, reg: u16, cmd: u32) -> Res<()> {
        let to_mem = cmd & 0x2000 != 0;
        let ok = if to_mem { mode == 4 || (Self::control(mode, reg) && Self::alterable(mode, reg)) } else { mode == 3 || Self::control(mode, reg) };
        if !ok {
            return self.illegal();
        }
        self.fpu_wait();
        let list = if cmd & 0x0800 != 0 { self.d[((cmd >> 4) & 7) as usize] as u8 } else { cmd as u8 };
        // FP0 is the top bit, but the lowest for -(An); it is at the lowest address
        let list = if cmd & 0x1000 == 0 { list.reverse_bits() } else { list };
        let mut a = self.fpu_ea(b, mode, reg, 12 * list.count_ones())?;
        self.cyc += 8;
        for i in (0..8).filter(|i| list & (0x80 >> i) != 0) {
            let at = |k: u32| a.wrapping_add(4 * k);
            self.cyc += 12;
            if to_mem {
                let v = self.fpu.as_ref().unwrap().fp[i];
                self.wr(b, at(0), Sz::L, (v.se as u32) << 16)?;
                self.wr(b, at(1), Sz::L, (v.m >> 32) as u32)?;
                self.wr(b, at(2), Sz::L, v.m as u32)?;
            } else {
                let se = (self.rd(b, at(0), Sz::L)? >> 16) as u16;
                let h = self.rd(b, at(1), Sz::L)? as u64;
                let m = h << 32 | self.rd(b, at(2), Sz::L)? as u64;
                self.fpu.as_mut().unwrap().fp[i] = Fp { se, m };
            }
            a = at(3);
        }
        Ok(())
    }

    /// A condition, once the FPU has caught up: 16 of the 32 mind a NaN.
    fn fpu_test(&mut self, cond: u32) -> Res<bool> {
        if cond & 0x20 != 0 {
            return self.illegal();
        }
        self.fpu_sync()?;
        let f = self.fpu.as_mut().unwrap();
        if cond & 0x10 != 0 && f.fpsr & CC_NAN != 0 {
            f.fpsr |= BSUN;
            f.accrue(BSUN);
            if f.fpcr & BSUN != 0 {
                return Err(Stop::Exc(V_BSUN, 0, self.insn_pc));
            }
        }
        Ok(f.test(cond & 15))
    }

    /// FBcc
    fn fpu_branch<B: M68kBus>(&mut self, b: &mut B, op: u16) -> Res<()> {
        let base = self.pc;
        let d = if op & 0x40 != 0 { self.fetch32(b)? } else { self.fetch_s16(b)? };
        self.cyc += 14;
        if self.fpu_test(op as u32 & 0x3F)? {
            self.cyc += 2;
            self.jump(base.wrapping_add(d));
        }
        Ok(())
    }

    /// FScc, FDBcc, FTRAPcc
    fn fpu_cond<B: M68kBus>(&mut self, b: &mut B, op: u16) -> Res<()> {
        let (mode, reg) = ((op >> 3) & 7, op & 7);
        if mode == 7 && reg > 4 {
            return self.illegal();
        }
        let cond = self.fetch16(b)? & 0x3F;
        self.cyc += 14;
        match (mode, reg) {
            (1, _) => {
                let base = self.pc;
                let d = self.fetch_s16(b)?;
                if !self.fpu_test(cond)? {
                    let r = reg as usize;
                    let n = (self.d[r] as u16).wrapping_sub(1);
                    self.set_d(r, Sz::W, n as u32);
                    if n != 0xFFFF {
                        self.jump(base.wrapping_add(d));
                    }
                }
                Ok(())
            }
            (7, 2..=4) => {
                match reg {
                    2 => {
                        self.fetch16(b)?;
                    }
                    3 => {
                        self.fetch32(b)?;
                    }
                    _ => {}
                }
                if self.fpu_test(cond)? { self.trap(V_TRAPCC) } else { Ok(()) }
            }
            _ => {
                let v = self.fpu_test(cond)?;
                let ea = self.ea(b, mode, reg, Sz::B)?;
                self.write_ea(b, ea, Sz::B, if v { 0xFF } else { 0 })
            }
        }
    }

    fn fsave<B: M68kBus>(&mut self, b: &mut B, op: u16) -> Res<()> {
        let (mode, reg) = ((op >> 3) & 7, op & 7);
        if mode != 4 && !(Self::control(mode, reg) && Self::alterable(mode, reg)) {
            return self.illegal();
        }
        self.privileged()?;
        self.cyc += 14;
        if self.fpu.as_ref().unwrap().fresh {
            return self.fpu_write(b, mode, reg, &[0]);
        }
        self.fpu_wait();
        let f = self.fpu.as_mut().unwrap();
        let mut v = [0; IDLE_LEN as usize / 4];
        v[0] = IDLE;
        v[10] = (f.operand.se as u32) << 16;
        v[11] = (f.operand.m >> 32) as u32;
        v[12] = f.operand.m as u32;
        v[14] = 0x7000_0000 | if f.pending { 0 } else { NO_PENDING };
        f.pending = false;
        self.fpu_write(b, mode, reg, &v)
    }

    fn frestore<B: M68kBus>(&mut self, b: &mut B, op: u16) -> Res<()> {
        let (mode, reg) = ((op >> 3) & 7, op & 7);
        if mode != 3 && !Self::control(mode, reg) {
            return self.illegal();
        }
        self.privileged()?;
        self.cyc += 14;
        // the length is known once the first word is
        let a = if mode == 3 { self.a[reg as usize] } else { self.control_ea(b, mode, reg)? };
        let format = self.rd(b, a, Sz::L)?;
        let len = if format >> 24 == 0 {
            self.fpu = Some(Fpu::default());
            4
        } else if format >> 16 == IDLE >> 16 {
            let mut v = [0; IDLE_LEN as usize / 4];
            for (i, x) in v.iter_mut().enumerate().skip(1) {
                self.cyc += 3;
                *x = self.rd(b, a.wrapping_add(4 * i as u32), Sz::L)?;
            }
            let f = self.fpu.as_mut().unwrap();
            f.fresh = false;
            f.operand = Fp { se: (v[10] >> 16) as u16, m: (v[11] as u64) << 32 | v[12] as u64 };
            f.pending = v[14] & NO_PENDING == 0 && f.fpsr & f.fpcr & 0x7F00 != 0;
            IDLE_LEN
        } else {
            return Err(Stop::Exc(V_FORMAT, 0, self.insn_pc));
        };
        if mode == 3 {
            self.a[reg as usize] = a.wrapping_add(len);
        }
        Ok(())
    }
}

/// The registers for the debugger.
pub fn shown(v: Fp) -> String {
    let s = if v.sign() { "-" } else { "" };
    match v.kind() {
        Kind::Zero => format!("{}0", s),
        Kind::Inf => format!("{}inf", s),
        Kind::Nan => "nan".into(),
        Kind::Num(_) => {
            let mut env = Env { mode: Round::Nearest, prec: EXTENDED, exc: 0 };
            let w = decimal::pack(&mut env, v, 17);
            let e = (w[0] >> 12 & 0xF) * 1000 + (w[0] >> 24 & 0xF) * 100 + (w[0] >> 20 & 0xF) * 10 + (w[0] >> 16 & 0xF);
            let digits = format!("{:08X}{:08X}", w[1], w[2]);
            let digits = digits.trim_end_matches('0');
            format!("{}{}.{}e{}{}", s, w[0] & 0xF, if digits.is_empty() { "0" } else { digits }, if w[0] >> 30 & 1 != 0 { "-" } else { "" }, e)
        }
    }
}

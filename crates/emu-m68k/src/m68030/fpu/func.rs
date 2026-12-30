//! The transcendental functions, worked out with 128 bits of mantissa and rounded
//! once: closer to the true value than the chip itself, which is good to 64 bits but
//! for the last few.

use super::float::{Env, Fp, Kind, Round, DZ, INEX2, OPERR};

/// (-1)^s * m / 2^127 * 2^e; m has its top bit set, or the number is 0.
#[derive(Clone, Copy, Debug)]
pub struct W {
    s: bool,
    e: i32,
    m: u128,
}

pub const PI: W = W { s: false, e: 1, m: 0xC90FDAA22168C234C4C6628B80DC1CD1 };
const PI_2: W = W { s: false, e: 0, m: 0xC90FDAA22168C234C4C6628B80DC1CD1 };
pub const LN2: W = W { s: false, e: -1, m: 0xB17217F7D1CF79ABC9E3B39803F2F6AF };
pub const LN10: W = W { s: false, e: 1, m: 0x935D8DDDAAA8AC16EA56D62B82D30A29 };
pub const LOG2_E: W = W { s: false, e: 0, m: 0xB8AA3B295C17F0BBBE87FED0691D3E89 };
pub const LOG10_E: W = W { s: false, e: -2, m: 0xDE5BD8A937287195355BAAAFAD33DC32 };
pub const LOG10_2: W = W { s: false, e: -2, m: 0x9A209A84FBCFF7988F8959AC0B7C9178 };
const LOG2_10: W = W { s: false, e: 1, m: 0xD49A784BCD1B8AFE492BF6FF4DAFDB4D };
pub const E: W = W { s: false, e: 1, m: 0xADF85458A2BB4A9AAFDC5620273D3CF2 };
/// pi / 2 in units of 2^-254, the lowest word first.
const PI_2_LONG: [u64; 4] = [0x0105DF531D89CD91, 0x948127044533E63A, 0x62633145C06E0E68, 0x6487ED5110B4611A];

const ZERO: W = W { s: false, e: -99999, m: 0 };
const ONE: W = W { s: false, e: 0, m: 1 << 127 };

impl W {
    fn norm(s: bool, e: i32, m: u128) -> W {
        if m == 0 {
            return ZERO;
        }
        let z = m.leading_zeros();
        W { s, e: e - z as i32, m: m << z }
    }
    fn int(v: i32) -> W {
        W::norm(v < 0, 127, v.unsigned_abs() as u128)
    }
    fn neg(self) -> W {
        W { s: !self.s, ..self }
    }
    /// times 2^n
    fn by2(self, n: i32) -> W {
        if self.m == 0 { self } else { W { e: self.e + n, ..self } }
    }
    fn mul(self, o: W) -> W {
        let half = |v: u128| (v >> 64, v & u64::MAX as u128);
        let ((a, b), (c, d)) = (half(self.m), half(o.m));
        let mid = (b * d >> 64) + (a * d & u64::MAX as u128) + (b * c & u64::MAX as u128);
        W::norm(self.s != o.s, self.e + o.e + 1, a * c + (a * d >> 64) + (b * c >> 64) + (mid >> 64))
    }
    fn add(self, o: W) -> W {
        if self.m == 0 {
            return o;
        }
        if o.m == 0 {
            return self;
        }
        let (a, b) = if (self.e, self.m) >= (o.e, o.m) { (self, o) } else { (o, self) };
        let d = a.e - b.e;
        if d > 127 {
            return a;
        }
        if a.s == b.s {
            let (m, carry) = a.m.overflowing_add(b.m >> d);
            if carry { W { s: a.s, e: a.e + 1, m: m >> 1 | 1 << 127 } } else { W { m, ..a } }
        } else {
            // one bit more for what is shifted out by one
            let low = if d == 1 { b.m & 1 } else { 0 };
            let m = a.m - (b.m >> d);
            if low != 0 && m >> 127 == 0 { W::norm(a.s, a.e - 1, (m << 1) - 1) } else { W::norm(a.s, a.e, m) }
        }
    }
    fn sub(self, o: W) -> W {
        self.add(o.neg())
    }
    fn div(self, o: W) -> W {
        if self.m == 0 {
            return ZERO;
        }
        let (mut r, mut q) = (self.m, 0u128);
        let mut e = self.e - o.e;
        if r < o.m {
            e -= 1;
        } else {
            r -= o.m;
            q = 1;
        }
        // (when the first digit is 0, one more is worked out)
        while q >> 127 == 0 {
            let high = r >> 127 != 0;
            r = r.wrapping_shl(1);
            q <<= 1;
            if high || r >= o.m {
                r = r.wrapping_sub(o.m);
                q |= 1;
            }
        }
        W { s: self.s != o.s, e, m: q }
    }
    /// by a small number
    fn divn(self, n: u32) -> W {
        if self.m == 0 {
            return self;
        }
        let n = n as u128;
        let (q, r) = (self.m / n, self.m % n);
        let z = q.leading_zeros();
        W { s: self.s, e: self.e - z as i32, m: q << z | (r << z) / n }
    }
    fn sqrt(self) -> W {
        if self.m == 0 {
            return self;
        }
        // 64 bits from the integer root, and a step of Newton's
        let mut env = Env { mode: Round::Nearest, prec: super::float::EXTENDED, exc: 0 };
        let odd = self.e & 1;
        let x = W { e: odd, ..self };
        let y = W::from(env.sqrt(Fp { se: (0x3FFF + odd) as u16, m: (self.m >> 64) as u64 }));
        y.add(x.div(y)).by2(-1 + (self.e >> 1))
    }
    /// The nearest whole number of one below 2^30.
    fn round(self) -> i32 {
        if self.m == 0 || self.e < -1 {
            return 0;
        }
        // twice the number, cut
        let v = (self.m >> (126 - self.e)) as i32;
        let v = (v + 1) >> 1;
        if self.s { -v } else { v }
    }
}

impl From<Fp> for W {
    fn from(a: Fp) -> W {
        match a.kind() {
            Kind::Num(n) => W { s: n.s, e: n.e, m: (n.m as u128) << 64 },
            _ => ZERO,
        }
    }
}

/// e^r - 1 for |r| up to about 0.35
fn expm1_small(r: W) -> W {
    let (mut sum, mut t) = (r, r);
    for k in 2..34 {
        t = t.mul(r).divn(k);
        if t.m == 0 || t.e < sum.e - 130 {
            break;
        }
        sum = sum.add(t);
    }
    sum
}

/// e^x - 1 as (n, p) with e^x = 2^n * (1 + p)
fn exp_parts(x: W) -> (i32, W) {
    let n = x.mul(LOG2_E).round();
    (n, expm1_small(x.sub(LN2.mul(W::int(n)))))
}

/// e^x - 1 (|x| below 2^16)
fn expm1(x: W) -> W {
    let (n, p) = exp_parts(x);
    if n == 0 { p } else { ONE.add(p).by2(n).sub(ONE) }
}

/// ln((1 + t) / (1 - t)) for |t| up to about 0.18
fn log_ratio(t: W) -> W {
    let t2 = t.mul(t);
    let (mut sum, mut p) = (t, t);
    for k in 1..40 {
        p = p.mul(t2);
        let q = p.divn(2 * k + 1);
        if q.m == 0 || q.e < sum.e - 130 {
            break;
        }
        sum = sum.add(q);
    }
    sum.by2(1)
}

/// The logarithm of a positive number: (n, l) with ln x = n ln 2 + l.
fn log_parts(x: W) -> (i32, W) {
    // the mantissa between 0.707 and 1.414
    let up = x.m > 0xB504F333F9DE6484597D89B3754ABE9F;
    let m = W { s: false, e: -(up as i32), m: x.m };
    (x.e + up as i32, log_ratio(m.sub(ONE).div(m.add(ONE))))
}

/// ln(1 + x) for x > -1
fn ln1p(x: W) -> W {
    if x.e < -3 {
        return log_ratio(x.div(x.add(W::int(2))));
    }
    let (n, l) = log_parts(ONE.add(x));
    LN2.mul(W::int(n)).add(l)
}

/// sin and cos for |r| up to pi / 4
fn sincos_small(r: W) -> (W, W) {
    let r2 = r.mul(r).neg();
    let (mut s, mut c, mut t) = (r, ONE, ONE);
    for k in 1..20 {
        t = t.mul(r2).divn((2 * k - 1) * (2 * k));
        if t.m == 0 || t.e < -135 {
            break;
        }
        c = c.add(t);
        s = s.add(t.mul(r).divn(2 * k + 1));
    }
    (s, c)
}

/// The angle less a multiple of pi / 2 (between -pi / 4 and pi / 4), and which
/// multiple, modulo 4. Exact to some 120 bits up to 2^64; beyond that ever less, as
/// the chip.
fn reduce(x: W) -> (u32, W) {
    if x.e < -1 {
        return (0, x);
    }
    type L = [u64; 4];
    let p = PI_2_LONG;
    let below = |a: &L, b: &L| a.iter().rev().lt(b.iter().rev());
    let minus = |a: &L, b: &L| {
        let mut r = [0; 4];
        let mut borrow = false;
        for i in 0..4 {
            let (v, b1) = a[i].overflowing_sub(b[i]);
            let (v, b2) = v.overflowing_sub(borrow as u64);
            r[i] = v;
            borrow = b1 || b2;
        }
        r
    };
    // x's mantissa from 1 to 2 in units of 2^-254, then doubled as often as x says
    let start = x.m >> (1 + if x.e < 0 { 1 } else { 0 });
    let mut r: L = [0, 0, start as u64, (start >> 64) as u64];
    let mut q = 0u32;
    for i in 0..=x.e.max(0) {
        if i > 0 {
            for k in (1..4).rev() {
                r[k] = r[k] << 1 | r[k - 1] >> 63;
            }
            r[0] <<= 1;
            q <<= 1;
        }
        if !below(&r, &p) {
            r = minus(&r, &p);
            q |= 1;
        }
    }
    let rest = minus(&p, &r);
    let mut s = false;
    if below(&rest, &r) {
        r = rest;
        q = q.wrapping_add(1);
        s = true;
    }
    let high = (r[3] as u128) << 64 | r[2] as u128;
    let low = (r[1] as u128) << 64 | r[0] as u128;
    let v = if high != 0 {
        let z = high.leading_zeros();
        W { s, e: 1 - z as i32, m: high << z | low.checked_shr(128 - z).unwrap_or(0) }
    } else {
        W::norm(s, 1 - 128, low)
    };
    if x.s { (q.wrapping_neg() & 3, v.neg()) } else { (q & 3, v) }
}

fn sincos(x: W) -> (W, W) {
    let (q, r) = reduce(x);
    let (s, c) = sincos_small(r);
    match q {
        0 => (s, c),
        1 => (c, s.neg()),
        2 => (s.neg(), c.neg()),
        _ => (c.neg(), s),
    }
}

fn atan(x: W) -> W {
    if x.m == 0 {
        return x;
    }
    let a = W { s: false, ..x };
    let turned = a.e >= 0;
    let mut t = if turned { ONE.div(a) } else { a };
    // twice atan(t / (1 + sqrt(1 + t^2))) each time
    let mut n = 0;
    while t.e >= -3 {
        t = t.div(ONE.add(ONE.add(t.mul(t)).sqrt()));
        n += 1;
    }
    let t2 = t.mul(t).neg();
    let (mut sum, mut p) = (t, t);
    for k in 1..40 {
        p = p.mul(t2);
        let q = p.divn(2 * k + 1);
        if q.m == 0 || q.e < sum.e - 130 {
            break;
        }
        sum = sum.add(q);
    }
    let r = sum.by2(n);
    let r = if turned { PI_2.sub(r) } else { r };
    W { s: x.s, ..r }
}

/// A function of one operand.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fun {
    Sinh,
    Lognp1,
    Etoxm1,
    Tanh,
    Atan,
    Asin,
    Atanh,
    Sin,
    Tan,
    Etox,
    Twotox,
    Tentox,
    Logn,
    Log10,
    Log2,
    Cosh,
    Acos,
    Cos,
}

impl Env {
    /// Round a value that is never exact.
    pub fn wide(&mut self, x: W) -> Fp {
        let r = self.pack(x.s, x.e, x.m | 1);
        self.exc |= INEX2;
        r
    }
    /// One that is, when it is as close to 64 bits as makes no difference.
    fn wide_or_exact(&mut self, x: W) -> Fp {
        let near = x.m.wrapping_add(1 << 20);
        if near as u64 >> 21 == 0 {
            // (over the top: the next power of two)
            let (m, e) = if near < 1 << 64 { (1 << 127, x.e + 1) } else { (near >> 64 << 64, x.e) };
            return self.pack(x.s, e, m);
        }
        self.wide(x)
    }

    /// FMOVECR: a constant of the chip's ROM.
    pub fn constant(&mut self, n: u16) -> Fp {
        match n {
            0x00 => self.wide(PI),
            0x0B => {
                // the chip's is not rounded up to the nearest
                if self.mode == Round::Nearest && self.prec.bits == 64 {
                    self.exc |= INEX2;
                    return Fp { se: 0x3FFD, m: 0x9A209A84FBCFF798 };
                }
                self.wide(LOG10_2)
            }
            0x0C => self.wide(E),
            0x0D => self.wide(LOG2_E),
            0x0E => self.wide(LOG10_E),
            0x30 => self.wide(LN2),
            0x31 => self.wide(LN10),
            0x32 => Fp::ONE,
            0x33..=0x3F => {
                // 10^1, 2, 4, 8, ... 4096
                let mut x = W::int(10);
                for _ in 0x33..n {
                    x = x.mul(x);
                }
                self.wide_or_exact(x)
            }
            _ => Fp::zero(false),
        }
    }

    pub fn fun(&mut self, f: Fun, a: Fp) -> Fp {
        let s = a.sign();
        let n = match a.kind() {
            Kind::Nan => return a,
            Kind::Num(n) => n,
            Kind::Zero => {
                return match f {
                    Fun::Etox | Fun::Twotox | Fun::Tentox | Fun::Cosh | Fun::Cos => Fp::ONE,
                    Fun::Logn | Fun::Log10 | Fun::Log2 => self.div_zero(true),
                    Fun::Acos => self.wide(PI_2),
                    _ => a,
                };
            }
            Kind::Inf => {
                return match f {
                    Fun::Sinh => a,
                    Fun::Etox | Fun::Twotox | Fun::Tentox if s => Fp::zero(false),
                    Fun::Etoxm1 if s => Fp::ONE.neg(),
                    Fun::Lognp1 | Fun::Logn | Fun::Log10 | Fun::Log2 if s => self.operr(),
                    Fun::Etox | Fun::Twotox | Fun::Tentox | Fun::Etoxm1 | Fun::Cosh | Fun::Lognp1 | Fun::Logn | Fun::Log10 | Fun::Log2 => Fp::inf(false),
                    Fun::Tanh => if s { Fp::ONE.neg() } else { Fp::ONE },
                    Fun::Atan => self.wide(W { s, ..PI_2 }),
                    _ => self.operr(),
                };
            }
        };
        let x = W::from(a);
        // 1 - |x|: how far inside, for the functions of -1 to 1
        let inside = ONE.sub(W { s: false, ..x });
        let huge = n.e > 15;
        match f {
            Fun::Etox | Fun::Twotox | Fun::Tentox | Fun::Cosh | Fun::Sinh | Fun::Etoxm1 if huge => {
                let (s, tiny) = match f {
                    Fun::Sinh => (s, false),
                    Fun::Cosh => (false, false),
                    _ => (false, s),
                };
                if tiny && f == Fun::Etoxm1 {
                    return self.wide(ONE.neg().add(ONE.by2(-127)));
                }
                self.wide(W { s, e: if tiny { -40000 } else { 40000 }, m: 1 << 127 })
            }
            Fun::Etox => {
                let (n, p) = exp_parts(x);
                self.wide(ONE.add(p).by2(n))
            }
            Fun::Twotox => {
                let n = x.round();
                let r = x.sub(W::int(n));
                if r.m == 0 {
                    return self.pack(false, n, 1 << 127);
                }
                self.wide(ONE.add(expm1_small(r.mul(LN2))).by2(n))
            }
            Fun::Tentox => {
                let n = x.mul(LOG2_10).round();
                let r = x.mul(LN10).sub(LN2.mul(W::int(n)));
                self.wide_or_exact(ONE.add(expm1_small(r)).by2(n))
            }
            Fun::Etoxm1 => {
                let r = if x.s && x.e > 6 { ONE.neg().add(ONE.by2(-127)) } else { expm1(x) };
                self.wide(r)
            }
            Fun::Sinh => {
                // (p + p / (p + 1)) / 2 with p = e^|x| - 1
                let p = expm1(W { s: false, ..x });
                let r = p.add(p.div(p.add(ONE))).by2(-1);
                self.wide(W { s, ..r })
            }
            Fun::Cosh => {
                let (n, p) = exp_parts(W { s: false, ..x });
                let e = ONE.add(p).by2(n);
                self.wide(e.add(ONE.div(e)).by2(-1))
            }
            Fun::Tanh => {
                let r = if x.e > 6 {
                    ONE.sub(ONE.by2(-127))
                } else {
                    let p = expm1(W { s: false, ..x }.by2(1));
                    p.div(p.add(W::int(2)))
                };
                self.wide(W { s, ..r })
            }
            Fun::Lognp1 => {
                let y = ONE.add(x);
                if x.s && x.e >= 0 {
                    return if y.m == 0 { self.div_zero(true) } else { self.operr() };
                }
                self.wide(ln1p(x))
            }
            Fun::Logn | Fun::Log10 | Fun::Log2 => {
                if s {
                    return self.operr();
                }
                let (n, l) = log_parts(x);
                if l.m == 0 && (n == 0 || f == Fun::Log2) {
                    return self.fit(Fp::from_int(n as i64));
                }
                let n = W::int(n);
                match f {
                    Fun::Logn => self.wide(LN2.mul(n).add(l)),
                    Fun::Log2 => self.wide(n.add(l.mul(LOG2_E))),
                    _ => self.wide_or_exact(LOG10_2.mul(n).add(l.mul(LOG10_E))),
                }
            }
            Fun::Sin => self.wide(sincos(x).0),
            Fun::Cos => self.wide(sincos(x).1),
            Fun::Tan => {
                let (s, c) = sincos(x);
                self.wide(s.div(c))
            }
            Fun::Atan => self.wide(atan(x)),
            Fun::Asin | Fun::Acos | Fun::Atanh if inside.s => {
                self.exc |= OPERR;
                Fp::NAN
            }
            Fun::Atanh => {
                if inside.m == 0 {
                    self.exc |= DZ;
                    return Fp::inf(s);
                }
                let a = W { s: false, ..x };
                let r = ln1p(a.by2(1).div(inside)).by2(-1);
                self.wide(W { s, ..r })
            }
            Fun::Asin => {
                if inside.m == 0 {
                    return self.wide(W { s, ..PI_2 });
                }
                let c = inside.mul(ONE.add(W { s: false, ..x })).sqrt();
                self.wide(atan(x.div(c)))
            }
            Fun::Acos => {
                if inside.m == 0 {
                    return if s { self.wide(PI) } else { Fp::zero(false) };
                }
                // twice the arc tangent of sqrt((1 - x) / (1 + x))
                self.wide(atan(ONE.sub(x).div(ONE.add(x)).sqrt()).by2(1))
            }
        }
    }

    pub fn sin_cos(&mut self, a: Fp) -> (Fp, Fp) {
        match a.kind() {
            Kind::Num(_) => {
                let (s, c) = sincos(W::from(a));
                (self.wide(s), self.wide(c))
            }
            _ => (self.fun(Fun::Sin, a), self.fun(Fun::Cos, a)),
        }
    }
}

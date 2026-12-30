//! Extended precision numbers as the MC68881 / MC68882 have them (sign, 15-bit
//! exponent, 64-bit mantissa with its leading 1 written out) and the operations the
//! chip rounds exactly: add, multiply, divide, square root, remainders, conversions.
//!
//! Unlike the x87's, a number with exponent 0 is not scaled differently: exponent 0
//! goes on where exponent 1 leaves off, with the leading 1 or without.

/// The exceptions, as in the exception byte of the FPSR.
pub const BSUN: u32 = 0x8000;
pub const SNAN: u32 = 0x4000;
pub const OPERR: u32 = 0x2000;
pub const OVFL: u32 = 0x1000;
pub const UNFL: u32 = 0x0800;
pub const DZ: u32 = 0x0400;
pub const INEX2: u32 = 0x0200;
pub const INEX1: u32 = 0x0100;

const TOP: u64 = 1 << 63;
const QUIET: u64 = 1 << 62;
const BIAS: i32 = 16383;

/// A register: sign and exponent, mantissa.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct Fp {
    pub se: u16,
    pub m: u64,
}

impl std::fmt::Debug for Fp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:04X}_{:016X}", self.se, self.m)
    }
}

/// A number other than 0: (-1)^s * m / 2^63 * 2^e, the top bit of m set.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Num {
    pub s: bool,
    pub e: i32,
    pub m: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Zero,
    Num(Num),
    Inf,
    Nan,
}

/// The rounding modes of the FPCR.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Round {
    Nearest,
    Zero,
    Minus,
    Plus,
}

/// A format's bits of mantissa and exponents.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Prec {
    pub bits: u32,
    pub min: i32,
    pub max: i32,
}

pub const EXTENDED: Prec = Prec { bits: 64, min: -BIAS, max: BIAS };
pub const DOUBLE: Prec = Prec { bits: 53, min: -1022, max: 1023 };
pub const SINGLE: Prec = Prec { bits: 24, min: -126, max: 127 };
/// FSGLMUL and FSGLDIV: a single's mantissa, any exponent.
pub const SHORT: Prec = Prec { bits: 24, min: -BIAS, max: BIAS };

/// How to round, and the exceptions met.
#[derive(Clone, Copy, Debug)]
pub struct Env {
    pub mode: Round,
    pub prec: Prec,
    pub exc: u32,
}

/// Shift right, the bits lost gathered in the lowest.
fn shr_sticky(m: u128, n: u32) -> u128 {
    match n {
        0 => m,
        1..=127 => (m >> n) | (m << (128 - n) != 0) as u128,
        _ => (m != 0) as u128,
    }
}

impl Fp {
    pub const NAN: Fp = Fp { se: 0x7FFF, m: u64::MAX };
    pub const ONE: Fp = Fp { se: 0x3FFF, m: TOP };

    pub fn sign(self) -> bool {
        self.se & 0x8000 != 0
    }
    pub fn zero(s: bool) -> Fp {
        Fp { se: (s as u16) << 15, m: 0 }
    }
    pub fn inf(s: bool) -> Fp {
        Fp { se: (s as u16) << 15 | 0x7FFF, m: 0 }
    }
    pub fn neg(self) -> Fp {
        Fp { se: self.se ^ 0x8000, ..self }
    }
    pub fn abs(self) -> Fp {
        Fp { se: self.se & 0x7FFF, ..self }
    }

    pub fn kind(self) -> Kind {
        let e = (self.se & 0x7FFF) as i32;
        if e == 0x7FFF {
            return if self.m << 1 == 0 { Kind::Inf } else { Kind::Nan };
        }
        if self.m == 0 {
            return Kind::Zero;
        }
        let z = self.m.leading_zeros();
        Kind::Num(Num { s: self.sign(), e: e - BIAS - z as i32, m: self.m << z })
    }
    pub fn is_nan(self) -> bool {
        self.kind() == Kind::Nan
    }
    pub fn is_snan(self) -> bool {
        self.is_nan() && self.m & QUIET == 0
    }
    pub fn quiet(self) -> Fp {
        Fp { m: self.m | QUIET, ..self }
    }

    /// A number exactly: `m` / 2^63 * 2^e, not too large or small for the format.
    fn exact(s: bool, e: i32, m: u64) -> Fp {
        if m == 0 {
            return Fp::zero(s);
        }
        let z = m.leading_zeros();
        Fp { se: (s as u16) << 15 | (e - z as i32 + BIAS) as u16, m: m << z }
    }

    pub fn from_int(v: i64) -> Fp {
        Fp::exact(v < 0, 63, v.unsigned_abs())
    }

    /// From a format with `eb` bits of exponent and `mb` of mantissa.
    fn from_short(v: u64, eb: u32, mb: u32) -> Fp {
        let s = v >> (eb + mb) != 0;
        let e = (v >> mb) as i32 & ((1 << eb) - 1);
        let m = v << (64 - mb) >> 1;
        let bias = (1 << (eb - 1)) - 1;
        match e {
            0 => Fp::exact(s, 1 - bias, m),
            _ if e == (1 << eb) - 1 => Fp { se: (s as u16) << 15 | 0x7FFF, m: if m == 0 { 0 } else { m | TOP } },
            _ => Fp::exact(s, e - bias, m | TOP),
        }
    }
    pub fn from_f32(v: u32) -> Fp {
        Fp::from_short(v as u64, 8, 23)
    }
    pub fn from_f64(v: u64) -> Fp {
        Fp::from_short(v, 11, 52)
    }
}

impl Env {
    /// Round a number of 128 bits (the top bit's weight is 2^e; the lowest gathers
    /// what is below) to a format. The result may lack its leading 1 (a denormal).
    fn round(&mut self, s: bool, mut e: i32, mut m: u128, p: Prec) -> Option<(i32, u64)> {
        if m == 0 {
            return Some((p.min, 0));
        }
        let z = m.leading_zeros();
        m <<= z;
        e -= z as i32;
        if e < p.min {
            self.exc |= UNFL;
            m = shr_sticky(m, (p.min - e) as u32);
            e = p.min;
        }
        let ulp = 1u128 << (128 - p.bits);
        let rest = m & (ulp - 1);
        if rest != 0 {
            self.exc |= INEX2;
            m -= rest;
            let half = ulp >> 1;
            let up = match self.mode {
                Round::Nearest => rest > half || (rest == half && m & ulp != 0),
                Round::Zero => false,
                Round::Minus => s,
                Round::Plus => !s,
            };
            if up {
                let (r, carry) = m.overflowing_add(ulp);
                m = r;
                if carry {
                    m = 1 << 127;
                    e += 1;
                }
            }
        }
        if e > p.max {
            self.exc |= OVFL;
            return None;
        }
        Some((e, (m >> 64) as u64))
    }

    /// Whether an overflow gives infinity rather than the largest number.
    fn to_infinity(&self, s: bool) -> bool {
        match self.mode {
            Round::Nearest => true,
            Round::Zero => false,
            Round::Minus => s,
            Round::Plus => !s,
        }
    }

    pub fn pack_as(&mut self, s: bool, e: i32, m: u128, p: Prec) -> Fp {
        match self.round(s, e, m, p) {
            Some((e, m)) if p.min == EXTENDED.min => Fp { se: (s as u16) << 15 | (e + BIAS) as u16, m },
            Some((e, m)) => Fp::exact(s, e, m),
            None if self.to_infinity(s) => Fp::inf(s),
            None => Fp { se: (s as u16) << 15 | (p.max + BIAS) as u16, m: u64::MAX << (64 - p.bits) },
        }
    }
    /// Round to the precision of the FPCR.
    pub fn pack(&mut self, s: bool, e: i32, m: u128) -> Fp {
        self.pack_as(s, e, m, self.prec)
    }

    pub fn operr(&mut self) -> Fp {
        self.exc |= OPERR;
        Fp::NAN
    }
    pub fn div_zero(&mut self, s: bool) -> Fp {
        self.exc |= DZ;
        Fp::inf(s)
    }

    /// Round a register's value to the precision: FMOVE, FABS, FNEG.
    pub fn fit(&mut self, a: Fp) -> Fp {
        match a.kind() {
            Kind::Num(n) => self.pack(n.s, n.e, (n.m as u128) << 64),
            Kind::Inf => Fp::inf(a.sign()),
            _ => a,
        }
    }

    /// d + s
    pub fn add(&mut self, d: Fp, s: Fp) -> Fp {
        match (d.kind(), s.kind()) {
            (Kind::Inf, Kind::Inf) if d.sign() != s.sign() => self.operr(),
            (Kind::Inf, _) => Fp::inf(d.sign()),
            (_, Kind::Inf) => Fp::inf(s.sign()),
            (Kind::Zero, Kind::Zero) => {
                let (a, b) = (d.sign(), s.sign());
                Fp::zero(if a == b { a } else { self.mode == Round::Minus })
            }
            (Kind::Zero, _) => self.fit(s),
            (_, Kind::Zero) => self.fit(d),
            (Kind::Num(a), Kind::Num(b)) => {
                let (a, b) = if (a.e, a.m) >= (b.e, b.m) { (a, b) } else { (b, a) };
                let x = (a.m as u128) << 63;
                let y = shr_sticky((b.m as u128) << 63, (a.e - b.e) as u32);
                let r = if a.s == b.s { x + y } else { x - y };
                if r == 0 {
                    return Fp::zero(self.mode == Round::Minus);
                }
                self.pack(a.s, a.e + 1, r)
            }
            _ => Fp::NAN,
        }
    }

    pub fn mul(&mut self, d: Fp, s: Fp, p: Prec) -> Fp {
        let sign = d.sign() != s.sign();
        match (d.kind(), s.kind()) {
            (Kind::Inf, Kind::Zero) | (Kind::Zero, Kind::Inf) => self.operr(),
            (Kind::Inf, _) | (_, Kind::Inf) => Fp::inf(sign),
            (Kind::Num(a), Kind::Num(b)) => self.pack_as(sign, a.e + b.e + 1, a.m as u128 * b.m as u128, p),
            _ => Fp::zero(sign),
        }
    }

    /// d / s
    pub fn div(&mut self, d: Fp, s: Fp, p: Prec) -> Fp {
        let sign = d.sign() != s.sign();
        match (d.kind(), s.kind()) {
            (Kind::Inf, Kind::Inf) | (Kind::Zero, Kind::Zero) => self.operr(),
            (Kind::Inf, _) => Fp::inf(sign),
            (Kind::Zero, _) | (_, Kind::Inf) => Fp::zero(sign),
            (_, Kind::Zero) => self.div_zero(sign),
            (Kind::Num(a), Kind::Num(b)) => {
                let m = b.m as u128;
                let n = (a.m as u128) << 64;
                let (q, r) = (n / m, (n % m) << 62);
                self.pack_as(sign, a.e - b.e + 1, (q << 62) + r / m | (r % m != 0) as u128, p)
            }
            _ => Fp::NAN,
        }
    }

    pub fn sqrt(&mut self, a: Fp) -> Fp {
        match a.kind() {
            Kind::Zero => a,
            _ if a.sign() => self.operr(),
            Kind::Num(n) => {
                let v = (n.m as u128) << (63 + (n.e & 1));
                let mut r = 0u64;
                for i in (0..64).rev() {
                    let t = r | 1 << i;
                    if t as u128 * t as u128 <= v {
                        r = t;
                    }
                }
                let rest = v - r as u128 * r as u128;
                // below, at or above r + 1/2 (it is never just that)
                let low = if rest == 0 { 0 } else if rest > r as u128 { 3u128 << 62 } else { 1 << 62 };
                self.pack(false, n.e >> 1, (r as u128) << 64 | low)
            }
            _ => Fp::inf(false),
        }
    }

    /// To a whole number, kept as one: FINT and FINTRZ.
    pub fn int(&mut self, a: Fp, mode: Round) -> Fp {
        let Kind::Num(n) = a.kind() else { return a };
        let was = std::mem::replace(&mut self.mode, mode);
        let (v, exact) = self.whole(n);
        self.mode = was;
        if !exact {
            self.exc |= INEX2;
        }
        match v {
            Some(v) => {
                let r = Fp::exact(n.s, 63, v);
                // 2^64: the only one that does not fit
                self.fit(if v == 0 && n.e == 63 { Fp { se: (n.s as u16) << 15 | (BIAS + 64) as u16, m: TOP } } else { r })
            }
            None => self.fit(a),
        }
    }

    /// The whole number of a number below 2^64, rounded; None: it is one already.
    fn whole(&self, n: Num) -> (Option<u64>, bool) {
        if n.e >= 63 {
            return (None, true);
        }
        let m = shr_sticky((n.m as u128) << 64, (63 - n.e) as u32);
        let (i, rest) = ((m >> 64) as u64, m as u64);
        let up = match self.mode {
            Round::Nearest => rest > TOP || (rest == TOP && i & 1 != 0),
            Round::Zero => false,
            Round::Minus => n.s && rest != 0,
            Round::Plus => !n.s && rest != 0,
        };
        (Some(i + up as u64), rest == 0)
    }

    /// To an integer of `bits` bits. Too large: the nearest there is, and OPERR; a NaN:
    /// the top of its mantissa.
    pub fn to_int(&mut self, a: Fp, bits: u32) -> i32 {
        let max = (1i64 << (bits - 1)) - 1;
        match a.kind() {
            Kind::Zero => 0,
            Kind::Num(n) => {
                if n.e < 40 {
                    let (v, exact) = self.whole(n);
                    let v = v.unwrap() as i64;
                    let v = if n.s { -v } else { v };
                    if v == v.clamp(-max - 1, max) {
                        if !exact {
                            self.exc |= INEX2;
                        }
                        return v as i32;
                    }
                }
                self.exc |= OPERR;
                if n.s { (-max - 1) as i32 } else { max as i32 }
            }
            Kind::Inf => {
                self.exc |= OPERR;
                if a.sign() { (-max - 1) as i32 } else { max as i32 }
            }
            Kind::Nan => {
                self.exc |= OPERR | if a.is_snan() { SNAN } else { 0 };
                ((a.quiet().m >> 32) as i32) >> (32 - bits)
            }
        }
    }

    fn to_short(&mut self, a: Fp, p: Prec, mb: u32) -> u64 {
        let eb = 63 - (p.max as u64).leading_zeros() + 2;
        let sign = (a.sign() as u64) << (eb + mb);
        let top = ((1u64 << eb) - 1) << mb;
        let frac = |m: u64| m << 1 >> (64 - mb);
        match a.kind() {
            Kind::Zero => sign,
            Kind::Inf => sign | top,
            Kind::Nan => {
                if a.is_snan() {
                    self.exc |= SNAN;
                }
                sign | top | frac(a.quiet().m)
            }
            Kind::Num(n) => match self.round(n.s, n.e, (n.m as u128) << 64, p) {
                Some((e, m)) if m & TOP != 0 => sign | ((e + p.max) as u64) << mb | frac(m),
                Some((_, m)) => sign | frac(m),
                None if self.to_infinity(n.s) => sign | top,
                None => sign | (top - 1),
            },
        }
    }
    pub fn to_f32(&mut self, a: Fp) -> u32 {
        self.to_short(a, SINGLE, 23) as u32
    }
    pub fn to_f64(&mut self, a: Fp) -> u64 {
        self.to_short(a, DOUBLE, 52)
    }

    /// FMOD (the quotient cut) and FREM (to the nearest): d - s * q, and the quotient
    /// byte: its sign and lowest 7 bits.
    pub fn rem(&mut self, d: Fp, s: Fp, nearest: bool) -> (Fp, u8) {
        let sign = d.sign() != s.sign();
        let sq = (sign as u8) << 7;
        match (d.kind(), s.kind()) {
            (Kind::Inf, _) | (_, Kind::Zero) => (self.operr(), 0),
            (Kind::Zero, _) => (d, sq),
            (_, Kind::Inf) => (self.fit(d), sq),
            (Kind::Num(a), Kind::Num(b)) => {
                let (mut r, m, mut q) = (a.m as u128, b.m as u128, 0u32);
                let mut e = a.e;
                if a.e >= b.e {
                    e = b.e;
                    for i in 0..=a.e - b.e {
                        if i > 0 {
                            r <<= 1;
                            q <<= 1;
                        }
                        if r >= m {
                            r -= m;
                            q |= 1;
                        }
                    }
                }
                let mut s = a.s;
                // more than half of the divisor left (half: to the even quotient)?
                if nearest && a.e >= b.e - 1 {
                    let twice = if a.e >= b.e { r << 1 } else { r };
                    if twice > m || (twice == m && q & 1 != 0) {
                        // in units of the smaller exponent
                        r = if a.e >= b.e { m - r } else { (m << 1) - r };
                        q = q.wrapping_add(1);
                        s = !s;
                    }
                }
                let q = sq | (q & 0x7F) as u8;
                if r == 0 {
                    return (Fp::zero(a.s), q);
                }
                (self.pack(s, e + 64, r), q)
            }
            _ => (Fp::NAN, 0),
        }
    }

    /// d * 2^(s cut to a whole number)
    pub fn scale(&mut self, d: Fp, s: Fp) -> Fp {
        match (d.kind(), s.kind()) {
            (_, Kind::Inf) => self.operr(),
            (Kind::Num(n), Kind::Num(k)) => {
                let k = if k.e < 0 { 0 } else if k.e > 16 { if k.s { -99999 } else { 99999 } } else { (k.m >> (63 - k.e)) as i32 * if k.s { -1 } else { 1 } };
                self.pack(n.s, n.e + k, (n.m as u128) << 64)
            }
            (Kind::Inf, _) => Fp::inf(d.sign()),
            _ => self.fit(d),
        }
    }
}

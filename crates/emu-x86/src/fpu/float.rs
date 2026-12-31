//! 80 bit floating point as the x87 does it: sign, 15 bit exponent and 64 bit mantissa
//! with its leading 1 written out. Every operation takes a [`Cx`] with the rounding and
//! the precision of the control word, and leaves the exceptions there.
//!
//! Compared with a real x87 (an AMD Ryzen's, millions of random operands of every kind
//! in all the rounding and precision modes, masked and not): the basic operations, the
//! conversions, FSQRT, FPREM, FPREM1, FSCALE, FXTRACT and FRNDINT give the same bits and
//! the same exceptions; the transcendental ones are within one unit in the last place.

pub const IE: u8 = 1;
pub const DE: u8 = 2;
pub const ZE: u8 = 4;
pub const OE: u8 = 8;
pub const UE: u8 = 16;
pub const PE: u8 = 32;

const BIAS: i32 = 16383;
const TOP: u64 = 1 << 63;
/// What the exponent moves by when an overflow or underflow is not masked.
const WRAP: i32 = 24576;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct F80 {
    /// sign and exponent
    pub se: u16,
    pub m: u64,
}

impl std::fmt::Debug for F80 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:04X}:{:016X}", self.se, self.m)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Class {
    /// an encoding the 387 and later do not take (the leading 1 missing)
    Unsupported,
    Nan,
    Normal,
    Infinity,
    Zero,
    Denormal,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Order {
    Less,
    Equal,
    Greater,
    Unordered,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    Add,
    Mul,
    /// the second from the first
    Sub,
    SubR,
    Div,
    DivR,
}

/// The control word's part in an operation, and what comes out besides the result.
#[derive(Clone, Copy, Debug)]
pub struct Cx {
    /// rounding: 0 nearest (even), 1 down, 2 up, 3 to zero
    pub rc: u8,
    /// bits of the mantissa: 24, 53, 64
    pub prec: u32,
    /// exceptions that are masked
    pub mask: u8,
    /// exceptions met
    pub ex: u8,
    /// the last rounding went away from zero
    pub up: bool,
    /// an operand was denormal in memory (it is none any more in 80 bits)
    pub small: bool,
    /// the 8087's ways: every NaN in a calculation is invalid, an overflow gives
    /// infinity in every rounding mode, the constants are always the nearest
    pub old: bool,
    /// its projective infinity (one, without a sign), which it starts with
    pub projective: bool,
}

/// A finite number that is not 0: mantissa with bit 63 set, exponent as far as it goes.
#[derive(Clone, Copy)]
struct Num {
    s: bool,
    e: i32,
    m: u64,
}

impl F80 {
    pub const ZERO: F80 = F80 { se: 0, m: 0 };
    pub const ONE: F80 = F80 { se: 0x3FFF, m: TOP };
    /// what an invalid operation gives
    pub const DEFAULT_NAN: F80 = F80 { se: 0xFFFF, m: 3 << 62 };

    /// As its 10 bytes in memory.
    pub fn bits(self) -> u128 {
        self.m as u128 | (self.se as u128) << 64
    }
    pub fn from_bits(v: u128) -> F80 {
        F80 { se: (v >> 64) as u16, m: v as u64 }
    }
    pub fn sign(self) -> bool {
        self.se & 0x8000 != 0
    }
    fn exp(self) -> i32 {
        (self.se & 0x7FFF) as i32
    }
    pub fn inf(s: bool) -> F80 {
        F80 { se: 0x7FFF | (s as u16) << 15, m: TOP }
    }
    pub fn zero(s: bool) -> F80 {
        F80 { se: (s as u16) << 15, m: 0 }
    }
    pub fn neg(self) -> F80 {
        F80 { se: self.se ^ 0x8000, m: self.m }
    }
    pub fn abs(self) -> F80 {
        F80 { se: self.se & 0x7FFF, m: self.m }
    }
    pub fn class(self) -> Class {
        match (self.exp(), self.m) {
            (0, 0) => Class::Zero,
            (0, _) => Class::Denormal,
            (_, m) if m & TOP == 0 => Class::Unsupported,
            (0x7FFF, TOP) => Class::Infinity,
            (0x7FFF, _) => Class::Nan,
            _ => Class::Normal,
        }
    }
    fn is_snan(self) -> bool {
        self.class() == Class::Nan && self.m & 1 << 62 == 0
    }
    pub fn quiet(self) -> F80 {
        F80 { se: self.se, m: self.m | 1 << 62 }
    }
    /// (Normal and Denormal ones.)
    fn num(self) -> Num {
        let lz = self.m.leading_zeros();
        Num { s: self.sign(), e: self.exp().max(1) - lz as i32, m: self.m << lz }
    }
    fn pack(s: bool, e: i32, m: u64) -> F80 {
        F80 { se: (s as u16) << 15 | (e as u16 & 0x7FFF), m }
    }

    pub fn from_i64(v: i64) -> F80 {
        if v == 0 {
            return F80::ZERO;
        }
        let m = v.unsigned_abs();
        let lz = m.leading_zeros();
        F80::pack(v < 0, BIAS + 63 - lz as i32, m << lz)
    }

    /// A 32 or 64 bit number as it is (`ebits` of exponent, `mbits` of fraction), and
    /// whether it was denormal. A signalling NaN stays one.
    fn widen(v: u64, ebits: u32, mbits: u32) -> (F80, bool) {
        let s = v >> (ebits + mbits) & 1 != 0;
        let top = (1 << ebits) - 1;
        let e = (v >> mbits) as i32 & top;
        let f = v & ((1 << mbits) - 1);
        let frac = f << (63 - mbits);
        let bias = top >> 1;
        if e == top {
            (F80::pack(s, 0x7FFF, TOP | frac), false)
        } else if e != 0 {
            (F80::pack(s, e - bias + BIAS, TOP | frac), false)
        } else if f == 0 {
            (F80::zero(s), false)
        } else {
            let lz = frac.leading_zeros();
            (F80::pack(s, 1 - bias + BIAS - lz as i32, frac << lz), true)
        }
    }
    pub fn from_f32(v: u32) -> (F80, bool) {
        F80::widen(v as u64, 8, 23)
    }
    pub fn from_f64(v: u64) -> (F80, bool) {
        F80::widen(v, 11, 52)
    }

    /// Roughly, for showing it.
    pub fn to_f64_lossy(self) -> f64 {
        let v = match self.class() {
            Class::Zero => 0.0,
            Class::Infinity => f64::INFINITY,
            Class::Nan | Class::Unsupported => f64::NAN,
            _ => {
                let n = self.num();
                (n.m as f64) * 2f64.powi((n.e - BIAS - 63).clamp(-1100, 1100))
            }
        };
        if self.sign() { -v } else { v }
    }
}

/// `v` shifted right by `n`, the bits lost kept in the lowest.
fn jam(v: u128, n: u32) -> u128 {
    match n {
        0 => v,
        1..=127 => v >> n | (v << (128 - n) != 0) as u128,
        _ => (v != 0) as u128,
    }
}

/// The integer square root.
fn isqrt(n: u128) -> u64 {
    // an estimate good to 50 bits, and two steps of Newton's
    let mut r = (n as f64).sqrt() as u128;
    for _ in 0..2 {
        r = (r + n / r) >> 1;
    }
    r = r.min(u64::MAX as u128);
    while r * r > n {
        r -= 1;
    }
    while r < u64::MAX as u128 && (r + 1) * (r + 1) <= n {
        r += 1;
    }
    r as u64
}

impl Cx {
    fn masked(&self, e: u8) -> bool {
        self.mask & e != 0
    }

    /// `m` cut to `prec` bits by the rounding mode: mantissa, carry out, inexact.
    fn cut(&mut self, s: bool, m: u128, prec: u32) -> (u64, bool, bool) {
        let drop = 128 - prec;
        let rest = m & ((1u128 << drop) - 1);
        let half = 1u128 << (drop - 1);
        let mut v = m >> drop;
        let up = match self.rc {
            0 => rest > half || (rest == half && v & 1 != 0),
            1 => rest != 0 && s,
            2 => rest != 0 && !s,
            _ => false,
        };
        self.up = up;
        v += up as u128;
        let carry = v >> prec != 0;
        if carry {
            v >>= 1;
        }
        ((v << (64 - prec)) as u64, carry, rest != 0)
    }

    /// The number `m` (bit 127 set; its lowest bit stands for all that is below) *
    /// 2^(e - BIAS - 127), rounded to `prec` bits and packed.
    fn round(&mut self, s: bool, mut e: i32, m: u128, prec: u32) -> F80 {
        if e <= 0 {
            // small also after rounding, had the exponent no end?
            let (_, carry, _) = self.cut(s, m, prec);
            let tiny = e < 0 || !carry;
            if tiny && !self.masked(UE) {
                self.ex |= UE;
                e += WRAP;
            } else {
                let (v, carry, inexact) = self.cut(s, jam(m, (1 - e) as u32), prec);
                // (a carry into bit 63 makes it the smallest normal number)
                debug_assert!(!carry);
                if inexact {
                    self.ex |= PE | if tiny { UE } else { 0 };
                }
                return F80::pack(s, (v & TOP != 0) as i32, v);
            }
        }
        let (v, carry, inexact) = self.cut(s, m, prec);
        e += carry as i32;
        if e >= 0x7FFF {
            self.ex |= OE;
            if self.masked(OE) {
                self.ex |= PE;
                let to_inf = self.old || self.rc == 0 || self.rc == if s { 1 } else { 2 };
                self.up = to_inf;
                return if to_inf { F80::inf(s) } else { F80::pack(s, 0x7FFE, !0 << (64 - prec)) };
            }
            e -= WRAP;
        }
        if inexact {
            self.ex |= PE;
        }
        // so far out that no bias helps (FSCALE)
        if e >= 0x7FFF || e <= 0 {
            self.ex |= PE;
            self.up = e > 0;
            return if e > 0 { F80::inf(s) } else { F80::zero(s) };
        }
        F80::pack(s, e, v)
    }

    fn invalid(&mut self) -> F80 {
        self.ex |= IE;
        F80::DEFAULT_NAN
    }

    /// The result when one of the two is a NaN or no number at all.
    fn nan2(&mut self, a: F80, b: F80) -> Option<F80> {
        let (ca, cb) = (a.class(), b.class());
        if ca == Class::Unsupported || cb == Class::Unsupported {
            return Some(self.invalid());
        }
        let (na, nb) = (ca == Class::Nan, cb == Class::Nan);
        if !na && !nb {
            return None;
        }
        let (sa, sb) = (a.is_snan(), b.is_snan());
        if sa || sb || self.old {
            self.ex |= IE;
        }
        // a quiet one goes before a signalling one, else the larger mantissa
        let first = if !nb {
            true
        } else if !na {
            false
        } else if sa != sb {
            sb
        } else {
            let (x, y) = (a.quiet().m, b.quiet().m);
            x > y || (x == y && !a.sign())
        };
        Some(if first { a } else { b }.quiet())
    }
    fn nan1(&mut self, a: F80) -> Option<F80> {
        match a.class() {
            Class::Unsupported => Some(self.invalid()),
            Class::Nan => {
                if a.is_snan() || self.old {
                    self.ex |= IE;
                }
                Some(a.quiet())
            }
            _ => None,
        }
    }
    /// Notes denormal operands; true if that ends the operation.
    fn denormal(&mut self, x: &[F80]) -> bool {
        if self.small || x.iter().any(|v| v.class() == Class::Denormal) {
            self.ex |= DE;
            return !self.masked(DE);
        }
        false
    }

    pub fn arith(&mut self, op: Op, a: F80, b: F80) -> F80 {
        let (a, b, op) = match op {
            Op::SubR => (b, a, Op::Sub),
            Op::DivR => (b, a, Op::Div),
            _ => (a, b, op),
        };
        if let Some(n) = self.nan2(a, b) {
            return n;
        }
        let (ca, cb) = (a.class(), b.class());
        let (ia, ib) = (ca == Class::Infinity, cb == Class::Infinity);
        let (za, zb) = (ca == Class::Zero, cb == Class::Zero);
        let s = a.sign() != b.sign();
        match op {
            Op::Mul => {
                if (ia && zb) || (ib && za) {
                    return self.invalid();
                }
                if self.denormal(&[a, b]) {
                    return a;
                }
                if ia || ib {
                    return F80::inf(s);
                }
                if za || zb {
                    return F80::zero(s);
                }
                let (x, y) = (a.num(), b.num());
                let p = x.m as u128 * y.m as u128;
                let lz = p.leading_zeros();
                self.round(s, x.e + y.e - BIAS + 1 - lz as i32, p << lz, self.prec)
            }
            Op::Div => {
                if (ia && ib) || (za && zb) {
                    return self.invalid();
                }
                if zb && !ia {
                    self.ex |= ZE;
                    return F80::inf(s);
                }
                if self.denormal(&[a, b]) {
                    return a;
                }
                if ia {
                    return F80::inf(s);
                }
                if za || ib {
                    return F80::zero(s);
                }
                let (x, y) = (a.num(), b.num());
                let small = x.m < y.m;
                let n = (x.m as u128) << (63 + small as u32);
                let d = y.m as u128;
                let (q, r) = (n / d, n % d);
                let (q2, r2) = ((r << 64) / d, (r << 64) % d);
                self.round(s, x.e - y.e + BIAS - small as i32, q << 64 | q2 | (r2 != 0) as u128, self.prec)
            }
            _ => {
                let b = if op == Op::Sub { b.neg() } else { b };
                let s = a.sign() != b.sign();
                if ia && ib && (s || self.projective) {
                    return self.invalid();
                }
                if self.denormal(&[a, b]) {
                    return a;
                }
                if ia {
                    return a;
                }
                if ib {
                    return b;
                }
                if za && zb {
                    return if s { F80::zero(self.rc == 1) } else { a };
                }
                if za || zb {
                    let n = if za { b } else { a }.num();
                    return self.round(n.s, n.e, (n.m as u128) << 64, self.prec);
                }
                self.add(a.num(), b.num())
            }
        }
    }

    fn add(&mut self, a: Num, b: Num) -> F80 {
        let (a, b) = if (a.e, a.m) >= (b.e, b.m) { (a, b) } else { (b, a) };
        let x = (a.m as u128) << 63;
        let y = jam((b.m as u128) << 63, (a.e - b.e) as u32);
        let v = if a.s == b.s { x + y } else { x - y };
        if v == 0 {
            return F80::zero(self.rc == 1);
        }
        let lz = v.leading_zeros();
        self.round(a.s, a.e + 1 - lz as i32, v << lz, self.prec)
    }

    pub fn sqrt(&mut self, a: F80) -> F80 {
        if let Some(n) = self.nan1(a) {
            return n;
        }
        if a.class() == Class::Zero {
            return a;
        }
        if a.sign() || (self.projective && a.class() == Class::Infinity) {
            return self.invalid();
        }
        if a.class() == Class::Infinity || self.denormal(&[a]) {
            return a;
        }
        let x = a.num();
        let e = x.e - BIAS;
        let n = (x.m as u128) << (63 + (e & 1));
        let r = isqrt(n);
        let rest = n - r as u128 * r as u128;
        // the root goes on with less or more than a half
        let low: u64 = if rest == 0 { 0 } else if rest > r as u128 { 3 << 62 } else { 1 << 62 };
        self.round(false, (e >> 1) + BIAS, (r as u128) << 64 | low as u128, self.prec)
    }

    /// `quiet`: only signalling NaNs are invalid (FUCOM).
    pub fn compare(&mut self, a: F80, b: F80, quiet: bool) -> Order {
        let (ca, cb) = (a.class(), b.class());
        if ca == Class::Unsupported || cb == Class::Unsupported {
            self.ex |= IE;
            return Order::Unordered;
        }
        if ca == Class::Nan || cb == Class::Nan {
            if !quiet || a.is_snan() || b.is_snan() {
                self.ex |= IE;
            }
            return Order::Unordered;
        }
        if self.projective && (ca == Class::Infinity || cb == Class::Infinity) {
            if ca == cb {
                return Order::Equal;
            }
            // (nothing is above or below it)
            self.ex |= IE;
            return Order::Unordered;
        }
        self.denormal(&[a, b]);
        let key = |v: F80, c: Class| match c {
            Class::Zero => (0, 0),
            Class::Infinity => (i32::MAX, 0),
            _ => {
                let n = v.num();
                (n.e + 0x10000, n.m)
            }
        };
        let (ka, kb) = (key(a, ca), key(b, cb));
        let ord = if ka == (0, 0) && kb == (0, 0) {
            std::cmp::Ordering::Equal
        } else {
            match (a.sign(), b.sign()) {
                (false, false) => ka.cmp(&kb),
                (true, true) => kb.cmp(&ka),
                (true, false) => std::cmp::Ordering::Less,
                (false, true) => std::cmp::Ordering::Greater,
            }
        };
        match ord {
            std::cmp::Ordering::Less => Order::Less,
            std::cmp::Ordering::Equal => Order::Equal,
            std::cmp::Ordering::Greater => Order::Greater,
        }
    }

    // --------------------------------------------------------- conversions

    /// To an integer by the rounding mode: (sign, magnitude), None if it has more than
    /// 64 bits. (Finite numbers.)
    fn integer(&mut self, a: F80) -> Option<u64> {
        self.up = false;
        if a.class() == Class::Zero {
            return Some(0);
        }
        let n = a.num();
        let e = n.e - BIAS;
        if e > 63 {
            return None;
        }
        // 64 bits before the point, 64 after it
        let v = jam((n.m as u128) << 64, (63 - e) as u32);
        let (int, frac) = ((v >> 64) as u64, v as u64);
        let up = match self.rc {
            0 => frac > TOP || (frac == TOP && int & 1 != 0),
            1 => frac != 0 && n.s,
            2 => frac != 0 && !n.s,
            _ => false,
        };
        let r = if up { int.checked_add(1)? } else { int };
        self.up = up;
        if frac != 0 {
            self.ex |= PE;
        }
        Some(r)
    }

    /// To an integer of `bits` (16, 32, 64), or the "integer indefinite".
    pub fn to_int(&mut self, a: F80, bits: u32) -> i64 {
        let least = i64::MIN >> (64 - bits);
        let ok = matches!(a.class(), Class::Zero | Class::Normal | Class::Denormal);
        if let Some(m) = if ok { self.integer(a) } else { None } {
            let end = 1u64 << (bits - 1);
            if m < end || (m == end && a.sign()) {
                return if a.sign() { (m as i64).wrapping_neg() } else { m as i64 };
            }
        }
        self.ex = self.ex & !PE | IE;
        self.up = false;
        least
    }

    /// To packed decimal, 18 digits.
    pub fn to_bcd(&mut self, a: F80) -> [u8; 10] {
        let mut out = [0; 10];
        let ok = matches!(a.class(), Class::Zero | Class::Normal | Class::Denormal);
        match if ok { self.integer(a) } else { None } {
            Some(mut m) if m < 1_000_000_000_000_000_000 => {
                for o in &mut out[..9] {
                    *o = (m % 10) as u8 | ((m / 10 % 10) as u8) << 4;
                    m /= 100;
                }
                out[9] = (a.sign() as u8) << 7;
            }
            _ => {
                self.ex = self.ex & !PE | IE;
                self.up = false;
                out[7..].copy_from_slice(&[0xC0, 0xFF, 0xFF]);
            }
        }
        out
    }
    pub fn from_bcd(b: &[u8; 10]) -> F80 {
        let m = b[..9].iter().rev().fold(0u64, |v, d| v.wrapping_mul(100).wrapping_add((d >> 4) as u64 * 10 + (d & 15) as u64));
        let v = F80::from_i64(m as i64);
        if b[9] & 0x80 != 0 { v.neg() } else { v }
    }

    pub fn round_int(&mut self, a: F80) -> F80 {
        if let Some(n) = self.nan1(a) {
            return n;
        }
        if matches!(a.class(), Class::Zero | Class::Infinity) || self.denormal(&[a]) || a.exp() >= BIAS + 63 {
            return a;
        }
        let m = self.integer(a).unwrap_or(0);
        let v = if m == 0 {
            F80::ZERO
        } else {
            let lz = m.leading_zeros();
            F80::pack(false, BIAS + 63 - lz as i32, m << lz)
        };
        if a.sign() { v.neg() } else { v }
    }

    /// To 32 or 64 bits. (Whether it is to be stored is for the caller to see from `ex`.)
    fn narrow(&mut self, a: F80, ebits: u32, mbits: u32) -> u64 {
        let top = (1u64 << ebits) - 1;
        let s = (a.sign() as u64) << (ebits + mbits);
        self.up = false;
        match a.class() {
            Class::Zero => return s,
            Class::Infinity => return s | top << mbits,
            Class::Nan | Class::Unsupported => {
                // (the 8087 stores one as it is)
                let n = if self.old { a } else { self.nan1(a).unwrap_or(a) };
                return ((n.sign() as u64) << (ebits + mbits)) | top << mbits | (n.m & !TOP) >> (63 - mbits);
            }
            _ => {}
        }
        let n = a.num();
        let e = n.e - BIAS + (top >> 1) as i32;
        let m = (n.m as u128) << 64;
        let prec = mbits + 1;
        if e <= 0 {
            let (_, carry, _) = self.cut(n.s, m, prec);
            let tiny = e < 0 || !carry;
            let (v, _, inexact) = self.cut(n.s, jam(m, (1 - e) as u32), prec);
            if tiny && !self.masked(UE) {
                // (nothing will be stored)
                self.ex |= UE;
                return 0;
            }
            if inexact {
                self.ex |= PE | if tiny { UE } else { 0 };
            }
            // (bit 63 counts one into the exponent)
            return s | v >> (63 - mbits);
        }
        let (v, carry, inexact) = self.cut(n.s, m, prec);
        let e = e + carry as i32;
        if e >= top as i32 {
            self.ex |= OE;
            if !self.masked(OE) {
                return 0;
            }
            self.ex |= PE;
            let to_inf = self.old || self.rc == 0 || self.rc == if n.s { 1 } else { 2 };
            self.up = to_inf;
            return s | if to_inf { top << mbits } else { (top << mbits) - 1 };
        }
        if inexact {
            self.ex |= PE;
        }
        s | (e as u64) << mbits | (v & !TOP) >> (63 - mbits)
    }
    pub fn to_f32(&mut self, a: F80) -> u32 {
        self.narrow(a, 8, 23) as u32
    }
    pub fn to_f64(&mut self, a: F80) -> u64 {
        self.narrow(a, 11, 52)
    }

    /// A real number out of memory on its way into a register.
    pub fn widened(&mut self, v: F80) -> F80 {
        if v.is_snan() && !self.old {
            self.ex |= IE;
            return v.quiet();
        }
        v
    }

    // ------------------------------------------------------- FPREM and such

    /// FPREM (`nearest`: FPREM1): the remainder and the quotient's low bits, or None in
    /// their place when the reduction is not finished.
    pub fn rem(&mut self, a: F80, b: F80, nearest: bool) -> (F80, Option<u8>) {
        if let Some(n) = self.nan2(a, b) {
            return (n, Some(0));
        }
        if a.class() == Class::Infinity || b.class() == Class::Zero {
            return (self.invalid(), Some(0));
        }
        if self.denormal(&[a, b]) {
            return (a, Some(0));
        }
        if a.class() == Class::Zero {
            return (a, Some(0));
        }
        if b.class() == Class::Infinity {
            return (self.exact(a.num()), Some(0));
        }
        let (x, y) = (a.num(), b.num());
        let d = x.e - y.e;
        if d < -1 || (d < 0 && !nearest) {
            return (self.exact(x), Some(0));
        }
        // x = m * 2^d units of y's last place
        let part = d >= 64;
        let n = if part { (d & 31 | 32) as u32 } else { d.max(0) as u32 };
        let ym = y.m as u128;
        if d == -1 {
            // half of y at the most: x, or what is missing to y
            return if x.m > y.m {
                (self.exact_u(!x.s, x.e, (ym << 1) - x.m as u128), Some(1))
            } else {
                (self.exact(x), Some(0))
            };
        }
        let v = (x.m as u128) << n;
        let (mut q, mut r) = ((v / ym) as u64, v % ym);
        if part {
            // (the quotient's bits so far are for nobody)
            return (self.exact_u(x.s, y.e + d - n as i32, r), None);
        }
        let mut s = x.s;
        if nearest && (r << 1 > ym || (r << 1 == ym && q & 1 != 0)) {
            q = q.wrapping_add(1);
            r = ym - r;
            s = !s;
        }
        (self.exact_u(s, y.e, r), Some(q as u8 & 7))
    }
    /// `m` units of the last place at exponent `e` (0: a 0 of that sign).
    fn exact_u(&mut self, s: bool, e: i32, m: u128) -> F80 {
        if m == 0 {
            return F80::zero(s);
        }
        let lz = m.leading_zeros();
        self.round(s, e + 64 - lz as i32, m << lz, 64)
    }
    fn exact(&mut self, n: Num) -> F80 {
        self.round(n.s, n.e, (n.m as u128) << 64, 64)
    }

    pub fn scale(&mut self, a: F80, b: F80) -> F80 {
        if let Some(n) = self.nan2(a, b) {
            return n;
        }
        let (ca, cb) = (a.class(), b.class());
        if cb == Class::Infinity && if b.sign() { ca == Class::Infinity } else { ca == Class::Zero } {
            return self.invalid();
        }
        if self.denormal(&[a, b]) {
            return a;
        }
        if cb == Class::Infinity {
            return if b.sign() { F80::zero(a.sign()) } else { F80::inf(a.sign()) };
        }
        if matches!(ca, Class::Zero | Class::Infinity) {
            return a;
        }
        let mut n = a.num();
        if cb != Class::Zero {
            let k = b.num();
            let e = k.e - BIAS;
            let v = if e < 0 { 0 } else if e > 16 { 1 << 17 } else { (k.m >> (63 - e)) as i32 };
            n.e += if k.s { -v } else { v };
        }
        self.exact(n)
    }

    /// Exponent and mantissa.
    pub fn extract(&mut self, a: F80) -> (F80, F80) {
        if let Some(n) = self.nan1(a) {
            return (n, n);
        }
        match a.class() {
            Class::Infinity if self.old => {
                let n = self.invalid();
                return (n, n);
            }
            Class::Infinity => return (F80::inf(false), a),
            Class::Zero if self.old => return (F80::ZERO, a),
            Class::Zero => {
                self.ex |= ZE;
                return (F80::inf(true), a);
            }
            _ => {}
        }
        if self.denormal(&[a]) {
            return (a, a);
        }
        let n = a.num();
        (F80::from_i64((n.e - BIAS) as i64), F80::pack(n.s, BIAS, n.m))
    }

    /// One of the constants: rounded by the mode, no exception.
    pub fn constant(&mut self, x: Big) -> F80 {
        let ex = self.ex;
        if self.old {
            self.rc = 0;
        }
        let v = self.round(x.s, x.e, x.m, 64);
        self.ex = ex;
        self.up = false;
        v
    }

    // ------------------------------------------------------- transcendental

    fn inexact(&mut self, x: Big) -> F80 {
        // (never exact, so never a half or nothing at the end)
        let v = self.round(x.s, x.e, x.m | 1, 64);
        self.ex |= PE;
        v
    }

    /// 2^a - 1 for -1 <= a <= 1.
    pub fn exp2m1(&mut self, a: F80) -> F80 {
        if let Some(n) = self.nan1(a) {
            return n;
        }
        match a.class() {
            Class::Zero => return a,
            Class::Infinity => return if a.sign() { F80::ONE.neg() } else { a },
            _ => {}
        }
        if self.denormal(&[a]) {
            return a;
        }
        let n = a.num();
        if n.e >= BIAS {
            // 1 and -1; what is further out has no result on the 486
            return if n.e == BIAS && n.m == TOP { if n.s { F80::pack(true, BIAS - 1, TOP) } else { a } } else { a };
        }
        let y = Big::from(n).mul(Big::LN2);
        // y + y^2/2! + y^3/3! ...
        let (mut sum, mut t) = (y, y);
        for k in 2..60 {
            t = t.mul(y).div_int(k);
            if t.e < sum.e - 130 {
                break;
            }
            sum = sum.add(t);
        }
        self.inexact(sum)
    }

    /// b * log2(a); `plus1`: b * log2(a + 1).
    pub fn log2(&mut self, a: F80, b: F80, plus1: bool) -> F80 {
        if let Some(n) = self.nan2(a, b) {
            return n;
        }
        let (ca, cb) = (a.class(), b.class());
        let s = b.sign();
        // the logarithm's sign, 0, or infinity
        let (zero, neg, inf) = if plus1 {
            if ca == Class::Zero && cb == Class::Infinity {
                return self.invalid();
            }
            if ca == Class::Infinity && (a.sign() || cb == Class::Zero) {
                return self.invalid();
            }
            (ca == Class::Zero, a.sign(), ca == Class::Infinity)
        } else {
            let one = ca == Class::Normal && a == F80::ONE;
            if (a.sign() && ca != Class::Zero) || (ca == Class::Zero && cb == Class::Zero) || (ca == Class::Infinity && cb == Class::Zero) || (one && cb == Class::Infinity) {
                return self.invalid();
            }
            (one, a.exp() < BIAS, matches!(ca, Class::Infinity | Class::Zero))
        };
        if ca == Class::Zero && inf && cb != Class::Infinity {
            self.ex |= ZE;
            return F80::inf(s != neg);
        }
        if self.denormal(&[a, b]) {
            return b;
        }
        if inf || cb == Class::Infinity {
            return F80::inf(s != neg);
        }
        if zero || cb == Class::Zero {
            return F80::zero(s != neg);
        }
        let x = Big::from(a.num());
        let y = Big::from(b.num());
        // log2(m * 2^e) = e + 2 atanh((m - 1) / (m + 1)) / ln 2
        let (e, z) = if plus1 && x.e < BIAS - 2 {
            (0, x.div(x.add(Big::TWO)))
        } else {
            let mut m = if plus1 { x.add(Big::ONE) } else { x };
            if m.s || m.m == 0 {
                // below -1: no result on the 486
                return a;
            }
            let mut e = m.e - BIAS;
            m.e = BIAS;
            // from the root of 1/2 to that of 2
            if m.m > 0xB504_F333_F9DE_6484 << 64 {
                m.e -= 1;
                e += 1;
            }
            let less = m.add(Big::ONE.neg());
            (e, if less.m == 0 { less } else { less.div(m.add(Big::ONE)) })
        };
        let mut r = Big::from_int(e as i64);
        if z.m != 0 {
            let z2 = z.mul(z);
            let (mut sum, mut p) = (z, z);
            for k in 1..80 {
                p = p.mul(z2);
                let t = p.div_int(2 * k + 1);
                if t.e < sum.e - 130 {
                    break;
                }
                sum = sum.add(t);
            }
            sum.e += 1;
            r = r.add(sum.mul(Big::LOG2E));
        } else if r.m != 0 && b.class() == Class::Normal {
            // a power of 2: the product may be exact (the chip says inexact all the same)
            let ex = self.ex;
            let v = self.arith_full(F80::from_i64(e as i64), b);
            if self.ex == ex {
                self.ex |= PE;
                return v;
            }
            self.ex = ex;
        }
        self.inexact(r.mul(y))
    }
    fn arith_full(&mut self, a: F80, b: F80) -> F80 {
        let prec = std::mem::replace(&mut self.prec, 64);
        let v = self.arith(Op::Mul, a, b);
        self.prec = prec;
        v
    }

    /// The angle of the point (x, y).
    pub fn atan2(&mut self, y: F80, x: F80) -> F80 {
        if let Some(n) = self.nan2(x, y) {
            return n;
        }
        if self.denormal(&[x, y]) {
            return y;
        }
        let (cx, cy) = (x.class(), y.class());
        let s = y.sign();
        let part = |n: u64| Big::PI.mul(Big::from_int(n as i64)).quarter();
        let r = match (cy, cx) {
            (Class::Zero, _) | (Class::Normal | Class::Denormal, Class::Infinity) => {
                if !x.sign() {
                    return F80::zero(s);
                }
                Big::PI
            }
            (Class::Infinity, Class::Infinity) => part(if x.sign() { 3 } else { 1 }),
            (Class::Infinity, _) | (_, Class::Zero) => part(2),
            _ => {
                let (a, b) = (Big::from(y.num()).abs(), Big::from(x.num()).abs());
                let swap = (a.e, a.m) > (b.e, b.m);
                let r = if swap { b.div(a) } else { a.div(b) };
                let mut t = Big::atan(r);
                if swap {
                    t = part(2).add(t.neg());
                }
                if x.sign() {
                    t = Big::PI.add(t.neg());
                } else if !swap && r.exact && t.m == r.m {
                    // so small that it is its own tangent: a little less than it
                    t = t.less();
                }
                t
            }
        };
        self.inexact(if s { r.neg() } else { r })
    }

    /// Sine and cosine, or None: too large (2^63 and up).
    pub fn sincos(&mut self, a: F80) -> Option<(F80, F80)> {
        let (s, c) = match self.trig(a)? {
            Ok(v) => v,
            Err(v) => return Some(v),
        };
        let cos = self.inexact(c);
        let sin = self.inexact(s);
        Some((sin, cos))
    }
    pub fn sin(&mut self, a: F80) -> Option<F80> {
        Some(match self.trig(a)? {
            Ok(v) => self.inexact(v.0),
            Err(v) => v.0,
        })
    }
    pub fn cos(&mut self, a: F80) -> Option<F80> {
        Some(match self.trig(a)? {
            Ok(v) => self.inexact(v.1),
            Err(v) => v.1,
        })
    }
    pub fn tan(&mut self, a: F80) -> Option<F80> {
        Some(match self.trig(a)? {
            Ok((s, c)) => self.inexact(s.div(c)),
            Err(v) => v.0,
        })
    }
    /// Sine and cosine before they are rounded; Err: final results.
    #[allow(clippy::type_complexity)]
    fn trig(&mut self, a: F80) -> Option<Result<(Big, Big), (F80, F80)>> {
        if let Some(n) = self.nan1(a) {
            return Some(Err((n, n)));
        }
        match a.class() {
            Class::Zero => return Some(Err((a, F80::ONE))),
            Class::Infinity => {
                let n = self.invalid();
                return Some(Err((n, n)));
            }
            _ => {}
        }
        if a.exp() >= BIAS + 63 {
            return None;
        }
        if self.denormal(&[a]) {
            return Some(Err((a, a)));
        }
        let n = a.num();
        // the remainder by a quarter turn, with the chip's 66 bits of pi: in units of
        // 2^-65
        let half_pi: u128 = 0xC90F_DAA2_2168_C234 << 2 | 3;
        let e = n.e - BIAS;
        let (mut q, r) = if e < -1 {
            (0u32, Big::from(n).abs())
        } else {
            // m * 2^(e - 63) = m * 2^(e + 2) * 2^-65
            let (mut q, mut r) = (0u32, n.m as u128);
            // (e + 2 from 1 to 64)
            for _ in 0..e + 2 {
                q <<= 1;
                r <<= 1;
                while r >= half_pi {
                    r -= half_pi;
                    q = q.wrapping_add(1);
                }
            }
            let back = r << 1 > half_pi;
            let r = if back { half_pi - r } else { r };
            q = q.wrapping_add(back as u32);
            (q, Big::int(back, r, -65))
        };
        // sin and cos of -pi/4..pi/4
        let r2 = r.mul(r).neg();
        let (mut s, mut t) = (r, r);
        let (mut c, mut u) = (Big::ONE, Big::ONE);
        for k in 1..40u32 {
            u = u.mul(r2).div_int((2 * k - 1) * (2 * k));
            t = t.mul(r2).div_int(2 * k * (2 * k + 1));
            if u.e < BIAS - 130 {
                break;
            }
            c = c.add(u);
            s = s.add(t);
        }
        if r.e < BIAS - 64 {
            // the next terms do not show, but they are there
            (s, c) = (s.less(), c.less());
        }
        q &= 3;
        let (mut s, c) = match q {
            0 => (s, c),
            1 => (c, s.neg()),
            2 => (s.neg(), c.neg()),
            _ => (c.neg(), s),
        };
        if n.s {
            s = s.neg();
        }
        Some(Ok((s, c)))
    }
}

/// A number with 128 bits of mantissa for the transcendental functions' insides (cut,
/// not rounded; no exceptions). m = 0: 0, else bit 127 is set.
#[derive(Clone, Copy, Debug)]
pub struct Big {
    s: bool,
    e: i32,
    m: u128,
    /// a quotient with no remainder
    exact: bool,
}

impl Big {
    const fn new(e: i32, m: u128) -> Big {
        Big { s: false, e: e + BIAS, m, exact: false }
    }
    pub const ONE: Big = Big::new(0, 1 << 127);
    const TWO: Big = Big::new(1, 1 << 127);
    pub const PI: Big = Big::new(1, 0xC90F_DAA2_2168_C234_C4C6_628B_80DC_1CD1);
    pub const LN2: Big = Big::new(-1, 0xB172_17F7_D1CF_79AB_C9E3_B398_03F2_F6AF);
    pub const LOG2E: Big = Big::new(0, 0xB8AA_3B29_5C17_F0BB_BE87_FED0_691D_3E88);
    pub const LOG2T: Big = Big::new(1, 0xD49A_784B_CD1B_8AFE_492B_F6FF_4DAF_DB4C);
    pub const LOG10_2: Big = Big::new(-2, 0x9A20_9A84_FBCF_F798_8F89_59AC_0B7C_9178);

    fn from(n: Num) -> Big {
        Big { s: n.s, e: n.e, m: (n.m as u128) << 64, exact: false }
    }
    /// `v` * 2^`e`
    fn int(s: bool, v: u128, e: i32) -> Big {
        if v == 0 {
            return Big { s, e: 0, m: 0, exact: false };
        }
        let lz = v.leading_zeros();
        Big { s, e: BIAS + e + 127 - lz as i32, m: v << lz, exact: false }
    }
    fn from_int(v: i64) -> Big {
        Big::int(v < 0, v.unsigned_abs() as u128, 0)
    }
    fn neg(self) -> Big {
        Big { s: !self.s, ..self }
    }
    fn abs(self) -> Big {
        Big { s: false, ..self }
    }
    /// The next number towards 0.
    fn less(self) -> Big {
        if self.m == 1 << 127 { Big { e: self.e - 1, m: !0, ..self } } else { Big { m: self.m - 1, ..self } }
    }
    fn quarter(self) -> Big {
        Big { e: self.e - 2, ..self }
    }
    fn mul(self, o: Big) -> Big {
        let s = self.s != o.s;
        if self.m == 0 || o.m == 0 {
            return Big { s, e: 0, m: 0, exact: false };
        }
        let lo = |v: u128| v & u64::MAX as u128;
        let (a, b, c, d) = (self.m >> 64, lo(self.m), o.m >> 64, lo(o.m));
        let (ad, bc) = (a * d, b * c);
        let mid = lo(ad) + lo(bc) + (b * d >> 64);
        let mut m = a * c + (ad >> 64) + (bc >> 64) + (mid >> 64);
        let mut e = self.e + o.e - BIAS + 1;
        if m >> 127 == 0 {
            m = m << 1 | (lo(mid) >> 63);
            e -= 1;
        }
        Big { s, e, m, exact: false }
    }
    fn div_int(self, k: u32) -> Big {
        if self.m == 0 {
            return self;
        }
        let k = k as u128;
        let (q, r) = (self.m / k, self.m % k);
        let lz = q.leading_zeros();
        Big { e: self.e - lz as i32, m: q << lz | (r << lz) / k, ..self }
    }
    fn div(self, o: Big) -> Big {
        let s = self.s != o.s;
        if self.m == 0 {
            return Big { s, ..self };
        }
        let small = self.m < o.m;
        // bit by bit; the remainder may need one more than 128
        let (mut r, mut q) = (self.m, 0u128);
        let mut high = false;
        for i in 0..128 + small as u32 {
            if i != 0 {
                high = r >> 127 != 0;
                r <<= 1;
            }
            q <<= 1;
            if high || r >= o.m {
                r = r.wrapping_sub(o.m);
                q |= 1;
            }
        }
        Big { s, e: self.e - o.e + BIAS - small as i32, m: q, exact: r == 0 }
    }
    fn add(self, o: Big) -> Big {
        if self.m == 0 {
            return o;
        }
        if o.m == 0 {
            return self;
        }
        let (a, b) = if (self.e, self.m) >= (o.e, o.m) { (self, o) } else { (o, self) };
        let d = (a.e - b.e) as u32;
        let y = if d > 127 { 0 } else { b.m >> d };
        if a.s == b.s {
            let (v, over) = a.m.overflowing_add(y);
            return if over { Big { e: a.e + 1, m: v >> 1 | 1 << 127, ..a } } else { Big { m: v, ..a } };
        }
        let v = a.m - y;
        if v == 0 {
            return Big { s: false, e: 0, m: 0, exact: false };
        }
        let lz = v.leading_zeros();
        Big { e: a.e - lz as i32, m: v << lz, ..a }
    }
    /// 0 < r <= 1
    fn atan(r: Big) -> Big {
        // twice atan(r) = 2 atan(r / (1 + sqrt(1 + r^2))) would need a root: take off
        // atan(1/2) or atan(1) where they are nearer than 0
        let near = |k: Big, a: Big| {
            // atan(r) - atan(k) = atan((r - k) / (1 + r k))
            let n = r.add(k.neg());
            a.add(Big::atan_series(if n.m == 0 { n } else { n.div(Big::ONE.add(r.mul(k))) }))
        };
        if r.e < BIAS - 2 {
            Big::atan_series(r)
        } else if r.e == BIAS - 1 && r.m > 0xC000_0000_0000_0000 << 64 || r.e >= BIAS {
            near(Big::ONE, Big::PI.quarter())
        } else {
            near(Big::new(-1, 1 << 127), Big::ATAN_HALF)
        }
    }
    const ATAN_HALF: Big = Big::new(-2, 0xED63_382B_0DDA_7B45_6FE4_45EC_BC3A_8D03);
    fn atan_series(z: Big) -> Big {
        if z.m == 0 {
            return z;
        }
        let z2 = z.mul(z).neg();
        let (mut sum, mut p) = (z, z);
        for k in 1..80 {
            p = p.mul(z2);
            let t = p.div_int(2 * k + 1);
            if t.e < sum.e - 130 {
                break;
            }
            sum = sum.add(t);
        }
        sum
    }
}

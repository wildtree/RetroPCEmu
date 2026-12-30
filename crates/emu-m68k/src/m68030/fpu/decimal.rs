//! The packed decimal format: 17 digits and an exponent of 3, in 96 bits. Worked out
//! with whole numbers as long as it takes, so every digit is right.

use super::float::{Env, Fp, Kind, Num, Round, EXTENDED, INEX1, INEX2, OPERR};

/// A whole number, the lowest word first.
struct Long(Vec<u32>);

impl Long {
    fn new(v: u64) -> Long {
        Long(vec![v as u32, (v >> 32) as u32])
    }
    fn times(&mut self, k: u32) {
        let mut c = 0u64;
        for w in &mut self.0 {
            c += *w as u64 * k as u64;
            *w = c as u32;
            c >>= 32;
        }
        if c != 0 {
            self.0.push(c as u32);
        }
    }
    /// Divide; whether something was left.
    fn over(&mut self, k: u32) -> bool {
        let mut r = 0u64;
        for w in self.0.iter_mut().rev() {
            r = r << 32 | *w as u64;
            *w = (r / k as u64) as u32;
            r %= k as u64;
        }
        while self.0.last() == Some(&0) {
            self.0.pop();
        }
        r != 0
    }
    fn times10(&mut self, mut n: u32) {
        while n >= 9 {
            self.times(1_000_000_000);
            n -= 9;
        }
        self.times(10u32.pow(n));
    }
    fn over10(&mut self, mut n: u32) -> bool {
        let mut rest = false;
        while n >= 9 {
            rest |= self.over(1_000_000_000);
            n -= 9;
        }
        self.over(10u32.pow(n)) | rest
    }
    fn shl(&mut self, n: u32) {
        self.times(1 << (n % 32));
        self.0.splice(0..0, std::iter::repeat_n(0, (n / 32) as usize));
    }
    fn bits(&self) -> u32 {
        self.0.iter().rposition(|&w| w != 0).map_or(0, |i| i as u32 * 32 + 32 - self.0[i].leading_zeros())
    }
    /// The number shifted right by `n`, which leaves at most 128 bits; whether
    /// something was lost.
    fn shr(&self, n: u32) -> (u128, bool) {
        let (skip, bit) = ((n / 32) as usize, n % 32);
        let word = |i: usize| self.0.get(i).copied().unwrap_or(0) as u128;
        let mut v = word(skip) >> bit;
        for i in 1..5 {
            let at = 32 * i as u32 - bit;
            if at < 128 {
                v |= word(skip + i) << at;
            }
        }
        let lost = self.0.iter().take(skip).any(|&w| w != 0) || word(skip) & ((1 << bit) - 1) != 0;
        (v, lost)
    }
}

/// From packed decimal.
pub fn unpack(env: &mut Env, w: [u32; 3]) -> Fp {
    let s = w[0] >> 31 != 0;
    let frac = (w[1] as u64) << 32 | w[2] as u64;
    if w[0] >> 16 & 0x7FFF == 0x7FFF {
        return if frac == 0 { Fp::inf(s) } else { Fp { se: (s as u16) << 15 | 0x7FFF, m: frac | 1 << 63 } };
    }
    let digit = |v: u32, i: u32| (v >> (4 * i)) & 0xF;
    let mut m = digit(w[0], 0) as u64;
    for i in (0..16).rev() {
        m = m * 10 + (frac >> (4 * i) & 0xF);
    }
    if m == 0 {
        return Fp::zero(s);
    }
    let e = (digit(w[0], 6) * 100 + digit(w[0], 5) * 10 + digit(w[0], 4)) as i32;
    let e = if w[0] >> 30 & 1 != 0 { -e } else { e } - 16;
    let mut x = Long::new(m);
    let (shift, mut rest) = if e >= 0 {
        x.times10(e as u32);
        (0, false)
    } else {
        // enough bits before the division for 128 after it
        let n = 128 + 4 * -e as u32;
        x.shl(n);
        (n as i32, x.over10(-e as u32))
    };
    let bits = x.bits();
    let down = bits.saturating_sub(128);
    let (v, lost) = x.shr(down);
    rest |= lost;
    // (no more than 128 bits: a number that short is exact)
    let mut t = Env { exc: 0, ..*env };
    let r = t.pack_as(s, 127 + down as i32 - shift, v | rest as u128, EXTENDED);
    if t.exc & INEX2 != 0 {
        env.exc |= INEX1;
    }
    r
}

/// |n| * 10^p to a whole number, rounded; whether that was exact.
fn scaled(n: Num, p: i32, mode: Round) -> (u128, bool) {
    // two bits more than wanted
    let t = n.e - 63 + 2;
    let up = t.max(0);
    let mut x = Long::new(n.m);
    let mut rest = false;
    if up > 0 {
        x.shl(up as u32);
    }
    if p >= 0 {
        x.times10(p as u32);
    } else {
        rest = x.over10(-p as u32);
    }
    let (v, lost) = x.shr((up - t) as u32);
    rest |= lost;
    let low = (v & 3) as u32 * 2 + rest as u32;
    let v = v >> 2;
    let away = match mode {
        Round::Nearest => low > 4 || (low == 4 && v & 1 != 0),
        Round::Zero => false,
        Round::Minus => n.s && low != 0,
        Round::Plus => !n.s && low != 0,
    };
    (v + away as u128, low == 0)
}

/// To packed decimal: `k` digits (above 0), or -`k` of them after the decimal point.
pub fn pack(env: &mut Env, a: Fp, k: i32) -> [u32; 3] {
    let top = (a.sign() as u32) << 31;
    let n = match a.kind() {
        Kind::Zero => return [top, 0, 0],
        Kind::Inf => return [top | 0x7FFF_0000, 0, 0],
        Kind::Nan => {
            if a.is_snan() {
                env.exc |= super::float::SNAN;
            }
            let m = a.quiet().m;
            return [top | 0x7FFF_0000, (m >> 32) as u32, m as u32];
        }
        Kind::Num(n) => n,
    };
    if k > 17 {
        env.exc |= OPERR;
    }
    // the exponent of 10, or one less; put right by the number of digits
    let mut e = ((n.e as f64 + (n.m as f64 / (1u64 << 63) as f64).log2()) * std::f64::consts::LOG10_2 - 1e-9).floor() as i32;
    let (v, exact, len) = loop {
        let len = (if k > 0 { k } else { e + 1 - k }).clamp(1, 17);
        let (v, exact) = scaled(n, len - 1 - e, env.mode);
        if v < 10u128.pow(len as u32) {
            break (v, exact, len);
        }
        e += 1;
    };
    if !exact {
        env.exc |= INEX2;
    }
    let mut v = v * 10u128.pow((17 - len) as u32);
    let mut digits = 0u128;
    for i in 0..17 {
        digits |= (v % 10) << (4 * i);
        v /= 10;
    }
    let x = e.unsigned_abs();
    if x > 999 {
        env.exc |= OPERR;
    }
    let exp = (x / 100 % 10) << 24 | (x / 10 % 10) << 20 | (x % 10) << 16 | (x / 1000) << 12;
    [top | ((e < 0) as u32) << 30 | exp | (digits >> 64) as u32, (digits >> 32) as u32, digits as u32]
}

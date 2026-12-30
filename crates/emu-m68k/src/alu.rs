//! The arithmetic of the 68000 family on a status register, shared by the MC68000
//! and MC68030 cores: operand sizes, add / subtract, BCD, shifts, conditions.

pub const SR_C: u16 = 0x0001;
pub const SR_V: u16 = 0x0002;
pub const SR_Z: u16 = 0x0004;
pub const SR_N: u16 = 0x0008;
pub const SR_X: u16 = 0x0010;
pub const SR_S: u16 = 0x2000;
pub const SR_T: u16 = 0x8000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sz {
    B,
    W,
    L,
}

impl Sz {
    #[inline]
    pub fn bytes(self) -> u32 {
        match self {
            Sz::B => 1,
            Sz::W => 2,
            Sz::L => 4,
        }
    }
    #[inline]
    pub fn mask(self) -> u32 {
        match self {
            Sz::B => 0xFF,
            Sz::W => 0xFFFF,
            Sz::L => 0xFFFF_FFFF,
        }
    }
    #[inline]
    pub fn msb(self) -> u32 {
        match self {
            Sz::B => 0x80,
            Sz::W => 0x8000,
            Sz::L => 0x8000_0000,
        }
    }
    /// Bits 7-6 of most instructions: 00 byte, 01 word, 10 long.
    pub fn from_bits(b: u16) -> Option<Sz> {
        match b & 3 {
            0 => Some(Sz::B),
            1 => Some(Sz::W),
            2 => Some(Sz::L),
            _ => None,
        }
    }
}

#[inline]
pub fn sext(v: u32, sz: Sz) -> u32 {
    match sz {
        Sz::B => v as u8 as i8 as i32 as u32,
        Sz::W => v as u16 as i16 as i32 as u32,
        Sz::L => v,
    }
}

#[inline]
pub fn flag(sr: u16, m: u16) -> bool {
    sr & m != 0
}
#[inline]
pub fn setf(sr: &mut u16, m: u16, on: bool) {
    if on {
        *sr |= m;
    } else {
        *sr &= !m;
    }
}

pub fn set_nz(sr: &mut u16, v: u32, sz: Sz) {
    let v = v & sz.mask();
    setf(sr, SR_N, v & sz.msb() != 0);
    setf(sr, SR_Z, v == 0);
}
pub fn logic_flags(sr: &mut u16, v: u32, sz: Sz) {
    set_nz(sr, v, sz);
    *sr &= !(SR_V | SR_C);
}

pub fn add(sr: &mut u16, s: u32, d: u32, x: bool, sz: Sz, addx: bool) -> u32 {
    let m = sz.mask();
    let (s, d) = (s & m, d & m);
    let r64 = s as u64 + d as u64 + x as u64;
    let r = (r64 as u32) & m;
    let msb = sz.msb();
    let c = r64 > m as u64;
    let v = ((s ^ r) & (d ^ r) & msb) != 0;
    setf(sr, SR_C, c);
    setf(sr, SR_X, c);
    setf(sr, SR_V, v);
    setf(sr, SR_N, r & msb != 0);
    if addx {
        if r != 0 {
            *sr &= !SR_Z;
        }
    } else {
        setf(sr, SR_Z, r == 0);
    }
    r
}

/// d - s - x, with X set (except for CMP).
pub fn sub(sr: &mut u16, s: u32, d: u32, x: bool, sz: Sz, setx: bool, subx: bool) -> u32 {
    let m = sz.mask();
    let (s, d) = (s & m, d & m);
    let r = d.wrapping_sub(s).wrapping_sub(x as u32) & m;
    let msb = sz.msb();
    let c = (s as u64 + x as u64) > d as u64;
    let v = ((s ^ d) & (r ^ d) & msb) != 0;
    setf(sr, SR_C, c);
    if setx {
        setf(sr, SR_X, c);
    }
    setf(sr, SR_V, v);
    setf(sr, SR_N, r & msb != 0);
    if subx {
        if r != 0 {
            *sr &= !SR_Z;
        }
    } else {
        setf(sr, SR_Z, r == 0);
    }
    r
}

pub fn cond(sr: u16, cc: u16) -> bool {
    let c = flag(sr, SR_C);
    let v = flag(sr, SR_V);
    let z = flag(sr, SR_Z);
    let n = flag(sr, SR_N);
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

pub fn bcd_add(sr: &mut u16, s: u32, d: u32, x: bool) -> u32 {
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
    setf(sr, SR_C, c);
    setf(sr, SR_X, c);
    if r != 0 {
        *sr &= !SR_Z;
    }
    setf(sr, SR_N, r & 0x80 != 0);
    r
}

/// d - s - x in BCD.
pub fn bcd_sub(sr: &mut u16, s: u32, d: u32, x: bool) -> u32 {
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
    setf(sr, SR_C, c);
    setf(sr, SR_X, c);
    if r != 0 {
        *sr &= !SR_Z;
    }
    setf(sr, SR_N, r & 0x80 != 0);
    r
}

/// kind: 0 arithmetic, 1 logical, 2 rotate with X, 3 rotate.
pub fn shift(sr: &mut u16, kind: u16, left: bool, v: u32, count: u32, sz: Sz) -> u32 {
    let bits = sz.bytes() * 8;
    let m = sz.mask();
    let msb = sz.msb();
    let mut v = v & m;
    let mut c = false;
    let mut x = flag(*sr, SR_X);
    let mut ovf = false;
    if count == 0 {
        *sr &= !(SR_V | SR_C);
        if kind == 2 {
            setf(sr, SR_C, x);
        }
        set_nz(sr, v, sz);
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
            setf(sr, SR_X, x);
            setf(sr, SR_V, kind == 0 && left && ovf);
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
            setf(sr, SR_X, x);
            *sr &= !SR_V;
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
            *sr &= !SR_V;
        }
    }
    setf(sr, SR_C, c);
    set_nz(sr, v, sz);
    v
}

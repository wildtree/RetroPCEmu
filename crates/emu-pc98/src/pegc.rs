//! PEGC: the "extended graphics" of the PC-9821s, 256 of 16.7 million colours in 512KB
//! of VRAM of its own, a byte for a dot. Port 6Ah turns it on (21h, 20h: off; allowed by
//! 07h); its registers are then in the memory at E0000h:
//!
//!   E0004h, E0006h  which 32KB of the VRAM (bits 3-0) is at A8000h and at B0000h
//!   E0100h  bit 0: 0 = a byte a dot (packed), 1 = planes (below)
//!   E0102h  bit 0: the whole VRAM at F00000h (and FFF00000h)
//!   E0104h  planes: bits that a write leaves alone and a read does not compare
//!   E0108h  bits 7-0 the raster operation, bit 8 = 1 the source is the CPU (0: what was
//!           read last), 9 = 1 from the right to the left, 11-10 the colours of the
//!           operation (0 the pattern, 1 E0118h, 2 E0114h, 3 E0114h where the source is
//!           1 and E0118h where it is 0), 12 = 1 use it (0: the source as it is),
//!           13 = 1 a read fills the pattern, 15 = 1 the pattern's registers are dots
//!   E010Ch  dots of an access that are written (32 bits, the first dot is bit 7)
//!   E0110h  dots of a block - 1 (12 bits)
//!   E0112h  first dot of the source in its first access, E0113h of the destination
//!   E0114h, E0118h  colours
//!   E0120h  the pattern of 32 dots: a dot each 4 bytes, or a plane each 4 bytes (bit n
//!           is dot n)
//!
//! With the planes an access of the CPU at A8000h-B7FFFh is 8, 16 or 32 dots at once, a
//! bit for each (the first dot is bit 7 of the lowest byte). A read tells which dots have
//! the colour E0114h; a write puts the source through the raster operation.
//!
//! NEC gave out nothing about the registers from E0100h on. Those of the packed mode are
//! what NEC's own start-up test and BIOS use; the planes follow the descriptions made by
//! other emulators' authors (MAME's pc9821), and were not compared with a machine.

use emu_core::StateIo;

/// Dots of the VRAM.
pub const DOTS: usize = 0x80000;

/// Offsets in `regs`, from E0100h.
const MODE: usize = 0x00;
const LINEAR: usize = 0x02;
const PLANES: usize = 0x04;
const ROP: usize = 0x08;
const MASK: usize = 0x0C;
const LENGTH: usize = 0x10;
const SHIFT_SRC: usize = 0x12;
const SHIFT_DST: usize = 0x13;
const COLOR1: usize = 0x14;
const COLOR2: usize = 0x18;

pub struct Pegc {
    bank: [u8; 2],
    regs: [u8; 0x20],
    pattern: [u8; 32],
    /// dots read (or given by the CPU) and not yet written
    fifo: Vec<u8>,
    /// dots left of the block; 0: the next access starts one
    left: u16,
    /// dots still to be passed over, source and destination
    skip: [u8; 2],
}

impl Default for Pegc {
    fn default() -> Self {
        Pegc { bank: [0; 2], regs: [0; 0x20], pattern: [0; 32], fifo: vec![], left: 0, skip: [0; 2] }
    }
}

impl Pegc {
    pub fn planar(&self) -> bool {
        self.regs[MODE] & 1 != 0
    }
    pub fn linear(&self) -> bool {
        self.regs[LINEAR] & 1 != 0
    }
    pub fn banks(&self) -> [u8; 2] {
        self.bank
    }

    fn rop(&self) -> u16 {
        u16::from_le_bytes([self.regs[ROP], self.regs[ROP + 1]])
    }

    /// The registers, `o` from E0000h.
    pub fn read_reg(&self, o: u32) -> u8 {
        let o = o as usize & 0x7FFF;
        match o {
            4 => self.bank[0],
            6 => self.bank[1],
            0x100..=0x11F => self.regs[o - 0x100],
            0x120..=0x19F => {
                let (n, lane) = ((o - 0x120) >> 2, o & 3);
                if self.rop() & 0x8000 != 0 {
                    if lane == 0 { self.pattern[n] } else { 0 }
                } else if n < 8 {
                    (0..8).fold(0, |v, i| v | ((self.pattern[lane * 8 + i] >> n) & 1) << i)
                } else {
                    0
                }
            }
            _ => 0,
        }
    }

    pub fn write_reg(&mut self, o: u32, v: u8) {
        let o = o as usize & 0x7FFF;
        match o {
            4 => self.bank[0] = v & 15,
            6 => self.bank[1] = v & 15,
            0x100..=0x11F => {
                self.regs[o - 0x100] = v;
                if (LENGTH..COLOR1).contains(&(o - 0x100)) || o - 0x100 == ROP + 1 {
                    self.finish();
                }
            }
            0x120..=0x19F => {
                let (n, lane) = ((o - 0x120) >> 2, o & 3);
                if self.rop() & 0x8000 != 0 {
                    if lane == 0 {
                        self.pattern[n] = v;
                    }
                } else if n < 8 {
                    for i in 0..8 {
                        let p = &mut self.pattern[lane * 8 + i];
                        *p = *p & !(1 << n) | ((v >> i) & 1) << n;
                    }
                }
            }
            _ => {}
        }
    }

    fn finish(&mut self) {
        self.left = 0;
        self.fifo.clear();
    }

    fn begin(&mut self) {
        if self.left == 0 {
            self.left = (u16::from_le_bytes([self.regs[LENGTH], self.regs[LENGTH + 1]]) & 0xFFF) + 1;
            self.skip = [self.regs[SHIFT_SRC] & 31, self.regs[SHIFT_DST] & 31];
            self.fifo.clear();
        }
    }

    /// The dot of the VRAM an access at byte `o` from A8000h begins with, and the place of
    /// the `i`th dot worked on (from the right to the left if so told).
    fn at(&self, o: u32, i: usize, dots: usize) -> usize {
        let i = if self.rop() & 0x0200 != 0 { dots - 1 - i } else { i };
        (o as usize * 8 + i) & (DOTS - 1)
    }

    /// The bit for dot `i` of an access.
    fn bit(i: usize) -> u32 {
        1 << (i & !7 | (7 - (i & 7)))
    }

    /// The first bytes of an access use the dots of their place in the 16.
    fn lane(o: u32, dots: usize) -> usize {
        if dots == 8 { (o as usize & 1) * 8 } else { 0 }
    }

    /// A read of `dots` (8, 16 or 32) dots with the planes.
    pub fn read(&mut self, mem: &[u8], o: u32, dots: usize) -> u32 {
        let rop = self.rop();
        let lane = Self::lane(o, dots);
        let mut v = 0;
        for i in 0..dots {
            let d = mem[(o as usize * 8 + i) & (DOTS - 1)];
            if (d ^ self.regs[COLOR1]) & !self.regs[PLANES] == 0 {
                v |= Self::bit(i);
            }
            if rop & 0x2000 != 0 {
                self.pattern[lane + i] = d;
            }
        }
        if rop & 0x0100 == 0 {
            self.begin();
            for i in 0..dots {
                if self.skip[0] > 0 {
                    self.skip[0] -= 1;
                } else if self.fifo.len() < 64 {
                    self.fifo.push(mem[self.at(o, i, dots)]);
                }
            }
        }
        v
    }

    /// A write of `dots` dots with the planes.
    pub fn write(&mut self, mem: &mut [u8], o: u32, dots: usize, v: u32) {
        let rop = self.rop();
        let lane = Self::lane(o, dots);
        let mask = u32::from_le_bytes(self.regs[MASK..MASK + 4].try_into().unwrap());
        let keep = self.regs[PLANES];
        let [c1, c2] = [self.regs[COLOR1], self.regs[COLOR2]];
        self.begin();
        if rop & 0x0100 != 0 {
            for i in 0..dots {
                if self.skip[0] > 0 {
                    self.skip[0] -= 1;
                } else if self.fifo.len() < 64 {
                    self.fifo.push(if v & Self::bit(i) != 0 { 0xFF } else { 0 });
                }
            }
        }
        let mut used = 0;
        for i in 0..dots {
            if self.skip[1] > 0 {
                self.skip[1] -= 1;
                continue;
            }
            let Some(&s) = self.fifo.get(used).filter(|_| self.left > 0) else { break };
            used += 1;
            self.left -= 1;
            if mask & Self::bit(lane + i) == 0 {
                continue;
            }
            let at = self.at(o, i, dots);
            let d = mem[at];
            let p = self.pattern[lane + i];
            let (one, zero) = match rop >> 10 & 3 {
                0 => (p, p),
                1 => (c2, c2),
                2 => (c1, c1),
                _ => (c1, c2),
            };
            let r = if rop & 0x1000 != 0 { raster(rop as u8, s, d, one, zero) } else { s };
            mem[at] = d & keep | r & !keep;
        }
        self.fifo.drain(..used);
        if self.left == 0 {
            self.finish();
        }
    }

    pub fn describe(&self) -> String {
        format!("PEGC banks={:X?} regs={:02X?} left={} fifo={}", self.bank, self.regs, self.left, self.fifo.len())
    }

    pub fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.bank);
        s.f(&mut self.regs);
        s.f(&mut self.pattern);
        s.f(&mut self.fifo);
        s.f(&mut self.left);
        s.f(&mut self.skip);
    }
}

/// The raster operation: bit 7 of `op` is what comes of source 1, destination 1, colour 1,
/// bit 0 of all three 0. The colour is `one` where the source is 1, `zero` where it is 0.
fn raster(op: u8, s: u8, d: u8, one: u8, zero: u8) -> u8 {
    let c = one & s | zero & !s;
    (0..8).filter(|k| op >> k & 1 != 0).fold(0, |v, k| {
        v | (if k & 4 != 0 { s } else { !s }) & (if k & 2 != 0 { d } else { !d }) & (if k & 1 != 0 { c } else { !c })
    })
}

/// The colours the 256 have after a reset, as (g, r, b): the table of the PC-9821Ap, As and
/// Ae in UNDOCUMENTED 9801/9821 Vol. 2 (io_disp.txt).
pub fn first_palette() -> [[u8; 3]; 256] {
    std::array::from_fn(|n| {
        let n = n as u8;
        if n & 7 != 0 {
            [4u8, 2, 1].map(|b| if n & b != 0 { n | 7 } else { 0 })
        } else {
            [n.saturating_sub(4); 3]
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(p: &mut Pegc, o: u32, v: &[u8]) {
        for (i, &b) in v.iter().enumerate() {
            p.write_reg(0x100 + o + i as u32, b);
        }
    }

    fn planes(rop: u16, len: u16) -> Pegc {
        let mut p = Pegc::default();
        set(&mut p, 0, &[1]);
        set(&mut p, 8, &rop.to_le_bytes());
        set(&mut p, 0x0C, &[0xFF; 4]);
        set(&mut p, 0x10, &(len - 1).to_le_bytes());
        p
    }

    #[test]
    fn the_cpu_draws_a_pattern_of_bits() {
        // the colour 5Ah where the CPU has 1, C3h where it has 0
        let mut p = planes(0x1D00 | 0b1010_1010, 16);
        set(&mut p, 0x14, &[0x5A, 0, 0, 0, 0xC3]);
        let mut m = vec![0x11; DOTS];
        p.write(&mut m, 2, 16, 0x0180);
        let want: Vec<u8> = (0..16).map(|i| if i == 0 || i == 15 { 0x5A } else { 0xC3 }).collect();
        assert_eq!(m[16..32], want[..]);
        assert_eq!((m[15], m[32]), (0x11, 0x11));
        // and finds the colour again
        assert_eq!(p.read(&m, 2, 16), 0x0180);
        assert_eq!(p.read(&m, 3, 8), 0x01);
        // the high planes left alone, the low ones 0
        set(&mut p, 4, &[0xF0]);
        set(&mut p, 9, &[0x01]);
        p.write(&mut m, 2, 16, 0);
        assert_eq!(m[16..18], [0x50, 0xC0]);
    }

    #[test]
    fn a_block_moves_by_dots() {
        for back in [false, true] {
            let mut p = planes(if back { 0x0200 } else { 0 }, 20);
            set(&mut p, 0x12, &[3, 5]);
            let mut m: Vec<u8> = (0..DOTS).map(|i| i as u8).collect();
            let (from, to) = (8u32, 0x100u32);
            for k in 0..2 {
                let k = if back { 2 - 2 * k } else { 2 * k };
                p.read(&m, from + k, 16);
                p.write(&mut m, to + k, 16, 0);
            }
            let first = if back { 32 - 5 - 20 } else { 5 };
            let src = if back { 64 + 32 - 3 - 20 } else { 64 + 3 };
            let at = to as usize * 8 + first;
            assert_eq!(m[at..at + 20], (src..src + 20).map(|v| v as u8).collect::<Vec<_>>()[..], "back {}", back);
            assert_eq!([m[at - 1], m[at + 20]], [(at - 1) as u8, (at + 20) as u8]);
            assert_eq!(p.left, 0);
        }
    }

    #[test]
    fn the_pattern_is_dots_or_planes() {
        let mut p = planes(0x8000, 16);
        for i in 0..32 {
            p.write_reg(0x120 + i * 4, i as u8);
        }
        assert_eq!([p.read_reg(0x120 + 4 * 9), p.read_reg(0x121)], [9, 0]);
        set(&mut p, 9, &[0]);
        assert_eq!((0..4).map(|i| p.read_reg(0x120 + i)).collect::<Vec<_>>(), [0xAA; 4]);
        assert_eq!((0..4).map(|i| p.read_reg(0x130 + i)).collect::<Vec<_>>(), [0, 0, 0xFF, 0xFF]);
        // 32 dots of it at once
        set(&mut p, 0x10, &[31, 0]);
        set(&mut p, 8, &[0b1010_1010, 0x11]);
        let mut m = vec![0; DOTS];
        p.write(&mut m, 4, 32, 0);
        assert_eq!(m[32..64], (0..32).collect::<Vec<u8>>()[..]);
        // a read takes the pattern from the picture
        set(&mut p, 9, &[0xA1]);
        m[0x200..0x210].fill(0x77);
        p.read(&m, 0x40, 16);
        assert_eq!([p.read_reg(0x120), p.read_reg(0x120 + 60), p.read_reg(0x120 + 64)], [0x77, 0x77, 16]);
    }

    #[test]
    fn the_first_palette() {
        let p = first_palette();
        assert_eq!([p[0], p[0x40], p[0x80], p[0xC0]], [[0; 3], [0x3C; 3], [0x7C; 3], [0xBC; 3]]);
        assert_eq!(p[0x46], [0x47, 0x47, 0]);
    }
}

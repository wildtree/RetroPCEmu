//! EGC (Enhanced Graphic Charger): the logic between the CPU and the graphic VRAM of
//! the PC-98s with a 286 or later. It takes over from the GRCG (7Ch bit 7) when the
//! mode flip-flops say so (6Ah: 07h, 05h), and works on 16 dots of all the planes at
//! once: a shifter that moves the source by any number of dots, and a raster
//! operation of source, destination and pattern.
//!
//! Registers (04A0h-04AFh, words, write only; they take writes only while the EGC is
//! at work):
//!
//! | port | |
//! |---|---|
//! | 4A0h | bits 3-0: planes I G R B left alone |
//! | 4A2h | bits 14-13: the pattern is 00 the pattern register, 01 the background colour, 10 the foreground colour; bits 9-8: plane that reads give |
//! | 4A4h | bit 13: reads compare the planes with the foreground colour (1 where all match); bits 12-11: writes put 00 the CPU's data, 01 the raster operation, 10 the pattern; bit 10: the shifter takes 0 the VRAM read, 1 the CPU's data; bits 9-8: the pattern register takes 01 what is read, 10 what is overwritten; bits 7-0: the raster operation (source F0h, destination CCh, pattern AAh) |
//! | 4A6h | foreground colour |
//! | 4A8h | mask: dots with 0 are left alone (takes writes only while 4A2h chooses the pattern register) |
//! | 4AAh | background colour |
//! | 4ACh | bit 12: 0 dots count to the right, 1 to the left; bits 7-4: first dot of the destination in its word, bits 3-0: of the source |
//! | 4AEh | dots of a line - 1 |
//!
//! The shifter is a queue of dots. A word that goes in leaves out the dots before the
//! source's first one, a word that comes out those before the destination's first and
//! those after the line's last; when the queue has too few for the word nothing is
//! written. After the last dot (and a write to 4ACh or 4AEh) it starts over. Going
//! left is the same with the words turned round.
//!
//! What the published register descriptions (UNDOCUMENTED 9801/9821 Vol. 2) leave open,
//! or say the other way round (the mask, the comparing reads), is as in MAME and Neko
//! Project II, where the two agree. The usual access is a word (NEC allows no other); bytes work the
//! same way on 8 dots.
//!
//! In here a word's bit 15 is its leftmost dot: the byte at the even address is the
//! high one.

use emu_core::StateIo;

/// The part of a word that an access reaches.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lane {
    Word,
    /// the byte at the even address (the left 8 dots)
    Even,
    Odd,
}

impl Lane {
    fn mask(self) -> u16 {
        match self {
            Lane::Word => 0xFFFF,
            Lane::Even => 0xFF00,
            Lane::Odd => 0x00FF,
        }
    }
    fn dots(self) -> u32 {
        if self == Lane::Word { 16 } else { 8 }
    }
    fn shift(self) -> u32 {
        if self == Lane::Even { 8 } else { 0 }
    }
}

/// `dots` low bits set.
fn ones(dots: u32) -> u16 {
    ((1u32 << dots) - 1) as u16
}

#[derive(Clone)]
pub struct Egc {
    /// the registers, 4A0h first
    reg: [u16; 8],
    mask: u16,
    /// pattern registers (B R G I, as all the plane arrays)
    pat: [u16; 4],
    /// what the shifter gave last, and the dots of it that count
    src: [u16; 4],
    src_mask: u16,
    /// a read has moved the shifter since the last write
    fresh: bool,
    /// the shifter's dots, the newest at the bottom
    queue: [u64; 4],
    held: u32,
    /// dots still to leave out of what goes in and what comes out, and to write
    skip_in: u32,
    skip_out: u32,
    left: u32,
}

impl Egc {
    /// The registers, for the debugger.
    pub fn describe(&self) -> String {
        format!("EGC regs={:04X?} mask={:04X}", self.reg, self.mask)
    }
}

impl Default for Egc {
    fn default() -> Self {
        let mut e = Egc {
            reg: [0xFFF0, 0x00FF, 0, 0, 0, 0, 0, 0x000F],
            mask: 0xFFFF,
            pat: [0; 4],
            src: [0; 4],
            src_mask: 0xFFFF,
            fresh: false,
            queue: [0; 4],
            held: 0,
            skip_in: 0,
            skip_out: 0,
            left: 0,
        };
        e.restart();
        e
    }
}

impl Egc {
    /// A byte of the registers (port 4A0h + `n`).
    pub fn write_reg(&mut self, n: usize, v: u8) {
        let put = |w: &mut u16| *w = if n & 1 != 0 { (*w & 0xFF) | (v as u16) << 8 } else { (*w & 0xFF00) | v as u16 };
        let r = n >> 1 & 7;
        if r == 4 {
            if self.reg[1] & 0x6000 == 0 {
                // (its low byte is for the even address: the left dots here)
                let mut m = self.mask.swap_bytes();
                put(&mut m);
                self.mask = m.swap_bytes();
            }
            return;
        }
        put(&mut self.reg[r]);
        if r >= 6 {
            self.restart();
            self.src_mask = 0xFFFF;
            self.fresh = false;
        }
    }

    fn restart(&mut self) {
        self.skip_in = self.reg[6] as u32 & 15;
        self.skip_out = self.reg[6] as u32 >> 4 & 15;
        self.left = (self.reg[7] as u32 & 0xFFF) + 1;
        self.held = 0;
    }

    /// The part of `w` that `lane` is, its first dot at the top.
    fn dots_of(&self, w: u16, lane: Lane) -> u16 {
        let v = (w & lane.mask()) >> lane.shift();
        if self.reg[6] & 0x1000 != 0 { v.reverse_bits() >> (16 - lane.dots()) } else { v }
    }

    /// The inverse.
    fn to_lane(&self, v: u16, lane: Lane) -> u16 {
        let v = if self.reg[6] & 0x1000 != 0 { v.reverse_bits() >> (16 - lane.dots()) } else { v };
        v << lane.shift()
    }

    /// The shifter takes a word (or byte) of each plane and gives the next one.
    fn shift(&mut self, data: [u16; 4], lane: Lane) {
        let n = lane.dots();
        if self.held <= 16 {
            if self.skip_in >= n {
                self.skip_in -= n;
            } else {
                for k in 0..4 {
                    self.queue[k] = self.queue[k] << n | self.dots_of(data[k], lane) as u64;
                }
                self.held += n - self.skip_in;
                self.skip_in = 0;
            }
        }
        self.src_mask &= !lane.mask();
        if self.skip_out >= n {
            self.skip_out -= n;
            return;
        }
        let take = n - self.skip_out;
        if self.held < take {
            return;
        }
        self.held -= take;
        self.skip_out = 0;
        for k in 0..4 {
            let v = (self.queue[k] >> self.held) as u16 & ones(take);
            self.src[k] = (self.src[k] & !lane.mask()) | self.to_lane(v, lane);
        }
        let past = take.saturating_sub(self.left);
        self.src_mask |= self.to_lane(ones(take) & !ones(past), lane);
        self.left -= take - past;
        if self.left == 0 {
            self.restart();
        }
    }

    fn color(&self, r: usize) -> [u16; 4] {
        std::array::from_fn(|k| if self.reg[r] >> k & 1 != 0 { 0xFFFF } else { 0 })
    }

    fn pattern(&self) -> [u16; 4] {
        match self.reg[1] >> 13 & 3 {
            1 => self.color(5),
            2 => self.color(3),
            _ => self.pat,
        }
    }

    fn load_pattern(&mut self, vram: [u16; 4], lane: Lane) {
        let m = lane.mask();
        for (p, v) in self.pat.iter_mut().zip(vram) {
            *p = (*p & !m) | (v & m);
        }
    }

    /// The CPU reads where the planes hold `vram`.
    pub fn read(&mut self, vram: [u16; 4], lane: Lane) -> u16 {
        let ope = self.reg[2];
        if ope & 0x0400 == 0 {
            self.shift(vram, lane);
            self.fresh = true;
        }
        if ope & 0x0300 == 0x0100 {
            self.load_pattern(vram, lane);
        }
        if ope & 0x2000 != 0 {
            let c = if self.reg[1] >> 13 & 3 == 1 { self.color(5) } else { self.color(3) };
            !vram.iter().zip(c).fold(0, |d, (v, c)| d | (v ^ c))
        } else {
            let k = self.reg[1] as usize >> 8 & 3;
            if ope & 0x0400 == 0 { self.src[k] } else { vram[k] }
        }
    }

    /// The CPU writes `data` where the planes hold `vram`: what they hold then.
    pub fn write(&mut self, vram: [u16; 4], data: u16, lane: Lane) -> [u16; 4] {
        let ope = self.reg[2];
        let source = ope >> 11 & 3;
        if ope & 0x0300 == 0x0200 {
            self.load_pattern(vram, lane);
        }
        // writes of the CPU's data or the pattern keep to the line's dots with no read
        // before them, too
        if ope & 0x0400 != 0 || (source != 1 && !self.fresh) {
            self.shift([data; 4], lane);
        }
        self.fresh = false;
        let p = self.pattern();
        let m = self.mask & self.src_mask & lane.mask();
        std::array::from_fn(|k| {
            if self.reg[0] >> k & 1 != 0 {
                return vram[k];
            }
            let v = match source {
                0 => data,
                1 => rop(ope as u8, self.src[k], vram[k], p[k]),
                2 => p[k],
                _ => return vram[k],
            };
            (vram[k] & !m) | (v & m)
        })
    }

    pub fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.reg);
        s.f(&mut self.mask);
        s.f(&mut self.pat);
        s.f(&mut self.src);
        s.f(&mut self.src_mask);
        s.f(&mut self.fresh);
        s.f(&mut self.queue);
        s.f(&mut self.held);
        s.f(&mut self.skip_in);
        s.f(&mut self.skip_out);
        s.f(&mut self.left);
    }
}

/// The raster operation: bit (s d p) of `op` for each dot.
fn rop(op: u8, s: u16, d: u16, p: u16) -> u16 {
    match op {
        0xF0 => s,
        0xCC => d,
        0xAA => p,
        _ => (0..8u16).filter(|i| op >> i & 1 != 0).fold(0, |v, i| {
            let a = if i & 4 != 0 { s } else { !s };
            let b = if i & 2 != 0 { d } else { !d };
            let c = if i & 1 != 0 { p } else { !p };
            v | (a & b & c)
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(e: &mut Egc, port: u16, v: u16) {
        e.write_reg(port as usize - 0x4A0, v as u8);
        e.write_reg(port as usize - 0x49F, (v >> 8) as u8);
    }

    /// Words of a line of dots, plane k with its own pattern.
    fn line(seed: u32) -> Vec<[u16; 4]> {
        let mut x = seed | 1;
        (0..12)
            .map(|_| {
                std::array::from_fn(|_| {
                    x ^= x << 13;
                    x ^= x >> 17;
                    x ^= x << 5;
                    x as u16
                })
            })
            .collect()
    }

    fn dot(l: &[[u16; 4]], x: usize) -> [bool; 4] {
        std::array::from_fn(|k| l[x / 16][k] >> (15 - x % 16) & 1 != 0)
    }

    /// Copies of every alignment, both ways and several lengths against dot by dot
    /// ones: one word more is read first when the source starts further in its word.
    #[test]
    fn copies_any_dots_to_any_dots() {
        let from = line(0x1234_5678);
        let back = line(0x9ABC_DEF1);
        for left in [false, true] {
            for s in 0..16usize {
                for d in 0..16usize {
                    for len in [1usize, 5, 16, 17, 40, 64, 100] {
                        let mut e = Egc::default();
                        set(&mut e, 0x4A0, 0xFFF0);
                        set(&mut e, 0x4A2, 0x00FF);
                        set(&mut e, 0x4A4, 0x28F0); // the source, from the VRAM
                        set(&mut e, 0x4A8, 0xFFFF);
                        set(&mut e, 0x4AC, (left as u16) << 12 | (d as u16) << 4 | s as u16);
                        set(&mut e, 0x4AE, len as u16 - 1);
                        let mut to = back.clone();
                        let at = |i: usize| if left { from.len() - 1 - i } else { i };
                        let mut r = 0;
                        if s > d {
                            e.read(from[at(r)], Lane::Word);
                            r += 1;
                        }
                        for w in 0..(d + len).div_ceil(16) {
                            e.read(from.get(at(r)).copied().unwrap_or_default(), Lane::Word);
                            r += 1;
                            to[at(w)] = e.write(to[at(w)], 0, Lane::Word);
                        }
                        for x in 0..from.len() * 16 {
                            let place = |x: usize| if left { from.len() * 16 - 1 - x } else { x };
                            let want = if (d..d + len).contains(&x) { dot(&from, place(x - d + s)) } else { dot(&back, place(x)) };
                            assert_eq!(dot(&to, place(x)), want, "left {} {} -> {} length {} dot {}", left, s, d, len, x);
                        }
                    }
                }
            }
        }
    }

    /// The same copy by bytes, while a byte is read and written in the same half of its
    /// word (as in the reference emulators: the shifter's output stays in that half).
    #[test]
    fn copies_by_bytes() {
        let from = line(77);
        for (s, d) in [(0usize, 0usize), (3, 3), (0, 5), (2, 7)] {
            let mut e = Egc::default();
            set(&mut e, 0x4A4, 0x08F0);
            set(&mut e, 0x4AC, (d as u16) << 4 | s as u16);
            set(&mut e, 0x4AE, 39);
            let mut to = vec![[0u16; 4]; 12];
            let lane = |i: usize| if i & 1 == 0 { Lane::Even } else { Lane::Odd };
            for w in 0..(d + 40).div_ceil(8) {
                e.read(from[w / 2], lane(w));
                to[w / 2] = e.write(to[w / 2], 0, lane(w));
            }
            for x in 0..192 {
                let want = if (d..d + 40).contains(&x) { dot(&from, x - d + s) } else { [false; 4] };
                assert_eq!(dot(&to, x), want, "{} -> {} dot {}", s, d, x);
            }
        }
    }

    #[test]
    fn raster_operations_and_the_pattern() {
        for op in 0..=255u8 {
            let v = rop(op, 0xF0F0, 0xCCCC, 0xAAAA);
            assert_eq!(v, (op as u16) << 8 | op as u16);
        }
        let vram = [0x00FF, 0x0F0F, 0x3333, 0x5555];
        // a fill with the foreground colour (5: B and G) of dots 4-23, plane I left alone
        let mut e = Egc::default();
        set(&mut e, 0x4A0, 0xFFF8);
        set(&mut e, 0x4A8, 0xFFFF);
        set(&mut e, 0x4A2, 0x40FF);
        set(&mut e, 0x4A6, 0x0005);
        set(&mut e, 0x4A4, 0x1000);
        set(&mut e, 0x4AC, 0x0040);
        set(&mut e, 0x4AE, 19);
        assert_eq!(e.write(vram, 0, Lane::Word), [0x0FFF, 0x0000, 0x3FFF, 0x5555]);
        assert_eq!(e.write(vram, 0, Lane::Word), [0xFFFF, 0x000F, 0xFF33, 0x5555]);
        // the mask takes no writes while a colour is chosen
        set(&mut e, 0x4A8, 0x0000);
        assert_eq!(e.write(vram, 0, Lane::Word)[0], 0x0FFF);
        // the pattern register: loaded by a read, then put through the mask, whose
        // low byte is for the left dots
        let mut e = Egc::default();
        set(&mut e, 0x4A8, 0x00FF);
        set(&mut e, 0x4A4, 0x0DAA); // P, the shifter on the CPU's data
        e.read([1, 2, 3, 4].map(|v| v * 0x1111), Lane::Word);
        assert_eq!(e.write([0; 4], 0, Lane::Word), [0x1100, 0x2200, 0x3300, 0x4400]);
        // loaded by the write itself: P is then the old picture (D ^ P clears it)
        let mut e = Egc::default();
        set(&mut e, 0x4A4, 0x0E66);
        assert_eq!(e.write(vram, 0xFFFF, Lane::Word), [0; 4]);
        // the CPU's data as the source: S ^ D
        let mut e = Egc::default();
        set(&mut e, 0x4A4, 0x0C3C);
        assert_eq!(e.write(vram, 0xFF00, Lane::Word), vram.map(|v| v ^ 0xFF00));
    }

    #[test]
    fn reads() {
        let vram = [0xFF00, 0x0FF0, 0x00FF, 0xF00F];
        let mut e = Egc::default();
        set(&mut e, 0x4A2, 0x02FF);
        assert_eq!(e.read(vram, Lane::Word), 0x00FF);
        // where the dots are colour 3 (B and R)
        set(&mut e, 0x4A2, 0x40FF);
        set(&mut e, 0x4A6, 3);
        set(&mut e, 0x4A4, 0x2000);
        assert_eq!(e.read(vram, Lane::Word), 0x0F00);
    }
}

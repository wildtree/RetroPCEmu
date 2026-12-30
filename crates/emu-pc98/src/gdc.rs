//! NEC uPD7220 graphic display controller: commands, parameters and drawing.
//!
//! Only the controller's logic lives here; the display device ([`crate::video`])
//! decides what its words are (text codes or bitmap planes) and draws the
//! picture from the registers kept here. Commands run at once: the FIFO is never
//! full and drawing never busy.
//!
//! Words handed to [`GdcVram`] are the GDC's own: bit n is dot n of the word.
//! Figure drawing (dots, lines, rectangles, arcs, graphic characters) follows the
//! uPD7220's parameters: FIGS sets the direction and DC / D / D2 / D1 / DM, FIGD
//! or GCHRD draws from the cursor (EAD / dAD) with the pattern in PRAM bytes 8-15
//! and the mode of the last WDAT (replace / complement / reset / set). An arc
//! (D = radius - 1, DC = the last step, DM = the first one drawn), one octant per
//! FIGD, starts from a cursor on the circle: the top, bottom, left or right of it.
//!
//! With twice the clock ([`Gdc::fast`]: the PC-98's 5MHz) a line has twice the
//! display cycles for the same words, and SYNC and PITCH count cycles: the display
//! goes on by half the pitch, and so do the figures whose FIGS has GD (DC bit 14).

use std::collections::VecDeque;

pub trait GdcVram {
    fn read_word(&mut self, addr: u32) -> u16;
    fn write_word(&mut self, addr: u32, v: u16);
}

/// Steps of the eight directions (DIR): 0 down, 2 right, 4 up, 6 left.
pub const X_DIR: [i32; 8] = [0, 1, 1, 1, 0, -1, -1, -1];
pub const Y_DIR: [i32; 8] = [1, 1, 0, -1, -1, -1, 0, 1];

const ADDR_MASK: u32 = 0x3_FFFF;

#[derive(Clone)]
pub struct Gdc {
    /// SYNC parameters (P1-P8)
    pub sync: [u8; 8],
    /// display enabled (SYNC / START / BCTRL)
    pub display: bool,
    pub pram: [u8; 16],
    pub pitch: u32,
    /// two display cycles a word (set by the display device, not part of the state)
    pub fast: bool,
    /// display zoom factor - 1
    pub zoom: u8,
    pub gchr_zoom: u8,
    /// CCHAR parameters
    pub cchar: [u8; 3],
    /// cursor / drawing address (word) and dot address
    pub ead: u32,
    pub dad: u8,
    pub mask: u16,
    cmd: u8,
    nparam: usize,
    pram_ptr: u8,
    figs: [u8; 11],
    fig_dir: u8,
    fig_type: u8,
    dc: u16,
    d: u16,
    d2: u16,
    d1: u16,
    dm: u16,
    /// last WDAT command (its mode is the drawing mode)
    wdat: u8,
    wlow: u8,
    rfifo: VecDeque<u8>,
}

impl Default for Gdc {
    fn default() -> Self {
        let mut g = Gdc {
            sync: [0; 8],
            display: false,
            pram: [0; 16],
            pitch: 80,
            fast: false,
            zoom: 0,
            gchr_zoom: 0,
            cchar: [0x0F, 0, 0],
            ead: 0,
            dad: 0,
            mask: 1,
            cmd: 0,
            nparam: 0,
            pram_ptr: 0,
            figs: [0; 11],
            fig_dir: 0,
            fig_type: 0,
            dc: 0,
            d: 8,
            d2: 8,
            d1: 0x3FFF,
            dm: 0x3FFF,
            wdat: 0x20,
            wlow: 0,
            rfifo: VecDeque::new(),
        };
        g.pram[8..16].fill(0xFF);
        g
    }
}

fn sext14(v: u16) -> i32 {
    ((v as i32) << 18) >> 18
}

impl Gdc {
    pub fn reset(&mut self) {
        *self = Gdc::default();
    }

    /// Words from a displayed line to the next.
    pub fn display_pitch(&self) -> u32 {
        if self.fast { self.pitch / 2 } else { self.pitch }
    }

    /// Words from a line to the next for the figure at hand (GD: FIGS P3 bit 6).
    fn draw_pitch(&self) -> i32 {
        (if self.fast && self.figs[2] & 0x40 != 0 { self.pitch / 2 } else { self.pitch }) as i32
    }

    /// Active words per line (SYNC P2 + 2).
    pub fn active_words(&self) -> u32 {
        self.sync[1] as u32 + 2
    }
    /// Active display lines (SYNC P7-P8).
    pub fn active_lines(&self) -> u32 {
        self.sync[6] as u32 | ((self.sync[7] as u32 & 3) << 8)
    }
    /// Lines from the start of the vertical sync to the first displayed one
    /// (SYNC VS + VBP).
    pub fn lines_before(&self) -> u32 {
        (self.sync[2] as u32 >> 5 | (self.sync[3] as u32 & 3) << 3) + (self.sync[7] as u32 >> 2)
    }
    /// Lines from the last displayed one to the vertical sync (SYNC VFP).
    pub fn lines_after(&self) -> u32 {
        self.sync[5] as u32 & 0x3F
    }
    /// Words per line with the horizontal blanking (AW + HS + HFP + HBP; the
    /// parameters hold one less, AW two).
    pub fn line_words(&self) -> u32 {
        self.active_words() + (self.sync[2] as u32 & 0x1F) + (self.sync[3] as u32 >> 2) + (self.sync[4] as u32 & 0x3F) + 3
    }
    /// Lines per character row (CCHAR LR + 1).
    pub fn row_lines(&self) -> u32 {
        (self.cchar[0] as u32 & 0x1F) + 1
    }
    pub fn cursor_shown(&self) -> bool {
        self.cchar[0] & 0x80 != 0
    }
    pub fn cursor_top(&self) -> u32 {
        self.cchar[1] as u32 & 0x1F
    }
    pub fn cursor_bottom(&self) -> u32 {
        self.cchar[2] as u32 >> 3
    }
    /// The cursor does not blink (CCHAR SC).
    pub fn cursor_steady(&self) -> bool {
        self.cchar[1] & 0x20 != 0
    }
    /// Blink rate in frames (BR, 5 bits).
    pub fn blink_rate(&self) -> u32 {
        let br = (self.cchar[1] as u32 >> 6) | ((self.cchar[2] as u32 & 7) << 2);
        if br == 0 { 32 } else { br * 2 }
    }

    /// Display area `n` (0-3) from PRAM: (start address, lines, image bit).
    pub fn area(&self, n: usize) -> (u32, u32, bool) {
        let p = &self.pram[n * 4..n * 4 + 4];
        let sad = p[0] as u32 | (p[1] as u32) << 8 | ((p[2] as u32 & 3) << 16);
        let len = (p[2] as u32 >> 4) | ((p[3] as u32 & 0x3F) << 4);
        (sad, len, p[3] & 0x40 != 0)
    }

    pub fn has_data(&self) -> bool {
        !self.rfifo.is_empty()
    }

    /// Status bits 0-4 (data ready, FIFO full (never), FIFO empty (always),
    /// drawing (never), DMA (never)); the display adds the sync bits.
    pub fn status(&self) -> u8 {
        (self.has_data() as u8) | 0x04
    }

    pub fn read_data(&mut self) -> u8 {
        self.rfifo.pop_front().unwrap_or(0xFF)
    }

    fn reset_figs(&mut self) {
        self.fig_type = 0;
        self.figs[2] = 0;
        self.dc = 0;
        self.d = 8;
        self.d2 = 8;
        self.d1 = 0x3FFF;
        self.dm = 0x3FFF;
    }

    // ---------------------------------------------------------------- moves

    fn step_dot(&mut self, dir: u8) {
        let dx = X_DIR[dir as usize & 7];
        let dy = Y_DIR[dir as usize & 7];
        let mut dad = self.dad as i32 + dx;
        let mut ead = self.ead as i32;
        if dad > 15 {
            dad = 0;
            ead += 1;
        } else if dad < 0 {
            dad = 15;
            ead -= 1;
        }
        ead += dy * self.draw_pitch();
        self.ead = ead as u32 & ADDR_MASK;
        self.dad = dad as u8;
        self.mask = 1 << self.dad;
    }

    fn step_word(&mut self, dir: u8) {
        let dx = X_DIR[dir as usize & 7];
        let dy = Y_DIR[dir as usize & 7];
        self.ead = (self.ead as i32 + dx + dy * self.draw_pitch()) as u32 & ADDR_MASK;
    }

    fn pattern(&self) -> u16 {
        u16::from_le_bytes([self.pram[8], self.pram[9]])
    }

    /// One dot at the cursor with the WDAT mode.
    fn dot(&mut self, vram: &mut dyn GdcVram, on: bool) {
        let bit = 1u16 << self.dad;
        let w = vram.read_word(self.ead);
        let n = match self.wdat & 3 {
            0 => {
                if on { w | bit } else { w & !bit }
            }
            1 => {
                if on { w ^ bit } else { w }
            }
            2 => {
                if on { w & !bit } else { w }
            }
            _ => {
                if on { w | bit } else { w }
            }
        };
        if n != w {
            vram.write_word(self.ead, n);
        }
    }

    /// A whole word through the mask with the WDAT mode.
    fn write_masked(&mut self, vram: &mut dyn GdcVram, data: u16) {
        let w = vram.read_word(self.ead);
        let m = self.mask;
        let n = match self.wdat & 3 {
            0 => (w & !m) | (data & m),
            1 => w ^ (data & m),
            2 => w & !(data & m),
            _ => w | (data & m),
        };
        vram.write_word(self.ead, n);
    }

    // ---------------------------------------------------------------- figures

    fn draw_figure(&mut self, vram: &mut dyn GdcVram) {
        let pat = self.pattern();
        let dir = self.fig_dir;
        let t = self.fig_type;
        if t & 0x01 != 0 {
            // line: DC + 1 dots, Bresenham with D / D1 / D2
            let mut err = sext14(self.d);
            let d1 = sext14(self.d1);
            let d2 = sext14(self.d2);
            for i in 0..=self.dc as u32 {
                self.dot(vram, pat >> (i & 15) & 1 != 0);
                if i == self.dc as u32 {
                    break;
                }
                // even octants step straight along DIR, odd ones diagonally
                let (straight, diag) = if dir & 1 == 0 { (dir, dir + 1) } else { (dir + 1, dir) };
                if err >= 0 {
                    self.step_dot(diag);
                    err += d2;
                } else {
                    self.step_dot(straight);
                    err += d1;
                }
            }
        } else if t & 0x08 != 0 {
            // rectangle: sides of D, D2, D, D2 dots
            let mut dir = dir;
            let mut k = 0u32;
            for side in 0..4 {
                let n = if side & 1 == 0 { self.d } else { self.d2 } as u32 & 0x3FFF;
                for _ in 0..n {
                    self.dot(vram, pat >> (k & 15) & 1 != 0);
                    k += 1;
                    self.step_dot(dir);
                }
                dir = (dir + 2) & 7;
            }
        } else if t & 0x04 != 0 {
            self.draw_arc(vram, pat);
        } else {
            // dots: DC + 1 along DIR
            for i in 0..=self.dc as u32 {
                self.dot(vram, pat >> (i & 15) & 1 != 0);
                self.step_dot(dir);
            }
        }
        self.reset_figs();
    }

    fn draw_arc(&mut self, vram: &mut dyn GdcVram, pat: u16) {
        let r = (self.d as i32 & 0x3FFF) + 1;
        let oct = self.fig_dir as usize & 7;
        // the cursor is on the circle, at one end of its horizontal or vertical
        // diameter: the arc runs from there along `tan` and bends towards `inw`
        let (tan, inw) = if oct & 1 == 0 { (oct, (oct + 2) & 7) } else { ((oct + 1) & 7, oct - 1) };
        let (cx, cd) = (self.ead, self.dad);
        let mut y = r;
        let mut err = 1 - r;
        let dm = self.dm as i32 & 0x3FFF;
        let dc = self.dc as i32 & 0x3FFF;
        for t in 0..=dc {
            if t >= dm {
                // offset from the cursor in dots / lines
                let dx = X_DIR[tan] * t + X_DIR[inw] * (r - y);
                let dy = Y_DIR[tan] * t + Y_DIR[inw] * (r - y);
                let dot = cd as i32 + dx;
                let ead = cx as i32 + dot.div_euclid(16) + dy * self.draw_pitch();
                self.ead = ead as u32 & ADDR_MASK;
                self.dad = dot.rem_euclid(16) as u8;
                self.dot(vram, pat >> (t & 15) & 1 != 0);
            }
            // midpoint step: the tangent grows by one, the radius may shrink
            if err < 0 {
                err += 2 * (t + 1) + 1;
            } else {
                y -= 1;
                err += 2 * (t + 1 - y) + 1;
            }
        }
        self.ead = cx;
        self.dad = cd;
        self.mask = 1 << cd;
    }

    /// GCHRD: the 8x8 pattern in PRAM 8-15 (byte 15 first), D dots wide and
    /// DC + 1 lines, each dot and line repeated by the GCHR zoom.
    fn draw_char(&mut self, vram: &mut dyn GdcVram) {
        let dir = self.fig_dir;
        let z = self.gchr_zoom as u32 + 1;
        let rows = (self.dc as u32 & 0x3FFF) + 1;
        let cols = (self.d as u32 & 0x3FFF).max(1);
        let (sx, sd) = (self.ead, self.dad);
        let line_dir = (dir + 2) & 7;
        let mut line = 0u32;
        for i in 0..rows {
            let bits = self.pram[15 - (i as usize & 7)];
            for _ in 0..z {
                // to the start of this line
                self.ead = sx;
                self.dad = sd;
                for _ in 0..line {
                    self.step_dot(line_dir);
                }
                for j in 0..cols {
                    let on = bits >> (j & 7) & 1 != 0;
                    for _ in 0..z {
                        self.dot(vram, on);
                        self.step_dot(dir);
                    }
                }
                line += 1;
            }
        }
        self.reset_figs();
    }

    // ---------------------------------------------------------------- bus

    /// A command byte (written to the command port).
    pub fn command(&mut self, v: u8, vram: &mut dyn GdcVram) {
        self.cmd = v;
        self.nparam = 0;
        match v {
            0x00 | 0x01 | 0x09 => self.display = false,
            0x0E | 0x0F => self.display = v & 1 != 0,
            0x0C | 0x0D => self.display = v & 1 != 0,
            // (05h: the BIOS of the PC-9821s sends it where nothing is to be shown)
            0x05 => self.display = false,
            0x6B => self.display = true,
            0x70..=0x7F => self.pram_ptr = v & 0x0F,
            0x6C => self.draw_figure(vram),
            0x68 => self.draw_char(vram),
            0x20..=0x3F => self.wdat = v,
            0xA0..=0xBF => {
                // RDAT: DC + 1 words (or bytes) into the FIFO
                let ty = (v >> 3) & 3;
                for _ in 0..=(self.dc as u32 & 0x3FFF) {
                    let w = vram.read_word(self.ead);
                    match ty {
                        0 => {
                            self.rfifo.push_back(w as u8);
                            self.rfifo.push_back((w >> 8) as u8);
                        }
                        2 => self.rfifo.push_back(w as u8),
                        3 => self.rfifo.push_back((w >> 8) as u8),
                        _ => {}
                    }
                    self.step_word(self.fig_dir);
                }
                self.reset_figs();
            }
            0xE0 => {
                // CURD
                self.rfifo.push_back(self.ead as u8);
                self.rfifo.push_back((self.ead >> 8) as u8);
                self.rfifo.push_back((self.ead >> 16) as u8 & 3);
                self.rfifo.push_back(self.mask as u8);
                self.rfifo.push_back((self.mask >> 8) as u8);
            }
            0xC0 => self.rfifo.extend([0, 0, 0]),
            _ => {}
        }
    }

    /// A parameter byte (written to the parameter port).
    pub fn param(&mut self, v: u8, vram: &mut dyn GdcVram) {
        let i = self.nparam;
        self.nparam += 1;
        match self.cmd {
            0x00 | 0x01 | 0x09 | 0x0E | 0x0F => {
                if i < 8 {
                    self.sync[i] = v;
                }
                // P2 (active words - 2) also sets the pitch, until PITCH changes it
                if i == 1 {
                    self.pitch = v as u32 + 2;
                }
            }
            0x4B => {
                if i < 3 {
                    self.cchar[i] = v;
                }
            }
            0x46 => {
                if i == 0 {
                    self.zoom = v >> 4;
                    self.gchr_zoom = v & 0x0F;
                }
            }
            0x49 => match i {
                0 => self.ead = (self.ead & !0xFF) | v as u32,
                1 => self.ead = (self.ead & !0xFF00) | (v as u32) << 8,
                2 => {
                    self.ead = (self.ead & 0xFFFF) | ((v as u32 & 3) << 16);
                    self.dad = v >> 4;
                    self.mask = 1 << self.dad;
                }
                _ => {}
            },
            0x70..=0x7F => {
                self.pram[self.pram_ptr as usize & 15] = v;
                self.pram_ptr = (self.pram_ptr + 1) & 15;
            }
            0x47 => {
                if i == 0 {
                    self.pitch = v as u32;
                }
            }
            0x4A => match i {
                0 => self.mask = (self.mask & 0xFF00) | v as u16,
                1 => self.mask = (self.mask & 0x00FF) | (v as u16) << 8,
                _ => {}
            },
            0x4C => {
                if i < 11 {
                    self.figs[i] = v;
                    let w = |k: usize| u16::from_le_bytes([self.figs[k], self.figs[k + 1]]) & 0x3FFF;
                    match i {
                        0 => {
                            self.fig_dir = v & 7;
                            self.fig_type = v >> 3;
                        }
                        2 => self.dc = w(1),
                        4 => self.d = w(3),
                        6 => self.d2 = w(5),
                        8 => self.d1 = w(7),
                        10 => self.dm = w(9),
                        _ => {}
                    }
                }
            }
            0x20..=0x3F => {
                // WDAT: a word (low, high) or a byte, written DC + 1 times
                let ty = (self.cmd >> 3) & 3;
                let data = match ty {
                    0 if i & 1 == 0 => {
                        self.wlow = v;
                        return;
                    }
                    0 => u16::from_le_bytes([self.wlow, v]),
                    2 => v as u16,
                    3 => (v as u16) << 8,
                    _ => return,
                };
                let saved = self.mask;
                if ty == 2 {
                    self.mask &= 0x00FF;
                } else if ty == 3 {
                    self.mask &= 0xFF00;
                }
                for _ in 0..=(self.dc as u32 & 0x3FFF) {
                    self.write_masked(vram, data);
                    self.step_word(self.fig_dir);
                }
                self.mask = saved;
                self.reset_figs();
            }
            _ => {}
        }
    }

    pub fn state(&mut self, s: &mut emu_core::StateIo) {
        s.f(&mut self.sync);
        s.f(&mut self.display);
        s.f(&mut self.pram);
        s.f(&mut self.pitch);
        s.f(&mut self.zoom);
        s.f(&mut self.gchr_zoom);
        s.f(&mut self.cchar);
        s.f(&mut self.ead);
        s.f(&mut self.dad);
        s.f(&mut self.mask);
        s.f(&mut self.cmd);
        s.f(&mut self.nparam);
        s.f(&mut self.pram_ptr);
        s.f(&mut self.figs);
        s.f(&mut self.fig_dir);
        s.f(&mut self.fig_type);
        s.f(&mut self.dc);
        s.f(&mut self.d);
        s.f(&mut self.d2);
        s.f(&mut self.d1);
        s.f(&mut self.dm);
        s.f(&mut self.wdat);
        s.f(&mut self.wlow);
        let mut f: Vec<u8> = self.rfifo.iter().copied().collect();
        s.f(&mut f);
        self.rfifo = f.into_iter().collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Plane(Vec<u16>);

    impl GdcVram for Plane {
        fn read_word(&mut self, addr: u32) -> u16 {
            self.0[addr as usize]
        }
        fn write_word(&mut self, addr: u32, v: u16) {
            self.0[addr as usize] = v;
        }
    }

    /// The commands NEC's BIOS gives for a circle at (320, 200) of radius 100: two
    /// arcs from each of its top, bottom, right and left.
    #[test]
    fn eight_arcs_from_points_on_the_circle_make_it() {
        let mut v = Plane(vec![0; 40 * 400]);
        let mut g = Gdc::default();
        let mut send = |c: u8, p: &[u8]| {
            g.command(c, &mut v);
            for &b in p {
                g.param(b, &mut v);
            }
        };
        send(0x47, &[40]);
        send(0x78, &[0xFF, 0xFF]);
        send(0x23, &[]);
        for (x, y, dir) in [(320u32, 100u32, 1u8), (320, 100, 6), (320, 300, 2), (320, 300, 5), (420, 200, 4), (420, 200, 7), (220, 200, 0), (220, 200, 3)] {
            let ead = y * 40 + x / 16;
            send(0x49, &[ead as u8, (ead >> 8) as u8, ((x % 16) << 4) as u8]);
            // DC 71, D 99, D2 198, D1 -1, DM 0
            send(0x4C, &[0x20 | dir, 71, 0, 99, 0, 198, 0, 0xFF, 0x3F, 0, 0]);
            send(0x6C, &[]);
        }
        let mut dots = 0;
        for y in 0..400i32 {
            for x in 0..640i32 {
                if v.0[(y * 40 + x / 16) as usize] >> (x % 16) & 1 != 0 {
                    let d = (((x - 320).pow(2) + (y - 200).pow(2)) as f64).sqrt();
                    assert!((d - 100.0).abs() < 0.8, "({}, {}) is {} from the centre", x, y, d);
                    dots += 1;
                }
            }
        }
        // 71 steps an octant and the four starting points: closed, nothing missing
        assert!((560..=572).contains(&dots), "{} dots", dots);
    }
}

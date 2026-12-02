//! Video display processors of the MSX family: Texas Instruments TMS9918A and
//! Yamaha V9938 / V9958. One implementation, three device types.
//!
//! regs:    0 = VRAM data (r/w), 1 = status (r) / address and register setup (w),
//!          2 = palette (w, V99x8), 3 = indirect register (w, V99x8)
//! outputs: int (vertical blanking / line interrupt), vsync (high from the end of
//!          the visible picture to the start of the next frame: wire to a screen)
//! params:  vram_kb (16 for the TMS9918A, 128 for the others); the clock domain is
//!          the master clock (21.477 MHz: 1368 clocks per line, 262 lines per frame)
//!
//! The layer is 544 x 240: 512 dots across (dots of the 256-wide modes are doubled)
//! with a 16-dot border on each side, and the 192 or 212 display lines centred in
//! 240. Each line is drawn when the beam reaches it, so changes made by a line
//! interrupt show from the next line on.
//!
//! VRAM is kept in the order the CPU sees it (the V9938 interleaves the two banks
//! in GRAPHIC 6/7, which only matters to programs that switch modes over data).
//! Commands of the V99x8 engine are carried out at once; CE stays set for about as
//! long as the real engine would take.

use emu_core::host::{Layer, OPAQUE};
use emu_core::state::StateField;
use emu_core::{BuildCtx, ClockId, Ctx, DevId, Device, SigId, StateIo, Time};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Variant {
    Tms9918a,
    V9938,
    V9958,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    G1,
    G2,
    Mc,
    T1,
    T2,
    G3,
    G4,
    G5,
    G6,
    G7,
}

pub const OUT_W: usize = 544;
pub const OUT_H: usize = 240;
const BORDER: usize = 16;
const LINE_CLOCKS: u64 = 1368;

/// TMS9918A colours (0 is transparent).
const TMS_RGB: [u32; 16] = [
    0x000000, 0x000000, 0x21C842, 0x5EDC78, 0x5455ED, 0x7D76FC, 0xD4524D, 0x42EBF5, 0xFC5554, 0xFF7978, 0xD4C154,
    0xE6CE80, 0x21B03B, 0xC95BBA, 0xCCCCCC, 0xFFFFFF,
];

/// V99x8 palette after reset (R, G, B; 3 bits each), as the MSX2 BIOS sets it.
const V9938_PAL: [(u8, u8, u8); 16] = [
    (0, 0, 0),
    (0, 0, 0),
    (1, 6, 1),
    (3, 7, 3),
    (1, 1, 7),
    (2, 3, 7),
    (5, 1, 1),
    (2, 6, 7),
    (7, 1, 1),
    (7, 3, 3),
    (6, 6, 1),
    (6, 6, 4),
    (1, 4, 1),
    (6, 2, 5),
    (5, 5, 5),
    (7, 7, 7),
];

/// Sprite colours in GRAPHIC 7 (fixed, GGGRRRBB).
const G7_SPRITE: [u8; 16] = [0x00, 0x02, 0x10, 0x12, 0x80, 0x82, 0x90, 0x92, 0x49, 0x03, 0x1C, 0x1F, 0xE0, 0xE3, 0xFC, 0xFF];

fn c3(v: u32) -> u32 {
    (v & 7) * 255 / 7
}

/// GGGRRRBB to 0xRRGGBB.
fn g7_rgb(v: u8) -> u32 {
    let g = c3((v >> 5) as u32);
    let r = c3((v >> 2) as u32);
    let b = [0, 2, 4, 7][(v & 3) as usize] * 255 / 7;
    (r << 16) | (g << 8) | b
}

fn yjk_rgb(y: i32, j: i32, k: i32) -> u32 {
    let r = (y + j).clamp(0, 31) as u32;
    let g = (y + k).clamp(0, 31) as u32;
    let b = ((5 * y - 2 * j - k) / 4).clamp(0, 31) as u32;
    ((r * 255 / 31) << 16) | ((g * 255 / 31) << 8) | (b * 255 / 31)
}

const EV_LINE: u32 = 0;

#[derive(Default)]
struct Cmd {
    /// command in progress (high nibble of R46); 0 = none
    op: u8,
    lop: u8,
    // transfer commands (HMMC, LMMC, LMCM): position and what is left
    x: i32,
    y: i32,
    left: i32,
    lines: i32,
    nx: i32,
    dix: i32,
    diy: i32,
    busy_until: Time,
}

impl StateField for Cmd {
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.op);
        s.f(&mut self.lop);
        s.f(&mut self.x);
        s.f(&mut self.y);
        s.f(&mut self.left);
        s.f(&mut self.lines);
        s.f(&mut self.nx);
        s.f(&mut self.dix);
        s.f(&mut self.diy);
        s.f(&mut self.busy_until);
    }
}

pub struct Vdp {
    id: DevId,
    variant: Variant,
    clock: ClockId,
    int_out: SigId,
    vsync_out: SigId,
    vram: Vec<u8>,
    vram_mask: u32,
    regs: [u8; 64],
    status: [u8; 10],
    /// first byte of a two-byte port 1 write
    latch: Option<u8>,
    pal_latch: Option<u8>,
    addr: u32,
    read_buf: u8,
    palette: [u16; 16],
    pal_rgb: [u32; 16],
    // beam: the line that starts next, and the one being drawn
    line: u32,
    cur: u32,
    line_start: Time,
    line_time: Time,
    top: u32,
    height: u32,
    frame: u64,
    blink_on: bool,
    blink_count: u32,
    /// 5th (9th) sprite seen this frame
    overflow: bool,
    cmd: Cmd,
    buf: Vec<u32>,
}

impl Vdp {
    pub fn new(bc: &mut BuildCtx, variant: Variant) -> Result<Self, String> {
        let kb = bc.int("vram_kb", if variant == Variant::Tms9918a { 16 } else { 128 }).clamp(16, 192) as usize;
        let size = (kb * 1024).next_power_of_two();
        let mut v = Vdp {
            id: bc.id,
            variant,
            clock: bc.clock()?,
            int_out: bc.output("int"),
            vsync_out: bc.output("vsync"),
            vram: vec![0; size],
            vram_mask: size as u32 - 1,
            regs: [0; 64],
            status: [0; 10],
            latch: None,
            pal_latch: None,
            addr: 0,
            read_buf: 0,
            palette: [0; 16],
            pal_rgb: [0; 16],
            line: 0,
            cur: 0,
            line_start: 0,
            line_time: 1,
            top: 24,
            height: 192,
            frame: 0,
            blink_on: false,
            blink_count: 0,
            overflow: false,
            cmd: Cmd::default(),
            buf: vec![0; OUT_W * OUT_H],
        };
        v.reset_palette();
        Ok(v)
    }

    fn v99(&self) -> bool {
        self.variant != Variant::Tms9918a
    }

    fn reset_palette(&mut self) {
        for (i, &(r, g, b)) in V9938_PAL.iter().enumerate() {
            self.palette[i] = ((r as u16) << 4) | ((g as u16) << 8) | b as u16;
        }
        self.update_rgb();
    }

    fn update_rgb(&mut self) {
        for i in 0..16 {
            self.pal_rgb[i] = if self.v99() {
                let p = self.palette[i] as u32;
                (c3(p >> 4) << 16) | (c3(p >> 8) << 8) | c3(p)
            } else {
                TMS_RGB[i]
            };
        }
    }

    fn mode(&self) -> Mode {
        let r0 = self.regs[0];
        let r1 = self.regs[1];
        let m1 = r1 & 0x10 != 0;
        let m2 = r1 & 0x08 != 0;
        let m3 = r0 & 0x02 != 0;
        if !self.v99() {
            return if m1 {
                Mode::T1
            } else if m2 {
                Mode::Mc
            } else if m3 {
                Mode::G2
            } else {
                Mode::G1
            };
        }
        let m45 = (r0 >> 2) & 3;
        match (m45, m3, m2, m1) {
            (0, false, false, false) => Mode::G1,
            (0, false, true, false) => Mode::Mc,
            (0, _, _, true) => Mode::T1,
            (0, true, _, false) => Mode::G2,
            (1, false, _, true) => Mode::T2,
            (1, false, _, false) => Mode::G3,
            (1, true, _, _) => Mode::G4,
            (2, false, _, _) => Mode::G5,
            (2, true, _, _) => Mode::G6,
            _ => Mode::G7,
        }
    }

    fn bitmap(m: Mode) -> bool {
        matches!(m, Mode::G4 | Mode::G5 | Mode::G6 | Mode::G7)
    }

    fn update_int(&self, ctx: &mut Ctx) {
        let vb = self.status[0] & 0x80 != 0 && self.regs[1] & 0x20 != 0;
        let hb = self.v99() && self.status[1] & 0x01 != 0 && self.regs[0] & 0x10 != 0;
        ctx.set_signal(self.int_out, (vb || hb) as u32);
    }

    #[inline]
    fn vb(&self, a: u32) -> u8 {
        self.vram[(a & self.vram_mask) as usize]
    }

    fn total_lines(&self) -> u32 {
        if self.v99() && self.regs[9] & 0x02 != 0 { 313 } else { 262 }
    }

    // ------------------------------------------------------------------ ports

    fn inc_addr(&mut self) {
        let tms_mode = matches!(self.mode(), Mode::G1 | Mode::G2 | Mode::Mc | Mode::T1);
        if !self.v99() || tms_mode {
            self.addr = (self.addr & !0x3FFF) | ((self.addr + 1) & 0x3FFF);
        } else {
            self.addr = (self.addr + 1) & 0x1FFFF;
            self.regs[14] = ((self.addr >> 14) & 7) as u8;
        }
    }

    fn write_reg(&mut self, r: usize, v: u8, ctx: &mut Ctx) {
        let r = if self.v99() { r & 0x3F } else { r & 7 };
        if self.v99() && r > 46 {
            return;
        }
        self.regs[r] = v;
        match r {
            0 | 1 => self.update_int(ctx),
            7 => {}
            14 => self.addr = (self.addr & 0x3FFF) | (((v & 7) as u32) << 14),
            16 => self.pal_latch = None,
            44 => {
                if matches!(self.cmd.op, 0xF | 0xB) {
                    self.transfer_in(v, ctx);
                }
            }
            46 => self.start_cmd(ctx),
            _ => {}
        }
    }

    fn read_status(&mut self, ctx: &mut Ctx) -> u8 {
        if !self.v99() {
            let v = self.status[0];
            self.status[0] &= 0x1F;
            self.update_int(ctx);
            return v;
        }
        let s = (self.regs[15] & 0x0F) as usize;
        match s {
            0 => {
                let v = self.status[0];
                self.status[0] &= 0x1F;
                self.update_int(ctx);
                v
            }
            1 => {
                let id = if self.variant == Variant::V9958 { 2 } else { 0 };
                let v = (self.status[1] & 0x01) | (id << 1);
                self.status[1] &= !0x01;
                self.update_int(ctx);
                v
            }
            2 => {
                let now = ctx.now();
                let pos = (now.saturating_sub(self.line_start) as u128 * LINE_CLOCKS as u128 / self.line_time.max(1) as u128) as u64;
                let hr = pos >= 1010;
                let f = self.cur;
                let vr = f < self.top || f >= self.top + self.height;
                let ce = self.cmd.op != 0 || now < self.cmd.busy_until;
                let tr = matches!(self.cmd.op, 0xF | 0xB | 0xA) || self.cmd.op == 0;
                (tr as u8) << 7 | (vr as u8) << 6 | (hr as u8) << 5 | (self.status[2] & 0x10) | 0x0C | ce as u8
            }
            3 => self.status[3],
            4 => self.status[4] | 0xFE,
            5 => self.status[5],
            6 => self.status[6] | 0xFC,
            7 => {
                let v = self.status[7];
                if self.cmd.op == 0xA {
                    self.transfer_out(ctx);
                }
                v
            }
            8 => self.status[8],
            9 => self.status[9] | 0xFE,
            _ => 0xFF,
        }
    }

    // ------------------------------------------------------------------ beam

    fn backdrop(&self, m: Mode) -> u32 {
        if m == Mode::G7 {
            return g7_rgb(self.regs[7]);
        }
        let i = if m == Mode::G5 { (self.regs[7] >> 2) & 3 } else { self.regs[7] & 15 };
        self.pal_rgb[i as usize]
    }

    /// Colour of a palette index, colour 0 being the backdrop unless TP is set.
    #[inline]
    fn col(&self, i: u8, back: u32) -> u32 {
        if i == 0 && (self.regs[8] & 0x20 == 0 || !self.v99()) { back } else { self.pal_rgb[(i & 15) as usize] }
    }

    fn on_line(&mut self, ctx: &mut Ctx) {
        let f = self.line;
        self.cur = f;
        self.line_start = ctx.now();
        if f == 0 {
            self.height = if self.v99() && self.regs[9] & 0x80 != 0 { 212 } else { 192 };
            self.top = (OUT_H as u32 - self.height) / 2;
            self.frame += 1;
            self.overflow = false;
            ctx.set_signal(self.vsync_out, 0);
            // T2 blinking: R13 gives on and off times in units of 10 frames
            if self.v99() {
                self.blink_count += 1;
                let (on, off) = ((self.regs[13] >> 4) as u32, (self.regs[13] & 15) as u32);
                let period = if self.blink_on { on } else { off } * 10;
                if on == 0 {
                    self.blink_on = false;
                } else if off == 0 {
                    self.blink_on = true;
                } else if self.blink_count >= period {
                    self.blink_count = 0;
                    self.blink_on = !self.blink_on;
                }
            }
        }
        if (f as usize) < OUT_H {
            self.render_row(f as usize);
        }
        let y = f as i32 - self.top as i32;
        if y == self.height as i32 {
            self.status[0] |= 0x80;
            self.update_int(ctx);
        }
        if self.v99() && (0..256).contains(&y) && y as u8 == self.regs[19].wrapping_sub(self.regs[23]) {
            self.status[1] |= 0x01;
            self.update_int(ctx);
        }
        if f as usize == OUT_H {
            ctx.set_signal(self.vsync_out, 1);
        }
        self.line += 1;
        if self.line >= self.total_lines() {
            self.line = 0;
        }
        ctx.schedule(self.id, EV_LINE, self.line_start + self.line_time);
    }

    fn render_row(&mut self, f: usize) {
        let m = self.mode();
        let back = self.backdrop(m);
        let y = f as i32 - self.top as i32;
        let mut px = [back; 512];
        let enabled = self.regs[1] & 0x40 != 0;
        if (0..self.height as i32).contains(&y) && enabled {
            let line = if self.v99() { (y as u32 + self.regs[23] as u32) & 0xFF } else { y as u32 };
            self.draw_background(m, line, back, &mut px);
            if !matches!(m, Mode::T1 | Mode::T2) && !(self.v99() && self.regs[8] & 0x02 != 0) {
                self.draw_sprites(m, line as u8, &mut px);
            }
            if self.variant == Variant::V9958 && self.regs[25] & 0x02 != 0 {
                // MSK: the leftmost 8 dots show the border
                px[..16].iter_mut().for_each(|p| *p = back);
            }
        }
        let row = &mut self.buf[f * OUT_W..(f + 1) * OUT_W];
        row[..BORDER].iter_mut().for_each(|p| *p = back);
        row[BORDER + 512..].iter_mut().for_each(|p| *p = back);
        row[BORDER..BORDER + 512].copy_from_slice(&px);
    }

    /// Horizontal scroll of the V9958 in dots to the left (256-dot units).
    fn hscroll(&self) -> usize {
        if self.variant != Variant::V9958 {
            return 0;
        }
        let s = (self.regs[26] as i32 & 0x3F) * 8 - (self.regs[27] as i32 & 7);
        s.rem_euclid(512) as usize
    }

    fn draw_background(&self, m: Mode, line: u32, back: u32, px: &mut [u32; 512]) {
        let r = &self.regs;
        let v99 = self.v99();
        let name_mask: u32 = if v99 { 0x7F } else { 0x0F };
        let pat_mask: u32 = if v99 { 0x3F } else { 0x07 };
        match m {
            Mode::T1 => {
                let fg = self.col(r[7] >> 4, back);
                let bg = self.col(r[7] & 15, back);
                let name = (r[2] as u32 & name_mask) << 10;
                let pat = (r[4] as u32 & pat_mask) << 11;
                for c in 0..40u32 {
                    let code = self.vb(name + (line >> 3) * 40 + c) as u32;
                    let bits = self.vb(pat + code * 8 + (line & 7));
                    for b in 0..6 {
                        let x = (8 + c * 6 + b) as usize * 2;
                        let p = if bits & (0x80 >> b) != 0 { fg } else { bg };
                        px[x] = p;
                        px[x + 1] = p;
                    }
                }
                px[..16].iter_mut().for_each(|p| *p = bg);
                px[496..].iter_mut().for_each(|p| *p = bg);
            }
            Mode::T2 => {
                let fg = self.col(r[7] >> 4, back);
                let bg = self.col(r[7] & 15, back);
                let bfg = self.col(r[12] >> 4, back);
                let bbg = self.col(r[12] & 15, back);
                let name = (r[2] as u32 & 0x7C) << 10;
                let pat = (r[4] as u32 & 0x3F) << 11;
                let colt = ((r[10] as u32 & 7) << 14) | ((r[3] as u32 & 0xF8) << 6);
                px.iter_mut().for_each(|p| *p = bg);
                for c in 0..80u32 {
                    let code = self.vb(name + (line >> 3) * 80 + c) as u32;
                    let bits = self.vb(pat + code * 8 + (line & 7));
                    let blink = self.blink_on && self.vb(colt + (line >> 3) * 10 + c / 8) & (0x80 >> (c & 7)) != 0;
                    let (f1, b1) = if blink { (bfg, bbg) } else { (fg, bg) };
                    for b in 0..6 {
                        px[(16 + c * 6 + b) as usize] = if bits & (0x80 >> b) != 0 { f1 } else { b1 };
                    }
                }
            }
            Mode::G1 => {
                let name = (r[2] as u32 & name_mask) << 10;
                let pat = (r[4] as u32 & pat_mask) << 11;
                let colt = if v99 { ((r[10] as u32 & 7) << 14) | ((r[3] as u32) << 6) } else { (r[3] as u32) << 6 };
                let mut row = [0u32; 256];
                for c in 0..32u32 {
                    let code = self.vb(name + (line >> 3) * 32 + c) as u32;
                    let bits = self.vb(pat + code * 8 + (line & 7));
                    let color = self.vb(colt + code / 8);
                    let (fg, bg) = (self.col(color >> 4, back), self.col(color & 15, back));
                    for b in 0..8 {
                        row[(c * 8 + b) as usize] = if bits & (0x80 >> b) != 0 { fg } else { bg };
                    }
                }
                self.put256(&row, px);
            }
            Mode::G2 | Mode::G3 => {
                let name = (r[2] as u32 & name_mask) << 10;
                let (patb, colb) = if v99 {
                    ((r[4] as u32 & 0x3F) << 11, ((r[10] as u32 & 7) << 14) | ((r[3] as u32) << 6))
                } else {
                    ((r[4] as u32 & 7) << 11, (r[3] as u32) << 6)
                };
                let mut row = [0u32; 256];
                for c in 0..32u32 {
                    let code = self.vb(name + (line >> 3) * 32 + c) as u32;
                    let idx = ((line >> 6) << 11) | (code << 3) | (line & 7);
                    let pa = (patb | 0x1FFF) & (idx | !0x1FFF);
                    let ca = (colb | 0x3F) & (idx | !0x1FFF);
                    let bits = self.vb(pa);
                    let color = self.vb(ca);
                    let (fg, bg) = (self.col(color >> 4, back), self.col(color & 15, back));
                    for b in 0..8 {
                        row[(c * 8 + b) as usize] = if bits & (0x80 >> b) != 0 { fg } else { bg };
                    }
                }
                self.put256(&row, px);
            }
            Mode::Mc => {
                let name = (r[2] as u32 & name_mask) << 10;
                let pat = (r[4] as u32 & pat_mask) << 11;
                let mut row = [0u32; 256];
                for c in 0..32u32 {
                    let code = self.vb(name + (line >> 3) * 32 + c) as u32;
                    let b = self.vb(pat + code * 8 + ((line >> 3) & 3) * 2 + ((line >> 2) & 1));
                    let (l, rr) = (self.col(b >> 4, back), self.col(b & 15, back));
                    for i in 0..4 {
                        row[(c * 8 + i) as usize] = l;
                        row[(c * 8 + 4 + i) as usize] = rr;
                    }
                }
                self.put256(&row, px);
            }
            Mode::G4 | Mode::G5 | Mode::G6 | Mode::G7 => self.draw_bitmap(m, line, back, px),
        }
        if !Self::bitmap(m) && !matches!(m, Mode::T1 | Mode::T2) {
            let s = self.hscroll();
            if s != 0 {
                let src = *px;
                for x in 0..512 {
                    px[x] = src[(x + s * 2) % 512];
                }
            }
        }
    }

    fn put256(&self, row: &[u32; 256], px: &mut [u32; 512]) {
        for x in 0..256 {
            px[x * 2] = row[x];
            px[x * 2 + 1] = row[x];
        }
    }

    /// One line of a bitmap mode, `page` 0/1 of the display page pair.
    fn bitmap_line(&self, m: Mode, page: u32, line: u32, back: u32, out: &mut [u32]) {
        let r = &self.regs;
        match m {
            Mode::G4 | Mode::G5 => {
                let base = (((r[2] as u32 >> 5) & 3) ^ page) << 15;
                let a = base + line * 128;
                for i in 0..128u32 {
                    let b = self.vb(a + i);
                    if m == Mode::G4 {
                        out[i as usize * 2] = self.col(b >> 4, back);
                        out[i as usize * 2 + 1] = self.col(b & 15, back);
                    } else {
                        for k in 0..4 {
                            out[i as usize * 4 + k] = self.col((b >> (6 - 2 * k)) & 3, back);
                        }
                    }
                }
            }
            Mode::G6 => {
                let base = (((r[2] as u32 >> 5) & 1) ^ page) << 16;
                let a = base + line * 256;
                for i in 0..256u32 {
                    let b = self.vb(a + i);
                    out[i as usize * 2] = self.col(b >> 4, back);
                    out[i as usize * 2 + 1] = self.col(b & 15, back);
                }
            }
            _ => {
                let base = (((r[2] as u32 >> 5) & 1) ^ page) << 16;
                let a = base + line * 256;
                let yjk = self.variant == Variant::V9958 && r[25] & 0x08 != 0;
                let yae = r[25] & 0x10 != 0;
                if yjk {
                    for g in 0..64u32 {
                        let b: [u8; 4] = std::array::from_fn(|k| self.vb(a + g * 4 + k as u32));
                        let sx = |v: u8| -> i32 { (v & 7) as i32 };
                        let mut k = sx(b[0]) | (sx(b[1]) << 3);
                        let mut j = sx(b[2]) | (sx(b[3]) << 3);
                        if k >= 32 {
                            k -= 64;
                        }
                        if j >= 32 {
                            j -= 64;
                        }
                        for (n, &v) in b.iter().enumerate() {
                            out[(g * 4) as usize + n] = if yae && v & 0x08 != 0 {
                                self.col(v >> 4, back)
                            } else if yae {
                                yjk_rgb(((v >> 4) as i32) << 1, j, k)
                            } else {
                                yjk_rgb((v >> 3) as i32, j, k)
                            };
                        }
                    }
                } else {
                    for i in 0..256u32 {
                        let b = self.vb(a + i);
                        out[i as usize] = if b == 0 && r[8] & 0x20 == 0 { back } else { g7_rgb(b) };
                    }
                }
            }
        }
    }

    fn draw_bitmap(&self, m: Mode, line: u32, back: u32, px: &mut [u32; 512]) {
        let w = if matches!(m, Mode::G5 | Mode::G6) { 512 } else { 256 };
        let s = self.hscroll() * (w / 256);
        let sp2 = self.variant == Variant::V9958 && self.regs[25] & 0x01 != 0;
        let mut a = [0u32; 1024];
        self.bitmap_line(m, 0, line, back, &mut a[..w]);
        let len = if sp2 {
            let (_, hi) = a.split_at_mut(w);
            self.bitmap_line(m, 1, line, back, &mut hi[..w]);
            w * 2
        } else {
            w
        };
        for x in 0..w {
            let v = a[(x + s) % len];
            if w == 256 {
                px[x * 2] = v;
                px[x * 2 + 1] = v;
            } else {
                px[x] = v;
            }
        }
    }

    // ------------------------------------------------------------------ sprites

    fn draw_sprites(&mut self, m: Mode, line: u8, px: &mut [u32; 512]) {
        let r = self.regs;
        let mode2 = !matches!(m, Mode::G1 | Mode::G2 | Mode::Mc);
        let v99 = self.v99();
        let sat = if mode2 {
            (((r[11] as u32 & 3) << 15) | ((r[5] as u32) << 7)) & !0x1FF
        } else if v99 {
            ((r[11] as u32 & 3) << 15) | ((r[5] as u32) << 7)
        } else {
            (r[5] as u32 & 0x7F) << 7
        };
        let sct = sat.wrapping_sub(0x200);
        let spg = if v99 { (r[6] as u32 & 0x3F) << 11 } else { (r[6] as u32 & 7) << 11 };
        let big = r[1] & 0x02 != 0;
        let mag = if r[1] & 0x01 != 0 { 2 } else { 1 };
        let size = if big { 16 } else { 8 };
        let limit = if mode2 { 8 } else { 4 };
        let end = if mode2 { 216 } else { 208 };
        let tp = v99 && r[8] & 0x20 != 0;
        // (colour, set, collidable) per dot
        let mut col = [0u8; 256];
        let mut set = [false; 256];
        let mut coll = [false; 256];
        let mut count = 0;
        let mut cc_base = false;
        let mut last = 31;
        for i in 0..32u32 {
            let a = sat + i * 4;
            let sy = self.vb(a);
            if sy == end {
                last = i;
                break;
            }
            let dy = line.wrapping_sub(sy).wrapping_sub(1) as u32;
            if dy >= size * mag {
                continue;
            }
            count += 1;
            if count > limit {
                if !self.overflow && self.status[0] & 0x40 == 0 {
                    self.status[0] = (self.status[0] & 0xE0) | 0x40 | i as u8;
                    self.overflow = true;
                }
                break;
            }
            let row = dy / mag;
            let mut pat = self.vb(a + 2) as u32;
            if big {
                pat &= 0xFC;
            }
            let (color, cc, ic, ec) = if mode2 {
                let c = self.vb(sct + i * 16 + row);
                (c & 15, c & 0x40 != 0, c & 0x20 != 0, c & 0x80 != 0)
            } else {
                let c = self.vb(a + 3);
                (c & 15, false, false, c & 0x80 != 0)
            };
            if cc && !cc_base {
                continue;
            }
            if !cc {
                cc_base = true;
            }
            let mut bits = (self.vb(spg + pat * 8 + row) as u32) << 8;
            if big {
                bits |= self.vb(spg + pat * 8 + 16 + row) as u32;
            }
            let x0 = self.vb(a + 1) as i32 - if ec { 32 } else { 0 };
            let visible = color != 0 || tp;
            for b in 0..size * mag {
                if bits & (0x8000 >> (b / mag)) == 0 {
                    continue;
                }
                let x = x0 + b as i32;
                if !(0..256).contains(&x) {
                    continue;
                }
                let x = x as usize;
                if cc {
                    if set[x] {
                        col[x] |= color;
                    } else if visible {
                        col[x] = color;
                        set[x] = true;
                    }
                    continue;
                }
                if coll[x] && !ic {
                    if self.status[0] & 0x20 == 0 {
                        self.status[3] = (x as u8).wrapping_add(12);
                        self.status[4] = ((x + 12) >> 8) as u8;
                        self.status[5] = line.wrapping_add(8);
                        self.status[6] = 0;
                    }
                    self.status[0] |= 0x20;
                }
                if !ic || !mode2 {
                    coll[x] = true;
                }
                if !set[x] && visible {
                    col[x] = color;
                    set[x] = true;
                }
            }
        }
        if !self.overflow && self.status[0] & 0x40 == 0 {
            self.status[0] = (self.status[0] & 0xE0) | last.min(31) as u8;
        }
        let yjk = self.variant == Variant::V9958 && r[25] & 0x08 != 0;
        for x in 0..256 {
            if !set[x] {
                continue;
            }
            let c = col[x];
            match m {
                Mode::G5 => {
                    px[x * 2] = self.pal_rgb[((c >> 2) & 3) as usize];
                    px[x * 2 + 1] = self.pal_rgb[(c & 3) as usize];
                }
                Mode::G7 if !yjk => {
                    let v = g7_rgb(G7_SPRITE[c as usize]);
                    px[x * 2] = v;
                    px[x * 2 + 1] = v;
                }
                _ => {
                    let v = self.pal_rgb[c as usize];
                    px[x * 2] = v;
                    px[x * 2 + 1] = v;
                }
            }
        }
    }

    // ------------------------------------------------------------------ command engine

    /// (dots per line, bits per dot) of the command engine's coordinate system.
    fn cmd_geom(&self) -> (i32, u32) {
        match self.mode() {
            Mode::G4 => (256, 4),
            Mode::G5 => (512, 2),
            Mode::G6 => (512, 4),
            _ => (256, 8),
        }
    }

    fn dot_addr(&self, x: i32, y: i32) -> (u32, u32, u8) {
        let (w, bpp) = self.cmd_geom();
        let x = (x & (w - 1)) as u32;
        let y = (y & 1023) as u32;
        let ppb = 8 / bpp;
        let bytes_per_line = w as u32 / ppb;
        let a = (y * bytes_per_line + x / ppb) & 0x1FFFF;
        let shift = (ppb - 1 - x % ppb) * bpp;
        (a, shift, ((1u32 << bpp) - 1) as u8)
    }

    fn pget(&self, x: i32, y: i32) -> u8 {
        let (a, sh, mask) = self.dot_addr(x, y);
        (self.vb(a) >> sh) & mask
    }

    fn pset(&mut self, x: i32, y: i32, c: u8, lop: u8) {
        let (a, sh, mask) = self.dot_addr(x, y);
        let c = c & mask;
        if lop & 8 != 0 && c == 0 {
            return;
        }
        let i = (a & self.vram_mask) as usize;
        let old = (self.vram[i] >> sh) & mask;
        let n = match lop & 7 {
            0 => c,
            1 => old & c,
            2 => old | c,
            3 => old ^ c,
            4 => !c & mask,
            _ => old,
        };
        self.vram[i] = (self.vram[i] & !(mask << sh)) | (n << sh);
    }

    fn reg16(&self, r: usize, bits: u32) -> i32 {
        ((self.regs[r] as u32 | ((self.regs[r + 1] as u32) << 8)) & ((1 << bits) - 1)) as i32
    }

    fn set_reg16(&mut self, r: usize, v: i32) {
        self.regs[r] = v as u8;
        self.regs[r + 1] = ((v >> 8) & 3) as u8;
    }

    fn busy(&mut self, units: i64, per: i64, ctx: &Ctx) {
        let f = ctx.clock_freq(self.clock);
        if !f.is_stopped() {
            self.cmd.busy_until = ctx.now() + f.cycles_to_time((units.max(1) * per) as u64);
        }
    }

    fn start_cmd(&mut self, ctx: &mut Ctx) {
        let op = self.regs[46] >> 4;
        let lop = self.regs[46] & 15;
        let arg = self.regs[45];
        let dix = if arg & 0x04 != 0 { -1 } else { 1 };
        let diy = if arg & 0x08 != 0 { -1 } else { 1 };
        let (w, bpp) = self.cmd_geom();
        let ppb = (8 / bpp) as i32;
        let sx = self.reg16(32, 9);
        let sy = self.reg16(34, 10);
        let dx = self.reg16(36, 9);
        let dy = self.reg16(38, 10);
        let nx = self.reg16(40, 10);
        let ny = self.reg16(42, 10);
        let nx = if nx == 0 { 1024 } else { nx };
        let ny = if ny == 0 { 1024 } else { ny };
        let clr = self.regs[44];
        self.cmd.op = 0;
        self.status[2] &= !0x10;
        match op {
            0x0 => {}
            0x4 => {
                // POINT
                self.status[7] = self.pget(sx, sy);
                self.busy(1, 40, ctx);
            }
            0x5 => {
                // PSET
                self.pset(dx, dy, clr, lop);
                self.busy(1, 60, ctx);
            }
            0x6 => {
                // SRCH
                let eq = arg & 0x02 != 0;
                let (_, _, mask) = self.dot_addr(0, 0);
                let mut x = sx;
                let mut n = 0;
                while (0..w).contains(&x) {
                    n += 1;
                    if (self.pget(x, sy) == clr & mask) ^ eq {
                        self.status[2] |= 0x10;
                        self.status[8] = x as u8;
                        self.status[9] = ((x >> 8) & 1) as u8;
                        break;
                    }
                    x += dix;
                }
                self.busy(n, 86, ctx);
            }
            0x7 => {
                // LINE
                let maj_y = arg & 0x01 != 0;
                let (mut x, mut y) = (dx, dy);
                let (nmaj, nmin) = (self.reg16(40, 10), self.reg16(42, 10));
                let mut acc = (nmaj - 1) >> 1;
                for _ in 0..=nmaj {
                    if !(0..w).contains(&x) {
                        break;
                    }
                    self.pset(x, y, clr, lop);
                    if maj_y {
                        y += diy;
                    } else {
                        x += dix;
                    }
                    if acc < nmin {
                        acc += nmaj;
                        if maj_y {
                            x += dix;
                        } else {
                            y += diy;
                        }
                    }
                    acc -= nmin;
                }
                self.set_reg16(38, y & 1023);
                self.busy(nmaj as i64 + 1, 88, ctx);
            }
            0x8 | 0x9 | 0xC | 0xD => {
                // LMMV, LMMM, HMMV, HMMM
                let bytes = op >= 0xC;
                let step = if bytes { ppb } else { 1 };
                let (sx0, dx0) = if bytes { (sx & !(ppb - 1), dx & !(ppb - 1)) } else { (sx, dx) };
                let n = if bytes { (nx / ppb).max(1) } else { nx };
                let mut units = 0i64;
                let (mut ys, mut yd) = (sy, dy);
                for _ in 0..ny {
                    let (mut xs, mut xd) = (sx0, dx0);
                    for _ in 0..n {
                        if !(0..w).contains(&xd) || (op & 1 == 1 && !(0..w).contains(&xs)) {
                            break;
                        }
                        match op {
                            0x8 => self.pset(xd, yd, clr, lop),
                            0x9 => {
                                let c = self.pget(xs, ys);
                                self.pset(xd, yd, c, lop);
                            }
                            0xC => {
                                let (a, _, _) = self.dot_addr(xd, yd);
                                let i = (a & self.vram_mask) as usize;
                                self.vram[i] = clr;
                            }
                            _ => {
                                let (a, _, _) = self.dot_addr(xs, ys);
                                let v = self.vb(a);
                                let (b, _, _) = self.dot_addr(xd, yd);
                                let i = (b & self.vram_mask) as usize;
                                self.vram[i] = v;
                            }
                        }
                        units += 1;
                        xs += dix * step;
                        xd += dix * step;
                    }
                    ys = (ys + diy) & 1023;
                    yd = (yd + diy) & 1023;
                }
                if op & 1 == 1 {
                    self.set_reg16(34, ys);
                }
                self.set_reg16(38, yd);
                self.set_reg16(42, 0);
                let per = match op {
                    0x8 => 72,
                    0x9 => 96,
                    0xC => 48,
                    _ => 64,
                };
                self.busy(units, per, ctx);
            }
            0xE => {
                // YMMM: bytes from (DX, SY) to (DX, DY), out to the edge DIX points at
                let x0 = dx & !(ppb - 1);
                let mut units = 0i64;
                let (mut ys, mut yd) = (sy, dy);
                for _ in 0..ny {
                    let mut x = x0;
                    while (0..w).contains(&x) {
                        let (a, _, _) = self.dot_addr(x, ys);
                        let v = self.vb(a);
                        let (b, _, _) = self.dot_addr(x, yd);
                        let i = (b & self.vram_mask) as usize;
                        self.vram[i] = v;
                        units += 1;
                        x += dix * ppb;
                    }
                    ys = (ys + diy) & 1023;
                    yd = (yd + diy) & 1023;
                }
                self.set_reg16(34, ys);
                self.set_reg16(38, yd);
                self.set_reg16(42, 0);
                self.busy(units, 40, ctx);
            }
            0xA | 0xB | 0xF => {
                // LMCM, LMMC, HMMC: one dot (byte) per CPU transfer
                let bytes = op == 0xF;
                self.cmd = Cmd {
                    op,
                    lop,
                    x: if op == 0xA { sx } else if bytes { dx & !(ppb - 1) } else { dx },
                    y: if op == 0xA { sy } else { dy },
                    left: if bytes { (nx / ppb).max(1) } else { nx },
                    nx: if bytes { (nx / ppb).max(1) } else { nx },
                    lines: ny,
                    dix,
                    diy,
                    busy_until: 0,
                };
                if op == 0xA {
                    self.status[7] = self.pget(self.cmd.x, self.cmd.y);
                } else {
                    self.transfer_in(clr, ctx);
                }
            }
            _ => {}
        }
    }

    /// Advance a transfer command by one unit; false when it is done.
    fn transfer_step(&mut self) -> bool {
        let (w, bpp) = self.cmd_geom();
        let step = if self.cmd.op == 0xF { (8 / bpp) as i32 } else { 1 };
        self.cmd.left -= 1;
        self.cmd.x += self.cmd.dix * step;
        let x_out = !(0..w).contains(&self.cmd.x);
        if self.cmd.left <= 0 || x_out {
            self.cmd.lines -= 1;
            self.cmd.y = (self.cmd.y + self.cmd.diy) & 1023;
            if self.cmd.lines <= 0 {
                let r = if self.cmd.op == 0xA { 34 } else { 38 };
                let y = self.cmd.y;
                self.set_reg16(r, y);
                self.set_reg16(42, 0);
                self.cmd.op = 0;
                return false;
            }
            self.cmd.left = self.cmd.nx;
            let start = if self.cmd.op == 0xA { self.reg16(32, 9) } else { self.reg16(36, 9) };
            self.cmd.x = if self.cmd.op == 0xF { start & !(step - 1) } else { start };
        }
        true
    }

    fn transfer_in(&mut self, v: u8, _ctx: &mut Ctx) {
        let (x, y) = (self.cmd.x, self.cmd.y);
        if self.cmd.op == 0xF {
            let (a, _, _) = self.dot_addr(x, y);
            let i = (a & self.vram_mask) as usize;
            self.vram[i] = v;
        } else {
            let lop = self.cmd.lop;
            self.pset(x, y, v, lop);
        }
        self.transfer_step();
    }

    fn transfer_out(&mut self, _ctx: &mut Ctx) {
        if self.transfer_step() {
            self.status[7] = self.pget(self.cmd.x, self.cmd.y);
        }
    }
}

impl Device for Vdp {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.regs = [0; 64];
        self.status = [0; 10];
        self.latch = None;
        self.pal_latch = None;
        self.addr = 0;
        self.cmd = Cmd::default();
        self.reset_palette();
        self.on_clock_change(ctx);
        self.line = 0;
        self.line_start = ctx.now();
        ctx.cancel(self.id, EV_LINE);
        ctx.schedule(self.id, EV_LINE, self.line_start);
        self.update_int(ctx);
    }
    fn io_regs(&self) -> u32 {
        if self.v99() { 4 } else { 2 }
    }
    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        match reg {
            0 => {
                self.latch = None;
                let v = self.read_buf;
                self.read_buf = self.vram[(self.addr & self.vram_mask) as usize];
                self.inc_addr();
                v
            }
            1 => {
                self.latch = None;
                self.read_status(ctx)
            }
            _ => 0xFF,
        }
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        match reg {
            0 => {
                self.latch = None;
                let i = (self.addr & self.vram_mask) as usize;
                self.vram[i] = v;
                self.read_buf = v;
                self.inc_addr();
            }
            1 => match self.latch.take() {
                None => self.latch = Some(v),
                Some(lo) => {
                    if v & 0x80 != 0 {
                        self.write_reg((v & 0x3F) as usize, lo, ctx);
                    } else {
                        let hi = if self.v99() { (self.regs[14] as u32 & 7) << 14 } else { 0 };
                        self.addr = hi | (((v & 0x3F) as u32) << 8) | lo as u32;
                        if v & 0x40 == 0 {
                            self.read_buf = self.vram[(self.addr & self.vram_mask) as usize];
                            self.inc_addr();
                        }
                    }
                }
            },
            2 if self.v99() => match self.pal_latch.take() {
                None => self.pal_latch = Some(v),
                Some(rb) => {
                    let i = (self.regs[16] & 15) as usize;
                    self.palette[i] = ((rb as u16 & 0x70) | (rb as u16 & 7)) | ((v as u16 & 7) << 8);
                    self.update_rgb();
                    self.regs[16] = ((i + 1) & 15) as u8;
                }
            },
            3 if self.v99() => {
                let r = (self.regs[17] & 0x3F) as usize;
                if r != 17 {
                    self.write_reg(r, v, ctx);
                }
                if self.regs[17] & 0x80 == 0 {
                    self.regs[17] = (self.regs[17] + 1) & 0x3F;
                }
            }
            _ => {}
        }
    }
    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        if tag == EV_LINE {
            self.on_line(ctx);
        }
    }
    fn on_clock_change(&mut self, ctx: &mut Ctx) {
        let f = ctx.clock_freq(self.clock);
        if !f.is_stopped() {
            self.line_time = f.cycles_to_time(LINE_CLOCKS).max(1);
        }
    }
    fn render(&mut self, _ctx: &mut Ctx, out: &mut Layer) {
        out.resize(OUT_W as u32, OUT_H as u32);
        for (o, p) in out.pixels.iter_mut().zip(self.buf.iter()) {
            *o = OPAQUE | p;
        }
    }
    fn query(&self, key: &str) -> Option<i64> {
        match key {
            "frame" => Some(self.frame as i64),
            "line" => Some(self.line as i64),
            "mode" => Some(self.mode() as i64),
            _ if key.starts_with("vram:") => {
                let a = i64::from_str_radix(key[5..].trim_start_matches("0x"), 16).ok()?;
                self.vram.get(a as usize).map(|v| *v as i64)
            }
            _ if key.starts_with("pixel:") => {
                // pixel:x,y of the layer (0xRRGGBB)
                let (x, y) = key[6..].split_once(',')?;
                let (x, y) = (x.parse::<usize>().ok()?, y.parse::<usize>().ok()?);
                self.buf.get(y * OUT_W + x).map(|v| *v as i64)
            }
            _ => {
                let r = key.strip_prefix('r')?.parse::<usize>().ok()?;
                self.regs.get(r).map(|v| *v as i64)
            }
        }
    }
    fn debug_state(&self) -> String {
        format!(
            "{:?} mode={:?} regs={:02X?} s0={:02X} s1={:02X} addr={:05X} line={} cmd={:X}",
            self.variant,
            self.mode(),
            &self.regs[..28],
            self.status[0],
            self.status[1],
            self.addr,
            self.line,
            self.cmd.op
        )
    }

    fn state(&mut self, s: &mut StateIo) {
        s.slice(&mut self.vram);
        s.f(&mut self.regs);
        s.f(&mut self.status);
        s.f(&mut self.latch);
        s.f(&mut self.pal_latch);
        s.f(&mut self.addr);
        s.f(&mut self.read_buf);
        s.f(&mut self.palette);
        s.f(&mut self.pal_rgb);
        s.f(&mut self.line);
        s.f(&mut self.cur);
        s.f(&mut self.line_start);
        s.f(&mut self.line_time);
        s.f(&mut self.top);
        s.f(&mut self.height);
        s.f(&mut self.frame);
        s.f(&mut self.blink_on);
        s.f(&mut self.blink_count);
        s.f(&mut self.overflow);
        s.f(&mut self.cmd);
    }
}

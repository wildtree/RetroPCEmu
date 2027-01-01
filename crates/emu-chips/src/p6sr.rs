//! NEC PC-6001mkIISR / PC-6601SR parts: the memory controller (8KB banks from ports
//! 60h-6Fh in SR mode, the mkII-compatible F0h-F2h banks otherwise) and the SR
//! screen (40/80-column text, 320x204 16-colour and 640x204 4-colour bitmaps).
//!
//! The facts about the hardware were learned from how PC6001VX (by Yumitaro and
//! eighttails) behaves, which the compatible SR ROMs are written against, and from MAME's
//! pc6001 driver; where the two differ, PC6001VX is followed. The code is this
//! emulator's own.

use crate::pc6001::{pen, P6Video};
use emu_core::host::{Layer, OPAQUE};
use emu_core::memory::RegionId;
use emu_core::{BuildCtx, Ctx, DevId, Device, SigId, StateIo};

// ====================================================================== p6sr_memory

/// What an 8KB window shows.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Src {
    Empty,
    /// SYSTEMROM1 / SYSTEMROM2 / CG ROM / internal RAM at this byte offset
    Sys1(u32),
    Sys2(u32),
    Cg(u32),
    Ram(u32),
    /// external (cartridge) RAM at this byte offset of its 64KB
    ExRam(u32),
    /// cartridge ROM, chip 0 or 1
    ExtRom(u32),
    /// SR bitmap window: 4-bit pixels of the graphic VRAM
    Gvram,
}

/// PC-6001mkIISR / PC-6601SR memory controller: answers every access to the CPU's
/// 64KB (map it with one `@name` rule over 0000h-FFFFh, read and write, offset 0).
///
/// regs:    0-15 ports 60h-6Fh (60h-67h: read bank of 0000h, 2000h, ... E000h;
///          68h-6Fh: write bank), 16 port C2h (bit 0: kanji (1) / voice (0) ROM in the
///          compatible banks, bit 1: kanji ROM half), 17 port C3h (which C2h bits a
///          write changes)
///
/// A bank value is `cs << 4 | page << 1`: cs 0 internal RAM (16KB steps: page & 6,
/// plus the window's own parity), 2 external RAM, Bh / Ch cartridge ROM chip 1 / 0,
/// Dh CG ROM (page & 1), Eh SYSTEMROM2 (pages 0-1 menu, 2-3 voice, 4-7 kanji),
/// Fh SYSTEMROM1; anything else reads FFh.
///
/// params:  sysrom1, sysrom2 (64KB regions), cgrom (16KB), ram (64KB), exram (optional
///          64KB region for external RAM), cart (optional device name: a
///          `p6_cartridge` that gets the cartridge ROM and, without `exram`, the
///          external RAM accesses)
/// inputs:  sr (1: SR mode, port C8h bit 0 = 0), f0, f1, f2 (the compatible bank
///          ports), f3 (bit 6 ROM wait, bit 5 RAM wait), f8 (CG ROM window: bit 6
///          enable, bits 5-3 / 2-0 its page), cg_on (8255 port C says "CG ROM"),
///          cg_sel (port C1h bit 1: N60 font (1) or N60m font (0)), bitmap (SR bitmap
///          mode: port C8h bit 3 = 0), gvram_y (ports CEh/CFh), gvram_page (C8h bit 4)
pub struct P6SrMemory {
    sys1: RegionId,
    sys2: RegionId,
    cg: RegionId,
    ram: RegionId,
    exram: Option<RegionId>,
    cart_name: Option<String>,
    /// the cartridge device, looked up on first use
    cart: Option<Option<DevId>>,
    regs: [u8; 16],
    kanji: bool,
    kanji_hi: bool,
    c3: u8,
    sr: SigId,
    f0: SigId,
    f1: SigId,
    f2: SigId,
    f3: SigId,
    f8: SigId,
    cg_on: SigId,
    cg_sel: SigId,
    bitmap: SigId,
    gvram_y: SigId,
    gvram_page: SigId,
}

const SR_READ_RESET: [u8; 8] = [0xF8, 0xFA, 0xFC, 0xFE, 0x08, 0x0A, 0x0C, 0x0E];
const SR_WRITE_RESET: [u8; 8] = [0x00, 0x02, 0x04, 0x06, 0x08, 0x0A, 0x0C, 0x0E];

/// Byte address of a graphic VRAM dot pair in the SR bitmap layout: x 0-319 (an even x is
/// the low nibble of the byte, the odd one after it the high one), y 0-203.
///
/// Four bytes hold a block of 4 dots by 2 lines, the upper line's two bytes first. The
/// blocks of x 0-255 are in order from 1A00h on, 64 to a pair of lines. Those of x 256-319
/// fill the 1A00h bytes before them, 16 to a pair of lines, where the pairs of every 16
/// lines are interleaved: first the even pairs, then the odd ones.
pub fn gvram_addr(x: u32, y: u32) -> u32 {
    let (pair, lower) = (y / 2, y % 2);
    let block = if x < 256 {
        0x1A00 + pair * 256 + x / 4 * 4
    } else {
        let place = pair / 8 * 8 + pair % 8 / 2 + pair % 2 * 4;
        place * 64 + (x - 256) / 4 * 4
    };
    block + lower * 2 + x % 4 / 2
}

impl P6SrMemory {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(P6SrMemory {
            sys1: bc.region("sysrom1")?,
            sys2: bc.region("sysrom2")?,
            cg: bc.region("cgrom")?,
            ram: bc.region("ram")?,
            exram: bc.region_opt("exram")?,
            cart_name: bc.str("cart").map(|s| s.to_string()),
            cart: None,
            regs: [0; 16],
            kanji: true,
            kanji_hi: true,
            c3: 0xFF,
            sr: bc.input("sr", 1),
            f0: bc.input("f0", 0x71),
            f1: bc.input("f1", 0xDD),
            f2: bc.input("f2", 0x50),
            f3: bc.input("f3", 0x40),
            f8: bc.input("f8", 0x43),
            cg_on: bc.input("cg_on", 0),
            cg_sel: bc.input("cg_sel", 1),
            bitmap: bc.input("bitmap", 0),
            gvram_y: bc.input("gvram_y", 0),
            gvram_page: bc.input("gvram_page", 0),
        })
    }

    fn cart(&mut self, ctx: &Ctx) -> Option<DevId> {
        if self.cart.is_none() {
            self.cart = Some(self.cart_name.as_deref().and_then(|n| ctx.find_device(n)));
        }
        self.cart.flatten()
    }

    /// An SR bank value as seen from window `win` (0-7).
    fn sr_source(v: u8, win: usize) -> Src {
        let page = ((v >> 1) & 7) as u32;
        match v >> 4 {
            0x0 => Src::Ram(((page & 6) + (win as u32 & 1)) * 0x2000),
            0x2 => Src::ExRam(page * 0x2000),
            0xB => Src::ExtRom(1),
            0xC => Src::ExtRom(0),
            0xD => Src::Cg((page & 1) * 0x2000),
            0xE => Src::Sys2(page * 0x2000),
            0xF => Src::Sys1(page * 0x2000),
            _ => Src::Empty,
        }
    }

    /// The kanji / voice / menu ROM of the compatible banks ("KNJROM").
    fn knj(&self, win: usize) -> Src {
        let half = (win & 1) as u32;
        if self.kanji {
            Src::Sys2(0x8000 + if self.kanji_hi { 0x4000 } else { 0 } + half * 0x2000)
        } else if win & 6 != 0 {
            Src::Sys2(0x4000 + half * 0x2000) // voice
        } else {
            Src::Sys2(half * 0x2000) // menu
        }
    }

    /// The compatible (mkII) read banks: a nibble of port F0h / F1h.
    fn compat_source(&self, win: usize, ctx: &Ctx) -> Src {
        let reg = if win < 4 { ctx.signal(self.f0) } else { ctx.signal(self.f1) };
        let nib = (reg >> ((win & 2) * 2)) & 15;
        // window pair (first / second 8KB of the 16KB area); SYSTEMROM1 pages 0-3
        let second = win & 1 != 0;
        let rom = |k: u32| Src::Sys1(k * 0x2000);
        let base = if win & 2 != 0 { 2 } else { 0 };
        let pair = |a: Src, b: Src| if second { b } else { a };
        match nib {
            1 => pair(rom(base), rom(base + 1)),
            2 => self.knj(win),
            3 => Src::ExtRom(1),
            4 => Src::ExtRom(0),
            5 => pair(self.knj(win), rom(base + 1)),
            6 => pair(rom(base), self.knj(win)),
            7 => pair(Src::ExtRom(0), Src::ExtRom(1)),
            8 => pair(Src::ExtRom(1), Src::ExtRom(0)),
            9 => pair(Src::ExtRom(1), rom(base + 1)),
            10 => pair(rom(base), Src::ExtRom(1)),
            11 => pair(Src::ExtRom(0), self.knj(win)),
            12 => pair(self.knj(win), Src::ExtRom(0)),
            13 => Src::Ram(win as u32 * 0x2000),
            14 => Src::ExRam(win as u32 * 0x2000),
            _ => Src::Empty,
        }
    }

    fn read_source(&self, win: usize, ctx: &Ctx) -> Src {
        if ctx.signal(self.sr) != 0 {
            let v = self.regs[win];
            if v == 0 && ctx.signal(self.bitmap) != 0 {
                return Src::Gvram;
            }
            return Self::sr_source(v, win);
        }
        // the CG ROM window (port F8h) while the 8255 asks for it
        // (bits 2-0 the window's page; a 1 in bits 5-3 leaves that page bit out of the
        // comparison, as bit 0 always is)
        let f8 = ctx.signal(self.f8);
        let compared = !(f8 >> 3) & 0b110;
        if ctx.signal(self.cg_on) != 0 && f8 & 0x40 != 0 && (win as u32 ^ f8) & compared == 0 {
            return Src::Cg(if ctx.signal(self.cg_sel) != 0 { 0 } else { 0x2000 });
        }
        self.compat_source(win, ctx)
    }

    /// Where a write lands: (internal RAM offset, external RAM offset).
    fn write_targets(&self, win: usize, ctx: &Ctx) -> (Option<u32>, Option<u32>, bool) {
        if ctx.signal(self.sr) != 0 {
            let v = self.regs[8 + win];
            if v == 0 && ctx.signal(self.bitmap) != 0 {
                return (None, None, true);
            }
            return match Self::sr_source(v, win) {
                Src::Ram(o) => (Some(o), None, false),
                Src::ExRam(o) => (None, Some(o), false),
                _ => (None, None, false),
            };
        }
        let field = (ctx.signal(self.f2) >> ((win / 2) * 2)) & 3;
        let o = win as u32 * 0x2000;
        match field {
            1 => (Some(o), None, false),
            2 => (None, Some(o), false),
            3 => (Some(o), Some(o), false),
            _ => (None, None, false),
        }
    }

    fn gvram_byte(&self, addr: u32, ctx: &Ctx) -> u32 {
        let x = (addr & 0x3FF) % 320;
        let y = (ctx.signal(self.gvram_y) & 0x1FF) % 204;
        let page = if ctx.signal(self.gvram_page) != 0 { 0x8000 } else { 0 };
        (page + gvram_addr(x & !1, y)) & 0xFFFF
    }

    fn wait(&self, rom: bool, ctx: &mut Ctx) {
        let f3 = ctx.signal(self.f3);
        if (rom && f3 & 0x40 != 0) || (!rom && f3 & 0x20 != 0) {
            ctx.wait += 1;
        }
    }
}

impl Device for P6SrMemory {
    fn reset(&mut self, _ctx: &mut Ctx) {
        self.regs[..8].copy_from_slice(&SR_READ_RESET);
        self.regs[8..].copy_from_slice(&SR_WRITE_RESET);
        self.kanji = true;
        self.kanji_hi = true;
        self.c3 = 0xFF;
    }
    fn io_regs(&self) -> u32 {
        18
    }
    fn io_read(&mut self, reg: u32, _ctx: &mut Ctx) -> u8 {
        match reg {
            0..=15 => self.regs[reg as usize],
            16 => 0xFC | (self.kanji_hi as u8) << 1 | self.kanji as u8,
            _ => 0xFF,
        }
    }
    fn io_write(&mut self, reg: u32, v: u8, _ctx: &mut Ctx) {
        match reg {
            0..=15 => self.regs[reg as usize] = v,
            16 => {
                if self.c3 & 2 != 0 {
                    self.kanji_hi = v & 2 != 0;
                }
                if self.c3 & 1 != 0 {
                    self.kanji = v & 1 != 0;
                }
            }
            17 => self.c3 = v,
            _ => {}
        }
    }

    fn mem_read(&mut self, off: u32, ctx: &mut Ctx) -> u8 {
        let addr = off & 0xFFFF;
        let win = (addr >> 13) as usize;
        let o = addr & 0x1FFF;
        let src = self.read_source(win, ctx);
        self.wait(!matches!(src, Src::Ram(_) | Src::ExRam(_) | Src::Gvram), ctx);
        match src {
            Src::Empty => 0xFF,
            Src::Sys1(b) => ctx.w.mem.region(self.sys1)[((b + o) & 0xFFFF) as usize],
            Src::Sys2(b) => ctx.w.mem.region(self.sys2)[((b + o) & 0xFFFF) as usize],
            Src::Cg(b) => ctx.w.mem.region(self.cg)[((b + o) & 0x3FFF) as usize],
            Src::Ram(b) => ctx.w.mem.region(self.ram)[((b + o) & 0xFFFF) as usize],
            Src::ExRam(b) => match (self.exram, self.cart(ctx)) {
                (Some(r), _) => ctx.w.mem.region(r)[((b + o) & 0xFFFF) as usize],
                (None, Some(c)) => ctx.dev_mem_read(c, 0x20000 | ((b + o) & 0xFFFF)),
                _ => 0xFF,
            },
            Src::ExtRom(chip) => match self.cart(ctx) {
                Some(c) => ctx.dev_mem_read(c, (chip << 16) | addr),
                None => 0xFF,
            },
            Src::Gvram => {
                let b = ctx.w.mem.region(self.ram)[self.gvram_byte(addr, ctx) as usize];
                if addr & 1 == 0 {
                    b & 15
                } else {
                    b >> 4
                }
            }
        }
    }

    fn mem_write(&mut self, off: u32, v: u8, ctx: &mut Ctx) {
        let addr = off & 0xFFFF;
        let win = (addr >> 13) as usize;
        let o = addr & 0x1FFF;
        let (int, ext, gv) = self.write_targets(win, ctx);
        self.wait(false, ctx);
        if gv {
            let a = self.gvram_byte(addr, ctx) as usize;
            let r = ctx.w.mem.region_mut(self.ram);
            r[a] = if addr & 1 == 0 { (r[a] & 0xF0) | (v & 15) } else { (r[a] & 0x0F) | (v << 4) };
            return;
        }
        if let Some(b) = int {
            ctx.w.mem.region_mut(self.ram)[((b + o) & 0xFFFF) as usize] = v;
        }
        if let Some(b) = ext {
            match (self.exram, self.cart(ctx)) {
                (Some(r), _) => ctx.w.mem.region_mut(r)[((b + o) & 0xFFFF) as usize] = v,
                (None, Some(c)) => ctx.dev_mem_write(c, 0x20000 | ((b + o) & 0xFFFF), v),
                _ => {}
            }
        }
    }

    fn debug_state(&self) -> String {
        format!("sr banks r={:02X?} w={:02X?} kanji={} hi={}", &self.regs[..8], &self.regs[8..], self.kanji, self.kanji_hi)
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.regs);
        s.f(&mut self.kanji);
        s.f(&mut self.kanji_hi);
        s.f(&mut self.c3);
    }
}

// ====================================================================== p6sr_video

/// The colours of the two bitmap sets at power-on. The first is also how the colour
/// registers number the colours: their bits 2-0 are turned round by one place.
const CG_SET0: [u8; 16] = [0, 4, 1, 5, 2, 6, 3, 7, 8, 12, 9, 13, 10, 14, 11, 15];
const CG_SET1: [u8; 16] = [10, 11, 12, 9, 15, 14, 13, 1, 10, 11, 12, 9, 15, 14, 13, 1];

/// One raster of the 25-line SR text's block graphics (attribute bit 7): the character
/// code is 2 x 4 blocks of 4x2 dots, two bits a row of them from the top, left one first.
fn semi8(code: u8, raster: usize) -> u8 {
    match code >> (6 - raster / 2 * 2) & 3 {
        0 => 0x00,
        1 => 0x0F,
        2 => 0xF0,
        _ => 0xFF,
    }
}

/// PC-6001mkIISR / PC-6601SR screen. In SR mode (input `sr`): text of 40 or 80
/// columns by 20 (8x10 font) or 25 (8x8 font, attribute bit 7 = block graphics)
/// lines, two bytes per cell (character, attribute: bit 7 font half, 6-4
/// background, 3-0 foreground) from (C9h & 0Fh) << 12; or bitmaps of 320x200/204 in
/// 16 colours (4 bits per pixel) or 640x200/204 in 4 colours (two planes), in the
/// SR graphic VRAM layout at 0000h / 8000h (C9h bit 3), scrolled by CAh-CCh.
/// Otherwise the mkII screen (`p6_video`). Draws 640x240.
///
/// regs:    0-3 ports 40h-43h (colour registers)
/// params:  ram (64KB region), font (the 16KB CG ROM: N60 font at 0, 8x8 font at
///          1000h, N60m / 20-line font at 2000h), and what `p6_video` takes
/// inputs:  sr, c0 (port C0h: bits 0-2 colour set), c1 (port C1h: bit 0 = 0 204
///          lines, bit 1 40 columns, bit 2 text, bit 3 320-dot bitmap), c8 (port C8h:
///          bit 2 20 lines), c9 (port C9h), scroll_x (CAh/CBh), scroll_y (CCh), and
///          `p6_video`'s base / colour_mode for the compatible modes
pub struct P6SrVideo {
    mk2: P6Video,
    tmp: Layer,
    ram: RegionId,
    font: RegionId,
    pal_an: [u8; 16],
    pal_cg: [[u8; 16]; 2],
    sr: SigId,
    c0: SigId,
    c1: SigId,
    c8: SigId,
    c9: SigId,
    sx: SigId,
    sy: SigId,
}

impl P6SrVideo {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(P6SrVideo {
            mk2: P6Video::new(bc)?,
            tmp: Layer::default(),
            ram: bc.region("ram")?,
            font: bc.region("font")?,
            pal_an: std::array::from_fn(|i| i as u8),
            pal_cg: [CG_SET0, CG_SET1],
            sr: bc.input("sr", 1),
            c0: bc.input("c0", 0),
            c1: bc.input("c1", 6),
            c8: bc.input("c8", 0x0C),
            c9: bc.input("c9", 0),
            sx: bc.input("scroll_x", 0),
            sy: bc.input("scroll_y", 0),
        })
    }

    fn render_text(&self, ctx: &Ctx, out: &mut [u32]) {
        let ram = ctx.w.mem.region(self.ram);
        let font = ctx.w.mem.region(self.font);
        let (c0, c1, c8) = (ctx.signal(self.c0), ctx.signal(self.c1), ctx.signal(self.c8));
        let cols = if c1 & 2 != 0 { 40 } else { 80 };
        let lines20 = c8 & 4 != 0;
        let (rows, ch_h) = if lines20 { (20, 10) } else { (25, 8) };
        let base = (ctx.signal(self.c9) as usize & 15) << 12;
        let css2 = ((c0 >> 1) & 1) as usize;
        let xs = 640 / (cols * 8);
        let top = 20;
        for row in 0..rows {
            for col in 0..cols {
                let a = base + (row * cols + col) * 2;
                let ch = ram[a & 0xFFFF] as usize;
                let at = ram[(a + 1) & 0xFFFF] as usize;
                let fg = OPAQUE | pen(16 + self.pal_an[at & 15] as u32);
                let bg = OPAQUE | pen(16 + self.pal_an[((at >> 4) & 7) | (css2 << 3)] as u32);
                let hi = if at & 0x80 != 0 { 256 } else { 0 };
                for r in 0..ch_h {
                    let bits = if lines20 {
                        font.get(0x2000 + (((ch + hi) * 16 + r) & 0x1FFF)).copied().unwrap_or(0)
                    } else if at & 0x80 != 0 {
                        semi8(ch as u8, r)
                    } else {
                        font.get(0x1000 + ((ch * 16 + r) & 0xFFF)).copied().unwrap_or(0)
                    };
                    let y = top + row * ch_h + r;
                    for i in 0..8 {
                        let c = if bits & (0x80 >> i) != 0 { fg } else { bg };
                        let x = (col * 8 + i) * xs;
                        for k in 0..xs {
                            out[y * 640 + x + k] = c;
                        }
                    }
                }
            }
        }
    }

    fn render_bitmap(&self, ctx: &Ctx, out: &mut [u32]) {
        let ram = ctx.w.mem.region(self.ram);
        let (c0, c1) = (ctx.signal(self.c0), ctx.signal(self.c1));
        let lines = if c1 & 1 == 0 { 204 } else { 200 };
        let page = (ctx.signal(self.c9) as usize & 8) << 12;
        let (css1, css2, css3) = ((c0 & 1) as usize, ((c0 >> 1) & 1) as usize, ((c0 >> 2) & 1) as usize);
        let pal = &self.pal_cg[css3];
        let sx = ctx.signal(self.sx) & 0x3FF;
        let sy = ctx.signal(self.sy) & 0x1FF;
        let top = (240 - lines) / 2;
        let byte = |x: u32, y: u32| ram[(page + gvram_addr(x, y) as usize) & 0xFFFF];
        for line in 0..lines {
            let y = (line as u32 + sy) % 204;
            let row = &mut out[(top + line) * 640..(top + line + 1) * 640];
            if c1 & 8 != 0 {
                // 320 dots, 4 bits per pixel: low nibble first
                for px in 0..320u32 {
                    let x = (px + sx) % 320;
                    let b = byte(x & !1, y);
                    let n = if x & 1 == 0 { b & 15 } else { b >> 4 };
                    let c = OPAQUE | pen(16 + pal[n as usize] as u32);
                    row[px as usize * 2] = c;
                    row[px as usize * 2 + 1] = c;
                }
            } else {
                // 640 dots: a data byte and an attribute byte per 8 dots
                for px in 0..640u32 {
                    let p = (px + sx * 2) % 640;
                    let x = (p / 8) * 4;
                    let (d, a) = (byte(x, y), byte(x + 2, y));
                    let bit = 7 - (p % 8);
                    let i = (css2 << 3) | (css1 << 2) | ((((a >> bit) & 1) as usize) << 1) | ((d >> bit) & 1) as usize;
                    row[px as usize] = OPAQUE | pen(16 + pal[i] as u32);
                }
            }
        }
    }
}

impl Device for P6SrVideo {
    fn reset(&mut self, _ctx: &mut Ctx) {
        self.pal_an = std::array::from_fn(|i| i as u8);
        self.pal_cg = [CG_SET0, CG_SET1];
    }
    fn io_regs(&self) -> u32 {
        4
    }
    fn io_write(&mut self, reg: u32, v: u8, _ctx: &mut Ctx) {
        let col = 15 - (reg as u8 & 3);
        let c = CG_SET0[15 - (v & 15) as usize];
        self.pal_an[CG_SET0[col as usize] as usize] = c;
        self.pal_cg[0][col as usize] = c;
        self.pal_cg[1][col as usize] = c;
    }
    fn render(&mut self, ctx: &mut Ctx, out: &mut Layer) {
        out.resize(640, 240);
        if ctx.signal(self.sr) == 0 {
            // the mkII screen, doubled horizontally
            self.mk2.render(ctx, &mut self.tmp);
            let (w, h) = (self.tmp.width as usize, self.tmp.height as usize);
            for y in 0..h.min(240) {
                for x in 0..w.min(320) {
                    let c = self.tmp.pixels[y * w + x];
                    out.pixels[y * 640 + x * 2] = c;
                    out.pixels[y * 640 + x * 2 + 1] = c;
                }
            }
            return;
        }
        let text = ctx.signal(self.c1) & 4 != 0;
        let border = if text { self.pal_an[0] } else { self.pal_cg[((ctx.signal(self.c0) >> 2) & 1) as usize][0] };
        out.clear(OPAQUE | pen(16 + border as u32));
        if text {
            self.render_text(ctx, &mut out.pixels);
        } else {
            self.render_bitmap(ctx, &mut out.pixels);
        }
    }
    fn query(&self, key: &str) -> Option<i64> {
        let i: usize = key.strip_prefix("pal_an")?.parse().ok()?;
        self.pal_an.get(i).map(|v| *v as i64)
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.pal_an);
        s.f(&mut self.pal_cg);
    }
}

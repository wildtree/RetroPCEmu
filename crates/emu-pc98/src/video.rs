//! PC-9801 display: two uPD7220s (text at 60h/62h, graphics at A0h/A2h), the text
//! VRAM with its attributes and the character generator, the graphic VRAM
//! (3 planes, or 4 with the 16-colour board, two pages), the digital and analogue
//! palettes, the mode flip-flops and the CRTV (vertical sync) interrupt.
//!
//! ```toml
//! [[device]]
//! name = "video"
//! type = "pc98_video"
//! tvram = "tvram"        # 16KB: codes A0000h-A1FFFh, attributes A2000h-A3FFFh
//! gvram = "gvram"        # 256KB: page p, plane k (B R G I) at p * 20000h + k * 8000h
//! font = "font"          # FONT.ROM: 8x8 ANK, 8x16 ANK at 800h, 16x16 kanji at 1800h
//! planes = 4             # 3, or 4 with the 16-colour board (analogue palette)
//! setup = "setup_ram"    # optional, 8KB: what A9h and the CG window reach while `cg_setup` is 1 (the
//!                        # settings that later machines keep by the battery)
//! egc = true             # optional: the EGC of the machines with a 286 or later
//! pegc = "pegc_vram"     # optional, 512KB: the 256 colours of the PC-9821s
//! inputs = { board16 = "color16" }  # optional: 0 = the 16-colour board is out
//!                        # (taken at reset: 3 planes, no analogue palette)
//! io = [ ... ]           # registers below
//! outputs = { crtv = "crtv", vsync = "vsync", access = "gaccess", grcg = "grcg" }
//!                        # with pegc also: pegc, pegc_linear, pegc_bank0, pegc_bank1
//! ```
//!
//! regs: 0 text GDC status / parameter (60h), 1 text GDC data / command (62h),
//!       2 graphic GDC status / parameter (A0h), 3 graphic GDC data / command (A2h),
//!       4 CRTV interrupt reset (64h, w: the next vertical sync raises `crtv`),
//!       5 mode flip-flop 1 (68h, w: bits 3-1 select, bit 0 value: 0 attribute
//!       select (vertical line / simple graphics), 1 graphic mono, 2 40 columns,
//!       3 font select, 4 200 lines (odd lines blank), 5 KAC dot access, 6 memory
//!       switch write, 7 display), 6 mode flip-flop 2 (6Ah, w: bits 6-1 select,
//!       bit 0 value; flip-flop 0 = 16-colour mode; 82h-85h: the graphic GDC's
//!       clock, 5MHz with both 83h and 85h: see [`crate::gdc`]), 7 display page (A4h),
//!       8 access page (A6h), 9-12 palette (A8h AAh ACh AEh: in the 8-colour mode
//!       two digital entries each (A8h = 3 / 7, AAh = 1 / 5, ACh = 2 / 6, AEh =
//!       0 / 4, high nibble first); in the 16-colour mode A8h is the index and
//!       AAh / ACh / AEh its green / red / blue, 0-15), 13 character code 2nd
//!       byte (A1h), 14 character code 1st byte - 20h (A3h; 0 = ANK), 15 line
//!       (A5h: bits 3-0 line, bit 5 = 1 left half), 16 pattern (A9h: read, or
//!       write a user-defined character, rows 76h-77h), 17 GRCG mode (7Ch, w:
//!       bit 7 on, bit 6 RMW (0 = TDW / TCR), bits 3-0 planes I G R B left alone;
//!       a write restarts the tiles at B), 18 GRCG tile (7Eh, w: B, R, G, I in turn),
//!       19-24 the line counter (70h PL, 72h BL, 74h CL, 76h SSL, 78h SUR, 7Ah
//!       SDR, w: bits 4-0): a row's first line counts PL, the character face is
//!       counts 0 to CL - 1 and the underline is at BL; the rows from the one
//!       counting SUR as 0 to SDR are the smooth scroll area, whose lines run SSL
//!       ahead (into the next row), 25-40 the EGC's registers (4A0h-4AFh, w: see
//!       [`crate::egc`]), 41 the flip-flops' states (9A0h, w: which one, r: bit 0 its
//!       state, bit 1 the graphic GDC at 5MHz), 42 the monitor's horizontal frequency
//!       (9A8h: bit 0 = 1 31.5kHz, 0 24.8kHz)
//!
//! With `egc`, 6Ah has three more: 04h / 05h the GRCG or the EGC, taken while 07h (06h:
//! no) allows it. The EGC then has the CPU's accesses while the GRCG's bit 7 is set, and
//! the graphic GDC draws through either of them (the GRCG of the older machines is not
//! in its way).
//!
//! With `pegc` (see [`crate::pegc`]), 6Ah has 20h / 21h (16 or 256 colours: `pegc` is then 1,
//! or 2 with the planes) and 68h / 69h (two pages of 256KB, chosen by A4h, or one of 512KB),
//! again while 07h allows it. The palette ports are its 8 bit wide ones meanwhile: A8h the
//! colour, AAh green, ACh red, AEh blue. A word of the graphic GDC's addresses is 16 dots, as
//! ever. Its memory: map the region at A8000h (at `pegc_bank0` * 8000h) and B0000h
//! (`pegc_bank1`) while `pegc` is 1, all of it at F00000h while `pegc_linear` is 1, this
//! device's 40000h at A8000h while `pegc` is 2, and its 60000h at E0000h while `pegc` is not 0.
//!
//! mem:  the last 256 bytes of the text VRAM (3F00h-3FFFh; map their writes here), so
//!       that the memory switches (3FE2h + 4n, n = 0-7: kept by the battery) change
//!       only while flip-flop 6 allows it; the CG window (A4000h-A4FFFh, with KAC dot access: the selected
//!       character, line n at 2n (left half) and 2n + 1 (right half); for rows
//!       2Ch-2Fh, 76h-77h and 79h-7Ch only the odd bytes, the half by A5h); from
//!       10000h the graphic VRAM of the access page through the GRCG (map it
//!       over A8000h-BFFFFh at 10000h and E0000h-E7FFFh at 28000h while the
//!       `grcg` output is 1). TDW writes the tiles into every plane in use, TCR
//!       reads 1 where all of them match the tiles; RMW puts the tiles where the
//!       written byte has 1s, and reads the plane addressed.
//!
//! Text VRAM words: an ANK character has its code in the low byte and 0 in the
//! high byte; a kanji has JIS first byte - 20h in the low byte (bit 7 set in the
//! right half's cell) and the second byte in the high byte. The cell after a
//! full-width character's left half shows its right half whatever its code (NEC's
//! N88-BASIC(86) puts a mark there, 0087h), except after a user character: there
//! the cell's own code counts. Two cells with the same right half's code are the
//! two halves too (the boot sector of MS-DOS 3.3 writes its message so). A user
//! character's right half may have the mark in the second byte instead (NEC's VM
//! demonstration disk writes 5663h, 56E3h). Attributes (even
//! bytes at A2000h): bit 0 shown (0 = secret), 1 blink, 2 reverse, 3 underline,
//! 4 vertical line (simple graphics with flip-flop 0 set), bits 7-5 G R B. Secret
//! and blink hide the character only; reverse then inverts the cell (a secret one
//! becomes a solid block); the vertical line and the underline (shifted half a
//! cell right) are drawn over that. The cursor on a full-width character's left
//! half covers both halves.
//!
//! The picture is 640x400: the graphic screen with the text over it. Timing:
//! `frame_hz` (56.42) frames of `lines` (440) lines, 400 of them displayed; the
//! GDC status shows vertical sync (bit 5) for the rest and horizontal blanking
//! (bit 6) for the last fifth of each line.
//!
//! The text GDC makes the sync signals. When its SYNC parameters ask for more than
//! 400 lines (30BIOS and the like: 30 rows of text, 480 lines) the picture is that
//! high, and the frame as long as the parameters say (106 words are a line of the
//! 24.8kHz monitor). At 31.5kHz the parameters say it all. The graphic GDC follows the text GDC's vertical sync: its
//! picture starts where its own VS + VBP end, and is as high as its own AL.

use crate::egc::{Egc, Lane};
use crate::gdc::{Gdc, GdcVram};
use crate::pegc::{first_palette, Pegc, DOTS};
use emu_core::host::{Layer, OPAQUE};
use emu_core::memory::RegionId;
use emu_core::{BuildCtx, Ctx, DevId, Device, SigId, StateIo, Time, SEC};

const EV_VBLANK: u32 = 0;
const EV_VBLANK_END: u32 = 1;

const USER_ROWS: usize = 2;

/// The displayed lines of the usual picture, and the words of its lines with the
/// horizontal blanking (80 displayed, 8 + 10 + 8 around them).
const STD_LINES: u32 = 400;
const STD_LINE_WORDS: Time = 106;

/// Dots a second at 31.5kHz.
const DOT_HZ_31K: Time = 25_175_000;

/// The line counter at reset: 16-line character faces, no smooth scroll.
const LC_RESET: [u8; 6] = [0x00, 0x0F, 0x10, 0x00, 0x00, 0x00];

pub struct Pc98Video {
    id: DevId,
    tvram: RegionId,
    gvram: RegionId,
    font: RegionId,
    planes: u32,
    /// `planes` as configured (the 16-colour board fitted)
    max_planes: u32,
    board16: SigId,
    crtv: SigId,
    vsync: SigId,
    access_out: SigId,
    grcg_out: SigId,
    text: Gdc,
    graph: Gdc,
    /// mode flip-flops 1 (bit n = flip-flop n)
    mode1: u8,
    /// mode flip-flops 2 (bit 0 = 16 colours, bits 1-2 the graphic GDC's clock)
    mode2: u8,
    /// the EGC, on machines that have it
    egc: Option<Box<Egc>>,
    /// the 256 colours, on machines that have them: registers, VRAM, palette (g, r, b)
    pegc: Option<Box<Pegc>>,
    pegc_vram: RegionId,
    pal256: [[u8; 3]; 256],
    pal256_index: u8,
    pegc_out: [SigId; 4],
    /// 9A8h
    hfreq: u8,
    /// the settings' memory behind the CG port, and the signal that shows it
    setup: Option<RegionId>,
    cg_setup: SigId,
    /// flip-flop that 9A0h reads
    ff_sel: u8,
    disp_page: u8,
    access_page: u8,
    /// GRCG mode (7Ch), tiles (B R G I) and the next tile written
    grcg_mode: u8,
    grcg_tile: [u8; 4],
    grcg_next: u8,
    /// digital palette ports A8h AAh ACh AEh
    dpal: [u8; 4],
    /// analogue palette: (g, r, b) 0-15 per index
    apal: [[u8; 3]; 16],
    apal_index: u8,
    cg_lo: u8,
    cg_hi: u8,
    cg_line: u8,
    /// the line counter (70h-7Ah): PL, BL, CL, SSL, SUR, SDR
    lc: [u8; 6],
    /// user-defined characters (JIS rows 76h-77h): 96 x 32 bytes per row
    user: Vec<u8>,
    crtv_armed: bool,
    vblank: bool,
    line_time: Time,
    total_lines: u32,
    frame_start: Time,
    frame: u32,
}

/// The GDC's words on the graphic VRAM: dot 0 is the leftmost pixel, the MSB of
/// the word's first byte. Planes B, R and G are at 4000h, 8000h and C000h, the
/// 16-colour board's I at 0 (NEC's BIOS and LIO draw there).
struct GVram<'a> {
    mem: &'a mut [u8],
    page: usize,
    planes: u32,
    charger: Charger<'a>,
}

/// What is between the graphic GDC and its VRAM.
enum Charger<'a> {
    None,
    Grcg { mode: u8, tile: [u8; 4] },
    Egc(&'a mut Egc),
}

impl GVram<'_> {
    /// The plane (B R G I) of a GDC address.
    fn plane(addr: u32) -> u32 {
        ((addr >> 14) + 3) & 3
    }
}

impl GdcVram for GVram<'_> {
    fn read_word(&mut self, addr: u32) -> u16 {
        match self.charger {
            Charger::None => {}
            // the dots drawn alone reach the RMW cycle and the EGC, not the picture's
            Charger::Egc(_) => return 0,
            Charger::Grcg { mode, tile } => {
                return if mode & 0x40 != 0 {
                    0
                } else {
                    let o = self.page * 0x20000 + (addr as usize & 0x3FFF) * 2;
                    let v = [0, 1].map(|i| grcg_compare(self.mem, o + i, mode, tile, self.planes as usize).reverse_bits());
                    u16::from_le_bytes(v)
                };
            }
        }
        let plane = Self::plane(addr);
        if plane >= self.planes {
            return 0xFFFF;
        }
        let o = self.page * 0x20000 + plane as usize * 0x8000 + (addr as usize & 0x3FFF) * 2;
        u16::from_le_bytes([self.mem[o].reverse_bits(), self.mem[o + 1].reverse_bits()])
    }
    fn write_word(&mut self, addr: u32, v: u16) {
        let at = self.page * 0x20000 + (addr as usize & 0x3FFF) * 2;
        match &mut self.charger {
            Charger::None => {}
            Charger::Egc(e) => {
                let old = plane_words(self.mem, at, self.planes);
                put_plane_words(self.mem, at, self.planes, e.write(old, v.reverse_bits(), Lane::Word));
                return;
            }
            Charger::Grcg { mode, tile } => {
                let [a, b] = v.to_le_bytes();
                grcg_put(self.mem, at, a.reverse_bits(), *mode, *tile, self.planes as usize);
                grcg_put(self.mem, at + 1, b.reverse_bits(), *mode, *tile, self.planes as usize);
                return;
            }
        }
        let plane = Self::plane(addr);
        if plane >= self.planes {
            return;
        }
        let o = self.page * 0x20000 + plane as usize * 0x8000 + (addr as usize & 0x3FFF) * 2;
        self.mem[o] = (v as u8).reverse_bits();
        self.mem[o + 1] = ((v >> 8) as u8).reverse_bits();
    }
}

/// The planes' words at an even offset, their leftmost dot in bit 15.
fn plane_words(mem: &[u8], o: usize, planes: u32) -> [u16; 4] {
    std::array::from_fn(|k| if (k as u32) < planes { u16::from_be_bytes([mem[o + k * 0x8000], mem[o + k * 0x8000 + 1]]) } else { 0 })
}

fn put_plane_words(mem: &mut [u8], o: usize, planes: u32, v: [u16; 4]) {
    for (k, v) in v.iter().enumerate().take(planes as usize) {
        mem[o + k * 0x8000..][..2].copy_from_slice(&v.to_be_bytes());
    }
}

/// The GRCG's reads (TCR): 1 where the planes in use match the tiles.
fn grcg_compare(mem: &[u8], o: usize, mode: u8, tile: [u8; 4], planes: usize) -> u8 {
    (0..planes).filter(|k| mode & (1 << k) == 0).fold(0xFF, |v, k| v & !(mem[o + k * 0x8000] ^ tile[k]))
}

/// The GRCG's writes (TDW, RMW).
fn grcg_put(mem: &mut [u8], o: usize, v: u8, mode: u8, tile: [u8; 4], planes: usize) {
    for k in (0..planes).filter(|k| mode & (1 << k) == 0) {
        let b = &mut mem[o + k * 0x8000];
        *b = if mode & 0x40 != 0 { (*b & !v) | (tile[k] & v) } else { tile[k] };
    }
}

/// The text GDC's words: codes, then attributes from word 1000h.
/// Mode flip-flop 1's bit that lets the memory switches be written (68h: 0Dh / 0Ch).
const MSW_WRITE: u8 = 0x40;

/// Mode flip-flops 2 (6Ah: 83h, 85h) that run the graphic GDC at 5MHz.
const CLOCK5: u8 = 0x06;

/// Mode flip-flops 2: the EGC in the GRCG's place (05h), and the leave to change it (07h).
const EGC_MODE: u8 = 0x08;
const FF_UNLOCK: u8 = 0x10;

/// Mode flip-flops 2: 256 colours (21h), one page of 512KB (69h).
const PEGC_MODE: u8 = 0x20;
const ONE_PAGE: u8 = 0x40;

/// Where the PEGC's planes and its registers are in this device's memory.
const MEM_PLANES: u32 = 0x40000;
const MEM_REGS: u32 = 0x60000;

/// Offsets in the text VRAM of the eight memory switches.
fn is_msw(o: usize) -> bool {
    o & 0x3FE3 == 0x3FE2
}

struct TVram<'a> {
    mem: &'a mut [u8],
    /// the memory switches are write protected
    locked: bool,
}

impl GdcVram for TVram<'_> {
    fn read_word(&mut self, addr: u32) -> u16 {
        let o = (addr as usize & 0x1FFF) * 2;
        u16::from_le_bytes([self.mem[o], self.mem[o + 1]])
    }
    fn write_word(&mut self, addr: u32, v: u16) {
        let o = (addr as usize & 0x1FFF) * 2;
        let [lo, hi] = v.to_le_bytes();
        if !(self.locked && is_msw(o)) {
            self.mem[o] = lo;
        }
        self.mem[o + 1] = hi;
    }
}

fn level(v: u8) -> u32 {
    (v as u32 & 15) * 17
}

impl Pc98Video {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let hz = bc.float("frame_hz", 56.42).max(1.0);
        let total = bc.int("lines", 440).max(401) as u32;
        let frame_time = (SEC as f64 / hz) as Time;
        let tvram = bc.region("tvram")?;
        let gvram = bc.region("gvram")?;
        let font = bc.region("font")?;
        let tsize = bc.w.mem.regions[tvram as usize].size;
        let gsize = bc.w.mem.regions[gvram as usize].size;
        if tsize < 0x4000 || gsize < 0x40000 {
            return Err(format!("pc98_video '{}': tvram needs 16KB and gvram 256KB", bc.name));
        }
        if bc.str("setup").is_some() {
            let r = bc.region("setup")?;
            if bc.w.mem.regions[r as usize].size < 0x2000 {
                return Err(format!("pc98_video '{}': setup needs 8KB", bc.name));
            }
        }
        let pegc_vram = bc.region_opt("pegc")?;
        if let Some(r) = pegc_vram {
            if (bc.w.mem.regions[r as usize].size as usize) < DOTS {
                return Err(format!("pc98_video '{}': pegc needs 512KB", bc.name));
            }
        }
        let mut v = Pc98Video {
            id: bc.id,
            tvram,
            gvram,
            font,
            planes: bc.int("planes", 3).clamp(3, 4) as u32,
            max_planes: bc.int("planes", 3).clamp(3, 4) as u32,
            board16: bc.input("board16", 1),
            crtv: bc.output("crtv"),
            vsync: bc.output("vsync"),
            access_out: bc.output("access"),
            grcg_out: bc.output("grcg"),
            text: Gdc::default(),
            graph: Gdc::default(),
            mode1: 0,
            mode2: 0,
            egc: bc.bool("egc", false).then(Default::default),
            pegc: pegc_vram.map(|_| Default::default()),
            pegc_vram: pegc_vram.unwrap_or(gvram),
            pal256: [[0; 3]; 256],
            pal256_index: 0,
            pegc_out: if pegc_vram.is_some() { ["pegc", "pegc_linear", "pegc_bank0", "pegc_bank1"].map(|n| bc.output(n)) } else { [0; 4] },
            hfreq: 0,
            setup: if bc.str("setup").is_some() { Some(bc.region("setup")?) } else { None },
            cg_setup: bc.input("cg_setup", 0),
            ff_sel: 0,
            disp_page: 0,
            access_page: 0,
            grcg_mode: 0,
            grcg_tile: [0; 4],
            grcg_next: 0,
            dpal: [0x37, 0x15, 0x26, 0x04],
            apal: [[0; 3]; 16],
            apal_index: 0,
            cg_lo: 0,
            cg_hi: 0,
            cg_line: 0,
            lc: LC_RESET,
            user: vec![0; USER_ROWS * 96 * 32],
            crtv_armed: false,
            vblank: false,
            line_time: frame_time / total as Time,
            total_lines: total,
            frame_start: 0,
            frame: 0,
        };
        v.reset_palette();
        Ok(v)
    }

    fn reset_palette(&mut self) {
        if self.pegc.is_some() {
            self.pal256 = first_palette();
        }
        self.dpal = [0x37, 0x15, 0x26, 0x04];
        for i in 0..16 {
            let on = |b: usize| -> u8 {
                if i == 8 {
                    4
                } else if i & b == 0 {
                    0
                } else if i < 8 {
                    7
                } else {
                    15
                }
            };
            self.apal[i] = [on(4), on(2), on(1)];
        }
    }

    /// The graphic GDC runs at 5MHz (both flip-flops, 83h and 85h).
    fn clock5(&self) -> bool {
        self.mode2 & CLOCK5 == CLOCK5
    }

    fn analog(&self) -> bool {
        self.planes == 4 && self.mode2 & 1 != 0
    }

    /// Digital palette entry `i` (0-7): its GRB value.
    fn digital(&self, i: usize) -> u8 {
        let (port, hi) = match i {
            3 => (0, true),
            7 => (0, false),
            1 => (1, true),
            5 => (1, false),
            2 => (2, true),
            6 => (2, false),
            0 => (3, true),
            _ => (3, false),
        };
        let v = self.dpal[port];
        if hi { (v >> 4) & 7 } else { v & 7 }
    }

    /// The graphic screen's 16 colours (0xRRGGBB).
    fn graphic_colors(&self) -> [u32; 16] {
        let mut c = [0u32; 16];
        for (i, e) in c.iter_mut().enumerate() {
            *e = if self.analog() {
                let [g, r, b] = self.apal[i];
                level(r) << 16 | level(g) << 8 | level(b)
            } else {
                digital_rgb(self.digital(i & 7))
            };
        }
        c
    }

    /// The text GDC asks for a picture of more than 400 lines.
    fn tall(&self) -> bool {
        self.text.active_lines() > STD_LINES && self.text.lines_before() > 0
    }

    /// Lines of the picture.
    fn height(&self) -> u32 {
        if self.tall() { self.text.active_lines() } else { STD_LINES }
    }

    /// The time of a line, and the lines not displayed.
    fn timing(&self) -> (Time, u32) {
        if self.hfreq & 1 != 0 && self.text.active_lines() > 0 && self.text.lines_before() > 0 {
            let line = SEC * self.text.line_words() as Time * 8 / DOT_HZ_31K;
            // (fewer lines than the picture has: the rest is blank)
            let total = self.text.active_lines() + self.text.lines_before() + self.text.lines_after();
            (line, total.saturating_sub(self.height()).max(1))
        } else if self.tall() {
            let words = self.text.line_words() as Time;
            (self.line_time * words / STD_LINE_WORDS, self.text.lines_before() + self.text.lines_after())
        } else {
            (self.line_time, self.total_lines - STD_LINES)
        }
    }

    fn status(&self, gdc: &Gdc, ctx: &Ctx) -> u8 {
        let now = ctx.now();
        let line = self.timing().0.max(1);
        let in_line = (now.saturating_sub(self.frame_start)) % line;
        let hblank = in_line * 5 >= line * 4;
        gdc.status() | (self.vblank as u8) << 5 | (hblank as u8) << 6
    }

    /// The character generator's pattern byte for `code` (text VRAM word), `line`
    /// (0-15) and half (`right`).
    fn pattern(&self, font: &[u8], code: u16, line: usize, right: bool) -> u8 {
        if line >= 16 {
            return 0;
        }
        if code & 0xFF00 == 0 {
            return font.get(0x800 + (code as usize & 0xFF) * 16 + line).copied().unwrap_or(0);
        }
        let c1 = (code & 0x7F) as usize;
        let c2 = ((code >> 8) & 0x7F) as usize;
        // (all 96 of a row are there: the start-up test of the later machines tries 7620h too)
        let user = (0x56..0x56 + USER_ROWS).contains(&c1) && c2 >= 0x20;
        if !user && !(0x21..=0x7E).contains(&c2) {
            return 0;
        }
        // rows 29h-2Bh are half-width
        let right = right && !(0x09..=0x0B).contains(&c1);
        let half = if right { 16 } else { 0 };
        if user {
            return self.user[((c1 - 0x56) * 96 + (c2 - 0x20)) * 32 + half + line];
        }
        if c1 == 0 {
            return 0;
        }
        let idx = (c1 - 1) * 96 + (c2 - 0x21);
        font.get(0x1800 + idx * 32 + half + line).copied().unwrap_or(0)
    }

    /// The character selected by A1h / A3h, for the CG ports and window.
    fn cg_byte(&self, font: &[u8], line: usize, right: bool) -> u8 {
        if self.cg_hi == 0 {
            return font.get(0x800 + self.cg_lo as usize * 16 + (line & 15)).copied().unwrap_or(0xFF);
        }
        let code = (self.cg_hi as u16 & 0x7F) | (self.cg_lo as u16) << 8;
        self.pattern(font, code, line & 15, right)
    }

    fn cg_write(&mut self, line: usize, right: bool, v: u8) {
        let c1 = self.cg_hi as usize & 0x7F;
        let c2 = self.cg_lo as usize & 0x7F;
        if (0x56..0x56 + USER_ROWS).contains(&c1) && (0x20..0x80).contains(&c2) {
            let o = ((c1 - 0x56) * 96 + (c2 - 0x20)) * 32 + if right { 16 } else { 0 } + (line & 15);
            self.user[o] = v;
        }
    }

    /// Where the CG port (or window) reaches in the settings' memory, while it is shown: rows
    /// 76h-77h, all 128 second bytes, two halves of 16 lines.
    fn setup_at(&self, line: usize, ctx: &Ctx) -> Option<(RegionId, usize)> {
        let r = self.setup.filter(|_| ctx.signal(self.cg_setup) != 0)?;
        let o = (self.cg_hi as usize & 1) << 12 | (self.cg_lo as usize & 0x7F) << 5 | (self.cg_line as usize & 0x20) >> 1 | (line & 15);
        Some((r, o))
    }

    /// The CG window's byte at `offset`: the half it reaches (true = right), or
    /// None. Rows 2Ch-2Fh, 76h-77h and 79h-7Ch answer on the odd bytes only, the
    /// half chosen by A5h bit 5; the others have the left half at 2n, the right at
    /// 2n + 1.
    fn window_half(&self, offset: u32) -> Option<bool> {
        let c1 = self.cg_hi & 0x7F;
        if matches!(c1, 0x0C..=0x0F | 0x56..=0x57 | 0x59..=0x5C) {
            (offset & 1 != 0).then_some(self.cg_line & 0x20 == 0)
        } else {
            Some(offset & 1 != 0)
        }
    }

    fn set_access(&mut self, v: u8, ctx: &mut Ctx) {
        self.access_page = v & 1;
        ctx.set_signal(self.access_out, self.access_page as u32);
    }

    fn set_grcg(&mut self, v: u8, ctx: &mut Ctx) {
        self.grcg_mode = v;
        self.grcg_next = 0;
        ctx.set_signal(self.grcg_out, (v >> 7) as u32);
    }

    /// A CPU read of the graphic VRAM through the GRCG: `o` is the offset from
    /// A8000h (planes B R G at 0, 8000h, 10000h; I at 18000h).
    fn grcg_read(&self, o: u32, ctx: &Ctx) -> u8 {
        let mem = ctx.w.mem.region(self.gvram);
        let base = self.access_page as usize * 0x20000 + (o as usize & 0x7FFF);
        if self.grcg_mode & 0x40 != 0 {
            let plane = (o as usize >> 15) & 3;
            return if (plane as u32) < self.planes { mem[base + plane * 0x8000] } else { 0xFF };
        }
        grcg_compare(mem, base, self.grcg_mode, self.grcg_tile, self.planes as usize)
    }

    fn grcg_write(&mut self, o: u32, v: u8, ctx: &mut Ctx) {
        let (mode, tile, planes) = (self.grcg_mode, self.grcg_tile, self.planes as usize);
        let mem = ctx.mem().region_mut(self.gvram);
        let base = self.access_page as usize * 0x20000 + (o as usize & 0x7FFF);
        grcg_put(mem, base, v, mode, tile, planes);
    }

    /// The EGC has the accesses to the graphic VRAM (and takes its registers).
    fn egc_on(&self) -> bool {
        self.mode2 & EGC_MODE != 0 && self.grcg_mode & 0x80 != 0
    }

    fn egc_read(&mut self, o: u32, lane: Lane, ctx: &Ctx) -> u16 {
        let base = self.access_page as usize * 0x20000 + (o as usize & 0x7FFE);
        let v = plane_words(ctx.w.mem.region(self.gvram), base, self.planes);
        self.egc.as_mut().map_or(0xFFFF, |e| e.read(v, lane))
    }

    fn egc_write(&mut self, o: u32, data: u16, lane: Lane, ctx: &mut Ctx) {
        let base = self.access_page as usize * 0x20000 + (o as usize & 0x7FFE);
        let mem = ctx.mem().region_mut(self.gvram);
        if let Some(e) = &mut self.egc {
            let v = e.write(plane_words(mem, base, self.planes), data, lane);
            put_plane_words(mem, base, self.planes, v);
        }
    }

    /// The 256 colours are on.
    fn pegc_on(&self) -> bool {
        self.mode2 & PEGC_MODE != 0
    }

    fn set_pegc(&self, ctx: &mut Ctx) {
        let Some(p) = &self.pegc else { return };
        let on = self.pegc_on();
        let [b0, b1] = p.banks();
        let v = [if !on { 0 } else { 1 + p.planar() as u32 }, (on && p.linear()) as u32, b0 as u32, b1 as u32];
        for (s, v) in self.pegc_out.iter().zip(v) {
            ctx.set_signal(*s, v);
        }
    }

    fn pegc_reg(&self, offset: u32) -> u8 {
        self.pegc.as_ref().map_or(0xFF, |p| p.read_reg(offset - MEM_REGS))
    }

    fn pegc_read(&mut self, offset: u32, dots: usize, ctx: &Ctx) -> u32 {
        let mem = ctx.w.mem.region(self.pegc_vram);
        self.pegc.as_mut().map_or(!0, |p| p.read(mem, offset - MEM_PLANES, dots))
    }

    fn pegc_write(&mut self, offset: u32, dots: usize, v: u32, ctx: &mut Ctx) {
        let mem = ctx.mem().region_mut(self.pegc_vram);
        if let Some(p) = &mut self.pegc {
            p.write(mem, offset - MEM_PLANES, dots, v);
        }
    }

    /// The graphic GDC, and what it draws on.
    fn graph_vram<'a>(&'a mut self, ctx: &'a mut Ctx) -> (&'a mut Gdc, GVram<'a>) {
        let egc_on = self.egc_on();
        let charger = match &mut self.egc {
            Some(e) if egc_on => Charger::Egc(e),
            Some(_) if self.grcg_mode & 0x80 != 0 => Charger::Grcg { mode: self.grcg_mode, tile: self.grcg_tile },
            _ => Charger::None,
        };
        let mem = ctx.mem().region_mut(self.gvram);
        (&mut self.graph, GVram { mem, page: self.access_page as usize, planes: self.planes, charger })
    }

    /// What 9A0h reads: the flip-flop chosen.
    fn flip_flop(&self) -> u8 {
        let on = match self.ff_sel {
            0x00 => return 0xFF,
            0x01 => self.mode1 & 0x02 != 0,
            0x02 => self.mode1 & 0x10 != 0,
            0x03 => self.mode1 & 0x80 != 0,
            0x04 => self.mode2 & 1 != 0,
            0x07 => self.mode2 & EGC_MODE != 0,
            0x08 => self.mode2 & FF_UNLOCK != 0,
            0x09 => self.mode2 & 0x02 != 0,
            0x0A => self.pegc_on(),
            0x0D => self.mode2 & ONE_PAGE != 0,
            _ => false,
        };
        0xFC | (self.clock5() as u8) << 1 | on as u8
    }

    fn gdc_command(&mut self, graphic: bool, v: u8, ctx: &mut Ctx) {
        if graphic {
            let (graph, mut vram) = self.graph_vram(ctx);
            graph.command(v, &mut vram);
        } else {
            let locked = self.mode1 & MSW_WRITE == 0;
            let mem = ctx.mem().region_mut(self.tvram);
            self.text.command(v, &mut TVram { mem, locked });
        }
    }

    fn gdc_param(&mut self, graphic: bool, v: u8, ctx: &mut Ctx) {
        if graphic {
            let (graph, mut vram) = self.graph_vram(ctx);
            graph.param(v, &mut vram);
        } else {
            let locked = self.mode1 & MSW_WRITE == 0;
            let mem = ctx.mem().region_mut(self.tvram);
            self.text.param(v, &mut TVram { mem, locked });
        }
    }

    // ---------------------------------------------------------------- picture

    fn render_graphics(&self, gv: &[u8], out: &mut Layer) {
        let g = &self.graph;
        let colors = self.graphic_colors();
        let wide = self.pegc_on();
        let colors256 = if wide { self.pal256.map(|[g, r, b]| OPAQUE | u32::from_be_bytes([0, r, g, b])) } else { [0; 256] };
        // (words of a page, and where it begins)
        let (words, base) = match self.mode2 & ONE_PAGE != 0 {
            true => (0x8000, 0),
            false => (0x4000, self.disp_page as usize * (DOTS / 2)),
        };
        let page = self.disp_page as usize * 0x20000;
        let pitch = if g.pitch == 0 { 40 } else { g.display_pitch() };
        let rep = (g.zoom as u32 + 1) * if g.row_lines() == 2 { 2 } else { 1 };
        let line200 = self.mode1 & 0x10 != 0;
        let digital_mask = if self.analog() { 15 } else { 7 };
        // display areas 1 and 2 (PRAM 0-7): start word and lines (0: to the end),
        // counted on the screen: a line shown twice counts as two
        let start_area = |n: usize| -> (u32, u32) {
            let (sad, len, _) = g.area(n);
            (sad, if len == 0 { u32::MAX } else { len })
        };
        let mut area = 0;
        let (mut addr, mut left) = start_area(0);
        let mut sub = 0;
        // in a picture of more than 400 lines: where the graphic GDC's lines are
        let (mut top, mut lines) = (0, out.height);
        if self.tall() && g.active_lines() > 0 && g.lines_before() > 0 {
            top = g.lines_before() as i32 - self.text.lines_before() as i32;
            lines = g.active_lines();
        }
        for y in 0..lines as i32 {
            if left == 0 && area == 0 {
                area = 1;
                let (a, l) = start_area(1);
                addr = a;
                left = l;
                sub = 0;
            }
            let at = y + top;
            if !(0..out.height as i32).contains(&at) {
                // above or below the picture
            } else if line200 && y & 1 != 0 {
                out.pixels[at as usize * 640..][..640].fill(if wide { colors256[0] } else { OPAQUE | colors[0] });
            } else if wide {
                for (xw, row) in out.pixels[at as usize * 640..][..640].chunks_exact_mut(16).enumerate() {
                    let o = base + ((addr as usize + xw) & (words - 1)) * 16;
                    for (p, &v) in row.iter_mut().zip(&gv[o..o + 16]) {
                        *p = colors256[v as usize];
                    }
                }
            } else {
                let row = &mut out.pixels[at as usize * 640..][..640];
                for xw in 0..40usize {
                    let w = ((addr as usize + xw) & 0x3FFF) * 2;
                    for b in 0..2 {
                        let o = page + w + b;
                        let p = [gv[o], gv[o + 0x8000], gv[o + 0x10000], if self.planes == 4 { gv[o + 0x18000] } else { 0 }];
                        for bit in 0..8 {
                            let s = 7 - bit;
                            let idx = ((p[0] >> s) & 1) | ((p[1] >> s) & 1) << 1 | ((p[2] >> s) & 1) << 2 | ((p[3] >> s) & 1) << 3;
                            row[xw * 16 + b * 8 + bit] = OPAQUE | colors[idx as usize & digital_mask];
                        }
                    }
                }
            }
            sub += 1;
            if sub >= rep {
                sub = 0;
                addr = addr.wrapping_add(pitch);
            }
            left = left.saturating_sub(1);
        }
    }

    fn render_text(&self, tv: &[u8], font: &[u8], out: &mut Layer) {
        let g = &self.text;
        let rl = g.row_lines().clamp(1, 32) as usize;
        let pitch = if g.pitch == 0 { 80 } else { g.pitch } as usize;
        let wide = self.mode1 & 0x04 != 0;
        let sg = self.mode1 & 0x01 != 0;
        let blink_on = (self.frame / 16) & 1 == 0;
        let cursor_on = g.cursor_shown() && (g.cursor_steady() || (self.frame / g.blink_rate()) & 1 == 0);
        let lines = g.active_lines().clamp(1, out.height) as usize;
        let [pl, bl, cl, ssl, sur, sdr] = self.lc.map(|v| v as usize & 0x1F);
        let cols = if wide { 40 } else { 80 };
        let cw = if wide { 16 } else { 8 };
        // areas: (start, lines) in rasters
        let mut y = 0usize;
        for n in 0..4 {
            let (sad, len, _) = g.area(n);
            let len = if len == 0 { lines } else { len as usize };
            let end = (y + len).min(lines);
            for yy in y..end {
                let mut r = (yy - y) / rl;
                let raster = (yy - y) % rl;
                let mut l = raster;
                // the smooth scroll area: its lines run SSL ahead, into the next row
                if (sur + r) & 0x1F <= sdr {
                    l += ssl;
                    r += l / rl;
                    l %= rl;
                }
                // the line counter: PL at a row's first line; the character face is
                // counts 0 to CL - 1, the underline at BL
                let count = (pl + l) & 0x1F;
                let glyph_line = if count < cl.min(16) { Some(count) } else { None };
                let ul_line = count == bl;
                let cursor_line = cursor_on && (g.cursor_top() as usize..=g.cursor_bottom() as usize).contains(&raster);
                let row_addr = sad as usize + r * pitch;
                let dst = &mut out.pixels[yy * 640..(yy + 1) * 640];
                let mut cursor_next = false;
                let mut left_half = None;
                for c in 0..cols {
                    let word = (row_addr + if wide { c * 2 } else { c }) & 0xFFF;
                    let code = u16::from_le_bytes([tv[word * 2], tv[word * 2 + 1]]);
                    let attr = tv[0x2000 + word * 2];
                    // bit 7 marks a kanji's right half; ANK codes use all 8 bits
                    let kanji = code & 0xFF00 != 0;
                    let right_of = left_half.take();
                    if right_of.is_none() && kanji && full_width_rom(code) {
                        // two cells with the same right half's code are a pair as well
                        let next = (row_addr + if wide { c * 2 + 2 } else { c + 1 }) & 0xFFF;
                        if code & 0x80 == 0 || (c + 1 < cols && [tv[next * 2], tv[next * 2 + 1]] == code.to_le_bytes()) {
                            left_half = Some(code);
                        }
                    }
                    let right_mark = code & 0x80 != 0 || (kanji && user_char(code) && code & 0x8000 != 0);
                    let shown = attr & 0x01 != 0 && (attr & 0x02 == 0 || blink_on);
                    let mut bits = if !shown {
                        0
                    } else if sg && attr & 0x10 != 0 {
                        // simple graphics: 2 x 4 blocks
                        let k = (l * 4 / rl).min(3);
                        ((code as u8 >> k) & 1) * 0xF0 | ((code as u8 >> (k + 4)) & 1) * 0x0F
                    } else if let Some(gl) = glyph_line {
                        match right_of {
                            Some(k) => self.pattern(font, k, gl, true),
                            None if kanji => self.pattern(font, code & !0x80, gl, right_mark && left_half.is_none()),
                            None => self.pattern(font, code, gl, false),
                        }
                    } else {
                        0
                    };
                    // reverse covers secret and blinked-off cells too (a solid block);
                    // the vertical line and the underline are not reversed
                    if attr & 0x04 != 0 {
                        bits = !bits;
                    }
                    if !sg && attr & 0x10 != 0 {
                        bits |= 0x80;
                    }
                    let mut cursor = cursor_next;
                    cursor_next = false;
                    if cursor_line && word as u32 == (g.ead & 0xFFF) {
                        cursor = true;
                        // on a full-width character's left half it covers both halves
                        cursor_next = kanji && (!right_mark || left_half.is_some()) && !(0x09..=0x0B).contains(&(code & 0x7F));
                    }
                    if cursor {
                        bits = !bits;
                    }
                    let color = OPAQUE | digital_rgb(attr >> 5);
                    for bit in 0..8 {
                        if bits & (0x80 >> bit) != 0 {
                            if wide {
                                dst[c * 16 + bit * 2] = color;
                                dst[c * 16 + bit * 2 + 1] = color;
                            } else {
                                dst[c * 8 + bit] = color;
                            }
                        }
                    }
                    // the underline runs half a cell to the right of its cell
                    if ul_line && attr & 0x08 != 0 {
                        let x = c * cw + cw / 2;
                        for p in &mut dst[x..(x + cw).min(640)] {
                            *p = color;
                        }
                    }
                }
            }
            y = end;
            if y >= lines {
                break;
            }
        }
    }
}

/// A full-width character of the ROM (either half's code): not a
/// half-width one (rows 29h-2Bh) nor a user character.
fn full_width_rom(code: u16) -> bool {
    let c1 = (code & 0x7F) as usize;
    c1 != 0 && !(0x09..=0x0B).contains(&c1) && !user_char(code)
}

/// A user-defined character (JIS rows 76h-77h).
fn user_char(code: u16) -> bool {
    (0x56..0x56 + USER_ROWS).contains(&((code & 0x7F) as usize))
}

/// A digital colour (bit 0 blue, 1 red, 2 green).
fn digital_rgb(v: u8) -> u32 {
    (if v & 2 != 0 { 0xFF0000 } else { 0 }) | (if v & 4 != 0 { 0x00FF00 } else { 0 }) | (if v & 1 != 0 { 0x0000FF } else { 0 })
}

impl Device for Pc98Video {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.planes = if ctx.signal(self.board16) != 0 { self.max_planes } else { 3 };
        self.text.reset();
        self.graph.reset();
        self.mode1 = 0;
        self.mode2 = 0;
        if let Some(e) = &mut self.egc {
            **e = Egc::default();
        }
        if let Some(p) = &mut self.pegc {
            **p = Pegc::default();
        }
        self.pal256_index = 0;
        self.hfreq = 0;
        self.set_pegc(ctx);
        self.ff_sel = 0;
        self.lc = LC_RESET;
        self.disp_page = 0;
        self.set_access(0, ctx);
        self.set_grcg(0, ctx);
        self.grcg_tile = [0; 4];
        self.reset_palette();
        self.crtv_armed = false;
        self.vblank = false;
        ctx.set_signal(self.crtv, 0);
        ctx.set_signal(self.vsync, 0);
        self.frame_start = ctx.now();
        ctx.cancel(self.id, EV_VBLANK_END);
        ctx.schedule_in(self.id, EV_VBLANK, self.line_time * STD_LINES as Time);
    }

    fn io_regs(&self) -> u32 {
        43
    }

    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        match reg {
            0 => self.status(&self.text, ctx),
            1 => self.text.read_data(),
            2 => self.status(&self.graph, ctx),
            3 => self.graph.read_data(),
            7 => self.disp_page,
            8 => self.access_page,
            9 => {
                if self.pegc_on() {
                    self.pal256_index
                } else if self.analog() {
                    self.apal_index
                } else {
                    self.dpal[0]
                }
            }
            10..=12 => {
                let k = (reg - 10) as usize;
                if self.pegc_on() {
                    self.pal256[self.pal256_index as usize][k]
                } else if self.analog() {
                    self.apal[self.apal_index as usize & 15][k]
                } else {
                    self.dpal[k + 1]
                }
            }
            16 => {
                if let Some((r, o)) = self.setup_at(self.cg_line as usize, ctx) {
                    return ctx.w.mem.region(r)[o];
                }
                let font = ctx.w.mem.region(self.font);
                // a half-width character (rows 29h-2Bh) has nothing in the right half: Dragon
                // Slayer: The Legend of Heroes puts the two together for its figures
                let right = self.cg_line & 0x20 == 0;
                if right && (0x09..=0x0B).contains(&(self.cg_hi & 0x7F)) {
                    0
                } else {
                    self.cg_byte(font, self.cg_line as usize & 15, right)
                }
            }
            41 => self.flip_flop(),
            42 => self.hfreq,
            _ => 0xFF,
        }
    }

    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        match reg {
            0 => self.gdc_param(false, v, ctx),
            1 => self.gdc_command(false, v, ctx),
            2 => self.gdc_param(true, v, ctx),
            3 => self.gdc_command(true, v, ctx),
            4 => self.crtv_armed = true,
            5 => {
                let n = (v >> 1) & 7;
                if v & 1 != 0 {
                    self.mode1 |= 1 << n;
                } else {
                    self.mode1 &= !(1 << n);
                }
            }
            6 => {
                // the 16-colour flip-flop, the graphic GDC's clock and the EGC are wired
                let bit = match v >> 1 {
                    0x41 => 0x02,
                    0x42 => 0x04,
                    2 if self.egc.is_some() && self.mode2 & FF_UNLOCK != 0 => EGC_MODE,
                    3 if self.egc.is_some() => FF_UNLOCK,
                    0x10 if self.pegc.is_some() && self.mode2 & FF_UNLOCK != 0 => PEGC_MODE,
                    0x34 if self.pegc.is_some() && self.mode2 & FF_UNLOCK != 0 => ONE_PAGE,
                    n if n & 0x3F == 0 && self.planes == 4 => 0x01,
                    _ => 0,
                };
                self.mode2 = if v & 1 != 0 { self.mode2 | bit } else { self.mode2 & !bit };
                self.graph.fast = self.clock5();
                self.set_pegc(ctx);
            }
            7 => self.disp_page = v & 1,
            8 => self.set_access(v, ctx),
            9 => {
                if self.pegc_on() {
                    self.pal256_index = v;
                } else if self.analog() {
                    self.apal_index = v & 15;
                } else {
                    self.dpal[0] = v;
                }
            }
            10..=12 => {
                let k = (reg - 10) as usize;
                if self.pegc_on() {
                    self.pal256[self.pal256_index as usize][k] = v;
                } else if self.analog() {
                    self.apal[self.apal_index as usize & 15][k] = v & 15;
                } else {
                    self.dpal[k + 1] = v;
                }
            }
            13 => self.cg_lo = v,
            14 => self.cg_hi = v,
            15 => self.cg_line = v,
            16 => {
                if let Some((r, o)) = self.setup_at(self.cg_line as usize, ctx) {
                    ctx.mem().region_mut(r)[o] = v;
                    return;
                }
                let (line, right) = (self.cg_line as usize & 15, self.cg_line & 0x20 == 0);
                self.cg_write(line, right, v);
            }
            17 => self.set_grcg(v, ctx),
            18 => {
                self.grcg_tile[self.grcg_next as usize & 3] = v;
                self.grcg_next = (self.grcg_next + 1) & 3;
            }
            19..=24 => self.lc[reg as usize - 19] = v & 0x1F,
            25..=40 if self.egc_on() => {
                if let Some(e) = &mut self.egc {
                    e.write_reg(reg as usize - 25, v);
                }
            }
            41 => self.ff_sel = v,
            42 if self.pegc.is_some() => self.hfreq = v & 3,
            _ => {}
        }
    }

    fn mem_read(&mut self, offset: u32, ctx: &mut Ctx) -> u8 {
        if offset >= MEM_REGS {
            return self.pegc_reg(offset);
        } else if offset >= MEM_PLANES {
            return self.pegc_read(offset, 8, ctx) as u8;
        }
        if offset >= 0x10000 {
            if self.egc_on() {
                return if offset & 1 == 0 { (self.egc_read(offset, Lane::Even, ctx) >> 8) as u8 } else { self.egc_read(offset, Lane::Odd, ctx) as u8 };
            }
            return self.grcg_read(offset - 0x10000, ctx);
        }
        let Some(right) = self.window_half(offset) else { return 0xFF };
        // (the ITF does this without KAC dot access)
        if let Some((r, o)) = self.setup_at(offset as usize >> 1, ctx) {
            return ctx.w.mem.region(r)[o];
        }
        if self.mode1 & 0x20 == 0 {
            return 0xFF;
        }
        let font = ctx.w.mem.region(self.font);
        self.cg_byte(font, (offset as usize >> 1) & 15, right)
    }

    fn mem_write(&mut self, offset: u32, v: u8, ctx: &mut Ctx) {
        if offset >= MEM_REGS {
            if let Some(p) = &mut self.pegc {
                p.write_reg(offset - MEM_REGS, v);
            }
            return self.set_pegc(ctx);
        } else if offset >= MEM_PLANES {
            return self.pegc_write(offset, 8, v as u32, ctx);
        }
        if offset >= 0x10000 {
            if self.egc_on() {
                let lane = if offset & 1 == 0 { Lane::Even } else { Lane::Odd };
                return self.egc_write(offset, v as u16 * 0x0101, lane, ctx);
            }
            return self.grcg_write(offset - 0x10000, v, ctx);
        }
        if offset & 0xFF00 == 0x3F00 {
            if !is_msw(offset as usize) || self.mode1 & MSW_WRITE != 0 {
                ctx.mem().region_mut(self.tvram)[offset as usize] = v;
            }
            return;
        }
        let Some(right) = self.window_half(offset) else { return };
        if let Some((r, o)) = self.setup_at(offset as usize >> 1, ctx) {
            ctx.mem().region_mut(r)[o] = v;
        } else if self.mode1 & 0x20 != 0 {
            self.cg_write((offset as usize >> 1) & 15, right, v);
        }
    }

    fn mem_read16(&mut self, offset: u32, ctx: &mut Ctx) -> u16 {
        if (MEM_PLANES..MEM_REGS).contains(&offset) {
            return self.pegc_read(offset, 16, ctx) as u16;
        }
        if (0x10000..MEM_PLANES).contains(&offset) && self.egc_on() {
            return self.egc_read(offset, Lane::Word, ctx).swap_bytes();
        }
        let lo = self.mem_read(offset, ctx);
        u16::from_le_bytes([lo, self.mem_read(offset + 1, ctx)])
    }

    fn mem_read32(&mut self, offset: u32, ctx: &mut Ctx) -> u32 {
        if (MEM_PLANES..MEM_REGS).contains(&offset) {
            return self.pegc_read(offset, 32, ctx);
        }
        let lo = self.mem_read16(offset, ctx) as u32;
        lo | (self.mem_read16(offset + 2, ctx) as u32) << 16
    }

    fn mem_write32(&mut self, offset: u32, v: u32, ctx: &mut Ctx) {
        if (MEM_PLANES..MEM_REGS).contains(&offset) {
            return self.pegc_write(offset, 32, v, ctx);
        }
        self.mem_write16(offset, v as u16, ctx);
        self.mem_write16(offset + 2, (v >> 16) as u16, ctx);
    }

    fn mem_write16(&mut self, offset: u32, v: u16, ctx: &mut Ctx) {
        if (MEM_PLANES..MEM_REGS).contains(&offset) {
            return self.pegc_write(offset, 16, v as u32, ctx);
        }
        if (0x10000..MEM_PLANES).contains(&offset) && self.egc_on() {
            return self.egc_write(offset, v.swap_bytes(), Lane::Word, ctx);
        }
        self.mem_write(offset, v as u8, ctx);
        self.mem_write(offset + 1, (v >> 8) as u8, ctx);
    }

    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        match tag {
            EV_VBLANK => {
                self.vblank = true;
                ctx.set_signal(self.vsync, 1);
                if self.crtv_armed {
                    self.crtv_armed = false;
                    ctx.set_signal(self.crtv, 1);
                }
                let (line, rest) = self.timing();
                ctx.schedule_in(self.id, EV_VBLANK_END, line * rest as Time);
            }
            _ => {
                self.vblank = false;
                self.frame = self.frame.wrapping_add(1);
                self.frame_start = ctx.now();
                ctx.set_signal(self.vsync, 0);
                ctx.set_signal(self.crtv, 0);
                ctx.schedule_in(self.id, EV_VBLANK, self.timing().0 * self.height() as Time);
            }
        }
    }

    fn render(&mut self, ctx: &mut Ctx, out: &mut Layer) {
        out.resize(640, self.height());
        out.clear(OPAQUE);
        let mem = &ctx.w.mem;
        if self.graph.display {
            self.render_graphics(mem.region(if self.pegc_on() { self.pegc_vram } else { self.gvram }), out);
        }
        if self.text.display && self.mode1 & 0x80 != 0 {
            self.render_text(mem.region(self.tvram), mem.region(self.font), out);
        }
    }

    fn query(&self, key: &str) -> Option<i64> {
        match key {
            "vblank" => Some(self.vblank as i64),
            "analog" => Some(self.analog() as i64),
            "mode1" => Some(self.mode1 as i64),
            "text_ead" => Some(self.text.ead as i64),
            "graph_ead" => Some(self.graph.ead as i64),
            "graph_dad" => Some(self.graph.dad as i64),
            // PL, BL, CL, SSL, SUR, SDR from the low byte up
            "line_counter" => Some(self.lc.iter().rev().fold(0i64, |a, &v| a << 8 | v as i64)),
            _ => None,
        }
    }

    fn debug_state(&self) -> String {
        format!(
            "text: display={} AW={} AL={} sync={:02X?} rows of {} cursor={:05X} | graph: display={} sync={:02X?} pitch={} ead={:05X} dad={} | mode1={:02X} mode2={:02X} page disp={} access={}",
            self.text.display,
            self.text.active_words(),
            self.text.active_lines(),
            self.text.sync,
            self.text.row_lines(),
            self.text.ead,
            self.graph.display,
            self.graph.sync,
            self.graph.pitch,
            self.graph.ead,
            self.graph.dad,
            self.mode1,
            self.mode2,
            self.disp_page,
            self.access_page
        ) + &self.egc.as_ref().map(|e| format!(" | {}", e.describe())).unwrap_or_default()
            + &self.pegc.as_ref().map(|p| format!(" | 9A8h={:02X} {}", self.hfreq, p.describe())).unwrap_or_default()
    }

    fn state(&mut self, s: &mut StateIo) {
        self.text.state(s);
        self.graph.state(s);
        s.f(&mut self.mode1);
        s.f(&mut self.mode2);
        self.graph.fast = self.clock5();
        s.f(&mut self.disp_page);
        s.f(&mut self.access_page);
        s.f(&mut self.grcg_mode);
        s.f(&mut self.grcg_tile);
        s.f(&mut self.grcg_next);
        s.f(&mut self.dpal);
        s.f(&mut self.apal);
        s.f(&mut self.apal_index);
        s.f(&mut self.cg_lo);
        s.f(&mut self.cg_hi);
        s.f(&mut self.cg_line);
        s.f(&mut self.lc);
        s.block(&mut self.user);
        s.f(&mut self.crtv_armed);
        s.f(&mut self.vblank);
        s.f(&mut self.frame_start);
        s.f(&mut self.frame);
        if let Some(e) = &mut self.egc {
            e.state(s);
            s.f(&mut self.ff_sel);
        }
        if let Some(p) = &mut self.pegc {
            p.state(s);
            s.f(&mut self.pal256);
            s.f(&mut self.pal256_index);
            s.f(&mut self.hfreq);
        }
    }
}

//! X68000 display: the CRTC (VICON's timing and memory modes, text VRAM access,
//! raster copy, graphic fast clear), the video controller (palettes and how the
//! screens are laid on each other), graphic VRAM and the sprite / BG controller.
//!
//! regs (`io`): 0000h-002Fh CRTC R00-R23 (bytes, high byte first), 0080h the
//!          operation port (E80481h: bit 3 raster copy, bit 1 graphic fast clear,
//!          1 until it is done), 2000h-23FFh the palettes (graphic, then text /
//!          sprite: GGGGGRRRRRBBBBBI), 2400h-2401h VC R0, 2500h-2501h R1, 2600h-2601h R2
//! memory (`@video`): 000000h-1FFFFFh graphic VRAM (C00000h-DFFFFFh) as CRTC R20
//!          bits 10-8 lay it out; 200000h-27FFFFh text VRAM (E00000h-E7FFFFh) with
//!          R21's simultaneous access and R23's write mask (map it only while the
//!          `tx_access` output is 1: plain text VRAM is the `tvram` region);
//!          300000h-30FFFFh the sprite / BG controller (EB0000h-EBFFFFh)
//! outputs: vdisp (1 during the vertical display period: MFP GPIP4 and TAI),
//!          cirq (1 on the raster R09 names: MFP GPIP6 reads it inverted), hsync
//!          (1 during horizontal blanking: GPIP7), vsync (1 during vertical
//!          blanking: the screen draws on its rising edge), tx_access (R21 bit 8 or 9:
//!          map text VRAM to this device)
//! params:  tvram (the text VRAM region, 4 planes of 128KB)
//!
//! Timing: 31.5kHz lines when R20 bit 4 is set, else 15.98kHz; R04 + 1 lines a
//! frame, the display from raster R06 to R07. The picture is drawn whole at the
//! end of the display period, from VRAM as it then is: raster effects are not
//! shown. Raster copy (R22: source raster block in the high byte, destination in
//! the low one, 4 lines each, on the planes R21 bits 3-0 pick) happens at the
//! start of each horizontal blank while the operation port's bit 3 is set, with
//! R22 as it is then: the IOCS writes R22 and bit 3 after each blank begins and
//! clears the bit after the last block.

use emu_core::host::{Layer, OPAQUE};
use emu_core::memory::RegionId;
use emu_core::{BuildCtx, Ctx, DevId, Device, SigId, StateIo, Time, SEC};

const EV_LINE: u32 = 0;
const EV_HDISP: u32 = 1;

const GV_WORDS: usize = 512 * 512;

pub struct X68kVideo {
    id: DevId,
    tvram: RegionId,
    vdisp_out: SigId,
    cirq_out: SigId,
    hsync_out: SigId,
    vsync_out: SigId,
    tx_access_out: SigId,
    crtc: [u16; 24],
    op: u8,
    /// fast clear asked for: done at the start of the next vertical blank
    clear_pending: bool,
    pal: Vec<u8>,
    vc: [u16; 3],
    gv: Vec<u16>,
    sp: Vec<u8>,
    line: u32,
    vdisp: bool,
    frame: u64,
}

fn rgb(w: u16) -> u32 {
    let i = (w & 1) as u32;
    let c = |v: u32| {
        let v6 = (v << 1) | i;
        (v6 << 2) | (v6 >> 4)
    };
    let g = c((w >> 11) as u32 & 31);
    let r = c((w >> 6) as u32 & 31);
    let b = c((w >> 1) as u32 & 31);
    OPAQUE | (r << 16) | (g << 8) | b
}

/// The bits of a byte in the lowest bit of eight nibbles.
const SPREAD: [u32; 256] = {
    let mut t = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut b = 0;
        while b < 8 {
            t[i] |= ((i as u32 >> b) & 1) << (b * 4);
            b += 1;
        }
        i += 1;
    }
    t
};

impl X68kVideo {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(X68kVideo {
            id: bc.id,
            tvram: bc.region("tvram")?,
            vdisp_out: bc.output("vdisp"),
            cirq_out: bc.output("cirq"),
            hsync_out: bc.output("hsync"),
            vsync_out: bc.output("vsync"),
            tx_access_out: bc.output("tx_access"),
            crtc: [0; 24],
            op: 0,
            clear_pending: false,
            pal: vec![0; 0x400],
            vc: [0; 3],
            gv: vec![0; GV_WORDS],
            sp: vec![0; 0x10000],
            line: 0,
            vdisp: false,
            frame: 0,
        })
    }

    fn hf(&self) -> bool {
        self.crtc[20] & 0x10 != 0
    }

    fn line_time(&self) -> Time {
        if self.hf() { SEC / 31_500 } else { SEC / 15_980 }
    }

    fn total_lines(&self) -> u32 {
        let t = self.crtc[4] as u32 + 1;
        if (64..=1100).contains(&t) {
            t
        } else if self.hf() {
            568
        } else {
            260
        }
    }

    fn word(&self, a: usize) -> u16 {
        (self.sp[a] as u16) << 8 | self.sp[a + 1] as u16
    }

    fn pal_word(&self, i: usize) -> u16 {
        (self.pal[i * 2] as u16) << 8 | self.pal[i * 2 + 1] as u16
    }

    // ---------------------------------------------------------------- graphic VRAM

    /// (word index, shift, width mask) of a graphic VRAM byte address, None for a
    /// byte the mode does not hold
    fn gv_cell(&self, off: u32) -> Option<(usize, u32, u16)> {
        let mode = (self.crtc[20] >> 8) & 7;
        let w = (off >> 1) as usize;
        if mode & 4 != 0 {
            // 1024 x 1024, 16 colours: four 512 x 512 quarters in the four nibbles
            if off & 1 == 0 {
                return None;
            }
            let (x, y) = (w & 1023, (w >> 10) & 1023);
            let q = ((y >> 9) << 1 | (x >> 9)) as u32;
            return Some(((y & 511) * 512 + (x & 511), q * 4, 0xF));
        }
        match mode & 3 {
            0 => {
                if off & 1 == 0 {
                    return None;
                }
                Some((w & (GV_WORDS - 1), (off >> 19) * 4, 0xF))
            }
            1 => {
                if off & 1 == 0 || off >= 0x100000 {
                    return None;
                }
                Some((w & (GV_WORDS - 1), (off >> 19) * 8, 0xFF))
            }
            _ => {
                if off >= 0x80000 {
                    return None;
                }
                Some((w, if off & 1 == 0 { 8 } else { 0 }, 0xFF))
            }
        }
    }

    fn gv_read(&self, off: u32) -> u8 {
        match self.gv_cell(off) {
            Some((i, sh, m)) => ((self.gv[i] >> sh) & m) as u8,
            None => 0,
        }
    }

    fn gv_write(&mut self, off: u32, v: u8) {
        if let Some((i, sh, m)) = self.gv_cell(off) {
            self.gv[i] = (self.gv[i] & !(m << sh)) | ((v as u16 & m) << sh);
        }
    }

    fn fast_clear(&mut self) {
        // the pages R21 bits 3-0 pick (in 16-colour terms: one nibble each)
        let mut keep = 0u16;
        for p in 0..4 {
            if self.crtc[21] & (1 << p) == 0 {
                keep |= 0xF << (p * 4);
            }
        }
        for w in self.gv.iter_mut() {
            *w &= keep;
        }
    }

    // ---------------------------------------------------------------- text VRAM

    fn tx_write(&mut self, off: u32, v: u8, ctx: &mut Ctx) {
        let r21 = self.crtc[21];
        let mask = if r21 & 0x200 != 0 {
            let m = self.crtc[23];
            if off & 1 == 0 { (m >> 8) as u8 } else { m as u8 }
        } else {
            0
        };
        let tv = ctx.w.mem.region_mut(self.tvram);
        let a = (off & 0x1FFFF) as usize;
        let planes: u8 = if r21 & 0x100 != 0 { ((r21 >> 4) & 15) as u8 } else { 1 << (off >> 17) };
        for p in 0..4 {
            if planes & (1 << p) != 0 {
                let i = p * 0x20000 + a;
                tv[i] = (tv[i] & mask) | (v & !mask);
            }
        }
    }

    fn raster_copy(&mut self, ctx: &mut Ctx) {
        let src = (self.crtc[22] >> 8) as usize * 512;
        let dst = (self.crtc[22] & 0xFF) as usize * 512;
        let planes = self.crtc[21] & 15;
        let tv = ctx.w.mem.region_mut(self.tvram);
        for p in 0..4 {
            if planes & (1 << p) != 0 {
                let b = p * 0x20000;
                tv.copy_within(b + src..b + src + 512, b + dst);
            }
        }
    }

    fn update_access(&self, ctx: &mut Ctx) {
        ctx.set_signal(self.tx_access_out, (self.crtc[21] & 0x300 != 0) as u32);
    }

    fn crtc_write(&mut self, reg: usize, v: u8, ctx: &mut Ctx) {
        let r = reg / 2;
        if r >= 24 {
            return;
        }
        let old = self.crtc[r];
        self.crtc[r] = if reg & 1 == 0 { (old & 0xFF) | (v as u16) << 8 } else { (old & 0xFF00) | v as u16 };
        match r {
            21 => self.update_access(ctx),
            _ => {}
        }
    }

    // ---------------------------------------------------------------- timing

    fn start_frame_events(&mut self, ctx: &mut Ctx) {
        ctx.cancel(self.id, EV_LINE);
        ctx.cancel(self.id, EV_HDISP);
        self.line = 0;
        ctx.schedule_in(self.id, EV_LINE, self.line_time());
    }

    fn set_line_signals(&mut self, ctx: &mut Ctx) {
        let (start, end) = (self.crtc[6] as u32, self.crtc[7] as u32);
        let (start, end) = if start < end && end <= self.total_lines() {
            (start, end)
        } else if self.hf() {
            (40, 552)
        } else {
            (16, 256)
        };
        let vd = self.line >= start && self.line < end;
        if vd != self.vdisp {
            self.vdisp = vd;
            ctx.set_signal(self.vdisp_out, vd as u32);
            ctx.set_signal(self.vsync_out, !vd as u32);
            if !vd {
                self.frame += 1;
                if self.clear_pending {
                    self.clear_pending = false;
                    self.fast_clear();
                    self.op &= !0x02;
                }
            }
        }
        ctx.set_signal(self.cirq_out, (self.line == self.crtc[9] as u32) as u32);
    }

    // ---------------------------------------------------------------- picture

    fn size(&self) -> (u32, u32) {
        let w = (self.crtc[3] as i32 - self.crtc[2] as i32) * 8;
        let lines = self.crtc[7] as i32 - self.crtc[6] as i32;
        let vd = (self.crtc[20] >> 2) & 3;
        let h = if self.hf() && vd == 0 {
            lines / 2
        } else if !self.hf() && vd != 0 {
            lines * 2
        } else {
            lines
        };
        if (64..=1024).contains(&w) && (64..=1024).contains(&h) {
            (w as u32, h as u32)
        } else {
            (768, 512)
        }
    }

    fn text_layer(&self, tv: &[u8], pal: &[u32], w: usize, out: &mut [u32]) {
        let sx = self.crtc[10] as usize & 1023;
        let sy = self.crtc[11] as usize & 1023;
        for (y, line) in out.chunks_exact_mut(w).enumerate() {
            let row = ((y + sy) & 1023) * 128;
            // a byte of the four planes at a time: 8 dots, of which the first may start left
            // of the picture
            let mut x = -((sx & 7) as i32);
            let mut col = sx >> 3;
            while x < w as i32 {
                let a = row + (col & 127);
                let b: [u8; 4] = std::array::from_fn(|p| tv[p * 0x20000 + a]);
                if u32::from_ne_bytes(b) != 0 {
                    let mut dots = (0..4).fold(0, |d, p| d | SPREAD[b[p] as usize] << p);
                    for i in x..x + 8 {
                        let c = (dots >> 28) as usize;
                        dots <<= 4;
                        if c != 0 && (0..w as i32).contains(&i) {
                            line[i as usize] = pal[c];
                        }
                    }
                }
                x += 8;
                col += 1;
            }
        }
    }

    /// One graphic page over the picture: the dots of `get` that are not `None`.
    #[inline(always)]
    fn graphic_page(&self, scroll: usize, w: usize, out: &mut [u32], get: impl Fn(u16) -> Option<u32>) {
        let (sx, sy) = (self.crtc[12 + scroll * 2] as usize, self.crtc[13 + scroll * 2] as usize);
        for (y, line) in out.chunks_exact_mut(w).enumerate() {
            let row = &self.gv[((y + sy) & 511) * 512..][..512];
            // the pieces of the line up to where the page begins again
            let mut from = sx & 511;
            let mut line = line;
            while !line.is_empty() {
                let (part, rest) = line.split_at_mut(line.len().min(512 - from));
                for (d, v) in part.iter_mut().zip(&row[from..]) {
                    if let Some(c) = get(*v) {
                        *d = c;
                    }
                }
                line = rest;
                from = 0;
            }
        }
    }

    fn graphic_layer(&self, pal: &[u32], w: usize, out: &mut [u32]) {
        let r0 = self.vc[0];
        let on = self.vc[2] & 15;
        if on == 0 {
            return;
        }
        if r0 & 4 != 0 {
            // 1024 x 1024, 16 colours
            let (sx, sy) = (self.crtc[12] as usize, self.crtc[13] as usize);
            for (y, line) in out.chunks_exact_mut(w).enumerate() {
                let gy = (y + sy) & 1023;
                let row = &self.gv[(gy & 511) * 512..][..512];
                for (x, d) in line.iter_mut().enumerate() {
                    let gx = (x + sx) & 1023;
                    let q = (gy >> 9) << 1 | (gx >> 9);
                    let c = (row[gx & 511] >> (q * 4)) & 15;
                    if c != 0 {
                        *d = pal[c as usize];
                    }
                }
            }
            return;
        }
        // several pages: R1 bits 7-0 are each one's priority, two bits each; the one behind first
        match r0 & 3 {
            0 => {
                let mut order: Vec<usize> = (0..4).filter(|p| on & (1 << p) != 0).collect();
                order.sort_by_key(|&p| (self.vc[1] >> (p * 2)) & 3);
                for &p in order.iter().rev() {
                    self.graphic_page(p, w, out, |v| {
                        let c = (v >> (p * 4)) & 15;
                        (c != 0).then(|| pal[c as usize])
                    });
                }
            }
            1 => {
                let mut order: Vec<usize> = (0..2).filter(|p| on & (3 << (p * 2)) != 0).collect();
                order.sort_by_key(|&p| (self.vc[1] >> (p * 4)) & 3);
                for &p in order.iter().rev() {
                    self.graphic_page(p * 2, w, out, |v| {
                        let c = (v >> (p * 8)) & 0xFF;
                        (c != 0).then(|| pal[c as usize])
                    });
                }
            }
            _ => self.graphic_page(0, w, out, |v| (v != 0).then(|| rgb(v))),
        }
    }

    /// One 8 x 8 cell of a pattern into the layer: `pat` is the cell's 32 bytes.
    #[allow(clippy::too_many_arguments)]
    fn put_cell(&self, pal: &[u32], pat: usize, px: i32, py: i32, hflip: bool, vflip: bool, block: usize, w: i32, h: i32, out: &mut [u32]) {
        for r in 0..8 {
            let y = py + if vflip { 7 - r } else { r };
            if y < 0 || y >= h {
                continue;
            }
            for c in 0..8 {
                let x = px + if hflip { 7 - c } else { c };
                if x < 0 || x >= w {
                    continue;
                }
                let b = self.sp[pat + (r * 4 + c / 2) as usize];
                let v = if c & 1 == 0 { b >> 4 } else { b & 15 };
                if v != 0 {
                    out[(y * w + x) as usize] = pal[block * 16 + v as usize];
                }
            }
        }
    }

    /// A 16 x 16 pattern (four 8 x 8 cells: top left, bottom left, top right,
    /// bottom right).
    #[allow(clippy::too_many_arguments)]
    fn put_pattern16(&self, pal: &[u32], n: usize, px: i32, py: i32, hflip: bool, vflip: bool, block: usize, w: i32, h: i32, out: &mut [u32]) {
        let base = 0x8000 + n * 128;
        for k in 0..4 {
            let (cx, cy) = ((k / 2) as i32 * 8, (k % 2) as i32 * 8);
            let x = px + if hflip { 8 - cx } else { cx };
            let y = py + if vflip { 8 - cy } else { cy };
            self.put_cell(pal, base + k * 32, x, y, hflip, vflip, block, w, h, out);
        }
    }

    fn bg_layer(&self, pal: &[u32], which: usize, w: i32, h: i32, out: &mut [u32]) {
        let ctl = self.word(0x808);
        let (on, page) = if which == 0 { (ctl & 1 != 0, (ctl >> 1) & 3) } else { (ctl & 8 != 0, (ctl >> 4) & 3) };
        if !on {
            return;
        }
        let big = self.word(0x810) & 3 != 0;
        if big && which == 1 {
            return;
        }
        let text = 0xC000 + (page as usize & 1) * 0x2000;
        let sx = self.word(0x800 + which * 4) as i32 & 1023;
        let sy = self.word(0x802 + which * 4) as i32 & 1023;
        let cell = if big { 16 } else { 8 };
        let span = 64 * cell;
        for ty in 0..64 {
            for tx in 0..64 {
                let e = self.word(text + (ty * 64 + tx) * 2);
                let n = (e & 0xFF) as usize;
                let block = ((e >> 8) & 15) as usize;
                let (vflip, hflip) = (e & 0x8000 != 0, e & 0x4000 != 0);
                let mut x = (tx as i32 * cell - sx).rem_euclid(span);
                let mut y = (ty as i32 * cell - sy).rem_euclid(span);
                if x > w {
                    x -= span;
                }
                if y > h {
                    y -= span;
                }
                if x <= -cell || y <= -cell || x >= w || y >= h {
                    continue;
                }
                if big {
                    self.put_pattern16(pal, n, x, y, hflip, vflip, block, w, h, out);
                } else {
                    self.put_cell(pal, 0x8000 + n * 32, x, y, hflip, vflip, block, w, h, out);
                }
            }
        }
    }

    fn sprites(&self, pal: &[u32], prw: u16, w: i32, h: i32, out: &mut [u32]) {
        // the lower numbers in front: draw from 127 down
        for n in (0..128).rev() {
            let a = n * 8;
            if self.word(a + 6) & 3 != prw {
                continue;
            }
            let x = (self.word(a) & 1023) as i32 - 16;
            let y = (self.word(a + 2) & 1023) as i32 - 16;
            let e = self.word(a + 4);
            self.put_pattern16(pal, (e & 0xFF) as usize, x, y, e & 0x4000 != 0, e & 0x8000 != 0, ((e >> 8) & 15) as usize, w, h, out);
        }
    }

    fn sprite_layer(&self, pal: &[u32], w: u32, h: u32, out: &mut [u32]) {
        if self.vc[2] & 0x40 == 0 || self.word(0x808) & 0x200 == 0 {
            return;
        }
        let (w, h) = (w as i32, h as i32);
        self.sprites(pal, 1, w, h, out);
        self.bg_layer(pal, 1, w, h, out);
        self.sprites(pal, 2, w, h, out);
        self.bg_layer(pal, 0, w, h, out);
        self.sprites(pal, 3, w, h, out);
    }
}

impl Device for X68kVideo {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.crtc = [0; 24];
        self.op = 0;
        self.clear_pending = false;
        self.vc = [0; 3];
        self.vdisp = false;
        ctx.set_signal(self.vdisp_out, 0);
        ctx.set_signal(self.vsync_out, 1);
        ctx.set_signal(self.cirq_out, 0);
        ctx.set_signal(self.hsync_out, 0);
        self.update_access(ctx);
        self.start_frame_events(ctx);
    }

    fn io_regs(&self) -> u32 {
        0x2700
    }

    fn io_read(&mut self, reg: u32, _ctx: &mut Ctx) -> u8 {
        let r = reg as usize;
        match r {
            0..=0x2F => {
                let v = self.crtc[r / 2];
                if r & 1 == 0 { (v >> 8) as u8 } else { v as u8 }
            }
            0x80 => self.op,
            0x2000..=0x23FF => self.pal[r - 0x2000],
            0x2400..=0x26FF => {
                let v = self.vc[(r - 0x2400) >> 8];
                if r & 1 == 0 { (v >> 8) as u8 } else { v as u8 }
            }
            _ => 0xFF,
        }
    }

    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        let r = reg as usize;
        match r {
            0..=0x2F => self.crtc_write(r, v, ctx),
            0x80 => {
                let old = self.op;
                self.op = v & 0x0B;
                if v & 0x02 != 0 && old & 0x02 == 0 {
                    self.clear_pending = true;
                }
                if self.clear_pending {
                    self.op |= 0x02;
                }
            }
            0x2000..=0x23FF => self.pal[r - 0x2000] = v,
            0x2400..=0x26FF => {
                let i = (r - 0x2400) >> 8;
                let old = self.vc[i];
                self.vc[i] = if r & 1 == 0 { (old & 0xFF) | (v as u16) << 8 } else { (old & 0xFF00) | v as u16 };
            }
            _ => {}
        }
    }

    fn mem_read(&mut self, offset: u32, ctx: &mut Ctx) -> u8 {
        match offset {
            0..=0x1FFFFF => self.gv_read(offset),
            0x200000..=0x27FFFF => ctx.w.mem.region(self.tvram)[(offset - 0x200000) as usize],
            0x300000..=0x30FFFF => self.sp[(offset - 0x300000) as usize],
            _ => 0xFF,
        }
    }

    fn mem_write(&mut self, offset: u32, v: u8, ctx: &mut Ctx) {
        match offset {
            0..=0x1FFFFF => self.gv_write(offset, v),
            0x200000..=0x27FFFF => self.tx_write(offset - 0x200000, v, ctx),
            0x300000..=0x30FFFF => self.sp[(offset - 0x300000) as usize] = v,
            _ => {}
        }
    }

    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        let lt = self.line_time();
        match tag {
            EV_LINE => {
                self.line += 1;
                if self.line >= self.total_lines() {
                    self.line = 0;
                }
                self.set_line_signals(ctx);
                // a horizontal blank: raster copy while the operation port asks
                if self.op & 0x08 != 0 {
                    self.raster_copy(ctx);
                }
                ctx.set_signal(self.hsync_out, 1);
                ctx.schedule_in(self.id, EV_HDISP, lt / 8);
                ctx.schedule_in(self.id, EV_LINE, lt);
            }
            _ => ctx.set_signal(self.hsync_out, 0),
        }
    }

    fn render(&mut self, ctx: &mut Ctx, out: &mut Layer) {
        let (w, h) = self.size();
        out.resize(w, h);
        let w = w as usize;
        let pal: Vec<u32> = (0..0x200).map(|i| rgb(self.pal_word(i))).collect();
        let (graphic, text) = pal.split_at(0x100);
        // the backdrop: text palette 0
        out.pixels.fill(text[0]);
        let mut layers = [((self.vc[1] >> 12) & 3, 0), ((self.vc[1] >> 10) & 3, 1), ((self.vc[1] >> 8) & 3, 2)];
        // back to front, each over what is there
        layers.sort_by_key(|&(p, k)| std::cmp::Reverse((p, k)));
        for (_, k) in layers {
            match k {
                0 => self.sprite_layer(text, w as u32, h, &mut out.pixels),
                1 => {
                    if self.vc[2] & 0x20 != 0 {
                        self.text_layer(ctx.w.mem.region(self.tvram), text, w, &mut out.pixels)
                    }
                }
                _ => self.graphic_layer(graphic, w, &mut out.pixels),
            }
        }
    }

    fn query(&self, key: &str) -> Option<i64> {
        if let Some(n) = key.strip_prefix("r").and_then(|s| s.parse::<usize>().ok()) {
            return self.crtc.get(n).map(|v| *v as i64);
        }
        match key {
            "line" => Some(self.line as i64),
            "vdisp" => Some(self.vdisp as i64),
            "frame" => Some(self.frame as i64),
            "vc0" => Some(self.vc[0] as i64),
            "vc1" => Some(self.vc[1] as i64),
            "vc2" => Some(self.vc[2] as i64),
            _ => None,
        }
    }

    fn debug_state(&self) -> String {
        format!("CRTC={:04X?} op={:02X} VC={:04X?} line={} size={:?}", self.crtc, self.op, self.vc, self.line, self.size())
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.crtc);
        s.f(&mut self.op);
        s.f(&mut self.clear_pending);
        s.f(&mut self.pal);
        s.f(&mut self.vc);
        s.f(&mut self.gv);
        s.f(&mut self.sp);
        s.f(&mut self.line);
        s.f(&mut self.vdisp);
        s.f(&mut self.frame);
    }
}

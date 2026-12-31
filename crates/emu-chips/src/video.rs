//! Generic display building blocks.
//!
//! A machine's picture is assembled in the definition file:
//!
//! * layer devices draw into their own bitmap at their native resolution
//!   (`char_display`, `bitplane`, `upd3301_text`, ...)
//! * a `screen` composites the enabled layers back to front (scaling each to its
//!   destination rectangle, alpha 0 = transparent) into the machine's virtual frame
//! * the host frontend then presents that frame (stretching, filtering, aspect)
//!
//! Colours come from `palette` devices whose entries are signals or expressions, so
//! palette registers are just latches in the definition.

use emu_core::host::{Layer, OPAQUE};
use emu_core::memory::{RegionId, SpaceId};
use emu_core::{BuildCtx, Ctx, DevId, Device, SigId, StateIo, Time, SEC};

/// Read every colour of a palette device (0x00RRGGBB).
pub fn fetch_palette(ctx: &Ctx, dev: DevId) -> Vec<u32> {
    let n = ctx.query(dev, "count").unwrap_or(0).max(0) as usize;
    (0..n).map(|i| ctx.query(dev, &i.to_string()).unwrap_or(0) as u32).collect()
}

fn vars(list: &[i64]) -> emu_core::expr::Vars {
    let mut v = emu_core::expr::NO_VARS;
    v[..list.len()].copy_from_slice(list);
    v
}

// ====================================================================== palette

/// entries: list of colours/signals/expressions (one per index)
/// color:   expression of `v` (the entry value) giving 0xRRGGBB (default: `v`)
pub struct Palette {
    entries: Vec<SigId>,
    color: u32,
    rgb: Vec<u32>,
}

impl Palette {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let list = bc.table.get("entries").and_then(|v| v.as_array()).cloned().ok_or_else(|| format!("palette '{}': needs 'entries'", bc.name))?;
        let mut entries = vec![];
        for (i, v) in list.iter().enumerate() {
            let s = bc.signal_expr(&format!("e{}", i), v);
            bc.listen(s, i as u32);
            entries.push(s);
        }
        let color = bc.expr_param("color", "v", &["v"]);
        let n = entries.len();
        Ok(Palette { entries, color, rgb: vec![0; n] })
    }
    fn update(&mut self, i: usize, ctx: &Ctx) {
        let v = ctx.signal(self.entries[i]) as i64;
        self.rgb[i] = ctx.eval(self.color, &vars(&[v])) as u32 & 0xFF_FFFF;
    }
}

impl Device for Palette {
    fn reset(&mut self, ctx: &mut Ctx) {
        for i in 0..self.entries.len() {
            self.update(i, ctx);
        }
    }
    fn on_signal(&mut self, input: u32, _value: u32, ctx: &mut Ctx) {
        self.update(input as usize, ctx);
    }
    fn query(&self, key: &str) -> Option<i64> {
        if key == "count" {
            return Some(self.rgb.len() as i64);
        }
        key.parse::<usize>().ok().and_then(|i| self.rgb.get(i)).map(|v| *v as i64)
    }

    /// The colours worked out from the entries' signals: loading a snapshot sets
    /// the signals back without telling the palette, so it keeps its colours here
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.rgb);
    }
}

// ====================================================================== screen

struct LayerSlot {
    dev: DevId,
    enable: SigId,
    rect: [u32; 4],
    buf: Layer,
}

/// The machine's virtual display: composites layers into the host frame.
///
/// params:  width, height, aspect (display aspect ratio), fps (when no vsync input),
///          background (0xRRGGBB), layers = [{ device, enable?, x?, y?, w?, h? }, ...]
/// inputs:  background (0xRRGGBB, overrides the parameter: the PC-8801's backdrop
///          follows port 52h), blank, vsync
/// inputs:  vsync (render on rising edge), blank (non-zero = black picture)
pub struct Screen {
    id: DevId,
    frame: u32,
    width: u32,
    height: u32,
    layers: Vec<LayerSlot>,
    /// the layer whose bitmap's size the screen takes (`size_of`)
    size_of: Option<usize>,
    blank: Option<SigId>,
    background: SigId,
    period: Option<Time>,
    px: Vec<u32>,
}

const EV_RENDER: u32 = 0;
const EV_TICK: u32 = 1;

impl Screen {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let width = bc.int("width", 640) as u32;
        let height = bc.int("height", 400) as u32;
        let aspect = bc.float("aspect", 4.0 / 3.0) as f32;
        let frame = bc.add_screen(width, height, aspect);
        let list = bc.table.get("layers").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        let mut layers = vec![];
        for (i, l) in list.iter().enumerate() {
            let t = l.as_table().ok_or_else(|| format!("screen '{}': layers must be tables", bc.name))?;
            let dname = t.get("device").and_then(|v| v.as_str()).ok_or_else(|| format!("screen '{}': layer needs 'device'", bc.name))?;
            let dev = bc.device_named(dname)?;
            let enable = match t.get("enable") {
                Some(v) => bc.signal_expr(&format!("layer{}", i), v),
                None => bc.signal_expr(&format!("layer{}", i), &toml::Value::Integer(1)),
            };
            let g = |k: &str, d: u32| t.get(k).and_then(|v| v.as_integer()).map(|v| v as u32).unwrap_or(d);
            layers.push(LayerSlot { dev, enable, rect: [g("x", 0), g("y", 0), g("w", width), g("h", height)], buf: Layer::default() });
        }
        let size_of = match bc.table.get("size_of").and_then(|v| v.as_str()).map(str::to_string) {
            Some(n) => {
                let dev = bc.device_named(&n)?;
                Some(layers.iter().position(|l| l.dev == dev).ok_or_else(|| format!("screen '{}': size_of names no layer", bc.name))?)
            }
            None => None,
        };
        let blank = bc.table.get("blank").cloned().map(|v| bc.signal_expr("blank", &v));
        let vsync = bc.has_input("vsync");
        if vsync {
            bc.input_listen("vsync", 0, 0);
        }
        let fps = bc.float("fps", 60.0);
        Ok(Screen {
            id: bc.id,
            frame,
            width,
            height,
            layers,
            size_of,
            blank,
            background: bc.input("background", bc.int("background", 0) as u32 & 0xFF_FFFF),
            period: if vsync { None } else { Some((SEC as f64 / fps) as Time) },
            px: vec![0; (width * height) as usize],
        })
    }

    fn compose(&mut self, ctx: &mut Ctx) {
        if let Some(l) = self.size_of.map(|i| &mut self.layers[i]) {
            if ctx.render_device(l.dev, &mut l.buf) && l.buf.width > 0 && l.buf.height > 0 {
                (self.width, self.height) = (l.buf.width, l.buf.height);
                l.rect = [0, 0, self.width, self.height];
                self.px.resize((self.width * self.height) as usize, 0);
            }
        }
        let (sw, sh) = (self.width as usize, self.height as usize);
        let background = ctx.signal(self.background) & 0xFF_FFFF;
        self.px.iter_mut().for_each(|p| *p = background);
        let blank = self.blank.is_some_and(|b| ctx.signal(b) != 0);
        if !blank {
            for (i, l) in self.layers.iter_mut().enumerate() {
                if ctx.signal(l.enable) == 0 {
                    continue;
                }
                if (self.size_of != Some(i) && !ctx.render_device(l.dev, &mut l.buf)) || l.buf.width == 0 || l.buf.height == 0 {
                    continue;
                }
                let [x0, y0, w, h] = l.rect.map(|v| v as usize);
                let (lw, lh) = (l.buf.width as usize, l.buf.height as usize);
                let w = w.min(sw.saturating_sub(x0));
                let xmap: Vec<usize> = (0..w).map(|dx| dx * lw / w.max(1)).collect();
                for dy in 0..h {
                    let y = y0 + dy;
                    if y >= sh {
                        break;
                    }
                    let sy = dy * lh / h;
                    let dst_row = y * sw + x0;
                    let src = &l.buf.pixels[sy * lw..(sy + 1) * lw];
                    let dst = &mut self.px[dst_row..dst_row + w];
                    let put = |d: &mut u32, p: u32| *d = if p >> 24 != 0 { p & 0xFF_FFFF } else { *d };
                    if w == lw {
                        dst.iter_mut().zip(src).for_each(|(d, p)| put(d, *p));
                    } else {
                        dst.iter_mut().zip(&xmap).for_each(|(d, sx)| put(d, src[*sx]));
                    }
                }
            }
        }
        let f = ctx.screen(self.frame);
        f.resize(self.width, self.height);
        f.pixels.copy_from_slice(&self.px);
        f.seq += 1;
    }
}

impl Device for Screen {
    fn reset(&mut self, ctx: &mut Ctx) {
        if let Some(p) = self.period {
            ctx.schedule_in(self.id, EV_TICK, p);
        }
    }
    fn on_signal(&mut self, _input: u32, value: u32, ctx: &mut Ctx) {
        // the vsync source is usually mid-callback; render once the call chain unwinds
        if value != 0 {
            let now = ctx.now();
            ctx.schedule(self.id, EV_RENDER, now);
        }
    }
    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        self.compose(ctx);
        if tag == EV_TICK {
            if let Some(p) = self.period {
                ctx.schedule_in(self.id, EV_TICK, p);
            }
        }
    }
}

// ====================================================================== video_timing

/// Frame timing generator. inputs: line_hz, lines, vblank_lines (expressions allowed)
/// params:  hblank (fraction of a line that is horizontal blanking; 0 = no hblank output)
/// outputs: vblank (1 during vertical blanking), vblank_n (inverted), hblank
pub struct VideoTiming {
    id: DevId,
    line_hz: SigId,
    lines: SigId,
    vblank_lines: SigId,
    vblank: SigId,
    vblank_n: SigId,
    hblank: SigId,
    hblank_frac: f64,
    /// `inputs.hblank_permille`: the blanking part of a line from a signal
    hblank_in: Option<SigId>,
    in_vblank: bool,
    in_hblank: bool,
}

impl VideoTiming {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(VideoTiming {
            id: bc.id,
            line_hz: bc.input("line_hz", 15734),
            lines: bc.input("lines", 262),
            vblank_lines: bc.input("vblank_lines", 62),
            vblank: bc.output("vblank"),
            vblank_n: bc.output("vblank_n"),
            hblank: bc.output("hblank"),
            hblank_frac: bc.float("hblank", 0.0).clamp(0.0, 0.9),
            hblank_in: if bc.has_input("hblank_permille") { Some(bc.input("hblank_permille", 0)) } else { None },
            in_vblank: false,
            in_hblank: false,
        })
    }
    fn frac(&self, ctx: &Ctx) -> f64 {
        match self.hblank_in {
            Some(s) => (ctx.signal(s) as f64 / 1000.0).clamp(0.0, 0.9),
            None => self.hblank_frac,
        }
    }
    fn next_h(&self, ctx: &mut Ctx) {
        let lt = SEC / ctx.signal(self.line_hz).max(100) as u64;
        let hb = (lt as f64 * self.frac(ctx)) as u64;
        ctx.schedule_in(self.id, 1, if self.in_hblank { hb.max(1) } else { (lt - hb).max(1) });
    }
    fn next(&self, ctx: &mut Ctx) {
        let lt = SEC / ctx.signal(self.line_hz).max(100) as u64;
        let total = ctx.signal(self.lines).max(2) as u64;
        let vb = (ctx.signal(self.vblank_lines) as u64).clamp(1, total - 1);
        let d = if self.in_vblank { lt * vb } else { lt * (total - vb) };
        ctx.schedule_in(self.id, 0, d);
    }
}

impl Device for VideoTiming {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.in_vblank = false;
        ctx.set_signal(self.vblank, 0);
        ctx.set_signal(self.vblank_n, 1);
        self.next(ctx);
        if self.hblank_frac > 0.0 || self.hblank_in.is_some() {
            self.in_hblank = false;
            ctx.set_signal(self.hblank, 0);
            self.next_h(ctx);
        }
    }
    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        if tag == 1 {
            self.in_hblank = !self.in_hblank;
            ctx.set_signal(self.hblank, self.in_hblank as u32);
            self.next_h(ctx);
            return;
        }
        self.in_vblank = !self.in_vblank;
        ctx.set_signal(self.vblank, self.in_vblank as u32);
        ctx.set_signal(self.vblank_n, !self.in_vblank as u32);
        self.next(ctx);
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.in_vblank);
        s.f(&mut self.in_hblank);
    }
}

// ====================================================================== blank_wait

/// Memory that the CPU may only touch while the display is blanked (MZ-700 VRAM):
/// an access during the display part of a line holds the CPU (WAIT) until the next
/// horizontal blanking starts. Name it in the memory's map rule: `hold = "<name>"`.
///
/// params:  clock (the CPU's clock domain), cpu
/// inputs:  hblank (1 while blanking; listened to for its start), line_hz
pub struct BlankWait {
    clock: emu_core::ClockId,
    cpu: DevId,
    hblank: SigId,
    line_hz: SigId,
    /// when the last horizontal blanking began
    blank_start: Time,
}

impl BlankWait {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(BlankWait {
            clock: bc.clock()?,
            cpu: bc.device("cpu")?.ok_or("blank_wait: 'cpu' is required")?,
            hblank: bc.input_listen("hblank", 0, 0),
            line_hz: bc.input("line_hz", 15734),
            blank_start: 0,
        })
    }

    fn hold(&self, ctx: &mut Ctx) {
        if ctx.signal(self.hblank) != 0 {
            return;
        }
        let line = SEC / ctx.signal(self.line_hz).max(100) as u64;
        let now = ctx.now();
        let mut next = self.blank_start + line;
        if next <= now {
            next += (now - next) / line * line + line;
        }
        let cycles = ctx.clock_freq(self.clock).time_to_cycles_ceil(next - now);
        ctx.stall_cpu(self.cpu, cycles);
    }
}

impl Device for BlankWait {
    fn on_signal(&mut self, _input: u32, value: u32, ctx: &mut Ctx) {
        if value != 0 {
            self.blank_start = ctx.now();
        }
    }
    fn bus_hold(&mut self, ctx: &mut Ctx) {
        self.hold(ctx);
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.blank_start);
    }
}

// ====================================================================== line_wait

/// A bus the display takes for the first part of every line it shows: an access that
/// comes then waits until the rest of the line, which is the CPU's. Name it in the
/// map rule or, for every access of a space, in the space: `hold = "<name>"`.
///
/// params:  clock (the CPU's clock domain), cpu
/// inputs:  vrtc (1 in the vertical blanking, when nothing waits; its end starts the
///          first line), line_hz, rows (lines displayed; nothing waits after them),
///          held (the display's part of a line, in 1/1000)
///
/// The CPU reports one time for all the accesses of an instruction, so the later ones
/// are placed as a Z80 makes them: 4 clocks for the first (the opcode), 3 for each other.
pub struct LineWait {
    clock: emu_core::ClockId,
    cpu: DevId,
    vrtc: SigId,
    line_hz: SigId,
    rows: SigId,
    held: SigId,
    /// when the first line began
    frame_start: Time,
    /// start of the instruction asked about last, and clocks from there to its next access
    insn: Time,
    offset: u64,
}

impl LineWait {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(LineWait {
            clock: bc.clock()?,
            cpu: bc.device("cpu")?.ok_or("line_wait: 'cpu' is required")?,
            vrtc: bc.input_listen("vrtc", 0, 0),
            line_hz: bc.input("line_hz", 15734),
            rows: bc.input("rows", 200),
            held: bc.input("held", 750),
            frame_start: 0,
            insn: Time::MAX,
            offset: 0,
        })
    }
}

impl Device for LineWait {
    fn reset(&mut self, _ctx: &mut Ctx) {
        self.insn = Time::MAX;
    }
    fn on_signal(&mut self, _input: u32, value: u32, ctx: &mut Ctx) {
        if value == 0 {
            self.frame_start = ctx.now();
        }
    }
    fn bus_hold(&mut self, ctx: &mut Ctx) {
        if ctx.signal(self.vrtc) != 0 {
            return;
        }
        let line = SEC / ctx.signal(self.line_hz).max(100) as u64;
        let held = line * ctx.signal(self.held).min(1000) as u64 / 1000;
        let f = ctx.clock_freq(self.clock);
        let now = ctx.now();
        if now != self.insn {
            (self.insn, self.offset) = (now, 0);
        }
        // the instruction's earlier accesses may have waited already
        let at = now + f.cycles_to_time(self.offset + ctx.wait as u64);
        self.offset += if self.offset == 0 { 4 } else { 3 };
        let dt = at.saturating_sub(self.frame_start);
        let phase = dt % line;
        if phase < held && dt / line < ctx.signal(self.rows) as u64 {
            ctx.stall_cpu(self.cpu, f.time_to_cycles_ceil(held - phase));
        }
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.frame_start);
        s.f(&mut self.insn);
        s.f(&mut self.offset);
    }
}

// ====================================================================== vram_snow

/// Display noise from CPU accesses that collide with the display's own fetches
/// (PC-8801 V1S high-speed drawing: GVRAM touched while a line is drawn shows a
/// short black dash there). Name it in the memory's map rule, `hold = "<name>"`,
/// and put it in the screen's layers above what the noise covers: it draws, for
/// the frame just shown, a black dash where the beam was at each such access.
///
/// params:  width (pixels, 640), dots (length of a dash, 8)
/// inputs:  on (count accesses at all), vrtc (1 in the vertical blanking; its end
///          starts a frame), line_hz, rows (display lines between two vertical
///          blankings), visible_permille (the part of a line that is displayed)
pub struct VramSnow {
    on: SigId,
    vrtc: SigId,
    line_hz: SigId,
    rows: SigId,
    visible: SigId,
    width: u32,
    dots: u32,
    /// when the displayed part of the frame began
    frame_start: Time,
    /// dashes of this frame: y << 16 | x
    marks: Vec<u32>,
    /// the frame before, which `render` draws (the screen renders as the vertical
    /// blanking begins, and this frame's dashes then go on into the next)
    shown: Vec<u32>,
}

const SNOW_MAX: usize = 16384;

impl VramSnow {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(VramSnow {
            on: bc.input("on", 1),
            vrtc: bc.input_listen("vrtc", 0, 0),
            line_hz: bc.input("line_hz", 15734),
            rows: bc.input("rows", 200),
            visible: bc.input("visible_permille", 750),
            width: bc.int("width", 640).max(8) as u32,
            dots: bc.int("dots", 8).max(1) as u32,
            frame_start: 0,
            marks: vec![],
            shown: vec![],
        })
    }
}

impl Device for VramSnow {
    fn on_signal(&mut self, _input: u32, value: u32, ctx: &mut Ctx) {
        if value != 0 {
            // the vertical blanking begins: the frame's dashes are complete
            std::mem::swap(&mut self.marks, &mut self.shown);
            self.marks.clear();
        } else {
            self.frame_start = ctx.now();
        }
    }
    fn bus_hold(&mut self, ctx: &mut Ctx) {
        if ctx.signal(self.on) == 0 || ctx.signal(self.vrtc) != 0 || self.marks.len() >= SNOW_MAX {
            return;
        }
        let line = SEC / ctx.signal(self.line_hz).max(100) as u64;
        let dt = ctx.now().saturating_sub(self.frame_start);
        let y = dt / line;
        if y >= ctx.signal(self.rows) as u64 {
            return;
        }
        let phase = (dt % line) * 1000 / line;
        let visible = ctx.signal(self.visible).clamp(1, 1000) as u64;
        if phase >= visible {
            return; // horizontal blanking: no collision
        }
        let x = (phase * self.width as u64 / visible) as u32 / self.dots * self.dots;
        self.marks.push((y as u32) << 16 | x);
    }
    fn render(&mut self, ctx: &mut Ctx, out: &mut Layer) {
        let rows = ctx.signal(self.rows).clamp(1, 1024);
        out.resize(self.width, rows);
        out.clear(0);
        let w = self.width as usize;
        for &m in &self.shown {
            let (x, y) = ((m & 0xFFFF) as usize, (m >> 16) as usize);
            if y < rows as usize {
                let end = (x + self.dots as usize).min(w);
                out.pixels[y * w + x.min(end)..y * w + end].iter_mut().for_each(|p| *p = OPAQUE);
            }
        }
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.frame_start);
        s.f(&mut self.marks);
        s.f(&mut self.shown);
    }
}

// ====================================================================== bitplane

enum PixFormat {
    /// one bit per plane; bit n of the colour index comes from plane n
    Planar(Vec<u32>),
    /// `bpp` bits per pixel, leftmost pixel in the most significant bits
    Packed(u32),
}

/// Bitmap graphics from a memory region.
///
/// params:  region, offset (0), width (pixels), height, stride (bytes per line),
///          planes = [offsets...] (planar) or bpp = n (packed), palette,
///          sources = [offsets...] (packed only: each byte is the OR of the bytes at
///          these offsets, as the PC-8001mkIISR shows the mkII's 4-colour mode from
///          its three planes),
///          transparent (colour index drawn transparent, -1 = none),
///          index (expression of `i` mapping a raw pixel value to a palette index)
/// inputs:  plane_mask (bit n enables plane n / pixel bit n),
///          source_mask (bit n enables source n)
pub struct Bitplane {
    region: RegionId,
    offset: usize,
    width: usize,
    height: usize,
    stride: usize,
    format: PixFormat,
    palette: DevId,
    plane_mask: SigId,
    sources: Vec<usize>,
    source_mask: SigId,
    transparent: i64,
    index: u32,
}

impl Bitplane {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let width = bc.int("width", 640) as usize;
        let format = if bc.table.contains_key("planes") {
            PixFormat::Planar(bc.int_list("planes").iter().map(|v| *v as u32).collect())
        } else {
            PixFormat::Packed(bc.int("bpp", 1).clamp(1, 8) as u32)
        };
        let bits = match &format {
            PixFormat::Planar(p) => p.len() as u32,
            PixFormat::Packed(b) => *b,
        };
        let stride = bc.int("stride", (width as u32 * if let PixFormat::Packed(b) = format { b } else { 1 }).div_ceil(8) as i64) as usize;
        let _ = bits;
        Ok(Bitplane {
            region: bc.region("region")?,
            offset: bc.int("offset", 0) as usize,
            width,
            height: bc.int("height", 200) as usize,
            stride,
            format,
            palette: bc.device("palette")?.ok_or_else(|| format!("bitplane '{}': needs 'palette'", bc.name))?,
            plane_mask: bc.input("plane_mask", 0xFF),
            sources: bc.int_list("sources").iter().map(|v| *v as usize).collect(),
            source_mask: bc.input("source_mask", 0xFF),
            transparent: bc.int("transparent", -1),
            index: bc.expr_param("index", "i", &["i"]),
        })
    }
}

impl Device for Bitplane {
    fn render(&mut self, ctx: &mut Ctx, out: &mut Layer) {
        out.resize(self.width as u32, self.height as u32);
        let pal = fetch_palette(ctx, self.palette);
        let bits = match &self.format {
            PixFormat::Planar(p) => p.len() as u32,
            PixFormat::Packed(b) => *b,
        };
        let mask = ctx.signal(self.plane_mask) as usize;
        let lut: Vec<u32> = (0..1usize << bits)
            .map(|raw| {
                let i = raw & mask;
                if i as i64 == self.transparent {
                    return 0;
                }
                let pi = ctx.eval(self.index, &vars(&[i as i64])) as usize;
                OPAQUE | pal.get(pi).copied().unwrap_or(0)
            })
            .collect();
        let mem = ctx.w.mem.region(self.region);
        let smask = ctx.signal(self.source_mask);
        let at = |o: usize| {
            if self.sources.is_empty() {
                return mem[(self.offset + o) % mem.len()];
            }
            let mut b = 0;
            for (n, s) in self.sources.iter().enumerate() {
                if smask & (1 << n) != 0 {
                    b |= mem[(self.offset + s + o) % mem.len()];
                }
            }
            b
        };
        let w = self.width;
        for y in 0..self.height {
            let row = &mut out.pixels[y * w..(y + 1) * w];
            match &self.format {
                PixFormat::Planar(planes) => {
                    let np = planes.len().min(8);
                    for xb in 0..w.div_ceil(8) {
                        let o = y * self.stride + xb;
                        let mut bytes = [0u8; 8];
                        for n in 0..np {
                            bytes[n] = at(planes[n] as usize + o);
                        }
                        // transpose: pixel `bit` gets bit n from plane n
                        let mut idx = [0usize; 8];
                        for (n, &b) in bytes[..np].iter().enumerate() {
                            if b == 0 {
                                continue;
                            }
                            for (bit, v) in idx.iter_mut().enumerate() {
                                *v |= (((b >> (7 - bit)) & 1) as usize) << n;
                            }
                        }
                        let x0 = xb * 8;
                        for (bit, &i) in idx.iter().enumerate() {
                            if x0 + bit < w {
                                row[x0 + bit] = lut[i];
                            }
                        }
                    }
                }
                PixFormat::Packed(bpp) => {
                    let bpp = *bpp as usize;
                    let per = 8 / bpp;
                    for (x, px) in row.iter_mut().enumerate() {
                        let b = at(y * self.stride + x / per);
                        let sh = 8 - bpp * (x % per + 1);
                        *px = lut[(b as usize >> sh) & ((1 << bpp) - 1)];
                    }
                }
            }
        }
    }
}

// ====================================================================== char_display

/// Character-cell display (text VRAM + optional attribute VRAM + font ROM).
///
/// params:  cols, rows, cell_w (8), cell_h (8), font (region) or font_space (address
///          space, so that [[map]] rules can swap glyphs, e.g. for a PCG), font_offset (0),
///          font_stride (bytes per glyph, = cell_h), lsb_left (false),
///          chars (region), chars_offset (0), row_stride (= cols),
///          attrs (region, optional), attrs_offset (0), attr_row_stride (= row_stride),
///          palette, transparent_bg (false)
///          glyph / fg / bg / reverse / hidden: expressions of code, attr, col, row, frame
///          font_planes = [offset, ...]: colour patterns instead (a PCG): plane n at
///          that offset in the font gives bit n of each dot's palette index; fg, bg
///          and reverse are not used, and index `transparent` (0) shows the layers
///          below (hidden cells too)
pub struct CharDisplay {
    cols: usize,
    rows: usize,
    cw: usize,
    ch: usize,
    font: Option<RegionId>,
    font_space: Option<SpaceId>,
    font_off: usize,
    font_stride: usize,
    lsb_left: bool,
    chars: RegionId,
    chars_off: usize,
    row_stride: usize,
    attrs: Option<RegionId>,
    attrs_off: usize,
    attr_stride: usize,
    palette: DevId,
    transparent_bg: bool,
    e_glyph: u32,
    e_fg: u32,
    e_bg: u32,
    e_rev: u32,
    e_hidden: u32,
    planes: Vec<usize>,
    transparent: i64,
    frame: u64,
}

const CELL_VARS: &[&str] = &["code", "attr", "col", "row", "frame"];

impl CharDisplay {
    /// A byte of the font: from the region (wrapping at its end) or the font space.
    fn font_byte(&self, ctx: &Ctx, a: usize) -> u8 {
        match (self.font_space, self.font) {
            (Some(sp), _) => ctx.peek(sp, a as u32),
            (None, Some(r)) => {
                let font = ctx.w.mem.region(r);
                font[a % font.len()]
            }
            (None, None) => 0,
        }
    }
}

impl CharDisplay {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let cols = bc.int("cols", 40) as usize;
        let ch = bc.int("cell_h", 8) as usize;
        let row_stride = bc.int("row_stride", cols as i64) as usize;
        Ok(CharDisplay {
            cols,
            rows: bc.int("rows", 25) as usize,
            cw: bc.int("cell_w", 8) as usize,
            ch,
            font: if bc.str("font_space").is_some() { None } else { Some(bc.region("font")?) },
            font_space: if bc.str("font_space").is_some() { Some(bc.space("font_space")?) } else { None },
            font_off: bc.int("font_offset", 0) as usize,
            font_stride: bc.int("font_stride", ch as i64) as usize,
            lsb_left: bc.bool("lsb_left", false),
            chars: bc.region("chars")?,
            chars_off: bc.int("chars_offset", 0) as usize,
            row_stride,
            attrs: bc.region_opt("attrs")?,
            attrs_off: bc.int("attrs_offset", 0) as usize,
            attr_stride: bc.int("attr_row_stride", row_stride as i64) as usize,
            palette: bc.device("palette")?.ok_or_else(|| format!("char_display '{}': needs 'palette'", bc.name))?,
            transparent_bg: bc.bool("transparent_bg", false),
            e_glyph: bc.expr_param("glyph", "code", CELL_VARS),
            e_fg: bc.expr_param("fg", "7", CELL_VARS),
            e_bg: bc.expr_param("bg", "0", CELL_VARS),
            e_rev: bc.expr_param("reverse", "0", CELL_VARS),
            e_hidden: bc.expr_param("hidden", "0", CELL_VARS),
            planes: bc.int_list("font_planes").iter().map(|v| *v as usize).collect(),
            transparent: bc.int("transparent", 0),
            frame: 0,
        })
    }
}

impl Device for CharDisplay {
    fn render(&mut self, ctx: &mut Ctx, out: &mut Layer) {
        self.frame += 1;
        let (w, h) = (self.cols * self.cw, self.rows * self.ch);
        out.resize(w as u32, h as u32);
        let pal = fetch_palette(ctx, self.palette);
        let color = |i: i64| OPAQUE | pal.get(i as usize).copied().unwrap_or(0);
        for row in 0..self.rows {
            for col in 0..self.cols {
                let (code, attr) = {
                    let cm = ctx.w.mem.region(self.chars);
                    let code = cm[(self.chars_off + row * self.row_stride + col) % cm.len()] as i64;
                    let attr = self.attrs.map(|r| {
                        let am = ctx.w.mem.region(r);
                        am[(self.attrs_off + row * self.attr_stride + col) % am.len()] as i64
                    });
                    (code, attr.unwrap_or(0))
                };
                let v = vars(&[code, attr, col as i64, row as i64, self.frame as i64]);
                let glyph = ctx.eval(self.e_glyph, &v) as usize;
                if !self.planes.is_empty() {
                    let hidden = ctx.eval(self.e_hidden, &v) != 0;
                    for l in 0..self.ch {
                        let y = row * self.ch + l;
                        let mut bits = [0u8; 8];
                        if !hidden && l < self.font_stride {
                            for (n, off) in self.planes.iter().enumerate().take(8) {
                                bits[n] = self.font_byte(ctx, off + self.font_off + glyph * self.font_stride + l);
                            }
                        }
                        for b in 0..self.cw.min(8) {
                            let m = if self.lsb_left { 1 << b } else { 0x80 >> b };
                            let i = bits.iter().take(self.planes.len()).enumerate().fold(0i64, |a, (n, p)| a | (((p & m != 0) as i64) << n));
                            out.pixels[y * w + col * self.cw + b] = if i == self.transparent { 0 } else { color(i) };
                        }
                    }
                    continue;
                }
                let mut fg = color(ctx.eval(self.e_fg, &v));
                let mut bg = if self.transparent_bg { 0 } else { color(ctx.eval(self.e_bg, &v)) };
                if ctx.eval(self.e_rev, &v) != 0 {
                    std::mem::swap(&mut fg, &mut bg);
                }
                let hidden = ctx.eval(self.e_hidden, &v) != 0;
                for l in 0..self.ch {
                    let bits = if hidden || l >= self.font_stride {
                        0
                    } else {
                        self.font_byte(ctx, self.font_off + glyph * self.font_stride + l)
                    };
                    let y = row * self.ch + l;
                    for b in 0..self.cw.min(8) {
                        let on = if self.lsb_left { bits & (1 << b) } else { bits & (0x80 >> b) } != 0;
                        out.pixels[y * w + col * self.cw + b] = if on { fg } else { bg };
                    }
                }
            }
        }
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.frame);
    }
}

// ====================================================================== upd3301_text

/// Text screen of a NEC uPD3301 CRTC fed by DMA: each row is `width` characters
/// followed by (position, attribute) pairs. Used by the PC-8001 and PC-8801 series.
///
/// The pairs: column 0 always starts a run of columns and each position starts
/// another; the positions are taken in ascending order and the attributes in the
/// order they are written, the first attribute for the first run. So a row whose
/// first position is not 0 has one run more than it has positions, and each
/// attribute then reaches *up to* its own position (how N88-BASIC writes them);
/// a row starting with position 0 has each attribute *from* its position (how
/// N-BASIC writes them). Colour attributes and decorations change separately.
/// (Real-machine experiments: <https://mydocuments.g2.xrea.com/html/p8/vraminfo.html>.)
///
/// params:  crtc, dmac (devices), dma_addr ("ch2.addr"), text_space, font (region) or
///          font_space (address space, so that [[map]] rules can swap glyphs, e.g. for
///          a PCG), font_offset, palette (8 colours),
///          gfx_region + gfx_planes (optional: monochrome graphics coloured by the text
///          attributes, as the PC-8801 shows 640x200 B&W graphics: each dot takes the
///          colour of the character cell it lies in),
///          gfx_planes320 (optional: the planes of a 320x200 version, 40 bytes a line,
///          each dot two wide — the PC-8001mkIISR's six-plane attribute graphics),
///          gfx_palette (optional: the dots take the cell's colour number from this
///          palette instead of `palette`)
/// inputs:  cols80 (1 = 80 columns, 0 = 40 columns), text_on (default 1),
///          mono (1: every character in colour 7, whatever its attribute says —
///          the PC-8801's monochrome text screen, port 30h bit 1),
///          gfx_on (draw the monochrome graphics), gfx_mask (planes shown, bit n = plane n),
///          gfx320 (use gfx_planes320), gfx_over (dots over the characters, not under)
pub struct Upd3301Text {
    crtc: DevId,
    dmac: DevId,
    dma_key: String,
    text_space: SpaceId,
    font: Option<RegionId>,
    font_space: Option<SpaceId>,
    font_off: usize,
    palette: DevId,
    cols80: SigId,
    frame: u64,
    gfx_region: Option<RegionId>,
    gfx_planes: Vec<usize>,
    gfx_planes320: Vec<usize>,
    gfx_palette: Option<DevId>,
    gfx_on: SigId,
    gfx_mask: SigId,
    gfx320: SigId,
    gfx_over: SigId,
    text_on: SigId,
    mono: SigId,
}

#[derive(Clone, Copy)]
struct Attr {
    color: u8,
    reverse: bool,
    secret: bool,
    blink: bool,
    under: bool,
    upper: bool,
    graph: bool,
}

const PLAIN: Attr = Attr { color: 7, reverse: false, secret: false, blink: false, under: false, upper: false, graph: false };

impl Upd3301Text {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(Upd3301Text {
            crtc: bc.device("crtc")?.ok_or("upd3301_text: missing 'crtc'")?,
            dmac: bc.device("dmac")?.ok_or("upd3301_text: missing 'dmac'")?,
            dma_key: bc.str("dma_addr").unwrap_or("ch2.addr").to_string(),
            text_space: bc.space("text_space")?,
            font: if bc.str("font_space").is_some() { None } else { Some(bc.region("font")?) },
            font_space: if bc.str("font_space").is_some() { Some(bc.space("font_space")?) } else { None },
            font_off: bc.int("font_offset", 0) as usize,
            palette: bc.device("palette")?.ok_or("upd3301_text: missing 'palette'")?,
            cols80: bc.input("cols80", 1),
            frame: 0,
            gfx_region: if bc.str("gfx_region").is_some() { Some(bc.region("gfx_region")?) } else { None },
            gfx_planes: bc.int_list("gfx_planes").iter().map(|v| *v as usize).collect(),
            gfx_planes320: bc.int_list("gfx_planes320").iter().map(|v| *v as usize).collect(),
            gfx_palette: bc.device("gfx_palette")?,
            gfx_on: bc.input("gfx_on", 0),
            gfx_mask: bc.input("gfx_mask", 7),
            gfx320: bc.input("gfx320", 0),
            gfx_over: bc.input("gfx_over", 0),
            text_on: bc.input("text_on", 1),
            mono: bc.input("mono", 0),
        })
    }

    /// The monochrome graphics as 640x200 dots (1 = set): the OR of the shown planes,
    /// 80 bytes a line, or in 320x200 (`gfx320`) 40 bytes a line with each dot doubled.
    fn gfx_dots(&self, ctx: &Ctx) -> Vec<u8> {
        let mut dots = vec![0u8; 640 * 200];
        let Some(r) = self.gfx_region else { return dots };
        let gv = ctx.w.mem.region(r);
        let mask = ctx.signal(self.gfx_mask);
        let wide = ctx.signal(self.gfx320) != 0 && !self.gfx_planes320.is_empty();
        let (planes, bytes) = if wide { (&self.gfx_planes320, 40) } else { (&self.gfx_planes, 80) };
        for y in 0..200 {
            for bx in 0..bytes {
                let mut b = 0;
                for (i, p) in planes.iter().enumerate() {
                    if mask & (1 << i) != 0 {
                        b |= gv.get(p + y * bytes + bx).copied().unwrap_or(0);
                    }
                }
                if b == 0 {
                    continue;
                }
                for i in 0..8 {
                    if b & (0x80 >> i) != 0 {
                        if wide {
                            dots[y * 640 + bx * 16 + i * 2] = 1;
                            dots[y * 640 + bx * 16 + i * 2 + 1] = 1;
                        } else {
                            dots[y * 640 + bx * 8 + i] = 1;
                        }
                    }
                }
            }
        }
        dots
    }

    /// Graphics in white, for when the CRTC shows no text (no attribute colours).
    fn draw_plain_gfx(&self, ctx: &Ctx, out: &mut Layer) {
        if self.gfx_region.is_none() {
            return;
        }
        for (px, &d) in out.pixels.iter_mut().zip(&self.gfx_dots(ctx)) {
            if d != 0 {
                *px = OPAQUE | 0xFF_FFFF;
            }
        }
    }
}

impl Device for Upd3301Text {
    fn render(&mut self, ctx: &mut Ctx, out: &mut Layer) {
        self.frame += 1;
        out.resize(640, 200);
        out.clear(0);
        let q = |k: &str| ctx.query(self.crtc, k).unwrap_or(0);
        let gfx_on = self.gfx_region.is_some() && ctx.signal(self.gfx_on) != 0;
        if q("display") == 0 {
            if gfx_on {
                self.draw_plain_gfx(ctx, out);
            }
            return;
        }
        // the CRTC only gets text while its DMA channel is enabled (8257 mode register;
        // software turns text off by disabling the channel)
        let ch = self.dma_key.strip_prefix("ch").and_then(|k| k[..1].parse::<u32>().ok()).unwrap_or(2);
        if let Some(mode) = ctx.query(self.dmac, "mode") {
            if (mode >> ch) & 1 == 0 {
                if gfx_on {
                    self.draw_plain_gfx(ctx, out);
                }
                return;
            }
        }
        let text_on = ctx.signal(self.text_on) != 0;
        let gdots = if gfx_on { self.gfx_dots(ctx) } else { vec![] };
        let gpal = self.gfx_palette.map(|p| fetch_palette(ctx, p));
        let gfx_over = ctx.signal(self.gfx_over) != 0;
        let width = q("width").clamp(1, 80) as usize;
        let rows = q("rows").clamp(1, 64) as usize;
        let char_lines = q("char_lines").clamp(1, 32) as usize;
        let attrs = q("attrs").clamp(1, 20) as usize;
        let attr_mode = q("attr_mode");
        let crtc_reverse = q("reverse") != 0;
        let cursor_on = q("cursor_on") != 0;
        let (cx, cy) = (q("cursor_x") as usize, q("cursor_y") as usize);
        let text_addr = ctx.query(self.dmac, &self.dma_key).unwrap_or(0) as u32;
        let pal = fetch_palette(ctx, self.palette);
        let cols80 = ctx.signal(self.cols80) != 0;
        // a monochrome text screen ignores the colour the attributes ask for
        let mono = ctx.signal(self.mono) != 0;
        // uPD3301 attribute mode (AT1 AT0 SC): 0b010 transparent colour, 0b000 transparent
        // B/W, 0b001 no attributes
        let text_color = attr_mode & 2 != 0;
        let stride = width + attrs * 2;
        // a CRTC programmed in 400-line units (24kHz monitor) is drawn at half height
        let units400 = rows * char_lines > 300;
        let ch200 = if units400 { char_lines.div_ceil(2) } else { char_lines };
        let colw = if cols80 { 8 } else { 16 };
        let ncols = if cols80 { width } else { width / 2 };
        let blink_on = (self.frame / 16) % 2 == 0;
        let mut cur = PLAIN;
        let mut line_attr = [PLAIN; 80];
        for row in 0..rows {
            let base = text_addr + (row * stride) as u32;
            let mut state = cur;
            if attr_mode != 1 {
                // run starts: column 0, then the positions (one more run when the
                // first position is not 0), in ascending order
                let mut starts = [0usize; 21];
                let mut vals = [0u8; 20];
                let skip = (ctx.peek(self.text_space, base + width as u32) != 0) as usize;
                for i in 0..attrs {
                    let raw = ctx.peek(self.text_space, base + (width + i * 2) as u32) as usize;
                    vals[i] = ctx.peek(self.text_space, base + (width + i * 2 + 1) as u32);
                    starts[i + skip] = if raw & 0x80 != 0 { width } else { raw.min(width) };
                }
                starts[..attrs + skip].sort_unstable();
                for (k, &a) in vals[..attrs].iter().enumerate() {
                    if text_color && a & 0x08 != 0 {
                        state.color = a >> 5;
                        state.graph = a & 0x10 != 0;
                    } else {
                        state.secret = a & 0x01 != 0;
                        state.blink = a & 0x02 != 0;
                        state.reverse = a & 0x04 != 0;
                        state.upper = a & 0x10 != 0;
                        state.under = a & 0x20 != 0;
                        if !text_color {
                            state.graph = a & 0x80 != 0;
                        }
                    }
                    // the last attribute runs to the end of the row
                    let end = if k + 1 < attrs { starts[k + 1] } else { width };
                    line_attr[starts[k].min(end)..end].iter_mut().for_each(|c| *c = state);
                }
            } else {
                state = PLAIN;
                line_attr[..width].iter_mut().for_each(|c| *c = state);
            }
            cur = line_attr[width - 1];
            // glyphs of this row: 8 lines per code
            let mut glyph = [[0u8; 8]; 256];
            let mut have = [false; 256];
            for col in 0..ncols {
                let src_col = if cols80 { col } else { col * 2 };
                let code = ctx.peek(self.text_space, base + src_col as u32) as usize;
                if !have[code] {
                    have[code] = true;
                    for l in 0..8 {
                        let a = self.font_off + code * 8 + l;
                        glyph[code][l] = match (self.font_space, self.font) {
                            (Some(sp), _) => ctx.peek(sp, a as u32),
                            (None, Some(r)) => {
                                let f = ctx.w.mem.region(r);
                                f[a % f.len()]
                            }
                            _ => 0,
                        };
                    }
                }
                let at = line_attr[src_col];
                let color = if mono { 7 } else { at.color & 7 };
                let fg = OPAQUE | pal.get(color as usize).copied().unwrap_or(0xFF_FFFF);
                let gfg = match &gpal {
                    Some(p) => OPAQUE | p.get(color as usize).copied().unwrap_or(0xFF_FFFF),
                    None => fg,
                };
                let mut rev = at.reverse ^ crtc_reverse;
                if cursor_on && src_col == cx && row == cy && blink_on {
                    rev = !rev;
                }
                let hidden = at.secret || (at.blink && !blink_on);
                for l in 0..ch200 {
                    let y = row * ch200 + l;
                    if y >= 200 {
                        break;
                    }
                    let mut bits: u8 = if hidden || !text_on {
                        0
                    } else if at.graph {
                        let blk = (l * 4 / ch200.max(1)).min(3);
                        (if code & (1 << blk) != 0 { 0xF0 } else { 0 }) | (if code & (0x10 << blk) != 0 { 0x0F } else { 0 })
                    } else if l < 8 {
                        glyph[code][l]
                    } else {
                        0
                    };
                    if (at.under && l == ch200 - 1) || (at.upper && l == 0) {
                        bits = 0xFF;
                    }
                    if rev && text_on {
                        bits = !bits;
                    }
                    // monochrome graphics in this cell, in the cell's colour: under the
                    // characters, or over them (`gfx_over`)
                    let x0 = col * colw;
                    let draw_gfx = |out: &mut Layer| {
                        if gdots.is_empty() {
                            return;
                        }
                        for x in x0..(x0 + colw).min(640) {
                            if gdots[y * 640 + x] != 0 {
                                out.pixels[y * 640 + x] = gfg;
                            }
                        }
                    };
                    if !gfx_over {
                        draw_gfx(out);
                    }
                    for bx in 0..8 {
                        if bits & (0x80 >> bx) != 0 {
                            for k in 0..colw / 8 {
                                let x = x0 + bx * (colw / 8) + k;
                                if x < 640 {
                                    out.pixels[y * 640 + x] = fg;
                                }
                            }
                        }
                    }
                    if gfx_over {
                        draw_gfx(out);
                    }
                }
            }
        }
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.frame);
    }
}

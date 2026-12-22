//! NEC uPD3301 CRT controller and Intel 8257 DMA controller.
//!
//! These hold the programmed state; a machine-specific video device reads it through
//! `query()` and composes the picture. The CRTC also generates frame timing.

use emu_core::{BuildCtx, Ctx, DevId, Device, SigId, StateIo, Time, SEC};

// ---------------------------------------------------------------- uPD3301

/// inputs:  line_hz (24826), lines (448), vrtc_lines (48)   – expressions allowed
/// outputs: vrtc, display (1 while the display is started)
///
/// A frame is as long as the reset command's parameters make it: (rows + rows of
/// vertical blanking) x lines per row. That gives the rates measured on a PC-8801FH
/// (http://www7b.biglobe.ne.jp/~crazyunit/pc88.html): 24kHz 55.416 Hz with 25 rows
/// and 56.424 with 20, 15kHz 62.422 and 61.462. `lines` and `vrtc_lines` only count
/// until the chip has been programmed.
///
/// Text DMA bus request (optional): params `cpu` (the CPU to hold) and `dmac` (the
/// 8257); inputs `busreq_x100` (CPU clocks per transferred byte x 100, 0 = off) and
/// `busreq_on` (condition). While the display and DMA channel 2 run, the CPU is held
/// on every displayed line for (channel 2 count + 1) x clocks / displayed lines,
/// as CSCP (ePC-8801MA) does after measurements on a PC-8801MA2.
/// regs:    0 = parameter write / data read, 1 = command write / status read
pub struct Upd3301 {
    id: DevId,
    vrtc: SigId,
    display_out: SigId,
    line_hz: SigId,
    lines: SigId,
    vrtc_lines: SigId,
    cmd: u8,
    params: [u8; 5],
    nparam: usize,
    expect: usize,
    cursor: [u8; 2],
    display: bool,
    reverse: bool,
    cursor_on: bool,
    status: u8,
    in_vrtc: bool,
    frame: u64,
    cpu: Option<DevId>,
    dmac: Option<DevId>,
    busreq_x100: SigId,
    busreq_on: SigId,
    /// displayed lines left in this frame (bus request events)
    lines_left: u64,
    /// lines of a frame and of its vertical blanking, as programmed (0 = not yet)
    frame_lines: [u32; 2],
}

const EV_VRTC_START: u32 = 0;
const EV_VRTC_END: u32 = 1;
const EV_LINE: u32 = 2;

impl Upd3301 {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(Upd3301 {
            id: bc.id,
            vrtc: bc.output("vrtc"),
            display_out: bc.output("display"),
            line_hz: bc.input("line_hz", 24826),
            lines: bc.input("lines", 448),
            vrtc_lines: bc.input("vrtc_lines", 48),
            cmd: 0,
            params: [0xCE, 0x98, 0x6F, 0x58, 0x53], // 80x25, 8 rasters, 20 attrs
            nparam: 0,
            expect: 0,
            cursor: [0; 2],
            display: false,
            reverse: false,
            cursor_on: false,
            status: 0,
            in_vrtc: false,
            frame: 0,
            cpu: bc.device("cpu")?,
            dmac: bc.device("dmac")?,
            busreq_x100: bc.input("busreq_x100", 0),
            busreq_on: bc.input("busreq_on", 1),
            lines_left: 0,
            frame_lines: [0; 2],
        })
    }

    /// Lines of a frame, and those of its vertical blanking.
    fn frame(&self, ctx: &Ctx) -> (u64, u64) {
        let [mut total, mut blank] = self.frame_lines;
        if total == 0 {
            (total, blank) = (ctx.signal(self.lines), ctx.signal(self.vrtc_lines));
        }
        let total = total.max(2) as u64;
        (total, (blank as u64).clamp(1, total - 1))
    }

    /// Hold the CPU for this line's share of the text DMA.
    fn bus_request(&mut self, ctx: &mut Ctx) {
        let (Some(cpu), Some(dmac)) = (self.cpu, self.dmac) else { return };
        let k = ctx.signal(self.busreq_x100);
        if k == 0 || ctx.signal(self.busreq_on) == 0 || !self.display || ctx.query(dmac, "ch2.enabled") != Some(1) {
            return;
        }
        let count = ctx.query(dmac, "ch2.count").unwrap_or(0) as u64 + 1;
        let (total, blank) = self.frame(ctx);
        let disp = total - blank;
        let clocks = (count * k as u64 + disp * 50) / (disp * 100);
        ctx.stall_cpu(cpu, clocks);
    }

    fn line_time(&self, ctx: &Ctx) -> Time {
        let hz = ctx.signal(self.line_hz).max(1000) as u64;
        SEC / hz
    }

    fn schedule_next(&self, ctx: &mut Ctx) {
        let lt = self.line_time(ctx);
        let (total, vr) = self.frame(ctx);
        if self.in_vrtc {
            ctx.schedule_in(self.id, EV_VRTC_END, lt * vr);
        } else {
            ctx.schedule_in(self.id, EV_VRTC_START, lt * (total - vr));
        }
    }
}

impl Upd3301 {
    fn io_write_inner(&mut self, reg: u32, v: u8) {
        if reg == 1 {
            self.cmd = v & 0xE0;
            self.nparam = 0;
            self.expect = 0;
            match v & 0xE0 {
                0x00 => {
                    self.display = false;
                    self.expect = 5;
                }
                0x20 => {
                    self.display = true;
                    self.reverse = v & 1 != 0;
                }
                0x40 => {}
                0x60 => {}
                0x80 => {
                    self.cursor_on = v & 1 != 0;
                    self.expect = 2;
                }
                0xA0 => self.status &= !0x06,
                0xC0 => {}
                _ => {}
            }
        } else if self.nparam < self.expect {
            match self.cmd {
                0x00 => self.params[self.nparam] = v,
                0x80 => self.cursor[self.nparam] = v,
                _ => {}
            }
            self.nparam += 1;
            if self.cmd == 0 && self.nparam == 5 {
                let p = &self.params;
                let char_lines = (p[2] & 0x1F) as u32 + 1;
                let blank = ((p[3] >> 5) as u32 + 1) * char_lines;
                self.frame_lines = [((p[1] & 0x3F) as u32 + 1) * char_lines + blank, blank];
            }
        }
    }
}

impl Device for Upd3301 {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.display = false;
        self.status = 0;
        self.in_vrtc = false;
        self.frame_lines = [0; 2];
        ctx.set_signal(self.vrtc, 0);
        self.schedule_next(ctx);
    }
    fn io_regs(&self) -> u32 {
        2
    }
    fn io_read(&mut self, reg: u32, _ctx: &mut Ctx) -> u8 {
        if reg == 1 {
            let s = self.status | if self.display { 0x10 } else { 0 };
            // underrun / light pen flags clear on read
            self.status &= !0x0B;
            s
        } else {
            0xFF
        }
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        self.io_write_inner(reg, v);
        ctx.set_signal(self.display_out, self.display as u32);
    }
    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        match tag {
            EV_VRTC_START => {
                self.in_vrtc = true;
                self.frame += 1;
                ctx.set_signal(self.vrtc, 1);
            }
            EV_VRTC_END => {
                self.in_vrtc = false;
                ctx.set_signal(self.vrtc, 0);
                if self.cpu.is_some() {
                    let (total, blank) = self.frame(ctx);
                    self.lines_left = total - blank;
                    ctx.schedule_in(self.id, EV_LINE, 0);
                }
            }
            EV_LINE => {
                if !self.in_vrtc && self.lines_left > 0 {
                    self.lines_left -= 1;
                    self.bus_request(ctx);
                    if self.lines_left > 0 {
                        let lt = self.line_time(ctx);
                        ctx.schedule_in(self.id, EV_LINE, lt);
                    }
                }
                return;
            }
            _ => {}
        }
        self.schedule_next(ctx);
    }
    fn query(&self, key: &str) -> Option<i64> {
        let p = &self.params;
        Some(match key {
            "width" => ((p[0] & 0x7F) + 2) as i64,
            "dma_char" => (p[0] >> 7) as i64,
            "rows" => ((p[1] & 0x3F) + 1) as i64,
            "blink" => (p[1] >> 6) as i64,
            "char_lines" => ((p[2] & 0x1F) + 1) as i64,
            "vrtc_rows" => ((p[3] >> 5) + 1) as i64,
            "cursor_mode" => ((p[2] >> 5) & 3) as i64,
            "skip_line" => (p[2] >> 7) as i64,
            "attrs" => ((p[4] & 0x1F) + 1) as i64,
            "attr_mode" => (p[4] >> 5) as i64,
            "display" => self.display as i64,
            "reverse" => self.reverse as i64,
            "cursor_on" => self.cursor_on as i64,
            "cursor_x" => self.cursor[0] as i64,
            "cursor_y" => self.cursor[1] as i64,
            "frame" => self.frame as i64,
            _ => return None,
        })
    }
    fn debug_state(&self) -> String {
        format!("params={:02X?} display={} cursor={:?}", self.params, self.display, self.cursor)
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.cmd);
        s.f(&mut self.params);
        s.f(&mut self.nparam);
        s.f(&mut self.expect);
        s.f(&mut self.cursor);
        s.f(&mut self.display);
        s.f(&mut self.reverse);
        s.f(&mut self.cursor_on);
        s.f(&mut self.status);
        s.f(&mut self.in_vrtc);
        s.f(&mut self.frame);
        s.f(&mut self.lines_left);
        s.f(&mut self.frame_lines);
    }
}

// ---------------------------------------------------------------- i8257

/// regs 0..7: channel address/count (low then high byte), reg 8: mode (w) / status (r).
pub struct I8257 {
    addr: [u16; 4],
    count: [u16; 4],
    mode: u8,
    ff: bool,
    status: u8,
}

impl I8257 {
    pub fn new(_bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(I8257 { addr: [0; 4], count: [0; 4], mode: 0, ff: false, status: 0 })
    }
}

impl Device for I8257 {
    fn reset(&mut self, _ctx: &mut Ctx) {
        self.mode = 0;
        self.ff = false;
    }
    fn io_regs(&self) -> u32 {
        9
    }
    fn io_read(&mut self, reg: u32, _ctx: &mut Ctx) -> u8 {
        if reg == 8 {
            let s = self.status;
            self.status &= 0xF0;
            return s;
        }
        let ch = (reg >> 1) as usize;
        let v = if reg & 1 == 0 { self.addr[ch] } else { self.count[ch] };
        let r = if self.ff { (v >> 8) as u8 } else { v as u8 };
        self.ff = !self.ff;
        r
    }
    fn io_write(&mut self, reg: u32, v: u8, _ctx: &mut Ctx) {
        if reg == 8 {
            self.mode = v;
            self.ff = false;
            return;
        }
        let ch = (reg >> 1) as usize;
        let tgt = if reg & 1 == 0 { &mut self.addr[ch] } else { &mut self.count[ch] };
        *tgt = if self.ff { (*tgt & 0x00FF) | ((v as u16) << 8) } else { (*tgt & 0xFF00) | v as u16 };
        // autoload: channel 2 writes are mirrored into channel 3
        if ch == 2 && self.mode & 0x80 != 0 {
            self.addr[3] = self.addr[2];
            self.count[3] = self.count[2];
        }
        self.ff = !self.ff;
    }
    fn query(&self, key: &str) -> Option<i64> {
        let b = key.as_bytes();
        if key == "mode" {
            return Some(self.mode as i64);
        }
        if b.len() > 3 && key.starts_with("ch") {
            let ch = (b[2] - b'0') as usize;
            if ch < 4 {
                return match &key[3..] {
                    ".addr" => Some(self.addr[ch] as i64),
                    ".count" => Some((self.count[ch] & 0x3FFF) as i64),
                    ".enabled" => Some(((self.mode >> ch) & 1) as i64),
                    _ => None,
                };
            }
        }
        None
    }
    fn debug_state(&self) -> String {
        format!("mode={:02X} addr={:04X?} count={:04X?}", self.mode, self.addr, self.count)
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.addr);
        s.f(&mut self.count);
        s.f(&mut self.mode);
        s.f(&mut self.ff);
        s.f(&mut self.status);
    }
}

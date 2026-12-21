//! OKI MSM6258 ADPCM speech synthesizer (playback), fed a byte at a time by a
//! DMA controller.
//!
//! regs:    0 command (w: bit 0 stop, bit 1 play, bit 2 record) / status (r: bit 7
//!          1 while not playing, bit 6 1 while recording), 1 data (w: two 4-bit
//!          samples, the low nibble first; r: 0)
//! inputs:  rate (the sample rate in Hz, an expression of the clock and divider
//!          the machine selects), left, right (1 = that channel sounds)
//! outputs: req (the data latch is empty while playing: a DMA request)
//! params:  volume
//!
//! The 12-bit output follows the OKI ADPCM step table; with no new byte in time
//! the last sample holds.

use emu_core::audio::StreamId;
use emu_core::{BuildCtx, Ctx, DevId, Device, Freq, SigId, StateIo, Time, SEC};

const OUT_RATE: f64 = 62_500.0;

const STEPS: [i32; 49] = [
    16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337,
    371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552,
];
const ADJ: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];

pub struct Msm6258 {
    id: DevId,
    rate: SigId,
    left: SigId,
    right: SigId,
    req: SigId,
    stream: StreamId,
    playing: bool,
    recording: bool,
    latch: Option<u8>,
    /// the byte being played and which nibble is next
    cur: u8,
    high: bool,
    signal: i32,
    step: i32,
    level: f32,
}

const EV_SAMPLE: u32 = 0;

impl Msm6258 {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let stream = bc.add_stream(Freq::from_hz(OUT_RATE));
        Ok(Msm6258 {
            id: bc.id,
            rate: bc.input("rate", 15625),
            left: bc.input("left", 1),
            right: bc.input("right", 1),
            req: bc.output("req"),
            stream,
            playing: false,
            recording: false,
            latch: None,
            cur: 0,
            high: false,
            signal: 0,
            step: 0,
            level: 0.0,
        })
    }

    fn render(&mut self, until: Time, ctx: &mut Ctx) {
        let n = ctx.stream_due(self.stream, until);
        let l = if ctx.signal(self.left) != 0 { self.level } else { 0.0 };
        let r = if ctx.signal(self.right) != 0 { self.level } else { 0.0 };
        for _ in 0..n {
            ctx.stream_push(self.stream, l, r);
        }
    }

    fn decode(&mut self, nib: u8) {
        let ss = STEPS[self.step as usize];
        let mut diff = ss >> 3;
        if nib & 1 != 0 {
            diff += ss >> 2;
        }
        if nib & 2 != 0 {
            diff += ss >> 1;
        }
        if nib & 4 != 0 {
            diff += ss;
        }
        if nib & 8 != 0 {
            diff = -diff;
        }
        self.signal = (self.signal + diff).clamp(-2048, 2047);
        self.step = (self.step + ADJ[(nib & 7) as usize]).clamp(0, 48);
        self.level = self.signal as f32 / 2048.0 * 0.5;
    }

    fn period(&self, ctx: &Ctx) -> Time {
        SEC / ctx.signal(self.rate).clamp(1000, 64000) as u64
    }

    fn update_req(&self, ctx: &mut Ctx) {
        ctx.set_signal(self.req, (self.playing && self.latch.is_none()) as u32);
    }
}

impl Device for Msm6258 {
    fn reset(&mut self, ctx: &mut Ctx) {
        ctx.cancel(self.id, EV_SAMPLE);
        self.playing = false;
        self.recording = false;
        self.latch = None;
        self.signal = 0;
        self.step = 0;
        self.level = 0.0;
        self.update_req(ctx);
    }
    fn io_regs(&self) -> u32 {
        2
    }
    fn io_read(&mut self, reg: u32, _ctx: &mut Ctx) -> u8 {
        if reg == 0 {
            (if self.playing { 0 } else { 0x80 }) | (if self.recording { 0x40 } else { 0 })
        } else {
            0
        }
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        let now = ctx.now();
        self.render(now, ctx);
        if reg == 1 {
            self.latch = Some(v);
            self.update_req(ctx);
            return;
        }
        if v & 1 != 0 {
            self.playing = false;
            self.recording = false;
            ctx.cancel(self.id, EV_SAMPLE);
        } else if v & 2 != 0 && !self.playing {
            self.playing = true;
            self.signal = 0;
            self.step = 0;
            self.high = false;
            self.latch = None;
            let p = self.period(ctx);
            ctx.schedule_in(self.id, EV_SAMPLE, p);
        } else if v & 4 != 0 {
            self.recording = true;
        }
        self.update_req(ctx);
    }
    fn on_event(&mut self, _tag: u32, ctx: &mut Ctx) {
        let now = ctx.now();
        self.render(now, ctx);
        if !self.playing {
            return;
        }
        if !self.high {
            if let Some(b) = self.latch.take() {
                self.cur = b;
                self.decode(b & 15);
                self.high = true;
            }
        } else {
            let b = self.cur;
            self.decode(b >> 4);
            self.high = false;
        }
        self.update_req(ctx);
        let p = self.period(ctx);
        ctx.schedule_in(self.id, EV_SAMPLE, p);
    }
    fn sound_update(&mut self, until: Time, ctx: &mut Ctx) {
        self.render(until, ctx);
    }
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.playing);
        s.f(&mut self.recording);
        s.f(&mut self.latch);
        s.f(&mut self.cur);
        s.f(&mut self.high);
        s.f(&mut self.signal);
        s.f(&mut self.step);
        s.f(&mut self.level);
    }
}

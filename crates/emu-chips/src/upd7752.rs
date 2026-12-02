//! NEC uPD7752 formant voice synthesizer (PC-6001mkII / PC-6601 TALK statement).
//!
//! regs: 0 write frame data / read status, 1 unused, 2 write mode, 3 write command;
//!       the status reads the same from every register.
//! status: bit 7 BSY (speaking), bit 6 REQ (wants the next data byte), bit 5 EXT
//!         (external frame data mode), bit 4 ERR.
//! mode (reg 2): bit 2 frame period 0 = 10ms / 1 = 20ms; bits 1-0 speed 00 normal,
//!         01 slow (x1.2), 10 fast (x0.8).
//! command (reg 3): FEh external frame data, FFh stop, 00h-3Fh built-in voices. The
//!         built-in voices live in the chip's own ROM, which no dump exists of; as in
//!         PC6001V/PC6001VX, recordings of them are played when present (`phrases`,
//!         looked up in the ROM directory: by default f40.wav-f44.wav for voices 0-4,
//!         PCM WAV of any rate, recorded at 160 samples per frame), otherwise they
//!         finish silently after a short busy period.
//!
//! Frame data (7 bytes): TIME(5) QMAG S.I V/UV | f1(5) b1(3) | .. | f5(5) b5(3) |
//! AMP(4) FV p(3). f, b and p are signed deltas to running values; TIME is the repeat
//! count (0 ends the speech) and each repeat after the first sends one more AMP/FV/p
//! byte. QMAG doubles the f and b deltas; S.I = 1 turns off interpolation.
//!
//! The interface follows the published descriptions of the chip (PC-6001 technical
//! notes, "TALK文のできるまで", "P6つくろうブログ"). The synthesis follows cisc's
//! measured model (d7752.c, Copyright (c) 2004 cisc, distributed under a zlib-style
//! permission notice; the coefficient, neutral-state and amplitude tables below are
//! from it): five cascaded two-pole sections whose coefficients come from tables
//! indexed by the running formant and bandwidth values, excited by a pitch impulse
//! train (voiced) or noise, at 9943Hz, with parameters interpolated across each frame.
//!
//! params: volume, phrases (list of WAV file names for built-in voices 0, 1, ...)

use emu_core::audio::StreamId;
use emu_core::state::StateField;
use emu_core::{BuildCtx, Ctx, DevId, Device, Freq, StateIo, Time, MS, US};
use std::collections::VecDeque;

const RATE: f64 = 9943.0;
const EV_FRAME: u32 = 0;
const EV_REQ: u32 = 1;
/// overall output gain (the filter cascade passes little energy of the pulse train)
const GAIN: f64 = 3.0;

/// Formant / bandwidth coefficient table (Q13), indexed by a formant value (7 bits) or
/// 2 x bandwidth + 1. From cisc's d7752.c.
#[rustfmt::skip]
const IIR1: [i32; 128] = [
    11424, 11400, 11377, 11331, 11285, 11265, 11195, 11149,
    11082, 11014, 10922, 10830, 10741, 10629, 10491, 10332,
    10172, 9992, 9788, 9560, 9311, 9037, 8721, 8377,
    8016, 7631, 7199, 6720, 6245, 5721, 5197, 4654,
    -11245, -11200, -11131, -11064, -10995, -10905, -10813, -10700,
    -10585, -10447, -10291, -10108, -9924, -9722, -9470, -9223,
    -8928, -8609, -8247, -7881, -7472, -7019, -6566, -6068,
    -5545, -4999, -4452, -3902, -3363, -2844, -2316, -1864,
    11585, 11561, 11561, 11561, 11561, 11540, 11540, 11540,
    11515, 11515, 11494, 11470, 11470, 11448, 11424, 11400,
    11377, 11356, 11307, 11285, 11241, 11195, 11149, 11082,
    11014, 10943, 10874, 10784, 10695, 10583, 10468, 10332,
    10193, 10013, 9833, 9628, 9399, 9155, 8876, 8584,
    8218, 7857, 7445, 6970, 6472, 5925, 5314, 4654,
    3948, 3178, 2312, 1429, 450, -543, -1614, -2729,
    -3883, -5066, -6250, -7404, -8500, -9497, -10359, -11038,
];
/// Bandwidth (pole radius squared) table (Q13), indexed by a bandwidth value (6 bits).
#[rustfmt::skip]
const IIR2: [i32; 64] = [
    8192, 8105, 7989, 7844, 7670, 7424, 7158, 6803,
    6370, 5860, 5252, 4579, 3824, 3057, 2307, 1623,
    8193, 8100, 7990, 7844, 7672, 7423, 7158, 6802,
    6371, 5857, 5253, 4576, 3825, 3057, 2309, 1617,
    -6739, -6476, -6141, -5738, -5225, -4604, -3872, -2975,
    -1930, -706, 686, 2224, 3871, 5518, 6992, 8085,
    -6746, -6481, -6140, -5738, -5228, -4602, -3873, -2972,
    -1931, -705, 685, 2228, 3870, 5516, 6993, 8084,
];
/// Amplitude code -> excitation level.
const AMP_TABLE: [i32; 16] = [0, 1, 1, 2, 3, 4, 5, 7, 9, 13, 17, 23, 31, 42, 56, 75];
/// Running values at the start of an utterance.
const F_DEFAULT: [f64; 5] = [126.0, 64.0, 121.0, 111.0, 96.0];
const B_DEFAULT: [f64; 5] = [9.0, 4.0, 9.0, 9.0, 11.0];
/// Samples per frame for mode bits 2-0 (10/20ms x normal/slow/fast).
const FRAME_SIZE: [u32; 8] = [100, 120, 80, 100, 200, 240, 160, 200];

#[derive(Clone, Copy, Default)]
struct Sub {
    /// deltas applied when this sub-frame starts (only the first of a frame has f/b)
    df: [i8; 5],
    db: [i8; 5],
    dp: i8,
    amp: u8,
    voiced: bool,
    noise_too: bool,
    interpolate: bool,
}

/// Synthesis state of one two-pole section.
#[derive(Clone, Copy, Default)]
struct Reso {
    y1: i32,
    y2: i32,
}

impl StateField for Sub {
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.df);
        s.f(&mut self.db);
        s.f(&mut self.dp);
        s.f(&mut self.amp);
        s.f(&mut self.voiced);
        s.f(&mut self.noise_too);
        s.f(&mut self.interpolate);
    }
}

impl StateField for Reso {
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.y1);
        s.f(&mut self.y2);
    }
}

pub struct Upd7752 {
    id: DevId,
    stream: StreamId,
    mode: u8,
    busy: bool,
    req: bool,
    ext: bool,
    err: bool,
    ended: bool,
    /// bytes of the frame being received
    rx: Vec<u8>,
    rx_need: usize,
    queue: VecDeque<Sub>,
    // running values (current, target at the end of the frame, step per sample)
    f: [f64; 5],
    b: [f64; 5],
    amp: f64,
    pitch: f64,
    next_f: [f64; 5],
    next_b: [f64; 5],
    next_amp: f64,
    next_pitch: f64,
    step_f: [f64; 5],
    step_b: [f64; 5],
    step_amp: f64,
    step_pitch: f64,
    voiced: bool,
    noise_too: bool,
    // synthesis
    frame_len: Time,
    pitch_count: i32,
    noise: u32,
    reso: [Reso; 5],
    last_t: Time,
    /// recordings of the built-in voices (samples, sample rate)
    phrases: Vec<Option<(Vec<f32>, f64)>>,
    /// built-in voice being played: index, position in its samples
    playing: Option<(usize, f64)>,
}

/// Mono samples and rate of a PCM WAV file (8/16/24/32-bit integer or 32-bit float).
fn parse_wav(d: &[u8]) -> Option<(Vec<f32>, f64)> {
    if d.len() < 12 || &d[0..4] != b"RIFF" || &d[8..12] != b"WAVE" {
        return None;
    }
    let u16_at = |i: usize| u16::from_le_bytes([d[i], d[i + 1]]);
    let u32_at = |i: usize| u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]);
    let mut pos = 12;
    let mut fmt = None;
    while pos + 8 <= d.len() {
        let id = &d[pos..pos + 4];
        let len = u32_at(pos + 4) as usize;
        let body = pos + 8;
        let end = (body + len).min(d.len());
        if id == b"fmt " && len >= 16 {
            fmt = Some((u16_at(body), u16_at(body + 2) as usize, u32_at(body + 4) as f64, u16_at(body + 14) as usize));
        } else if id == b"data" {
            let (format, ch, rate, bits) = fmt?;
            let bytes = bits / 8;
            if ch == 0 || bytes == 0 || rate <= 0.0 {
                return None;
            }
            let float = format == 3;
            let mut out = vec![];
            for frame in d[body..end].chunks_exact(ch * bytes) {
                let mut sum = 0.0;
                for c in 0..ch {
                    let s = &frame[c * bytes..(c + 1) * bytes];
                    sum += match (bytes, float) {
                        (1, _) => (s[0] as f32 - 128.0) / 128.0,
                        (2, _) => i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.0,
                        (3, _) => (i32::from_le_bytes([0, s[0], s[1], s[2]]) >> 8) as f32 / 8388608.0,
                        (4, true) => f32::from_le_bytes([s[0], s[1], s[2], s[3]]),
                        (4, false) => i32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f32 / 2147483648.0,
                        _ => return None,
                    };
                }
                out.push(sum / ch as f32);
            }
            return Some((out, rate));
        }
        pos = body + len + (len & 1);
    }
    None
}

fn sext(v: u8, bits: u32) -> i8 {
    let s = 8 - bits;
    ((v << s) as i8) >> s
}

impl Upd7752 {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let names = bc.str_list("phrases").unwrap_or_else(|| (0..5).map(|i| format!("f4{}.wav", i)).collect());
        let mut phrases = vec![];
        for name in &names {
            // optional: a missing recording leaves that voice silent
            let p = match bc.load_rom(name) {
                Ok(d) => Some(parse_wav(&d).ok_or_else(|| format!("{}: '{}' is not a PCM WAV file", bc.name, name))?),
                Err(_) => None,
            };
            phrases.push(p);
        }
        Ok(Upd7752 {
            id: bc.id,
            stream: bc.add_stream(Freq::from_hz(RATE)),
            mode: 0,
            busy: false,
            req: false,
            ext: false,
            err: false,
            ended: false,
            rx: vec![],
            rx_need: 7,
            queue: VecDeque::new(),
            f: F_DEFAULT,
            b: B_DEFAULT,
            amp: 0.0,
            pitch: 30.0,
            next_f: F_DEFAULT,
            next_b: B_DEFAULT,
            next_amp: 0.0,
            next_pitch: 30.0,
            step_f: [0.0; 5],
            step_b: [0.0; 5],
            step_amp: 0.0,
            step_pitch: 0.0,
            voiced: false,
            noise_too: false,
            frame_len: 10 * MS,
            pitch_count: 0,
            noise: 1,
            reso: [Reso::default(); 5],
            last_t: 0,
            phrases,
            playing: None,
        })
    }

    fn frame_samples(&self) -> u32 {
        FRAME_SIZE[(self.mode & 7) as usize]
    }

    fn frame_period(&self) -> Time {
        (self.frame_samples() as f64 / RATE * emu_core::SEC as f64) as Time
    }

    fn status(&self) -> u8 {
        (self.busy as u8) << 7 | (self.req as u8) << 6 | (self.ext as u8) << 5 | (self.err as u8) << 4
    }

    /// REQ: a byte is wanted while a frame is being received, or when at most one
    /// sub-frame is waiting to be played (one frame of look-ahead).
    fn update_req(&mut self) {
        self.req = self.busy && self.ext && !self.ended && ((!self.rx.is_empty() && self.rx.len() < self.rx_need) || self.queue.len() <= 1);
    }

    fn stop(&mut self, ctx: &mut Ctx) {
        self.busy = false;
        self.req = false;
        self.ended = false;
        self.rx.clear();
        self.queue.clear();
        self.playing = None;
        self.amp = 0.0;
        self.next_amp = 0.0;
        self.step_amp = 0.0;
        ctx.cancel(self.id, EV_FRAME);
        ctx.cancel(self.id, EV_REQ);
    }

    fn command(&mut self, v: u8, ctx: &mut Ctx) {
        let now = ctx.now();
        self.render(now, ctx);
        self.err = false;
        self.stop(ctx);
        match v {
            0xFE => {
                self.ext = true;
                self.busy = true;
                self.rx.clear();
                self.rx_need = 7;
                self.f = F_DEFAULT;
                self.b = B_DEFAULT;
                self.next_f = F_DEFAULT;
                self.next_b = B_DEFAULT;
                self.step_f = [0.0; 5];
                self.step_b = [0.0; 5];
                self.pitch = 30.0;
                self.next_pitch = 30.0;
                self.step_pitch = 0.0;
                self.amp = 0.0;
                self.next_amp = 0.0;
                self.step_amp = 0.0;
                self.pitch_count = 0;
                self.reso = [Reso::default(); 5];
                self.frame_len = self.frame_period();
                ctx.schedule_in(self.id, EV_FRAME, self.frame_len);
                self.update_req();
            }
            0xFF => self.ext = false,
            0x00..=0x3F if self.phrases.get(v as usize).is_some_and(|p| p.is_some()) => {
                // a recording of the built-in voice; its speed follows the frame length
                // (recorded at 160 samples per frame)
                let (s, rate) = self.phrases[v as usize].as_ref().unwrap();
                let secs = s.len() as f64 / rate * self.frame_samples() as f64 / 160.0;
                self.ext = false;
                self.busy = true;
                self.playing = Some((v as usize, 0.0));
                ctx.schedule_in(self.id, EV_FRAME, ((secs * emu_core::SEC as f64) as Time).max(1));
            }
            _ => {
                // built-in voice: its data lives inside the chip and is not available;
                // report a short busy period so software waiting for the end continues
                self.ext = false;
                self.busy = true;
                self.ended = true;
                self.frame_len = self.frame_period();
                ctx.schedule_in(self.id, EV_FRAME, self.frame_len * 20);
            }
        }
    }

    fn data(&mut self, v: u8, ctx: &mut Ctx) {
        if !self.req {
            self.err = true;
            return;
        }
        self.rx.push(v);
        if self.rx.len() == 1 {
            let time = (v >> 3) as usize;
            self.rx_need = if time == 0 { 7 } else { 7 + time - 1 };
        }
        // bytes 7.. each complete one sub-frame
        if self.rx.len() >= 7 {
            let h = self.rx[0];
            let time = h >> 3;
            if time == 0 {
                if self.rx.len() >= 7 {
                    self.ended = true;
                    self.rx.clear();
                }
            } else {
                let qmag = if h & 4 != 0 { 2 } else { 1 };
                let first = self.rx.len() == 7;
                let last = *self.rx.last().unwrap();
                let mut sub = Sub {
                    dp: sext(last & 7, 3),
                    amp: last >> 4,
                    voiced: h & 1 != 0,
                    noise_too: h & 1 != 0 && last & 8 != 0,
                    interpolate: h & 2 == 0,
                    ..Default::default()
                };
                if first {
                    for i in 0..5 {
                        let fb = self.rx[1 + i];
                        sub.df[i] = sext(fb >> 3, 5).saturating_mul(qmag);
                        sub.db[i] = sext(fb & 7, 3).saturating_mul(qmag);
                    }
                }
                self.queue.push_back(sub);
                if self.rx.len() >= self.rx_need {
                    self.rx.clear();
                }
            }
        }
        // REQ drops for each byte and comes back once the chip has taken it
        self.req = false;
        ctx.cancel(self.id, EV_REQ);
        ctx.schedule_in(self.id, EV_REQ, 20 * US);
    }

    /// Start the next sub-frame (or finish): the values reach their targets, and the
    /// next sub-frame's targets are interpolated towards over its length.
    fn next_frame(&mut self, ctx: &mut Ctx) {
        let now = ctx.now();
        self.render(now, ctx);
        self.f = self.next_f;
        self.b = self.next_b;
        self.amp = self.next_amp;
        self.pitch = self.next_pitch;
        let n = self.frame_samples() as f64;
        match self.queue.pop_front() {
            Some(s) => {
                for i in 0..5 {
                    self.next_f[i] = self.f[i] + s.df[i] as f64;
                    self.next_b[i] = self.b[i] + s.db[i] as f64;
                }
                self.next_amp = s.amp as f64;
                // pitch wraps within 1..128
                let p = self.pitch as i32;
                self.next_pitch = (((p + s.dp as i32 - 1) & 0x7F) + 1) as f64;
                self.voiced = s.voiced;
                self.noise_too = s.noise_too;
                let interp = s.interpolate;
                for i in 0..5 {
                    self.step_f[i] = if interp { (self.next_f[i] - self.f[i]) / n } else { 0.0 };
                    self.step_b[i] = if interp { (self.next_b[i] - self.b[i]) / n } else { 0.0 };
                    if !interp {
                        self.f[i] = self.next_f[i];
                        self.b[i] = self.next_b[i];
                    }
                }
                self.step_amp = if interp { (self.next_amp - self.amp) / n } else { 0.0 };
                self.step_pitch = if interp { (self.next_pitch - self.pitch) / n } else { 0.0 };
                if !interp {
                    self.amp = self.next_amp;
                    self.pitch = self.next_pitch;
                }
            }
            None if self.ended || !self.ext => {
                self.busy = false;
                self.ended = false;
                self.amp = 0.0;
                self.next_amp = 0.0;
                self.step_amp = 0.0;
                self.update_req();
                return;
            }
            None => {
                // data late: fade out the last sound
                self.next_amp = 0.0;
                self.step_amp = -self.amp / n;
            }
        }
        self.frame_len = self.frame_period();
        ctx.schedule_in(self.id, EV_FRAME, self.frame_len);
        self.update_req();
    }

    fn render(&mut self, until: Time, ctx: &mut Ctx) {
        let due = ctx.stream_due(self.stream, until);
        if due == 0 {
            return;
        }
        if let Some((i, mut pos)) = self.playing {
            let (s, rate) = self.phrases[i].as_ref().unwrap();
            let step = rate / RATE * 160.0 / self.frame_samples() as f64;
            for _ in 0..due {
                let v = s.get(pos as usize).copied().unwrap_or(0.0);
                pos += step;
                ctx.stream_push(self.stream, v, v);
            }
            self.playing = Some((i, pos));
            self.last_t = until;
            return;
        }
        for _ in 0..due {
            let v = if self.busy && self.ext && (self.amp > 0.0 || self.next_amp > 0.0) {
                let level = AMP_TABLE[(self.amp as usize).min(15)];
                // excitation
                let mut x = 0;
                if self.voiced {
                    let c = if self.pitch as i32 <= 0 { 128 } else { self.pitch as i32 };
                    self.pitch_count += 1;
                    if self.pitch_count >= c {
                        self.pitch_count = 0;
                        x += level * 16 - 1;
                    }
                }
                if !self.voiced || self.noise_too {
                    self.noise ^= self.noise << 13;
                    self.noise ^= self.noise >> 17;
                    self.noise ^= self.noise << 5;
                    let n = (level * 4 - 1).max(0);
                    x += if self.noise & 1 != 0 { n } else { -n };
                }
                // five two-pole sections in series (Q13 coefficients)
                let mut y = x;
                for i in 0..5 {
                    let fi = (self.f[i] as i32 & 0x7F) as usize;
                    let bi = self.b[i] as i32;
                    let af = IIR1[fi];
                    let ab = IIR1[((2 * bi + 1) & 0x7F) as usize];
                    let bb = IIR2[(bi & 0x3F) as usize];
                    let r = &mut self.reso[i];
                    let o = y + (af * ab / 8192) * r.y1 / 8192 - bb * r.y2 / 8192;
                    let o = o.clamp(-8192, 8191);
                    r.y2 = r.y1;
                    r.y1 = o;
                    y = o;
                }
                // advance the interpolation
                for i in 0..5 {
                    self.f[i] += self.step_f[i];
                    self.b[i] += self.step_b[i];
                }
                self.amp = (self.amp + self.step_amp).max(0.0);
                self.pitch += self.step_pitch;
                ((y as f64 / 8192.0) * GAIN).tanh() as f32
            } else {
                0.0
            };
            ctx.stream_push(self.stream, v, v);
        }
        self.last_t = until;
    }
}

impl Device for Upd7752 {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.stop(ctx);
        self.ext = false;
        self.err = false;
        self.mode = 0;
    }
    fn io_regs(&self) -> u32 {
        4
    }
    fn io_read(&mut self, _reg: u32, _ctx: &mut Ctx) -> u8 {
        self.status()
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        match reg {
            0 => self.data(v, ctx),
            2 => self.mode = v & 7,
            3 => self.command(v, ctx),
            _ => {}
        }
    }
    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        match tag {
            EV_FRAME => {
                if self.ext {
                    self.next_frame(ctx);
                } else {
                    // end of a built-in voice
                    let now = ctx.now();
                    self.render(now, ctx);
                    self.playing = None;
                    self.busy = false;
                    self.ended = false;
                }
            }
            EV_REQ => self.update_req(),
            _ => {}
        }
    }
    fn sound_update(&mut self, until: Time, ctx: &mut Ctx) {
        self.render(until, ctx);
    }
    fn debug_state(&self) -> String {
        format!(
            "status={:02X} mode={} rx={} need={} queue={} f={:?} b={:?} pitch={} amp={:.3}",
            self.status(),
            self.mode,
            self.rx.len(),
            self.rx_need,
            self.queue.len(),
            self.f,
            self.b,
            self.pitch,
            self.amp
        )
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.mode);
        s.f(&mut self.busy);
        s.f(&mut self.req);
        s.f(&mut self.ext);
        s.f(&mut self.err);
        s.f(&mut self.ended);
        s.f(&mut self.rx);
        s.f(&mut self.rx_need);
        s.f(&mut self.queue);
        s.f(&mut self.f);
        s.f(&mut self.b);
        s.f(&mut self.amp);
        s.f(&mut self.pitch);
        s.f(&mut self.next_f);
        s.f(&mut self.next_b);
        s.f(&mut self.next_amp);
        s.f(&mut self.next_pitch);
        s.f(&mut self.step_f);
        s.f(&mut self.step_b);
        s.f(&mut self.step_amp);
        s.f(&mut self.step_pitch);
        s.f(&mut self.voiced);
        s.f(&mut self.noise_too);
        s.f(&mut self.pitch_count);
        s.f(&mut self.noise);
        s.f(&mut self.reso);
        s.f(&mut self.last_t);
        s.f(&mut self.playing);
    }
}

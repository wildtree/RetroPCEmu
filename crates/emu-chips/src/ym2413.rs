//! Yamaha YM2413 (OPLL): nine 2-operator FM channels with 15 built-in instruments
//! and one user instrument, or six channels plus five rhythm sounds.
//!
//! regs:    0 = address (w), 1 = data (w)
//! params:  volume; the clock domain is the chip clock (3.579545 MHz; one sample
//!          every 72 clocks)
//!
//! A behavioural model (floating point envelopes and a sine table), not a
//! bit-exact one; the instrument table is the commonly used dump of the chip's ROM.

use emu_core::audio::StreamId;
use emu_core::state::StateField;
use emu_core::{state_enum, BuildCtx, ClockId, Ctx, Device, Freq, StateIo, Time};

#[rustfmt::skip]
const ROM: [[u8; 8]; 19] = [
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00], // user
    [0x71, 0x61, 0x1E, 0x17, 0xD0, 0x78, 0x00, 0x17], // violin
    [0x13, 0x41, 0x1A, 0x0D, 0xD8, 0xF7, 0x23, 0x13], // guitar
    [0x13, 0x01, 0x99, 0x00, 0xF2, 0xC4, 0x11, 0x23], // piano
    [0x31, 0x61, 0x0E, 0x07, 0xA8, 0x64, 0x70, 0x27], // flute
    [0x32, 0x21, 0x1E, 0x06, 0xE0, 0x76, 0x00, 0x28], // clarinet
    [0x31, 0x22, 0x16, 0x05, 0xE0, 0x71, 0x00, 0x18], // oboe
    [0x21, 0x61, 0x1D, 0x07, 0x82, 0x81, 0x10, 0x07], // trumpet
    [0x23, 0x21, 0x2D, 0x14, 0xA2, 0x72, 0x00, 0x07], // organ
    [0x61, 0x61, 0x1B, 0x06, 0x64, 0x65, 0x10, 0x17], // horn
    [0x41, 0x61, 0x0B, 0x18, 0x85, 0xF7, 0x71, 0x07], // synthesizer
    [0x13, 0x01, 0x83, 0x11, 0xFA, 0xE4, 0x10, 0x04], // harpsichord
    [0x17, 0xC1, 0x24, 0x07, 0xF8, 0xF8, 0x22, 0x12], // vibraphone
    [0x61, 0x50, 0x0C, 0x05, 0xC2, 0xF5, 0x20, 0x42], // synth bass
    [0x01, 0x01, 0x55, 0x03, 0xC9, 0x95, 0x03, 0x02], // acoustic bass
    [0x61, 0x41, 0x89, 0x03, 0xF1, 0xE4, 0x40, 0x13], // electric guitar
    [0x01, 0x01, 0x18, 0x0F, 0xDF, 0xF8, 0x6A, 0x6D], // bass drum
    [0x01, 0x01, 0x00, 0x00, 0xC8, 0xD8, 0xA7, 0x68], // high hat (mod) / snare drum (car)
    [0x05, 0x01, 0x00, 0x00, 0xF8, 0xAA, 0x59, 0x55], // tom-tom (mod) / top cymbal (car)
];

const ML: [f64; 16] = [0.5, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 10.0, 12.0, 12.0, 15.0, 15.0];
const KSL: [f64; 16] = [0.0, 18.0, 24.0, 27.75, 30.0, 32.25, 33.75, 35.25, 36.0, 37.5, 38.25, 39.0, 39.75, 40.5, 41.25, 42.0];
const SIN_BITS: u32 = 10;
const MAX_ATT: f64 = 96.0;

#[derive(Clone, Copy, PartialEq, Default, Debug)]
enum Eg {
    Attack,
    Decay,
    Sustain,
    #[default]
    Release,
}

/// One operator's parameters, from a patch.
#[derive(Clone, Copy, Default)]
struct Params {
    am: bool,
    pm: bool,
    eg: bool,
    kr: bool,
    ml: u8,
    ksl: u8,
    ar: u8,
    dr: u8,
    sl: u8,
    rr: u8,
    half: bool,
}

fn params(p: &[u8; 8], car: bool) -> Params {
    let k = car as usize;
    let b0 = p[k];
    Params {
        am: b0 & 0x80 != 0,
        pm: b0 & 0x40 != 0,
        eg: b0 & 0x20 != 0,
        kr: b0 & 0x10 != 0,
        ml: b0 & 15,
        ksl: p[2 + k] >> 6,
        ar: p[4 + k] >> 4,
        dr: p[4 + k] & 15,
        sl: p[6 + k] >> 4,
        rr: p[6 + k] & 15,
        half: p[3] & if car { 0x10 } else { 0x08 } != 0,
    }
}

state_enum!(Eg { Eg::Attack, Eg::Decay, Eg::Sustain, Eg::Release });

impl StateField for Params {
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.am);
        s.f(&mut self.pm);
        s.f(&mut self.eg);
        s.f(&mut self.kr);
        s.f(&mut self.ml);
        s.f(&mut self.ksl);
        s.f(&mut self.ar);
        s.f(&mut self.dr);
        s.f(&mut self.sl);
        s.f(&mut self.rr);
        s.f(&mut self.half);
    }
}

#[derive(Clone, Copy, Default)]
struct Slot {
    p: Params,
    /// total level (dB): modulator TL or carrier volume
    tl: f64,
    phase: u32,
    eg: Eg,
    att: f64,
    key: bool,
    out: [f64; 2],
}

impl StateField for Slot {
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.p);
        s.f(&mut self.tl);
        s.f(&mut self.phase);
        s.f(&mut self.eg);
        s.f(&mut self.att);
        s.f(&mut self.key);
        s.f(&mut self.out);
    }
}

pub struct Ym2413 {
    regs: [u8; 64],
    addr: u8,
    slots: [Slot; 18],
    sin: Vec<f64>,
    stream: StreamId,
    clock: ClockId,
    rate: f64,
    lfo_am: f64,
    lfo_pm: f64,
    noise: u32,
}

impl Ym2413 {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let clock = bc.clock()?;
        let stream = bc.add_stream(Freq::from_hz(3_579_545.0 / 72.0));
        let n = 1usize << SIN_BITS;
        let sin = (0..n).map(|i| (std::f64::consts::TAU * (i as f64 + 0.5) / n as f64).sin()).collect();
        let mut s = Ym2413 { regs: [0; 64], addr: 0, slots: [Slot::default(); 18], sin, stream, clock, rate: 3_579_545.0 / 72.0, lfo_am: 0.0, lfo_pm: 0.0, noise: 1 };
        for sl in &mut s.slots {
            sl.att = MAX_ATT;
        }
        Ok(s)
    }

    fn rhythm(&self) -> bool {
        self.regs[0x0E] & 0x20 != 0
    }

    fn patch(&self, ch: usize) -> [u8; 8] {
        if self.rhythm() && ch >= 6 {
            return ROM[16 + ch - 6];
        }
        let inst = (self.regs[0x30 + ch] >> 4) as usize;
        if inst == 0 {
            let mut u = [0u8; 8];
            u.copy_from_slice(&self.regs[0..8]);
            u
        } else {
            ROM[inst]
        }
    }

    /// Recompute the parameters of both slots of a channel.
    fn update_channel(&mut self, ch: usize) {
        let p = self.patch(ch);
        let vol = (self.regs[0x30 + ch] & 15) as f64 * 3.0;
        let (m, c) = (ch * 2, ch * 2 + 1);
        self.slots[m].p = params(&p, false);
        self.slots[c].p = params(&p, true);
        self.slots[m].tl = (p[2] & 0x3F) as f64 * 0.75;
        self.slots[c].tl = vol;
        if self.rhythm() && ch >= 7 {
            // high hat and tom-tom take their volume from the upper nibble
            self.slots[m].tl = (self.regs[0x30 + ch] >> 4) as f64 * 3.0;
        }
    }

    fn fnum_block(&self, ch: usize) -> (u32, u32) {
        let f = self.regs[0x10 + ch] as u32 | ((self.regs[0x20 + ch] as u32 & 1) << 8);
        (f, (self.regs[0x20 + ch] as u32 >> 1) & 7)
    }

    fn key(&mut self, s: usize, on: bool) {
        let sl = &mut self.slots[s];
        if on && !sl.key {
            sl.eg = Eg::Attack;
            sl.phase = 0;
        } else if !on && sl.key {
            sl.eg = Eg::Release;
        }
        sl.key = on;
    }

    fn update_keys(&mut self) {
        let r = self.regs[0x0E];
        for ch in 0..9 {
            let k = self.regs[0x20 + ch] & 0x10 != 0;
            if self.rhythm() && ch >= 6 {
                let (mk, ck) = match ch {
                    6 => (r & 0x10 != 0, r & 0x10 != 0),
                    7 => (r & 0x01 != 0, r & 0x08 != 0),
                    _ => (r & 0x04 != 0, r & 0x02 != 0),
                };
                self.key(ch * 2, mk || k);
                self.key(ch * 2 + 1, ck || k);
            } else {
                self.key(ch * 2, k);
                self.key(ch * 2 + 1, k);
            }
        }
    }

    fn write(&mut self, r: u8, v: u8) {
        let r = r & 0x3F;
        self.regs[r as usize] = v;
        match r {
            0x00..=0x07 => {
                for ch in 0..9 {
                    if self.regs[0x30 + ch] >> 4 == 0 {
                        self.update_channel(ch);
                    }
                }
            }
            0x0E => {
                for ch in 6..9 {
                    self.update_channel(ch);
                }
                self.update_keys();
            }
            0x10..=0x18 => {}
            0x20..=0x28 => self.update_keys(),
            0x30..=0x38 => self.update_channel((r - 0x30) as usize),
            _ => {}
        }
    }

    /// Envelope rate index 0..63 for rate `r` (0..15).
    fn rate_index(&self, ch: usize, kr: bool, r: u8) -> f64 {
        if r == 0 {
            return 0.0;
        }
        let (f, b) = self.fnum_block(ch);
        let ks = if kr { (b << 1) | (f >> 8) } else { b >> 1 };
        ((r as u32 * 4 + ks).min(63)) as f64
    }

    fn step_env(&mut self, s: usize) {
        let ch = s / 2;
        let sus_on = self.regs[0x20 + ch] & 0x20 != 0;
        let sl = self.slots[s];
        if sl.eg == Eg::Release && sl.att >= MAX_ATT {
            return;
        }
        let p = sl.p;
        let fs = self.rate;
        let decay = |ri: f64| -> f64 {
            if ri <= 0.0 { 0.0 } else { MAX_ATT / (39.28 * 2f64.powf(1.0 - ri / 4.0) * fs) }
        };
        let mut att = sl.att;
        let mut eg = sl.eg;
        match eg {
            Eg::Attack => {
                let ri = self.rate_index(ch, p.kr, p.ar);
                if ri >= 60.0 {
                    att = 0.0;
                } else if ri > 0.0 {
                    let t = 2.826 * 2f64.powf(1.0 - ri / 4.0) / 6.87;
                    att -= att / (t * fs) + 0.0005;
                }
                if att <= 0.05 {
                    att = 0.0;
                    eg = Eg::Decay;
                }
            }
            Eg::Decay => {
                att += decay(self.rate_index(ch, p.kr, p.dr));
                let target = p.sl as f64 * 3.0;
                if att >= target {
                    att = target;
                    eg = Eg::Sustain;
                }
            }
            Eg::Sustain => {
                if !p.eg {
                    att += decay(self.rate_index(ch, p.kr, p.rr));
                }
            }
            Eg::Release => {
                let r = if sus_on { 5 } else if p.eg { p.rr } else { 7.max(p.rr) };
                att += decay(self.rate_index(ch, p.kr, r));
            }
        }
        self.slots[s].att = att.min(MAX_ATT);
        self.slots[s].eg = eg;
    }

    fn phase_inc(&self, s: usize) -> u32 {
        let ch = s / 2;
        let (f, b) = self.fnum_block(ch);
        let p = self.slots[s].p;
        let mut inc = f as f64 * 2f64.powi(b as i32 - 1) / (1u32 << 18) as f64 * ML[p.ml as usize];
        if p.pm {
            inc *= 1.0 + self.lfo_pm;
        }
        (inc * 4294967296.0) as u32
    }

    fn total_att(&self, s: usize) -> f64 {
        let ch = s / 2;
        let sl = &self.slots[s];
        let (f, b) = self.fnum_block(ch);
        let ksl = if sl.p.ksl == 0 {
            0.0
        } else {
            let base = (KSL[(f >> 5) as usize] - 6.0 * (7 - b) as f64).max(0.0);
            base * [0.0, 0.25, 0.5, 1.0][sl.p.ksl as usize]
        };
        let am = if sl.p.am { self.lfo_am } else { 0.0 };
        sl.att + sl.tl + ksl + am
    }

    fn wave(&self, phase: u32, half: bool) -> f64 {
        let v = self.sin[(phase >> (32 - SIN_BITS)) as usize];
        if half && v < 0.0 { 0.0 } else { v }
    }

    fn op(&mut self, s: usize, modulation: f64) -> f64 {
        let att = self.total_att(s);
        let sl = self.slots[s];
        let off = (modulation * 4294967296.0) as i64 as u32;
        let v = if att >= MAX_ATT { 0.0 } else { self.wave(sl.phase.wrapping_add(off), sl.p.half) * 10f64.powf(-att / 20.0) };
        v
    }

    fn sample(&mut self, t: f64) -> f64 {
        self.lfo_am = (1.0 + (t * std::f64::consts::TAU * 3.7).sin()) * 0.5 * 4.8;
        self.lfo_pm = (t * std::f64::consts::TAU * 6.4).sin() * 0.0081;
        for s in 0..18 {
            self.step_env(s);
        }
        // noise for the rhythm section
        let bit = ((self.noise >> 22) ^ (self.noise >> 8)) & 1;
        self.noise = ((self.noise << 1) | bit) & 0x7F_FFFF;
        let noise = self.noise & 1 != 0;
        let mut out = 0.0;
        let channels = if self.rhythm() { 6 } else { 9 };
        for ch in 0..channels {
            let (m, c) = (ch * 2, ch * 2 + 1);
            let fb = (self.patch(ch)[3] & 7) as i32;
            let fbmod = if fb == 0 { 0.0 } else { (self.slots[m].out[0] + self.slots[m].out[1]) * 0.5 * 2f64.powi(fb - 7) };
            let mv = self.op(m, fbmod);
            self.slots[m].out = [self.slots[m].out[1], mv];
            out += self.op(c, mv * 2.0);
        }
        if self.rhythm() {
            // bass drum: a normal FM channel, twice as loud
            let fb = (ROM[16][3] & 7) as i32;
            let fbmod = (self.slots[12].out[0] + self.slots[12].out[1]) * 0.5 * 2f64.powi(fb - 7);
            let mv = self.op(12, fbmod);
            self.slots[12].out = [self.slots[12].out[1], mv];
            out += self.op(13, mv * 2.0) * 2.0;
            let p7 = self.slots[14].phase;
            let p8 = self.slots[17].phase;
            let a = |me: &Self, s: usize| -> f64 { let x = me.total_att(s); if x >= MAX_ATT { 0.0 } else { 10f64.powf(-x / 20.0) } };
            // high hat: square waves of two operators' phases, with noise
            let sq = ((p7 >> 31) ^ (p8 >> 30)) & 1 != 0;
            let hh = if sq ^ noise { 1.0 } else { -1.0 } * 0.6;
            out += hh * a(self, 14) * 2.0;
            // snare drum: the high hat operator's phase with noise
            let sd = if (p7 >> 31 != 0) ^ noise { 1.0 } else { -1.0 } * 0.7;
            out += sd * a(self, 15) * 2.0;
            // tom-tom: a plain sine
            out += self.wave(self.slots[16].phase, false) * a(self, 16) * 2.0;
            // top cymbal: square of the two phases
            let cy = if ((p7 >> 29) ^ (p8 >> 31)) & 1 != 0 { 1.0 } else { -1.0 } * 0.5;
            out += cy * a(self, 17) * 2.0;
        }
        for s in 0..18 {
            let inc = self.phase_inc(s);
            self.slots[s].phase = self.slots[s].phase.wrapping_add(inc);
        }
        out
    }

    fn render(&mut self, until: Time, ctx: &mut Ctx) {
        let n = ctx.stream_due(self.stream, until);
        let t0 = until as f64 / emu_core::SEC as f64 - n as f64 / self.rate;
        for i in 0..n {
            let v = (self.sample(t0 + i as f64 / self.rate) * 0.09) as f32;
            ctx.stream_push(self.stream, v, v);
        }
    }
}

impl Device for Ym2413 {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.on_clock_change(ctx);
        let now = ctx.now();
        self.render(now, ctx);
        self.regs = [0; 64];
        for s in &mut self.slots {
            *s = Slot { att: MAX_ATT, ..Default::default() };
        }
        for ch in 0..9 {
            self.update_channel(ch);
        }
    }
    fn io_regs(&self) -> u32 {
        2
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        if reg == 0 {
            self.addr = v;
        } else {
            let now = ctx.now();
            self.render(now, ctx);
            self.write(self.addr, v);
        }
    }
    fn on_clock_change(&mut self, ctx: &mut Ctx) {
        let f = ctx.clock_freq(self.clock);
        if !f.is_stopped() {
            self.rate = f.hz() / 72.0;
            ctx.set_stream_rate(self.stream, Freq(f.0 / 72));
        }
    }
    fn sound_update(&mut self, until: Time, ctx: &mut Ctx) {
        self.render(until, ctx);
    }
    fn debug_state(&self) -> String {
        format!("addr={:02X} r0E={:02X} f={:02X?} k={:02X?} v={:02X?}", self.addr, self.regs[0x0E], &self.regs[0x10..0x19], &self.regs[0x20..0x29], &self.regs[0x30..0x39])
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.regs);
        s.f(&mut self.addr);
        s.f(&mut self.slots);
        s.f(&mut self.lfo_am);
        s.f(&mut self.lfo_pm);
        s.f(&mut self.noise);
    }
}

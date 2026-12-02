//! TI SN76489(AN) programmable sound generator: three square-wave tones and a noise
//! channel, each with a 4-bit attenuator. Several chips can share one device so a
//! port can write to all of them at once (the MZ-1500 writes both of its PSGs
//! through one port and each through its own).
//!
//! regs:    0 = every chip, 1.. = chip 0, chip 1, ...
//! params:  chips (1), pan = [p0, p1, ...] (-1 left .. 0 centre .. 1 right per chip),
//!          volume; the chip clock is the device's clock domain (3.579545 MHz typical)

use emu_core::audio::StreamId;
use emu_core::state::StateField;
use emu_core::{BuildCtx, ClockId, Ctx, Device, Freq, StateIo, Time};

/// Chip clocks per output sample: the tone counters step every 16 clocks; four
/// of those steps are averaged into one sample (about 56 kHz at 3.58 MHz).
const STEPS: u32 = 4;

#[derive(Clone)]
struct Psg {
    period: [u16; 3],
    count: [u16; 3],
    out: [bool; 3],
    atten: [u8; 4],
    noise_ctl: u8,
    noise_count: u16,
    noise_flip: bool,
    lfsr: u16,
    latched: usize,
    gain: (f32, f32),
}

impl Psg {
    fn new(pan: f32) -> Psg {
        let pan = pan.clamp(-1.0, 1.0);
        Psg {
            period: [0; 3],
            count: [0; 3],
            out: [false; 3],
            atten: [15; 4],
            noise_ctl: 0,
            noise_count: 0,
            noise_flip: false,
            lfsr: 0x4000,
            latched: 0,
            gain: ((1.0 - pan).min(1.0), (1.0 + pan).min(1.0)),
        }
    }

    fn write(&mut self, v: u8) {
        if v & 0x80 != 0 {
            let reg = ((v >> 4) & 7) as usize;
            self.latched = reg;
            self.set(reg, (v & 0x0F) as u16, false);
        } else {
            self.set(self.latched, (v & 0x3F) as u16, true);
        }
    }

    fn set(&mut self, reg: usize, d: u16, high: bool) {
        let ch = reg >> 1;
        if reg & 1 == 1 {
            self.atten[ch] = (d & 0x0F) as u8;
        } else if ch < 3 {
            self.period[ch] = if high { (self.period[ch] & 0x0F) | (d << 4) } else { (self.period[ch] & 0x3F0) | d };
        } else {
            self.noise_ctl = (d & 7) as u8;
            self.lfsr = 0x4000;
        }
    }

    fn noise_period(&self) -> u16 {
        match self.noise_ctl & 3 {
            0 => 0x10,
            1 => 0x20,
            2 => 0x40,
            _ => self.period[2].max(1),
        }
    }

    /// One step of the divide-by-16 clock; returns the four channel levels (0/1).
    fn step(&mut self, acc: &mut [f32; 4]) {
        for c in 0..3 {
            let p = self.period[c];
            if p <= 1 {
                // too fast to hear: the output stays high (used to play samples
                // through the attenuator)
                self.out[c] = true;
            } else {
                if self.count[c] == 0 {
                    self.count[c] = p;
                    self.out[c] = !self.out[c];
                }
                self.count[c] -= 1;
            }
            if self.out[c] {
                acc[c] += 1.0;
            }
        }
        if self.noise_count == 0 {
            self.noise_count = self.noise_period();
            self.noise_flip = !self.noise_flip;
            if self.noise_flip {
                let fb = if self.noise_ctl & 4 != 0 { (self.lfsr ^ (self.lfsr >> 1)) & 1 } else { self.lfsr & 1 };
                self.lfsr = (self.lfsr >> 1) | (fb << 14);
            }
        }
        self.noise_count -= 1;
        if self.lfsr & 1 != 0 {
            acc[3] += 1.0;
        }
    }
}

impl StateField for Psg {
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.period);
        s.f(&mut self.count);
        s.f(&mut self.out);
        s.f(&mut self.atten);
        s.f(&mut self.noise_ctl);
        s.f(&mut self.noise_count);
        s.f(&mut self.noise_flip);
        s.f(&mut self.lfsr);
        s.f(&mut self.latched);
    }
}

pub struct Sn76489 {
    chips: Vec<Psg>,
    stream: StreamId,
    clock: ClockId,
    amp: [f32; 16],
}

impl Sn76489 {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let n = bc.int("chips", 1).clamp(1, 8) as usize;
        let pan: Vec<f32> = bc.table.get("pan").and_then(|v| v.as_array()).map(|a| a.iter().map(|x| x.as_float().or(x.as_integer().map(|i| i as f64)).unwrap_or(0.0) as f32).collect()).unwrap_or_default();
        let clock = bc.clock()?;
        // the real rate is set at reset, once the clock domain is known
        let stream = bc.add_stream(Freq::from_hz(3_579_545.0 / 16.0 / STEPS as f64));
        let mut amp = [0.0; 16];
        for (i, a) in amp.iter_mut().enumerate().take(15) {
            // 2 dB per step; four channels of a chip together reach 1.0
            *a = 0.25 * 10f32.powf(-(i as f32) * 2.0 / 20.0);
        }
        Ok(Sn76489 { chips: (0..n).map(|i| Psg::new(pan.get(i).copied().unwrap_or(0.0))).collect(), stream, clock, amp })
    }

    fn render(&mut self, until: Time, ctx: &mut Ctx) {
        let n = ctx.stream_due(self.stream, until);
        for _ in 0..n {
            let (mut l, mut r) = (0.0, 0.0);
            for p in &mut self.chips {
                let mut acc = [0.0f32; 4];
                for _ in 0..STEPS {
                    p.step(&mut acc);
                }
                let mut v = 0.0;
                for c in 0..4 {
                    // bipolar square wave around zero
                    v += self.amp[p.atten[c] as usize] * (acc[c] / STEPS as f32 * 2.0 - 1.0);
                }
                l += v * p.gain.0;
                r += v * p.gain.1;
            }
            ctx.stream_push(self.stream, l * 0.5, r * 0.5);
        }
    }
}

impl Device for Sn76489 {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.on_clock_change(ctx);
        let now = ctx.now();
        self.render(now, ctx);
        for p in &mut self.chips {
            let gain = p.gain;
            *p = Psg::new(0.0);
            p.gain = gain;
        }
    }
    fn io_regs(&self) -> u32 {
        self.chips.len() as u32 + 1
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        let now = ctx.now();
        self.render(now, ctx);
        if reg == 0 {
            self.chips.iter_mut().for_each(|p| p.write(v));
        } else if let Some(p) = self.chips.get_mut(reg as usize - 1) {
            p.write(v);
        }
    }
    fn on_clock_change(&mut self, ctx: &mut Ctx) {
        let f = ctx.clock_freq(self.clock);
        if !f.is_stopped() {
            ctx.set_stream_rate(self.stream, Freq(f.0 / (16 * STEPS as u64)));
        }
    }
    fn sound_update(&mut self, until: Time, ctx: &mut Ctx) {
        self.render(until, ctx);
    }

    fn state(&mut self, s: &mut StateIo) {
        s.slice(&mut self.chips);
    }
}

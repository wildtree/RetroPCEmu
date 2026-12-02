//! Audio streams and the output mixer.
//!
//! Each sound device owns a stream at its native sample rate. Samples carry exact
//! timestamps (via the same integer clock math as CPUs), and the mixer resamples every
//! stream to the host rate with linear interpolation. The host only ever sees
//! interleaved stereo `f32` at the rate it asked for.

use crate::state::StateIo;
use crate::time::{Freq, Time};
use std::collections::VecDeque;

pub type StreamId = u32;

pub struct Stream {
    pub name: String,
    pub rate: Freq,
    pub volume: f32,
    epoch: Time,
    generated: u64,
    buf: VecDeque<[f32; 2]>,
    buf_start: u64,
    hold: [f32; 2],
}

impl Stream {
    /// Samples (with timestamp <= t) that still need to be generated.
    pub fn due(&self, t: Time) -> usize {
        if t < self.epoch || self.rate.is_stopped() {
            return 0;
        }
        let total = self.rate.time_to_cycles(t - self.epoch) + 1;
        total.saturating_sub(self.generated) as usize
    }
    /// Timestamp of the next sample to be generated.
    pub fn next_time(&self) -> Time {
        self.epoch.saturating_add(self.rate.cycles_to_time(self.generated))
    }
    pub fn push(&mut self, l: f32, r: f32) {
        self.buf.push_back([l, r]);
        self.generated += 1;
    }
    fn restart(&mut self, at: Time, rate: Freq) {
        if let Some(s) = self.buf.back() {
            self.hold = *s;
        }
        self.buf.clear();
        self.rate = rate;
        self.epoch = at;
        self.generated = 0;
        self.buf_start = 0;
    }
    /// A sound device paces itself by what its stream still owes ([`due`](Self::due)),
    /// so a snapshot has to put that bookkeeping back or the chip would come back
    /// a few samples out of step. The samples waiting to be mixed are not kept:
    /// the host has long since played them.
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.rate);
        s.f(&mut self.epoch);
        s.f(&mut self.generated);
        s.f(&mut self.hold);
        if s.loading() {
            self.buf.clear();
            self.buf_start = self.generated;
        }
    }

    fn sample_at(&mut self, t: Time) -> [f32; 2] {
        if t < self.epoch || self.rate.is_stopped() {
            return self.hold;
        }
        let dt = (t - self.epoch) as u128 * self.rate.0 as u128;
        const D: u128 = 1_000_000_000_000_000;
        let i = (dt / D) as u64;
        let frac = ((dt % D) as f64 / D as f64) as f32;
        // drop consumed samples
        while self.buf_start < i && self.buf.len() > 1 {
            self.hold = self.buf.pop_front().unwrap();
            self.buf_start += 1;
        }
        let k = i.saturating_sub(self.buf_start) as usize;
        match (self.buf.get(k), self.buf.get(k + 1)) {
            (Some(a), Some(b)) => [a[0] + (b[0] - a[0]) * frac, a[1] + (b[1] - a[1]) * frac],
            (Some(a), None) => *a,
            _ => self.hold,
        }
    }
}

pub struct Audio {
    pub streams: Vec<Stream>,
    pub out_rate: Freq,
    pub master_volume: f32,
    out_epoch: Time,
    out_generated: u64,
    pub out: Vec<f32>,
    /// Cap on buffered host samples (frames) so an idle host cannot grow memory forever.
    pub max_buffer: usize,
}

impl Default for Audio {
    fn default() -> Self {
        Audio {
            streams: vec![],
            out_rate: Freq::from_hz(48000.0),
            master_volume: 1.0,
            out_epoch: 0,
            out_generated: 0,
            out: vec![],
            max_buffer: 48000,
        }
    }
}

impl Audio {
    pub fn add_stream(&mut self, name: &str, rate: Freq, volume: f32, now: Time) -> StreamId {
        let id = self.streams.len() as StreamId;
        self.streams.push(Stream {
            name: name.to_string(),
            rate,
            volume,
            epoch: now,
            generated: 0,
            buf: VecDeque::new(),
            buf_start: 0,
            hold: [0.0; 2],
        });
        id
    }

    pub fn set_stream_rate(&mut self, id: StreamId, rate: Freq, now: Time) {
        let s = &mut self.streams[id as usize];
        if s.rate != rate {
            s.restart(now, rate);
        }
    }

    /// What each stream has generated so far, which is how its device knows how
    /// much sound it still owes.
    pub fn state(&mut self, s: &mut StateIo) {
        let mut n = self.streams.len() as u32;
        s.f(&mut n);
        if s.loading() && n as usize != self.streams.len() {
            s.fail("snapshot: the machine has a different number of sound streams");
            return;
        }
        for st in self.streams.iter_mut() {
            st.state(s);
        }
    }

    /// Start the host's side of the mixer again at `now`, throwing away what was
    /// buffered: for after a snapshot has been loaded and emulated time jumped.
    /// The streams themselves keep the position their devices expect.
    pub fn rebase_output(&mut self, now: Time) {
        self.out_epoch = now;
        self.out_generated = 0;
        self.out.clear();
    }

    pub fn set_out_rate(&mut self, hz: f64, now: Time) {
        self.out_rate = Freq::from_hz(hz);
        self.out_epoch = now;
        self.out_generated = 0;
        self.max_buffer = hz as usize;
    }

    /// Produce host samples up to time `t` (all streams must be generated up to `t`).
    pub fn mix_until(&mut self, t: Time) {
        if t < self.out_epoch {
            return;
        }
        let total = self.out_rate.time_to_cycles(t - self.out_epoch) + 1;
        while self.out_generated < total {
            let ts = self.out_epoch + self.out_rate.cycles_to_time(self.out_generated);
            let (mut l, mut r) = (0.0f32, 0.0f32);
            for s in &mut self.streams {
                let v = s.sample_at(ts);
                l += v[0] * s.volume;
                r += v[1] * s.volume;
            }
            self.out.push((l * self.master_volume).clamp(-1.0, 1.0));
            self.out.push((r * self.master_volume).clamp(-1.0, 1.0));
            self.out_generated += 1;
        }
        let max = self.max_buffer * 2;
        if self.out.len() > max {
            let drop = self.out.len() - max;
            self.out.drain(..drop);
        }
        // keep the u128 math small over very long sessions
        if self.out_generated > 1 << 32 {
            self.out_epoch += self.out_rate.cycles_to_time(self.out_generated);
            self.out_generated = 0;
        }
    }
}

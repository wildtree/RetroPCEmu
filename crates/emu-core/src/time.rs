//! Global time base. All scheduling happens in picoseconds (u64 ≈ 213 days).
//! Clock domains convert between their own cycles and global time with
//! 128-bit integer math, so arbitrary (and runtime-changeable) clock rates
//! never accumulate drift.

pub type Time = u64;

pub const NS: Time = 1_000;
pub const US: Time = 1_000_000;
pub const MS: Time = 1_000_000_000;
pub const SEC: Time = 1_000_000_000_000;

/// Frequency in millihertz (so fractional rates like 3.579545 MHz are exact enough).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Freq(pub u64);

const PS_MHZ: u128 = 1_000_000_000_000_000; // ps per second * 1000 (mHz)

impl Freq {
    pub const STOPPED: Freq = Freq(0);
    pub fn from_hz(hz: f64) -> Freq {
        Freq((hz * 1000.0).round().max(0.0) as u64)
    }
    pub fn hz(self) -> f64 {
        self.0 as f64 / 1000.0
    }
    pub fn is_stopped(self) -> bool {
        self.0 == 0
    }
    /// Duration of `cycles` cycles.
    pub fn cycles_to_time(self, cycles: u64) -> Time {
        if self.0 == 0 {
            return Time::MAX;
        }
        let t = (cycles as u128 * PS_MHZ) / self.0 as u128;
        t.min(Time::MAX as u128) as Time
    }
    /// Duration of `cycles` cycles, rounded up: at this time at least `cycles` whole
    /// cycles have elapsed (use for scheduling, so converting back never falls short).
    pub fn cycles_to_time_ceil(self, cycles: u64) -> Time {
        if self.0 == 0 {
            return Time::MAX;
        }
        let t = (cycles as u128 * PS_MHZ).div_ceil(self.0 as u128);
        t.min(Time::MAX as u128) as Time
    }
    /// Number of whole cycles that fit in `t`.
    pub fn time_to_cycles(self, t: Time) -> u64 {
        ((t as u128 * self.0 as u128) / PS_MHZ) as u64
    }
    /// Number of cycles needed to reach or pass `t` (ceil).
    pub fn time_to_cycles_ceil(self, t: Time) -> u64 {
        if self.0 == 0 {
            return 0;
        }
        ((t as u128 * self.0 as u128 + PS_MHZ - 1) / PS_MHZ) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ceil_time_round_trips() {
        // scheduling at cycles_to_time_ceil(n) must see at least n cycles elapsed
        for hz in [15611.0, 886724.0, 3993600.0, 3546894.0, 7987200.0, 55466.67] {
            let f = Freq::from_hz(hz);
            for n in [1u64, 2, 3, 60, 61, 1000, 123_457, 10_000_019] {
                assert!(f.time_to_cycles(f.cycles_to_time_ceil(n)) >= n, "{} Hz, {} cycles", hz, n);
                assert!(f.time_to_cycles(f.cycles_to_time(n)) <= n);
            }
        }
    }
}

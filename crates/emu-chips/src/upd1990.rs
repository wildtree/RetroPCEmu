//! NEC uPD1990A / uPD4990A serial calendar clock.
//!
//! inputs:  cmd (C0..C2 in bits 0-2), din, stb (rising edge executes cmd), clk (rising edge shifts)
//! outputs: dout
//! params:  variant ("1990" or "4990"),
//!          time_source ("host": the host's clock, read live; "emulated": starts at the host
//!          time at power-on and then advances with emulated time, so pausing or
//!          fast-forwarding the machine moves it accordingly),
//!          utc_offset_hours (time zone; default: the host's local time zone)
//!
//! The 4990A adds a serial command mode: four command bits are clocked in through DIN (in
//! any mode) and executed by a strobe with C2-C0 = 7. Its time register then has the year
//! too (48 bits); with the 1990A's commands on C2-C0 it has the 1990A's 40.
//! Setting the time from the program keeps an offset to the clock above, so the set
//! time keeps running; the battery keeps that offset.

use emu_core::{BuildCtx, Ctx, Device, SigId, StateIo};

pub struct Upd1990 {
    cmd: SigId,
    din: SigId,
    dout: SigId,
    shift: u64,
    mode: u8,
    stb: bool,
    clk: bool,
    utc_offset: i64,
    adjust: i64,
    emulated: bool,
    /// host time (s) at power-on, for the emulated clock
    boot: i64,
    is4990: bool,
    cmdreg: u8,
}

pub(crate) fn host_unix_time() -> i64 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
    }
    #[cfg(target_arch = "wasm32")]
    {
        (js_sys::Date::now() / 1000.0) as i64
    }
}

/// The host's local time-zone offset from UTC in seconds.
pub(crate) fn host_utc_offset() -> i64 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use chrono::Offset;
        chrono::Local::now().offset().fix().local_minus_utc() as i64
    }
    #[cfg(target_arch = "wasm32")]
    {
        // minutes behind UTC
        -(js_sys::Date::new_0().get_timezone_offset() as i64) * 60
    }
}

fn bcd(v: i64) -> u64 {
    (((v / 10) << 4) | (v % 10)) as u64
}
fn from_bcd(v: u64) -> i64 {
    ((v >> 4) * 10 + (v & 15)) as i64
}

/// days since 1970-01-01 -> (y, m, d)
pub(crate) fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub(crate) fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// `mode`: the command came serially (4990A)
const SERIAL: u8 = 0x10;

impl Upd1990 {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        // edge detection starts from "low"; the ids are only needed for notifications
        bc.input_listen("stb", 0, 0);
        bc.input_listen("clk", 0, 1);
        Ok(Upd1990 {
            cmd: bc.input("cmd", 0),
            din: bc.input("din", 0),
            dout: bc.output("dout"),
            shift: 0,
            mode: 0,
            stb: false,
            clk: false,
            utc_offset: match bc.table.get("utc_offset_hours") {
                Some(v) => v.as_integer().map(|h| h * 3600).or_else(|| v.as_float().map(|h| (h * 3600.0) as i64)).unwrap_or(0),
                None => host_utc_offset(),
            },
            adjust: 0,
            emulated: match bc.str("time_source").unwrap_or("host") {
                "host" => false,
                "emulated" => true,
                other => return Err(format!("upd1990: time_source must be \"host\" or \"emulated\", not \"{}\"", other)),
            },
            boot: host_unix_time(),
            is4990: bc.str("variant") == Some("4990"),
            cmdreg: 0,
        })
    }

    /// Local time (seconds since 1970) as the clock chip counts it; `emu_s` is the
    /// emulated time since power-on.
    fn local_now(&self, emu_s: i64) -> i64 {
        let base = if self.emulated { self.boot + emu_s } else { host_unix_time() };
        base + self.utc_offset + self.adjust
    }

    fn load_time(&mut self, emu_s: i64) {
        let t = self.local_now(emu_s);
        let days = t.div_euclid(86400);
        let secs = t.rem_euclid(86400);
        let (y, m, d) = civil(days);
        let wday = (days + 4).rem_euclid(7); // 1970-01-01 was a Thursday
        self.shift = bcd(secs % 60)
            | bcd(secs / 60 % 60) << 8
            | bcd(secs / 3600) << 16
            | bcd(d) << 24
            | (wday as u64) << 32
            | (m as u64) << 36;
        if self.mode & SERIAL != 0 {
            self.shift |= bcd(y.rem_euclid(100)) << 40;
        }
    }

    fn set_time(&mut self, emu_s: i64) {
        let s = self.shift;
        let sec = from_bcd(s & 0xFF);
        let min = from_bcd((s >> 8) & 0xFF);
        let hour = from_bcd((s >> 16) & 0xFF);
        let day = from_bcd((s >> 24) & 0xFF).max(1);
        let month = ((s >> 36) & 0xF) as i64;
        let now = self.local_now(emu_s);
        let (mut y, _, _) = civil(now.div_euclid(86400));
        if self.mode & SERIAL != 0 {
            // two-digit year: 80-99 = 19xx, 00-79 = 20xx
            let yy = from_bcd((s >> 40) & 0xFF);
            y = if yy >= 80 { 1900 + yy } else { 2000 + yy };
        }
        let target = days_from_civil(y, month.clamp(1, 12), day) * 86400 + hour * 3600 + min * 60 + sec;
        self.adjust += target - now;
    }
}

impl Device for Upd1990 {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.mode = 0;
        ctx.set_signal(self.dout, 0);
    }
    fn on_signal(&mut self, input: u32, value: u32, ctx: &mut Ctx) {
        let rising;
        if input == 0 {
            rising = value != 0 && !self.stb;
            self.stb = value != 0;
            if rising {
                self.mode = (ctx.signal(self.cmd) & 7) as u8;
                if self.mode == 7 && self.is4990 {
                    self.mode = self.cmdreg & 0x0F | SERIAL;
                }
                match self.mode & !SERIAL {
                    2 => {
                        self.set_time((ctx.now() / emu_core::SEC) as i64);
                        self.mode = 1 | self.mode & SERIAL;
                    }
                    3 => {
                        // load only; shifting starts with the shift command
                        self.load_time((ctx.now() / emu_core::SEC) as i64);
                    }
                    _ => {}
                }
            }
        } else {
            rising = value != 0 && !self.clk;
            self.clk = value != 0;
            if rising {
                let mut din = (ctx.signal(self.din) & 1) as u64;
                let through = (self.cmdreg & 1) as u64;
                if self.is4990 {
                    self.cmdreg = (self.cmdreg >> 1) | ((din as u8) << 3);
                }
                if self.mode & !SERIAL == 1 {
                    if self.mode & SERIAL != 0 {
                        // through the command register: the time, then the command to set it
                        din = through;
                    }
                    let top = if self.mode & SERIAL != 0 { 47 } else { 39 };
                    self.shift = (self.shift >> 1) | (din << top);
                }
            }
        }
        let out = if matches!(self.mode & !SERIAL, 1 | 3) { (self.shift & 1) as u32 } else { 0 };
        ctx.set_signal(self.dout, out);
    }
    fn debug_state(&self) -> String {
        format!("mode={} cmdreg={:X} shift={:013X} stb={} clk={}", self.mode, self.cmdreg, self.shift, self.stb, self.clk)
    }

    fn battery(&mut self, s: &mut StateIo) {
        s.f(&mut self.adjust);
    }
    fn battery_label(&self) -> [&'static str; 2] {
        ["Clock", "時計"]
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.shift);
        s.f(&mut self.mode);
        s.f(&mut self.stb);
        s.f(&mut self.clk);
        s.f(&mut self.adjust);
        s.f(&mut self.boot);
        s.f(&mut self.cmdreg);
    }
}

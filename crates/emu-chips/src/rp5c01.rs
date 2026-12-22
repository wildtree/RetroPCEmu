//! Ricoh RP5C01 real-time clock with 26 nibbles of battery-backed RAM.
//!
//! regs:    0 = register number (w), 1 = data (r/w; 4 bits, reads with the upper
//!          bits set); with `direct = true` (the RP5C15, as the X68000 has it)
//!          regs 0-15 are the chip's registers themselves
//! params:  utc_offset_hours (default: the host's time zone), direct (false)
//!
//! Register 0Dh selects one of four blocks: 0 = time (seconds to years), 1 = alarm,
//! 12/24-hour select and leap-year counter, 2 and 3 = RAM. The time runs from the
//! host's clock; setting it keeps an offset from there. The battery keeps that offset
//! and blocks 1-3.

use crate::upd1990::{civil, days_from_civil, host_unix_time, host_utc_offset};
use emu_core::{BuildCtx, Ctx, Device, StateIo};

pub struct Rp5c01 {
    direct: bool,
    addr: u8,
    mode: u8,
    blocks: [[u8; 13]; 4],
    utc_offset: i64,
    adjust: i64,
}

/// Fields of a local time: sec, min, hour, day of week, day, month, year.
struct Fields {
    sec: i64,
    min: i64,
    hour: i64,
    dow: i64,
    day: i64,
    month: i64,
    year: i64,
}

fn fields(t: i64) -> Fields {
    let days = t.div_euclid(86400);
    let s = t.rem_euclid(86400);
    let (y, m, d) = civil(days);
    Fields { sec: s % 60, min: s / 60 % 60, hour: s / 3600, dow: (days + 4).rem_euclid(7), day: d, month: m, year: y }
}

fn from_fields(f: &Fields) -> i64 {
    days_from_civil(f.year, f.month.clamp(1, 12), f.day.clamp(1, 31)) * 86400 + f.hour.clamp(0, 23) * 3600 + f.min.clamp(0, 59) * 60 + f.sec.clamp(0, 59)
}

impl Rp5c01 {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let utc_offset = match bc.table.get("utc_offset_hours") {
            Some(v) => (v.as_float().or(v.as_integer().map(|i| i as f64)).unwrap_or(0.0) * 3600.0) as i64,
            None => host_utc_offset(),
        };
        let mut blocks = [[0u8; 13]; 4];
        blocks[1][0x0A] = 1; // 24-hour clock
        Ok(Rp5c01 { direct: bc.bool("direct", false), addr: 0, mode: 0, blocks, utc_offset, adjust: 0 })
    }

    fn now(&self) -> i64 {
        host_unix_time() + self.utc_offset + self.adjust
    }

    fn h24(&self) -> bool {
        self.blocks[1][0x0A] & 1 != 0
    }

    fn time_reg(&self, r: usize) -> u8 {
        let f = fields(self.now());
        let (h, pm) = if self.h24() { (f.hour, false) } else { ((f.hour + 11) % 12 + 1, f.hour >= 12) };
        let y = (f.year - 1980).rem_euclid(100);
        (match r {
            0 => f.sec % 10,
            1 => f.sec / 10,
            2 => f.min % 10,
            3 => f.min / 10,
            4 => h % 10,
            5 => h / 10 | if pm { 2 } else { 0 },
            6 => f.dow,
            7 => f.day % 10,
            8 => f.day / 10,
            9 => f.month % 10,
            10 => f.month / 10,
            11 => y % 10,
            _ => y / 10,
        }) as u8
    }

    fn set_time_reg(&mut self, r: usize, v: u8) {
        let mut f = fields(self.now());
        let v = v as i64;
        let set = |x: i64, ones: bool| if ones { x / 10 * 10 + v } else { v * 10 + x % 10 };
        match r {
            0 | 1 => f.sec = set(f.sec, r == 0),
            2 | 3 => f.min = set(f.min, r == 2),
            4 => f.hour = set(f.hour % if self.h24() { 100 } else { 12 }, true) + if !self.h24() && f.hour >= 12 { 12 } else { 0 },
            5 => {
                if self.h24() {
                    f.hour = (v & 3) * 10 + f.hour % 10;
                } else {
                    f.hour = (v & 1) * 10 + f.hour % 10 % 12 + if v & 2 != 0 { 12 } else { 0 };
                }
            }
            6 => return,
            7 | 8 => f.day = set(f.day, r == 7),
            9 | 10 => f.month = set(f.month, r == 9),
            _ => {
                let y = set((f.year - 1980).rem_euclid(100), r == 11);
                f.year = 1980 + y;
            }
        }
        let t = from_fields(&f);
        self.adjust += t - self.now();
    }
}

impl Device for Rp5c01 {
    fn io_regs(&self) -> u32 {
        if self.direct { 16 } else { 2 }
    }
    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        if self.direct && reg & 0x100 == 0 {
            self.addr = reg as u8 & 15;
            return self.io_read(1 | 0x100, ctx);
        }
        if reg == 0 {
            return 0xFF;
        }
        let r = (self.addr & 15) as usize;
        let block = (self.mode & 3) as usize;
        let v = match r {
            0x0D => self.mode,
            0x0E | 0x0F => 0x0F,
            _ if block == 0 => self.time_reg(r),
            _ if block == 1 && r == 0x0B => (fields(self.now()).year & 3) as u8,
            _ => self.blocks[block][r],
        };
        0xF0 | (v & 15)
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        if self.direct && reg & 0x100 == 0 {
            self.addr = reg as u8 & 15;
            return self.io_write(1 | 0x100, v, ctx);
        }
        if reg == 0 {
            self.addr = v & 15;
            return;
        }
        let r = (self.addr & 15) as usize;
        let v = v & 15;
        let block = (self.mode & 3) as usize;
        match r {
            0x0D => self.mode = v,
            0x0E | 0x0F => {}
            _ if block == 0 => self.set_time_reg(r, v),
            _ => self.blocks[block][r] = v,
        }
    }
    fn debug_state(&self) -> String {
        format!("addr={:X} mode={:X} ram2={:X?} ram3={:X?}", self.addr, self.mode, self.blocks[2], self.blocks[3])
    }

    fn battery(&mut self, s: &mut StateIo) {
        s.f(&mut self.blocks);
        s.f(&mut self.adjust);
    }
    fn battery_label(&self) -> [&'static str; 2] {
        ["Clock", "時計"]
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.addr);
        s.f(&mut self.mode);
        s.f(&mut self.blocks);
        s.f(&mut self.adjust);
    }
}

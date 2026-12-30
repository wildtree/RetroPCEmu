//! The software DIP switches of the later PC-98s, their time stamp counter and their
//! CPU speed register.
//!
//! From the PC-9801FA on the DIP switches are registers, two banks of twelve bytes at
//! 841Eh, 851Eh ... 8F1Eh, kept by the battery: neither a reset nor the power touches
//! them. The start-up test (ITF) checks that each has an odd number of ones, and if one has
//! not, says "SET THE SOFTWARE DIP-SWITCH" and writes the factory settings. The hardware
//! takes some bits from there: this device gives the bytes of the first bank as signals,
//! and the machine definition picks the bits. (What they mean:
//! UNDOCUMENTED 9801/9821 Vol. 2,
//! https://www.webtech.co.jp/company/doc/undocumented_mem/io_sdip.txt)
//!
//! The time stamp (5Ch-5Fh, io_tstmp.txt there) counts 307.2kHz from the reset: 24 bits,
//! of which 5Ch reads bits 15-0 and 5Eh bits 23-8. A write to 5Fh holds the CPU for 0.6
//! microseconds.
//!
//! 534h holds the CPU's speed in bit 0 (1: middle or low). The clock changes with the CPU
//! stopped, and a reset starts it again: the BIOS and the ITF write the bit and wait for
//! that in a HLT. (After the BIOS restarts the machine, by a jump to FFFFh:0, the ITF goes
//! on only that way.) Here the speed stays the same.
//!
//! regs:    0-11 the switches (841Eh + 100h * n), 12 bank (8F1Fh, w: 80h the first, C0h
//!          the second), 13-16 the time stamp (5Ch-5Fh), 17 the CPU's speed (534h)
//! outputs: sw0..sw11 (the first bank's bytes), bank, cpu_reset (a pulse)
//! params:  wait_cycles (24: CPU cycles that a write to 5Fh takes)

use emu_core::{BuildCtx, Ctx, DevId, Device, SigId, StateIo, SEC, US};

const SWITCHES: usize = 12;
const STAMP_HZ: u128 = 307_200;
const EV_RESET: u32 = 0;
const EV_DROP: u32 = 1;

pub struct SoftDip {
    id: DevId,
    out: [SigId; SWITCHES],
    bank_out: SigId,
    cpu_reset: SigId,
    wait_cycles: u32,
    sw: [[u8; SWITCHES]; 2],
    bank: u8,
    speed: u8,
    /// the time of the reset
    start: u64,
    /// the high byte that goes with the low one read last
    high: Option<(u8, u8)>,
}

impl SoftDip {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(SoftDip {
            id: bc.id,
            out: std::array::from_fn(|n| bc.output(&format!("sw{}", n))),
            bank_out: bc.output("bank"),
            cpu_reset: bc.output("cpu_reset"),
            wait_cycles: bc.int("wait_cycles", 24).clamp(0, 1000) as u32,
            sw: [[0; SWITCHES]; 2],
            bank: 0,
            speed: 0,
            start: 0,
            high: None,
        })
    }

    fn stamp(&self, ctx: &Ctx) -> u32 {
        ((ctx.now() - self.start) as u128 * STAMP_HZ / SEC as u128) as u32 & 0xFF_FFFF
    }
}

impl Device for SoftDip {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.bank = 0;
        self.speed = 0;
        ctx.cancel(self.id, EV_RESET);
        ctx.cancel(self.id, EV_DROP);
        ctx.set_signal(self.cpu_reset, 0);
        self.start = ctx.now();
        self.high = None;
        for (s, v) in self.out.into_iter().zip(self.sw[0]) {
            ctx.set_signal(s, v as u32);
        }
        ctx.set_signal(self.bank_out, 0);
    }

    fn io_regs(&self) -> u32 {
        18
    }

    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        match reg {
            0..=11 => self.sw[self.bank as usize][reg as usize],
            13..=16 => {
                let r = reg as u8 - 13;
                // a word is one count, though its bytes come one after the other
                if let Some((of, v)) = self.high.take() {
                    if of == r {
                        return v;
                    }
                }
                let word = (self.stamp(ctx) >> (r / 2 * 8)) as u16;
                if r & 1 == 0 {
                    self.high = Some((r + 1, (word >> 8) as u8));
                    word as u8
                } else {
                    (word >> 8) as u8
                }
            }
            17 => self.speed,
            _ => 0xFF,
        }
    }

    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        match reg {
            0..=11 => {
                self.sw[self.bank as usize][reg as usize] = v;
                if self.bank == 0 {
                    ctx.set_signal(self.out[reg as usize], v as u32);
                }
            }
            12 if v & 0xBF == 0x80 => {
                self.bank = v >> 6 & 1;
                ctx.set_signal(self.bank_out, self.bank as u32);
            }
            16 => ctx.wait += self.wait_cycles,
            17 => {
                let changed = (self.speed ^ v) & 1 != 0;
                self.speed = v & 0x0D;
                ctx.cancel(self.id, EV_RESET);
                if changed {
                    ctx.schedule_in(self.id, EV_RESET, 100 * US);
                }
            }
            _ => {}
        }
    }

    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        ctx.set_signal(self.cpu_reset, (tag == EV_RESET) as u32);
        if tag == EV_RESET {
            ctx.schedule_in(self.id, EV_DROP, US);
        }
    }

    fn battery(&mut self, s: &mut StateIo) {
        for b in &mut self.sw {
            s.f(b);
        }
    }
    fn battery_label(&self) -> [&'static str; 2] {
        ["Software DIP switches", "ソフトウェア DIP スイッチ"]
    }

    fn debug_state(&self) -> String {
        format!("bank {} | {:02X?} | {:02X?}", self.bank, self.sw[0], self.sw[1])
    }

    fn state(&mut self, s: &mut StateIo) {
        for b in &mut self.sw {
            s.f(b);
        }
        s.f(&mut self.bank);
        s.f(&mut self.speed);
        s.f(&mut self.start);
    }
}

//! General Instrument AY-3-8910 / Yamaha YM2149 programmable sound generator:
//! three square-wave tones, noise, an envelope generator and two 8-bit I/O ports.
//!
//! regs:    0 = address (w), 1 = data (w), 2 = data (r)
//! inputs:  porta, portb (values read from a port set as input; register 7 bits 6/7 = 0)
//! outputs: porta_out, portb_out (last values written to registers 0Eh / 0Fh)
//! params:  volume; the clock domain is the chip clock (1.789772 MHz on the MSX)
//!
//! Registers keep only their implemented bits, as the AY-3-8910 reads them back.

use emu_core::audio::StreamId;
use emu_core::{BuildCtx, ClockId, Ctx, Device, Freq, SigId, StateIo, Time};

const MASK: [u8; 16] = [0xFF, 0x0F, 0xFF, 0x0F, 0xFF, 0x0F, 0x1F, 0xFF, 0x1F, 0x1F, 0x1F, 0xFF, 0xFF, 0x0F, 0xFF, 0xFF];

pub struct Ay8910 {
    regs: [u8; 16],
    addr: u8,
    count: [u32; 3],
    out: [bool; 3],
    noise_count: u32,
    lfsr: u32,
    env_count: u32,
    env_step: i32,
    env_attack: i32,
    env_hold: bool,
    env_alt: bool,
    env_holding: bool,
    vol: [f32; 32],
    stream: StreamId,
    clock: ClockId,
    port_in: [SigId; 2],
    port_out: [SigId; 2],
}

impl Ay8910 {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let clock = bc.clock()?;
        let stream = bc.add_stream(Freq::from_hz(1_789_772.0 / 16.0));
        let mut vol = [0f32; 32];
        for (i, v) in vol.iter_mut().enumerate().skip(1) {
            *v = 10f32.powf((i as f32 - 31.0) * 1.5 / 20.0);
        }
        Ok(Ay8910 {
            regs: [0; 16],
            addr: 0,
            count: [0; 3],
            out: [false; 3],
            noise_count: 0,
            lfsr: 1,
            env_count: 0,
            env_step: 31,
            env_attack: 0,
            env_hold: true,
            env_alt: false,
            env_holding: true,
            vol,
            stream,
            clock,
            port_in: [bc.input("porta", 0xFF), bc.input("portb", 0xFF)],
            port_out: [bc.output("porta_out"), bc.output("portb_out")],
        })
    }

    fn tone_period(&self, ch: usize) -> u32 {
        ((self.regs[ch * 2] as u32) | ((self.regs[ch * 2 + 1] as u32 & 15) << 8)).max(1)
    }

    fn write(&mut self, r: usize, v: u8, ctx: &mut Ctx) {
        self.regs[r] = v & MASK[r];
        match r {
            13 => {
                self.env_attack = if v & 4 != 0 { 31 } else { 0 };
                if v & 8 == 0 {
                    self.env_hold = true;
                    self.env_alt = self.env_attack != 0;
                } else {
                    self.env_hold = v & 1 != 0;
                    self.env_alt = v & 2 != 0;
                }
                self.env_step = 31;
                self.env_holding = false;
                self.env_count = 0;
            }
            14 | 15 => ctx.set_signal(self.port_out[r - 14], v as u32),
            _ => {}
        }
    }

    /// One step at the chip clock / 8.
    fn tick(&mut self) {
        for ch in 0..3 {
            self.count[ch] += 1;
            if self.count[ch] >= self.tone_period(ch) {
                self.count[ch] = 0;
                self.out[ch] = !self.out[ch];
            }
        }
        self.noise_count += 1;
        if self.noise_count >= ((self.regs[6] & 31) as u32).max(1) * 2 {
            self.noise_count = 0;
            let bit = (self.lfsr ^ (self.lfsr >> 3)) & 1;
            self.lfsr = (self.lfsr >> 1) | (bit << 16);
        }
        let ep = ((self.regs[11] as u32) | ((self.regs[12] as u32) << 8)).max(1);
        self.env_count += 1;
        if self.env_count >= ep {
            self.env_count = 0;
            if !self.env_holding {
                self.env_step -= 1;
                if self.env_step < 0 {
                    if self.env_alt {
                        self.env_attack ^= 31;
                    }
                    if self.env_hold {
                        self.env_holding = true;
                        self.env_step = 0;
                    } else {
                        self.env_step &= 31;
                    }
                }
            }
        }
    }

    fn level(&self) -> f32 {
        let mix = self.regs[7];
        let noise = self.lfsr & 1 != 0;
        let env = (self.env_step ^ self.env_attack) as usize & 31;
        let mut sum = 0.0;
        for ch in 0..3 {
            let tone_on = mix & (1 << ch) == 0;
            let noise_on = mix & (8 << ch) == 0;
            // a tone with period 0/1 is above hearing: it stays high (sample playback)
            let tone = self.out[ch] || self.tone_period(ch) <= 1;
            if (tone || !tone_on) && (noise || !noise_on) {
                let a = self.regs[8 + ch];
                let lv = if a & 0x10 != 0 { env } else if a & 15 == 0 { 0 } else { (a & 15) as usize * 2 + 1 };
                sum += self.vol[lv];
            }
        }
        sum
    }

    fn render(&mut self, until: Time, ctx: &mut Ctx) {
        let n = ctx.stream_due(self.stream, until);
        for _ in 0..n {
            self.tick();
            let a = self.level();
            self.tick();
            let v = (a + self.level()) * 0.5 * 0.25;
            ctx.stream_push(self.stream, v, v);
        }
    }
}

impl Device for Ay8910 {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.on_clock_change(ctx);
        let now = ctx.now();
        self.render(now, ctx);
        for r in 0..16 {
            self.write(r, 0, ctx);
        }
        self.env_holding = true;
        self.addr = 0;
    }
    fn io_regs(&self) -> u32 {
        3
    }
    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        if reg != 2 {
            return 0xFF;
        }
        match self.addr {
            14 | 15 => {
                let k = (self.addr - 14) as usize;
                if self.regs[7] & (0x40 << k) == 0 { ctx.signal(self.port_in[k]) as u8 } else { self.regs[self.addr as usize] }
            }
            a if a < 16 => self.regs[a as usize],
            _ => 0xFF,
        }
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        match reg {
            0 => self.addr = v,
            1 if self.addr < 16 => {
                let now = ctx.now();
                self.render(now, ctx);
                self.write(self.addr as usize, v, ctx);
            }
            _ => {}
        }
    }
    fn on_clock_change(&mut self, ctx: &mut Ctx) {
        let f = ctx.clock_freq(self.clock);
        if !f.is_stopped() {
            ctx.set_stream_rate(self.stream, Freq(f.0 / 16));
        }
    }
    fn sound_update(&mut self, until: Time, ctx: &mut Ctx) {
        self.render(until, ctx);
    }
    fn debug_state(&self) -> String {
        format!("addr={:02X} regs={:02X?}", self.addr, self.regs)
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.regs);
        s.f(&mut self.addr);
        s.f(&mut self.count);
        s.f(&mut self.out);
        s.f(&mut self.noise_count);
        s.f(&mut self.lfsr);
        s.f(&mut self.env_count);
        s.f(&mut self.env_step);
        s.f(&mut self.env_attack);
        s.f(&mut self.env_hold);
        s.f(&mut self.env_alt);
        s.f(&mut self.env_holding);
    }
}

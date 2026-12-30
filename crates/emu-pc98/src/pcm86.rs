//! The PCM part of the PC-9801-86 sound board, which the PC-9821A series has built in: a
//! 32KB FIFO that the CPU fills and a converter that empties it.
//!
//! regs:    0 A460h sound ID (bits 7-4) and the OPNA's switches (bit 0 its extended part, 1
//!          masked), 1 A466h status (r: bit 7 full, 6 empty, 0 the channel clock) / volume
//!          (w: bits 7-5 which, 3-0 attenuation; 5: the PCM's), 2 A468h control (bit 7 run,
//!          6 record, 5 interrupt allowed, 4 interrupt (w 0: taken back), 3 empties the
//!          FIFO, 2-0 the rate), 3 A46Ah (bit 5 of A468h = 0: bit 6 8-bit samples, 5-4 left
//!          and right; = 1, w: the interrupt comes when 128 times this is left), 4 A46Ch
//!          data, 5 A66Eh (bit 0 mute)
//! inputs:  connected (1)
//! outputs: irq, opna_on (0 while A460h masks the OPNA)
//! params:  id (4: at 188h; 5: at 288h), volume
//!
//! From UNDOCUMENTED 9801/9821 Vol. 2 (io_sound.txt); that 16-bit samples have their high
//! byte first and the left one comes before the right one is how the buffers of NEC's PCM
//! driver are (PC-9800 Series Technical Data Book, multimedia volume, ASCII). Neither says
//! what the interrupt does when less than its amount is there from the start (here: nothing
//! until the FIFO held more). Recording gives silence.

use emu_core::audio::StreamId;
use emu_core::{BuildCtx, Ctx, DevId, Device, Freq, SigId, StateIo, Time, SEC};
use std::collections::VecDeque;

const FIFO: usize = 0x8000;
const RATES: [u32; 8] = [44100, 33075, 22050, 16538, 11025, 8269, 5513, 4134];

pub struct Pcm86 {
    id: DevId,
    connected: SigId,
    irq: SigId,
    opna_on: SigId,
    stream: StreamId,
    sound_id: u8,
    ctl: u8,
    format: u8,
    level: f32,
    /// bytes left at which the interrupt comes
    size: u32,
    /// more than that were there since the last one
    armed: bool,
    flag: bool,
    mute: bool,
    fifo: VecDeque<u8>,
    last: [f32; 2],
}

impl Pcm86 {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(Pcm86 {
            id: bc.id,
            connected: bc.input("connected", 1),
            irq: bc.output("irq"),
            opna_on: bc.output("opna_on"),
            stream: bc.add_stream(Freq::from_hz(RATES[0] as f64)),
            sound_id: (bc.int("id", 4) as u8) << 4,
            ctl: 0,
            format: 0x30,
            level: 1.0,
            size: 0,
            armed: false,
            flag: false,
            mute: false,
            fifo: VecDeque::new(),
            last: [0.0; 2],
        })
    }

    fn running(&self) -> bool {
        self.ctl & 0x80 != 0
    }
    fn recording(&self) -> bool {
        self.ctl & 0x40 != 0
    }
    fn rate(&self) -> u32 {
        RATES[self.ctl as usize & 7]
    }

    /// Bytes for one sampling.
    fn frame(&self) -> usize {
        let channels = (self.format >> 4 & 3).count_ones() as usize;
        channels * if self.format & 0x40 != 0 { 1 } else { 2 }
    }

    fn sample(&mut self) -> f32 {
        let hi = self.fifo.pop_front().unwrap_or(0);
        let lo = if self.format & 0x40 != 0 { 0 } else { self.fifo.pop_front().unwrap_or(0) };
        i16::from_be_bytes([hi, lo]) as f32 / 32768.0
    }

    fn step(&mut self) {
        let n = self.frame();
        if !self.running() || n == 0 {
            self.last = [0.0; 2];
        } else if self.recording() {
            for _ in 0..n.min(FIFO - self.fifo.len()) {
                self.fifo.push_back(0);
            }
        } else if self.fifo.len() >= n {
            let on = [self.format & 0x20 != 0, self.format & 0x10 != 0];
            for (c, on) in on.into_iter().enumerate() {
                self.last[c] = if on { self.sample() } else { 0.0 };
            }
        }
        self.watch();
    }

    /// The interrupt comes as the FIFO passes its amount.
    fn watch(&mut self) {
        let len = self.fifo.len() as u32;
        let there = if self.recording() { len >= self.size } else { len <= self.size };
        if !there {
            self.armed = true;
        } else if self.armed && self.running() && self.ctl & 0x20 != 0 {
            self.armed = false;
            self.flag = true;
        }
    }

    fn render(&mut self, until: Time, ctx: &mut Ctx) {
        for _ in 0..ctx.stream_due(self.stream, until) {
            self.step();
            let k = if self.mute || ctx.signal(self.connected) == 0 { 0.0 } else { self.level * 0.5 };
            ctx.stream_push(self.stream, self.last[0] * k, self.last[1] * k);
        }
        ctx.set_signal(self.irq, self.flag as u32);
    }

    /// Come back when the interrupt is due.
    fn plan(&mut self, ctx: &mut Ctx) {
        ctx.cancel(self.id, 0);
        ctx.set_signal(self.irq, self.flag as u32);
        let n = self.frame() as u32;
        if !self.running() || self.ctl & 0x20 == 0 || self.flag || !self.armed || n == 0 {
            return;
        }
        let bytes = if self.recording() { self.size.saturating_sub(self.fifo.len() as u32) } else { (self.fifo.len() as u32).saturating_sub(self.size) };
        let steps = bytes.div_ceil(n).max(1) as Time;
        ctx.schedule_in(self.id, 0, SEC * steps / self.rate() as Time + 1);
    }

    fn control(&mut self, v: u8, ctx: &mut Ctx) {
        self.ctl = v & !0x10;
        if v & 0x10 == 0 {
            self.flag = false;
        }
        if v & 0x08 != 0 {
            self.fifo.clear();
            self.armed = false;
        }
        ctx.set_stream_rate(self.stream, Freq::from_hz(self.rate() as f64));
    }
}

impl Device for Pcm86 {
    fn reset(&mut self, ctx: &mut Ctx) {
        let now = ctx.now();
        self.render(now, ctx);
        self.sound_id &= 0xF0;
        self.format = 0x30;
        self.level = 1.0;
        self.size = 0;
        self.armed = false;
        self.flag = false;
        self.mute = false;
        self.fifo.clear();
        self.last = [0.0; 2];
        self.control(0, ctx);
        ctx.set_signal(self.opna_on, 1);
        self.plan(ctx);
    }

    fn io_regs(&self) -> u32 {
        6
    }

    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        if ctx.signal(self.connected) == 0 {
            return 0xFF;
        }
        let now = ctx.now();
        self.render(now, ctx);
        match reg {
            0 => self.sound_id,
            1 => {
                let clock = (now as u128 * self.rate() as u128 * 2 / SEC as u128) as u8 & 1;
                (self.fifo.len() >= FIFO) as u8 * 0x80 | self.fifo.is_empty() as u8 * 0x40 | clock
            }
            2 => self.ctl | (self.flag as u8) << 4,
            3 => self.format,
            4 => {
                let v = self.fifo.pop_front().unwrap_or(0);
                self.watch();
                self.plan(ctx);
                v
            }
            5 => 0xFE | self.mute as u8,
            _ => 0xFF,
        }
    }

    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        if ctx.signal(self.connected) == 0 {
            return;
        }
        let now = ctx.now();
        self.render(now, ctx);
        match reg {
            0 => {
                self.sound_id = self.sound_id & 0xF0 | v & 3;
                ctx.set_signal(self.opna_on, (v & 2 == 0) as u32);
            }
            1 if v >> 5 == 5 => self.level = (15 - (v & 15)) as f32 / 15.0,
            2 => self.control(v, ctx),
            3 if self.ctl & 0x20 != 0 => {
                self.size = v as u32 * 128;
                self.watch();
            }
            3 => self.format = v,
            4 if self.fifo.len() < FIFO => {
                self.fifo.push_back(v);
                self.watch();
            }
            5 => self.mute = v & 1 != 0,
            _ => {}
        }
        self.plan(ctx);
    }

    fn on_event(&mut self, _tag: u32, ctx: &mut Ctx) {
        let now = ctx.now();
        self.render(now, ctx);
        self.plan(ctx);
    }

    fn sound_update(&mut self, until: Time, ctx: &mut Ctx) {
        self.render(until, ctx);
        self.plan(ctx);
    }

    fn debug_state(&self) -> String {
        format!("A460h={:02X} A468h={:02X} A46Ah={:02X} {} Hz FIFO {} bytes, interrupt at {} ({})", self.sound_id, self.ctl, self.format, self.rate(), self.fifo.len(), self.size, self.flag)
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.sound_id);
        s.f(&mut self.ctl);
        s.f(&mut self.format);
        s.f(&mut self.level);
        s.f(&mut self.size);
        s.f(&mut self.armed);
        s.f(&mut self.flag);
        s.f(&mut self.mute);
        s.f(&mut self.fifo);
        s.f(&mut self.last);
    }
}

//! Yamaha YM2608 (OPNA): the YM2203 plus three more FM channels, stereo output
//! with an LFO, a rhythm section (six sampled drums from the chip's ROM) and an
//! ADPCM-B channel playing from its own RAM.
//!
//! regs:    0 = address (w) / status 0 (r), 1 = data (w) / data (r: SSG registers,
//!          FFh = chip ID 01h), 2 = extended address (w) / status 1 (r: ADPCM flags),
//!          3 = extended data (w) / ADPCM data (r)
//! inputs:  porta, portb (SSG I/O ports), connected (default 1; 0 = no chip: reads
//!          FFh, writes ignored, silent)
//! outputs: irq, porta_out, portb_out
//! params:  ram (region for ADPCM, e.g. 256KB), rhythm (region: the 8KB rhythm ROM,
//!          ym2608_adpcm_rom.bin; optional), rhythm_wav = [bd, sd, top, hh, tom, rim]
//!          (WAV files used when the ROM is missing; optional), fm_volume,
//!          ssg_volume, rhythm_volume, adpcm_volume, volume
//!
//! The clock domain is the master clock (7.9872 MHz on the PC-8801FA/MA); the chip
//! divides it by two internally, so every rate matches the YM2203 at half that.
//! Status flags: bit 0 timer A, 1 timer B, 2 EOS, 3 BRDY, 4 ZERO (5 = PCMBSY when
//! read). Register 29h bit 7 turns on channels 4-6, bits 0-4 enable the interrupt
//! of each flag; register 110h masks flags (bit 7 clears them all).

use super::{Channel, Eg, Ssg};
use emu_core::audio::StreamId;
use emu_core::memory::RegionId;
use emu_core::state::StateField;
use emu_core::{BuildCtx, ClockId, Ctx, DevId, Device, Freq, SigId, StateIo, Time};

const EV_TA: u32 = 0;
const EV_TB: u32 = 1;

const LFO_HZ: [f32; 8] = [3.98, 5.56, 6.02, 6.37, 6.88, 9.63, 48.1, 72.2];
/// AMS: attenuation depth in dB
const AMS_DB: [f32; 4] = [0.0, 1.4, 5.9, 11.8];
/// PMS: depth in cents
const PMS_CENT: [f32; 8] = [0.0, 3.4, 6.7, 10.0, 14.0, 20.0, 40.0, 80.0];

/// ADPCM-A (rhythm ROM) step sizes and index changes.
const A_STEPS: [i32; 49] = [
    16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279,
    307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552,
];
const A_INDEX: [i32; 8] = [-1, -1, -1, -1, 2, 5, 7, 9];
/// Where each drum is in the rhythm ROM: BD, SD, TOP, HH, TOM, RIM.
const RHYTHM_ROM: [(usize, usize); 6] = [(0x0000, 0x01C0), (0x01C0, 0x0440), (0x0440, 0x1B80), (0x1B80, 0x1D00), (0x1D00, 0x1F80), (0x1F80, 0x2000)];
/// ADPCM-B step multipliers (/64).
const B_STEPS: [i32; 8] = [57, 57, 57, 57, 77, 102, 128, 153];

/// Decode an ADPCM-A sample (high nibble first) to 16-bit PCM.
pub fn decode_adpcm_a(data: &[u8]) -> Vec<i16> {
    let mut acc = 0i32;
    let mut idx = 0i32;
    let mut out = Vec::with_capacity(data.len() * 2);
    for &b in data {
        for n in [b >> 4, b & 15] {
            let step = A_STEPS[idx as usize];
            let delta = (step * ((n & 7) as i32 * 2 + 1)) >> 3;
            acc = if n & 8 != 0 { acc - delta } else { acc + delta };
            acc = acc.clamp(-2048, 2047);
            idx = (idx + A_INDEX[(n & 7) as usize]).clamp(0, 48);
            out.push((acc << 4) as i16);
        }
    }
    out
}

/// 16-bit mono (or the first channel of) PCM from a WAV file, and its rate.
fn parse_wav(d: &[u8]) -> Option<(Vec<i16>, f32)> {
    if d.len() < 12 || &d[0..4] != b"RIFF" || &d[8..12] != b"WAVE" {
        return None;
    }
    let mut p = 12;
    let (mut ch, mut rate, mut bits) = (1usize, 44100u32, 16u16);
    while p + 8 <= d.len() {
        let id = &d[p..p + 4];
        let len = u32::from_le_bytes([d[p + 4], d[p + 5], d[p + 6], d[p + 7]]) as usize;
        let body = &d[p + 8..(p + 8 + len).min(d.len())];
        if id == b"fmt " && body.len() >= 16 {
            ch = u16::from_le_bytes([body[2], body[3]]).max(1) as usize;
            rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
            bits = u16::from_le_bytes([body[14], body[15]]);
        } else if id == b"data" {
            let v: Vec<i16> = match bits {
                8 => body.iter().step_by(ch).map(|&b| ((b as i16) - 128) << 8).collect(),
                _ => body.chunks_exact(2 * ch).map(|c| i16::from_le_bytes([c[0], c[1]])).collect(),
            };
            return Some((v, rate as f32));
        }
        p += 8 + len + (len & 1);
    }
    None
}

#[derive(Default)]
struct Drum {
    pcm: Vec<i16>,
    rate: f32,
    pos: Option<f32>,
    level: u8,
    pan: u8,
}

/// ADPCM-B: plays (or the CPU writes and reads) 4-bit ADPCM in the chip's RAM.
#[derive(Default)]
struct DeltaT {
    regs: [u8; 16],
    /// current position in nibbles
    pos: u32,
    end: u32,
    playing: bool,
    acc: i32,
    step: i32,
    frac: u32,
    prev: i32,
    /// CPU memory access: address in bytes, read pipeline
    mem: u32,
    read_buf: u8,
    dummy: u8,
}

impl DeltaT {
    fn shift(&self) -> u32 {
        if self.regs[1] & 3 == 0 { 2 } else { 5 }
    }
    fn start_byte(&self) -> u32 {
        (self.regs[2] as u32 | (self.regs[3] as u32) << 8) << self.shift()
    }
    fn end_byte(&self) -> u32 {
        (((self.regs[4] as u32 | (self.regs[5] as u32) << 8) + 1) << self.shift()) - 1
    }
    fn limit_byte(&self) -> u32 {
        let l = self.regs[12] as u32 | (self.regs[13] as u32) << 8;
        if l == 0 { u32::MAX } else { ((l + 1) << self.shift()) - 1 }
    }
    fn delta_n(&self) -> u32 {
        self.regs[9] as u32 | (self.regs[10] as u32) << 8
    }
}

impl StateField for Drum {
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.pos);
        s.f(&mut self.level);
        s.f(&mut self.pan);
    }
}

impl StateField for DeltaT {
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.regs);
        s.f(&mut self.pos);
        s.f(&mut self.end);
        s.f(&mut self.playing);
        s.f(&mut self.acc);
        s.f(&mut self.step);
        s.f(&mut self.frac);
        s.f(&mut self.prev);
        s.f(&mut self.mem);
        s.f(&mut self.read_buf);
        s.f(&mut self.dummy);
    }
}

pub struct Ym2608 {
    id: DevId,
    clock: ClockId,
    stream: StreamId,
    irq: SigId,
    port_in: [SigId; 2],
    port_out: [SigId; 2],
    connected: SigId,
    addr: [u8; 2],
    regs: [[u8; 256]; 2],
    prescaler: u32,
    ch: [Channel; 6],
    fnum_latch: [u8; 2],
    ch3_latch: u8,
    ch3_fnum: [u16; 3],
    ch3_block: [u8; 3],
    mode: u8,
    eg_timer: u32,
    eg_counter: u32,
    status: u8,
    irq_enable: u8,
    flag_mask: u8,
    six: bool,
    pan: [u8; 6],
    lfo_phase: f32,
    ssg: Ssg,
    ssg_acc: u32,
    drums: [Drum; 6],
    rhythm_tl: u8,
    adpcm: DeltaT,
    ram: Option<RegionId>,
    fm_vol: f32,
    ssg_vol: f32,
    rhythm_vol: f32,
    adpcm_vol: f32,
}

impl Ym2608 {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let clock = bc.clock()?;
        let ram = bc.region_opt("ram")?;
        // rhythm samples: the chip's ROM, or WAV files
        let mut drums: [Drum; 6] = Default::default();
        let rom = bc.region_opt("rhythm")?.map(|r| bc.w.mem.region(r).to_vec());
        let rom_ok = rom.as_ref().is_some_and(|r| r.len() >= 0x2000 && r.iter().any(|&b| b != 0xFF && b != 0));
        if rom_ok {
            let rom = rom.unwrap();
            for (d, &(s, e)) in drums.iter_mut().zip(RHYTHM_ROM.iter()) {
                d.pcm = decode_adpcm_a(&rom[s..e]);
                d.rate = 0.0; // set from the clock: one sample per 3 output samples
            }
        } else if let Some(files) = bc.str_list("rhythm_wav") {
            for (d, f) in drums.iter_mut().zip(files.iter()) {
                if let Some((pcm, rate)) = bc.load_rom(f).ok().and_then(|data| parse_wav(&data)) {
                    d.pcm = pcm;
                    d.rate = rate;
                }
            }
        }
        let mut s = Ym2608 {
            id: bc.id,
            clock,
            stream: bc.add_stream(Freq::from_hz(7_987_200.0 / 144.0)),
            irq: bc.output("irq"),
            port_in: [bc.input("porta", 0xFF), bc.input("portb", 0xFF)],
            port_out: [bc.output("porta_out"), bc.output("portb_out")],
            connected: bc.input("connected", 1),
            addr: [0; 2],
            regs: [[0; 256]; 2],
            prescaler: 6,
            ch: [Channel::default(); 6],
            fnum_latch: [0; 2],
            ch3_latch: 0,
            ch3_fnum: [0; 3],
            ch3_block: [0; 3],
            mode: 0,
            eg_timer: 0,
            eg_counter: 0,
            status: 0,
            irq_enable: 0x1F,
            flag_mask: 0,
            six: false,
            pan: [0xC0; 6],
            lfo_phase: 0.0,
            ssg: Ssg::default(),
            ssg_acc: 0,
            drums,
            rhythm_tl: 0,
            adpcm: DeltaT { step: 127, ..Default::default() },
            ram,
            fm_vol: bc.float("fm_volume", 1.0) as f32,
            ssg_vol: bc.float("ssg_volume", 1.0) as f32,
            rhythm_vol: bc.float("rhythm_volume", 1.0) as f32,
            adpcm_vol: bc.float("adpcm_volume", 1.0) as f32,
        };
        s.ssg.lfsr = 1;
        Ok(s)
    }

    fn on(&self, ctx: &Ctx) -> bool {
        ctx.signal(self.connected) != 0
    }

    fn sample_rate(&self, ctx: &Ctx) -> Freq {
        let f = ctx.clock_freq(self.clock);
        Freq(f.0 / (24 * self.prescaler as u64))
    }

    fn update_irq(&self, ctx: &mut Ctx) {
        let on = self.on(ctx) && self.status & self.irq_enable & 0x1F != 0;
        ctx.set_signal(self.irq, on as u32);
    }

    fn set_flag(&mut self, bit: u8) {
        if self.flag_mask & bit == 0 {
            self.status |= bit;
        }
    }

    fn timer_period(&self, ctx: &Ctx, b: bool) -> Time {
        let f = ctx.clock_freq(self.clock);
        let r = &self.regs[0];
        let ticks = if b { (256 - r[0x26] as u64) * 16 } else { 1024 - (((r[0x24] as u64) << 2) | (r[0x25] as u64 & 3)) };
        f.cycles_to_time(ticks * 24 * self.prescaler as u64)
    }

    fn update_channel(&mut self, c: usize) {
        let special = c == 2 && self.mode & 0xC0 != 0;
        let ch = &mut self.ch[c];
        for i in 0..4 {
            let (f, b) = if special && i < 3 {
                let k = [1, 2, 0][i];
                (self.ch3_fnum[k], self.ch3_block[k])
            } else {
                (ch.fnum, ch.block)
            };
            ch.op[i].calc_inc(f, b);
        }
    }

    // ------------------------------------------------------------------ registers

    fn write_fm(&mut self, bank: usize, r: u8, v: u8, ctx: &mut Ctx) {
        let old = self.regs[bank][r as usize];
        self.regs[bank][r as usize] = v;
        if bank == 0 && r < 0x10 {
            self.ssg.write(r as usize, v);
            if r >= 0x0E {
                ctx.set_signal(self.port_out[r as usize - 0x0E], v as u32);
            }
            return;
        }
        if bank == 1 && r <= 0x10 {
            self.write_adpcm(r, v, ctx);
            return;
        }
        match (bank, r) {
            (0, 0x10) => {
                let dump = v & 0x80 != 0;
                for (k, d) in self.drums.iter_mut().enumerate() {
                    if v & (1 << k) != 0 {
                        d.pos = if dump { None } else { Some(0.0) };
                    }
                }
            }
            (0, 0x11) => self.rhythm_tl = v & 0x3F,
            (0, 0x18..=0x1D) => {
                let d = &mut self.drums[(r - 0x18) as usize];
                d.level = v & 0x1F;
                d.pan = v >> 6;
            }
            (0, 0x22) => {}
            (0, 0x27) => {
                let prev_mode = self.mode;
                self.mode = v & 0xC0;
                if v & 0x10 != 0 {
                    self.status &= !1;
                }
                if v & 0x20 != 0 {
                    self.status &= !2;
                }
                if v & 1 != 0 && (old & 1 == 0 || !ctx.is_scheduled(self.id, EV_TA)) {
                    let p = self.timer_period(ctx, false);
                    ctx.schedule_in(self.id, EV_TA, p);
                } else if v & 1 == 0 {
                    ctx.cancel(self.id, EV_TA);
                }
                if v & 2 != 0 && (old & 2 == 0 || !ctx.is_scheduled(self.id, EV_TB)) {
                    let p = self.timer_period(ctx, true);
                    ctx.schedule_in(self.id, EV_TB, p);
                } else if v & 2 == 0 {
                    ctx.cancel(self.id, EV_TB);
                }
                if prev_mode != self.mode {
                    self.update_channel(2);
                }
                self.update_irq(ctx);
            }
            (0, 0x28) => {
                let c = match v & 7 {
                    x @ 0..=2 => x as usize,
                    x @ 4..=6 => x as usize - 1,
                    _ => return,
                };
                for (i, bit) in [0x10u8, 0x20, 0x40, 0x80].iter().enumerate() {
                    if v & bit != 0 { self.ch[c].op[i].key_on() } else { self.ch[c].op[i].key_off() }
                }
            }
            (0, 0x29) => {
                self.six = v & 0x80 != 0;
                self.irq_enable = v & 0x1F;
                self.update_irq(ctx);
            }
            (0, 0x2D) => self.set_prescaler(6, ctx),
            (0, 0x2E) => self.set_prescaler(3, ctx),
            (0, 0x2F) => self.set_prescaler(2, ctx),
            (_, 0x30..=0x9F) => {
                if r & 3 == 3 {
                    return;
                }
                let c = (r & 3) as usize + bank * 3;
                let i = [0usize, 2, 1, 3][((r >> 2) & 3) as usize];
                let op = &mut self.ch[c].op[i];
                match r & 0xF0 {
                    0x30 => {
                        op.dt = (v >> 4) & 7;
                        op.mul = v & 15;
                    }
                    0x40 => op.tl = v & 0x7F,
                    0x50 => {
                        op.ks = v >> 6;
                        op.ar = v & 31;
                    }
                    0x60 => {
                        op.dr = v & 31;
                        op.am = v & 0x80 != 0;
                    }
                    0x70 => op.sr = v & 31,
                    0x80 => {
                        op.sl = v >> 4;
                        op.rr = v & 15;
                    }
                    _ => {}
                }
                self.update_channel(c);
            }
            (_, 0xA0..=0xA2) => {
                let c = (r & 3) as usize + bank * 3;
                self.ch[c].fnum = ((self.fnum_latch[bank] as u16 & 7) << 8) | v as u16;
                self.ch[c].block = (self.fnum_latch[bank] >> 3) & 7;
                self.update_channel(c);
            }
            (_, 0xA4..=0xA6) => self.fnum_latch[bank] = v & 0x3F,
            (0, 0xA8..=0xAA) => {
                let k = (r & 3) as usize;
                self.ch3_fnum[k] = ((self.ch3_latch as u16 & 7) << 8) | v as u16;
                self.ch3_block[k] = (self.ch3_latch >> 3) & 7;
                self.update_channel(2);
            }
            (0, 0xAC..=0xAE) => self.ch3_latch = v & 0x3F,
            (_, 0xB0..=0xB2) => {
                let c = (r & 3) as usize + bank * 3;
                self.ch[c].fb = (v >> 3) & 7;
                self.ch[c].alg = v & 7;
            }
            (_, 0xB4..=0xB6) => self.pan[(r & 3) as usize + bank * 3] = v,
            _ => {}
        }
    }

    fn write_adpcm(&mut self, r: u8, v: u8, ctx: &mut Ctx) {
        let a = &mut self.adpcm;
        a.regs[r as usize & 15] = v;
        match r {
            0x00 => {
                if v & 0x01 != 0 {
                    a.playing = false;
                    return;
                }
                if v & 0x80 != 0 {
                    a.pos = a.start_byte() * 2;
                    a.end = a.end_byte() * 2 + 1;
                    a.acc = 0;
                    a.prev = 0;
                    a.step = 127;
                    a.frac = 0;
                    a.playing = true;
                } else {
                    a.playing = false;
                    // CPU access to the memory: from the start address
                    a.mem = a.start_byte();
                    a.dummy = 2;
                    if v & 0x20 != 0 {
                        self.set_flag(0x08);
                    }
                }
            }
            0x08 => {
                // CPU write (REC + MEMDATA)
                if a.regs[0] & 0x60 == 0x60 {
                    let (m, end, limit) = (a.mem, a.end_byte(), a.limit_byte());
                    if let Some(r) = self.ram {
                        let mem = ctx.w.mem.region_mut(r);
                        let n = mem.len();
                        mem[m as usize % n] = v;
                    }
                    let a = &mut self.adpcm;
                    a.mem = if m >= limit { 0 } else { m + 1 };
                    if m == end {
                        self.set_flag(0x04);
                    }
                    self.set_flag(0x08);
                }
            }
            0x10 => {
                if v & 0x80 != 0 {
                    self.status = 0;
                } else {
                    self.flag_mask = v & 0x1F;
                    self.status &= !self.flag_mask;
                }
            }
            _ => {}
        }
        self.update_irq(ctx);
    }

    fn read_adpcm_data(&mut self, ctx: &mut Ctx) -> u8 {
        let a = &mut self.adpcm;
        if a.regs[0] & 0x60 != 0x20 {
            return 0;
        }
        let byte = |ctx: &mut Ctx, ram: Option<RegionId>, m: u32| -> u8 {
            match ram {
                Some(r) => {
                    let mem = ctx.w.mem.region(r);
                    mem[m as usize % mem.len()]
                }
                None => 0xFF,
            }
        };
        let (end, limit) = (a.end_byte(), a.limit_byte());
        let out = if a.dummy > 0 {
            a.dummy -= 1;
            if a.dummy == 0 {
                a.read_buf = byte(ctx, self.ram, a.mem);
            }
            0
        } else {
            let v = a.read_buf;
            let m = a.mem;
            a.mem = if m >= limit { 0 } else { m + 1 };
            a.read_buf = byte(ctx, self.ram, a.mem);
            if m == end {
                self.set_flag(0x04);
            }
            v
        };
        self.set_flag(0x08);
        self.update_irq(ctx);
        out
    }

    fn set_prescaler(&mut self, p: u32, ctx: &mut Ctx) {
        if self.prescaler != p {
            self.prescaler = p;
            let rate = self.sample_rate(ctx);
            ctx.set_stream_rate(self.stream, rate);
        }
    }

    // ------------------------------------------------------------------ sound

    /// Next ADPCM-B sample, or None at the end.
    fn adpcm_nibble(&mut self, ctx: &mut Ctx) -> bool {
        let a = &mut self.adpcm;
        if a.pos > a.end {
            if a.regs[0] & 0x10 != 0 {
                a.pos = a.start_byte() * 2;
                a.acc = 0;
                a.step = 127;
            } else {
                a.playing = false;
                self.set_flag(0x04);
                self.update_irq(ctx);
                return false;
            }
        }
        let byte = match self.ram {
            Some(r) => {
                let mem = ctx.w.mem.region(r);
                mem[(a.pos / 2) as usize % mem.len()]
            }
            None => 0x80,
        };
        let n = if a.pos & 1 == 0 { byte >> 4 } else { byte & 15 } as i32;
        a.pos += 1;
        a.prev = a.acc;
        let delta = (a.step * ((n & 7) * 2 + 1)) >> 3;
        a.acc = if n & 8 != 0 { a.acc - delta } else { a.acc + delta }.clamp(-32768, 32767);
        a.step = (a.step * B_STEPS[(n & 7) as usize] / 64).clamp(127, 24576);
        true
    }

    fn render(&mut self, until: Time, ctx: &mut Ctx) {
        let n = ctx.stream_due(self.stream, until);
        if n == 0 {
            return;
        }
        if !self.on(ctx) {
            for _ in 0..n {
                ctx.stream_push(self.stream, 0.0, 0.0);
            }
            return;
        }
        let fs = self.sample_rate(ctx).hz() as f32;
        let ssg_clocks = 12 * self.prescaler / (self.prescaler * 2 / 3).max(1);
        let lfo = self.regs[0][0x22];
        let lfo_step = if lfo & 8 != 0 { LFO_HZ[(lfo & 7) as usize] / fs.max(1.0) } else { 0.0 };
        let rom_rate = fs / 3.0;
        for _ in 0..n {
            self.eg_timer += 1;
            if self.eg_timer >= 3 {
                self.eg_timer = 0;
                self.eg_counter = self.eg_counter.wrapping_add(1);
                let c = self.eg_counter;
                for ch in &mut self.ch {
                    for op in &mut ch.op {
                        op.eg_step(c);
                    }
                }
            }
            // LFO: triangle for AM, sine for PM
            self.lfo_phase = (self.lfo_phase + lfo_step) % 1.0;
            let tri = if self.lfo_phase < 0.5 { self.lfo_phase * 2.0 } else { 2.0 - self.lfo_phase * 2.0 };
            let sin = (self.lfo_phase * std::f32::consts::TAU).sin();
            let lfo_on = lfo & 8 != 0;
            let (mut l, mut r) = (0i32, 0i32);
            let nch = if self.six { 6 } else { 3 };
            for c in 0..nch {
                let pan = self.pan[c];
                let ams = ((pan >> 4) & 3) as usize;
                let pms = (pan & 7) as usize;
                let am = if lfo_on && ams != 0 { (tri * AMS_DB[ams] / 0.09375) as i32 } else { 0 };
                let ch = &mut self.ch[c];
                for op in &mut ch.op {
                    op.am_att = if op.am { am } else { 0 };
                }
                let v = ch.compute();
                let pm = if lfo_on && pms != 0 { 2f32.powf(sin * PMS_CENT[pms] / 1200.0) } else { 1.0 };
                for op in &mut ch.op {
                    let inc = if pm == 1.0 { op.inc } else { (op.inc as f32 * pm) as u32 };
                    op.phase = (op.phase + inc) & 0xFFFFF;
                }
                if pan & 0x80 != 0 {
                    l += v;
                }
                if pan & 0x40 != 0 {
                    r += v;
                }
            }
            // channels 4-6 are still clocked in 3-channel mode
            if !self.six {
                for ch in &mut self.ch[3..] {
                    for op in &mut ch.op {
                        op.phase = (op.phase + op.inc) & 0xFFFFF;
                    }
                }
            }
            self.ssg_acc += ssg_clocks;
            let mut ssg = 0.0;
            let mut ticks = 0;
            while self.ssg_acc >= 8 {
                self.ssg_acc -= 8;
                self.ssg.tick();
                ssg += self.ssg.level();
                ticks += 1;
            }
            let ssg = if ticks > 0 { ssg / ticks as f32 } else { self.ssg.level() } * 0.15 * self.ssg_vol;
            let mut lf = l as f32 / 8192.0 * 0.4 * self.fm_vol + ssg;
            let mut rf = r as f32 / 8192.0 * 0.4 * self.fm_vol + ssg;
            // rhythm
            for d in &mut self.drums {
                let Some(p) = d.pos else { continue };
                let i = p as usize;
                if i >= d.pcm.len() {
                    d.pos = None;
                    continue;
                }
                let att = ((63 - self.rhythm_tl as i32) + (31 - d.level as i32)) as f32 * 0.75;
                let v = d.pcm[i] as f32 / 32768.0 * 10f32.powf(-att / 20.0) * 0.5 * self.rhythm_vol;
                if d.pan & 2 != 0 {
                    lf += v;
                }
                if d.pan & 1 != 0 {
                    rf += v;
                }
                let rate = if d.rate == 0.0 { rom_rate } else { d.rate };
                d.pos = Some(p + rate / fs);
            }
            // ADPCM-B
            if self.adpcm.playing {
                self.adpcm.frac += self.adpcm.delta_n();
                while self.adpcm.frac >= 0x10000 {
                    self.adpcm.frac -= 0x10000;
                    if !self.adpcm_nibble(ctx) {
                        break;
                    }
                }
                let a = &self.adpcm;
                let t = a.frac as f32 / 65536.0;
                let s = (a.prev as f32 * (1.0 - t) + a.acc as f32 * t) / 32768.0 * a.regs[11] as f32 / 256.0 * 0.6 * self.adpcm_vol;
                if a.regs[1] & 0x80 != 0 {
                    lf += s;
                }
                if a.regs[1] & 0x40 != 0 {
                    rf += s;
                }
            }
            ctx.stream_push(self.stream, lf, rf);
        }
    }
}

impl Device for Ym2608 {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.prescaler = 6;
        let rate = self.sample_rate(ctx);
        ctx.set_stream_rate(self.stream, rate);
        for r in 0..0x10u8 {
            self.write_fm(0, r, 0, ctx);
        }
        self.write_fm(0, 7, 0x3F, ctx);
        for ch in &mut self.ch {
            for op in &mut ch.op {
                op.key = false;
                op.eg = Eg::Release;
                op.env = 1023;
                op.am = false;
                op.am_att = 0;
            }
        }
        self.status = 0;
        self.mode = 0;
        self.six = false;
        self.irq_enable = 0x1F;
        self.flag_mask = 0;
        self.pan = [0xC0; 6];
        self.regs[0][0x27] = 0;
        self.regs[0][0x22] = 0;
        for d in &mut self.drums {
            d.pos = None;
            d.level = 0;
            d.pan = 0;
        }
        self.rhythm_tl = 0;
        self.adpcm = DeltaT { step: 127, ..Default::default() };
        ctx.cancel(self.id, EV_TA);
        ctx.cancel(self.id, EV_TB);
        self.update_irq(ctx);
    }
    fn io_regs(&self) -> u32 {
        4
    }
    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        if !self.on(ctx) {
            return 0xFF;
        }
        match reg {
            0 => self.status & 3,
            1 => match self.addr[0] {
                0x0E | 0x0F => {
                    let k = (self.addr[0] - 0x0E) as usize;
                    if self.ssg.regs[7] & (0x40 << k) == 0 { ctx.signal(self.port_in[k]) as u8 } else { self.ssg.regs[self.addr[0] as usize] }
                }
                a if a < 0x10 => self.ssg.regs[a as usize],
                0xFF => 0x01,
                _ => 0xFF,
            },
            2 => (self.status & 0x1F) | if self.adpcm.playing { 0x20 } else { 0 },
            _ => match self.addr[1] {
                0x08 => self.read_adpcm_data(ctx),
                0x0F => (self.adpcm.acc >> 8) as u8,
                _ => 0xFF,
            },
        }
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        if !self.on(ctx) {
            return;
        }
        match reg {
            0 => {
                self.addr[0] = v;
                if (0x2D..=0x2F).contains(&v) {
                    let now = ctx.now();
                    self.render(now, ctx);
                    self.write_fm(0, v, 0, ctx);
                }
            }
            2 => self.addr[1] = v,
            _ => {
                let now = ctx.now();
                self.render(now, ctx);
                let bank = (reg == 3) as usize;
                let a = self.addr[bank];
                self.write_fm(bank, a, v, ctx);
            }
        }
    }
    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        let now = ctx.now();
        self.render(now, ctx);
        let ctrl = self.regs[0][0x27];
        if tag == EV_TA {
            if ctrl & 4 != 0 {
                self.set_flag(0x01);
            }
            if self.mode == 0x80 {
                for op in &mut self.ch[2].op {
                    op.key_off();
                    op.key_on();
                }
            }
            if ctrl & 1 != 0 {
                let p = self.timer_period(ctx, false);
                ctx.schedule_in(self.id, EV_TA, p);
            }
        } else {
            if ctrl & 8 != 0 {
                self.set_flag(0x02);
            }
            if ctrl & 2 != 0 {
                let p = self.timer_period(ctx, true);
                ctx.schedule_in(self.id, EV_TB, p);
            }
        }
        self.update_irq(ctx);
    }
    fn on_clock_change(&mut self, ctx: &mut Ctx) {
        let rate = self.sample_rate(ctx);
        ctx.set_stream_rate(self.stream, rate);
    }
    fn sound_update(&mut self, until: Time, ctx: &mut Ctx) {
        self.render(until, ctx);
    }
    fn query(&self, key: &str) -> Option<i64> {
        match key {
            "drums" => Some(self.drums.iter().filter(|d| !d.pcm.is_empty()).count() as i64),
            "adpcm_pos" => Some(self.adpcm.pos as i64),
            _ => None,
        }
    }
    fn debug_state(&self) -> String {
        format!(
            "addr={:02X}/{:02X} status={:02X} r27={:02X} r29 six={} irq_en={:02X} mask={:02X} adpcm ctrl={:02X} playing={} mem={:X} drums={}",
            self.addr[0],
            self.addr[1],
            self.status,
            self.regs[0][0x27],
            self.six,
            self.irq_enable,
            self.flag_mask,
            self.adpcm.regs[0],
            self.adpcm.playing,
            self.adpcm.mem,
            self.drums.iter().filter(|d| !d.pcm.is_empty()).count()
        )
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.addr);
        s.f(&mut self.regs);
        s.f(&mut self.prescaler);
        s.f(&mut self.ch);
        s.f(&mut self.fnum_latch);
        s.f(&mut self.ch3_latch);
        s.f(&mut self.ch3_fnum);
        s.f(&mut self.ch3_block);
        s.f(&mut self.mode);
        s.f(&mut self.eg_timer);
        s.f(&mut self.eg_counter);
        s.f(&mut self.status);
        s.f(&mut self.irq_enable);
        s.f(&mut self.flag_mask);
        s.f(&mut self.six);
        s.f(&mut self.pan);
        s.f(&mut self.lfo_phase);
        s.f(&mut self.ssg);
        s.f(&mut self.ssg_acc);
        s.f(&mut self.drums);
        s.f(&mut self.rhythm_tl);
        s.f(&mut self.adpcm);
    }
}

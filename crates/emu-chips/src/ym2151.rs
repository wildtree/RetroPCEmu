//! Yamaha YM2151 (OPM): 8 FM channels of 4 operators, LFO (saw / square /
//! triangle / noise, AM and PM), noise on channel 8's last operator, two timers,
//! stereo output. The operators and envelopes are the OPN ones (`ym2203`); the
//! pitch, detune, LFO and noise follow ymfm's OPM (BSD-3-Clause, Aaron Giles).
//!
//! regs:    0 = address (w) / status (r), 1 = data (w) / status (r); status bit 7
//!          (busy) is set for 64 chip clocks after a data write (ymfm's OPM),
//!          bits 1-0 are the timer flags
//! inputs:  connected (default 1; 0: the board is absent, reads FFh, writes ignored)
//! outputs: irq (timer A / B flags), ct (register 1Bh bits 7-6)
//! params:  volume; the clock domain is the chip clock (sample rate clock / 64)

use crate::ym2203::{Eg, Op};
use emu_core::audio::StreamId;
use emu_core::state::StateField;
use emu_core::{BuildCtx, ClockId, Ctx, DevId, Device, Freq, SigId, StateIo, Time};
use std::sync::OnceLock;

/// DT1 (ymfm s_detune_adjustment), by key code 0-31, for DT1 & 3 = 1, 2, 3.
#[rustfmt::skip]
static DT1: [[u8; 3]; 32] = [
    [0,1,2],[0,1,2],[0,1,2],[0,1,2],[1,2,2],[1,2,3],[1,2,3],[1,2,3],
    [1,2,4],[1,3,4],[1,3,4],[1,3,5],[2,4,5],[2,4,6],[2,4,6],[2,5,7],
    [2,5,8],[3,6,8],[3,6,9],[3,7,10],[4,8,11],[4,8,12],[4,9,13],[5,10,14],
    [5,11,16],[6,12,17],[6,13,19],[7,14,20],[8,16,22],[8,16,22],[8,16,22],[8,16,22],
];
/// DT2 in 1/64 semitones.
static DT2: [i32; 4] = [0, 384, 500, 608];

/// Phase step (20-bit phase per sample) of position x (1/64 semitones) of octave
/// 0; the sample rate is clock / 64, so the step does not depend on the clock.
/// A4 (octave 4, note A, KF 0) = 440Hz at 3.579545MHz.
fn step_table() -> &'static [f64; 768] {
    static T: OnceLock<[f64; 768]> = OnceLock::new();
    T.get_or_init(|| {
        let k = 440.0 * 64.0 * (1u32 << 20) as f64 / 3_579_545.0;
        std::array::from_fn(|x| k * 2f64.powf((x as f64 - 3584.0) / 768.0))
    })
}

#[derive(Clone, Copy, Default)]
struct Ch {
    op: [Op; 4],
    /// algorithm order O1-O4 -> register slot (M1, C1, M2, C2)
    kc: u8,
    kf: u8,
    alg: u8,
    fb: u8,
    fb_buf: [i32; 2],
    left: bool,
    right: bool,
    pms: u8,
    ams: u8,
    am_en: [bool; 4],
    dt1: [u8; 4],
    dt2: [u8; 4],
    mul: [u8; 4],
}

/// register slot k (address bits 4-3: M1, M2, C1, C2) -> algorithm operator
const SLOT_OP: [usize; 4] = [0, 2, 1, 3];

impl StateField for Ch {
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.op);
        s.f(&mut self.kc);
        s.f(&mut self.kf);
        s.f(&mut self.alg);
        s.f(&mut self.fb);
        s.f(&mut self.fb_buf);
        s.f(&mut self.left);
        s.f(&mut self.right);
        s.f(&mut self.pms);
        s.f(&mut self.ams);
        s.f(&mut self.am_en);
        s.f(&mut self.dt1);
        s.f(&mut self.dt2);
        s.f(&mut self.mul);
    }
}

pub struct Ym2151 {
    id: DevId,
    clock: ClockId,
    stream: StreamId,
    irq: SigId,
    ct: SigId,
    connected: SigId,
    addr: u8,
    regs: [u8; 256],
    ch: [Ch; 8],
    eg_timer: u32,
    eg_counter: u32,
    lfo_counter: u32,
    lfo_lfsr: u32,
    lfo_am: u32,
    lfo_pm: i32,
    noise_lfsr: u32,
    noise_count: u32,
    noise_state: bool,
    status: u8,
    /// busy (status bit 7) until then
    busy_end: Time,
    volume: f32,
    /// for the debug view: each channel's last key on / off write (value, when),
    /// data writes while busy, and how far the chip has run
    keys: [Option<(u8, Time)>; 8],
    busy_writes: u32,
    now: Time,
}

/// Chip clocks the chip is busy after a data write.
const BUSY_CLOCKS: u64 = 64;

const EV_TA: u32 = 0;
const EV_TB: u32 = 1;

impl Ym2151 {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let clock = bc.clock()?;
        Ok(Ym2151 {
            id: bc.id,
            clock,
            stream: bc.add_stream(Freq::from_hz(4_000_000.0 / 64.0)),
            irq: bc.output("irq"),
            ct: bc.output("ct"),
            connected: bc.input("connected", 1),
            addr: 0,
            regs: [0; 256],
            ch: [Ch::default(); 8],
            eg_timer: 0,
            eg_counter: 0,
            lfo_counter: 0,
            lfo_lfsr: 1,
            lfo_am: 0,
            lfo_pm: 0,
            noise_lfsr: 1,
            noise_count: 0,
            noise_state: false,
            status: 0,
            busy_end: 0,
            volume: bc.float("fm_volume", 1.0) as f32,
            keys: [None; 8],
            busy_writes: 0,
            now: 0,
        })
    }

    fn sample_rate(&self, ctx: &Ctx) -> Freq {
        Freq(ctx.clock_freq(self.clock).0 / 64)
    }

    /// Phase increments and key codes of a channel's operators (with the LFO's PM).
    fn update_pitch(&mut self, c: usize, pm: i32) {
        let ch = &mut self.ch[c];
        let block = (ch.kc >> 4) & 7;
        let note = ch.kc & 15;
        let code = (note - (note >> 2)) as i32; // 3, 7, 11, 15 skipped
        let keycode = ch.kc >> 2 & 31;
        let pm_delta = if ch.pms == 0 {
            0
        } else if ch.pms < 6 {
            pm >> (6 - ch.pms)
        } else {
            pm << (ch.pms - 5)
        };
        let t = step_table();
        for i in 0..4 {
            let mut x = block as i32 * 768 + code * 64 + (ch.kf >> 2) as i32 + DT2[ch.dt2[i] as usize] + pm_delta;
            x = x.clamp(0, 8 * 768 - 1);
            let (b, f) = (x / 768, (x % 768) as usize);
            let mut step = t[f] * (1u32 << b) as f64;
            let dt = ch.dt1[i];
            if dt & 3 != 0 {
                let d = DT1[keycode as usize][(dt & 3) as usize - 1] as f64;
                step += if dt & 4 != 0 { -d } else { d };
            }
            let mul = ch.mul[i] as f64;
            let inc = if mul == 0.0 { step / 2.0 } else { step * mul };
            let op = &mut ch.op[i];
            op.inc = (inc.max(0.0) as u32) & 0xFFFFF;
            op.kc = keycode;
        }
    }

    fn clock_lfo(&mut self) {
        let rate = self.regs[0x18] as u32;
        self.lfo_counter = self.lfo_counter.wrapping_add((0x10 | (rate & 15)) << (rate >> 4));
        // a new LFSR bit every sample (the noise waveform)
        let bit = ((self.lfo_lfsr >> 16) ^ (self.lfo_lfsr >> 13) ^ 1) & 1;
        self.lfo_lfsr = ((self.lfo_lfsr << 1) | bit) & 0x1FFFF;
        let i = (self.lfo_counter >> 22) & 0xFF;
        let (am, pm) = match self.regs[0x1B] & 3 {
            0 => (i ^ 0xFF, i),
            1 => {
                let am = if i & 0x80 != 0 { 0 } else { 0xFF };
                (am, am ^ 0x80)
            }
            2 => {
                let am = if i & 0x80 != 0 { (i << 1) & 0xFF } else { ((i ^ 0xFF) << 1) & 0xFF };
                (am, if i & 0x40 != 0 { am } else { !am & 0xFF })
            }
            _ => {
                let n = self.lfo_lfsr & 0xFF;
                (n, n)
            }
        };
        self.lfo_am = (am * (self.regs[0x19] as u32 & 0x7F)) >> 7;
        self.lfo_pm = ((pm as u8 as i8) as i32 * (self.regs[0x1A] as i32 & 0x7F)) >> 7;
    }

    fn clock_noise(&mut self) {
        let freq = (self.regs[0x0F] as u32 & 0x1F) ^ 0x1F;
        for _ in 0..2 {
            self.noise_count += 1;
            if self.noise_count >= freq.max(1) {
                self.noise_count = 0;
                let bit = ((self.noise_lfsr >> 16) ^ (self.noise_lfsr >> 13) ^ 1) & 1;
                self.noise_lfsr = ((self.noise_lfsr << 1) | bit) & 0x1FFFF;
                self.noise_state = self.noise_lfsr & 0x10000 != 0;
            }
        }
    }

    fn compute(&mut self, c: usize) -> i32 {
        let noise = c == 7 && self.regs[0x0F] & 0x80 != 0;
        let ns = self.noise_state;
        let ch = &mut self.ch[c];
        let fbm = if ch.fb != 0 { (ch.fb_buf[0] + ch.fb_buf[1]) >> (10 - ch.fb) } else { 0 };
        let o1 = ch.op[0].output(fbm);
        ch.fb_buf[0] = ch.fb_buf[1];
        ch.fb_buf[1] = o1;
        let m = |x: i32| x >> 1;
        let op = &ch.op;
        let last = |modu: i32| -> i32 {
            if noise {
                // the envelope's level at full amplitude, signed by the noise
                let mut o = op[3];
                o.phase = 256 << 10;
                let v = o.output(0);
                if ns { -v } else { v }
            } else {
                op[3].output(modu)
            }
        };
        let out = match ch.alg {
            0 => {
                let o2 = op[1].output(m(o1));
                let o3 = op[2].output(m(o2));
                last(m(o3))
            }
            1 => {
                let o2 = op[1].output(0);
                let o3 = op[2].output(m(o1 + o2));
                last(m(o3))
            }
            2 => {
                let o2 = op[1].output(0);
                let o3 = op[2].output(m(o2));
                last(m(o1 + o3))
            }
            3 => {
                let o2 = op[1].output(m(o1));
                let o3 = op[2].output(0);
                last(m(o2 + o3))
            }
            4 => {
                let o2 = op[1].output(m(o1));
                let o3 = op[2].output(0);
                o2 + last(m(o3))
            }
            5 => op[1].output(m(o1)) + op[2].output(m(o1)) + last(m(o1)),
            6 => op[1].output(m(o1)) + op[2].output(0) + last(0),
            _ => o1 + op[1].output(0) + op[2].output(0) + last(0),
        };
        out.clamp(-8192, 8191)
    }

    fn render(&mut self, until: Time, ctx: &mut Ctx) {
        self.now = self.now.max(until);
        let n = ctx.stream_due(self.stream, until);
        for _ in 0..n {
            self.eg_timer += 1;
            if self.eg_timer >= 3 {
                self.eg_timer = 0;
                self.eg_counter = self.eg_counter.wrapping_add(1);
                let cnt = self.eg_counter;
                for ch in &mut self.ch {
                    for op in &mut ch.op {
                        op.eg_step(cnt);
                    }
                }
            }
            self.clock_lfo();
            self.clock_noise();
            let pm = self.lfo_pm;
            let (mut l, mut r) = (0i32, 0i32);
            for c in 0..8 {
                if self.ch[c].pms != 0 && self.regs[0x1A] & 0x7F != 0 {
                    self.update_pitch(c, pm);
                }
                let ams = self.ch[c].ams;
                let am = if ams == 0 { 0 } else { (self.lfo_am << (ams - 1)) as i32 };
                for i in 0..4 {
                    self.ch[c].op[i].am_att = if self.ch[c].am_en[i] { am } else { 0 };
                }
                let v = self.compute(c);
                if self.ch[c].left {
                    l += v;
                }
                if self.ch[c].right {
                    r += v;
                }
                for op in &mut self.ch[c].op {
                    op.phase = (op.phase + op.inc) & 0xFFFFF;
                }
            }
            let k = 0.3 * self.volume / 8192.0;
            ctx.stream_push(self.stream, l as f32 * k, r as f32 * k);
        }
    }

    fn update_irq(&self, ctx: &mut Ctx) {
        ctx.set_signal(self.irq, (self.status & 3 != 0) as u32);
    }

    fn timer_period(&self, ctx: &Ctx, b: bool) -> Time {
        let f = ctx.clock_freq(self.clock);
        let ticks = if b {
            (256 - self.regs[0x12] as u64) * 1024
        } else {
            (1024 - (((self.regs[0x10] as u64) << 2) | (self.regs[0x11] as u64 & 3))) * 64
        };
        f.cycles_to_time(ticks)
    }

    fn write_reg(&mut self, r: u8, v: u8, ctx: &mut Ctx) {
        let ri = r as usize;
        match r {
            0x01 => {
                if v & 2 != 0 {
                    self.lfo_counter = 0;
                }
            }
            0x08 => {
                let c = (v & 7) as usize;
                self.keys[c] = Some((v, ctx.now()));
                for i in 0..4 {
                    let op = &mut self.ch[c].op[i];
                    if v & (8 << i) != 0 {
                        op.key_on();
                    } else {
                        op.key_off();
                    }
                }
            }
            0x14 => {
                let old = self.regs[0x14];
                if v & 0x10 != 0 {
                    self.status &= !1;
                }
                if v & 0x20 != 0 {
                    self.status &= !2;
                }
                if v & 1 != 0 && (old & 1 == 0 || !ctx.is_scheduled(self.id, EV_TA)) {
                    let p = self.timer_period(ctx, false);
                    ctx.cancel(self.id, EV_TA);
                    ctx.schedule_in(self.id, EV_TA, p);
                } else if v & 1 == 0 {
                    ctx.cancel(self.id, EV_TA);
                }
                if v & 2 != 0 && (old & 2 == 0 || !ctx.is_scheduled(self.id, EV_TB)) {
                    let p = self.timer_period(ctx, true);
                    ctx.cancel(self.id, EV_TB);
                    ctx.schedule_in(self.id, EV_TB, p);
                } else if v & 2 == 0 {
                    ctx.cancel(self.id, EV_TB);
                }
                self.regs[0x14] = v;
                self.update_irq(ctx);
                return;
            }
            0x19 => {
                // bit 7: PM depth (kept at 1Ah) or AM depth
                if v & 0x80 != 0 {
                    self.regs[0x1A] = v & 0x7F;
                } else {
                    self.regs[0x19] = v & 0x7F;
                }
                return;
            }
            0x1B => ctx.set_signal(self.ct, (v >> 6) as u32),
            0x20..=0x27 => {
                let ch = &mut self.ch[ri & 7];
                ch.right = v & 0x80 != 0;
                ch.left = v & 0x40 != 0;
                ch.fb = (v >> 3) & 7;
                ch.alg = v & 7;
            }
            0x28..=0x2F => {
                self.ch[ri & 7].kc = v & 0x7F;
                self.update_pitch(ri & 7, 0);
            }
            0x30..=0x37 => {
                self.ch[ri & 7].kf = v & 0xFC;
                self.update_pitch(ri & 7, 0);
            }
            0x38..=0x3F => {
                let ch = &mut self.ch[ri & 7];
                ch.pms = (v >> 4) & 7;
                ch.ams = v & 3;
            }
            0x40..=0xFF => {
                let c = ri & 7;
                let i = SLOT_OP[(ri >> 3) & 3];
                let ch = &mut self.ch[c];
                match r & 0xE0 {
                    0x40 => {
                        ch.dt1[i] = (v >> 4) & 7;
                        ch.mul[i] = v & 15;
                        self.update_pitch(c, 0);
                    }
                    0x60 => ch.op[i].tl = v & 0x7F,
                    0x80 => {
                        ch.op[i].ks = v >> 6;
                        ch.op[i].ar = v & 31;
                    }
                    0xA0 => {
                        ch.am_en[i] = v & 0x80 != 0;
                        ch.op[i].dr = v & 31;
                    }
                    0xC0 => {
                        ch.dt2[i] = v >> 6;
                        ch.op[i].sr = v & 31;
                        self.update_pitch(c, 0);
                    }
                    _ => {
                        ch.op[i].sl = v >> 4;
                        ch.op[i].rr = v & 15;
                    }
                }
            }
            _ => {}
        }
        self.regs[ri] = v;
    }
}

impl Device for Ym2151 {
    fn reset(&mut self, ctx: &mut Ctx) {
        let rate = self.sample_rate(ctx);
        ctx.set_stream_rate(self.stream, rate);
        self.regs = [0; 256];
        self.ch = [Ch::default(); 8];
        for c in 0..8 {
            self.ch[c].left = true;
            self.ch[c].right = true;
            for op in &mut self.ch[c].op {
                op.key = false;
                op.eg = Eg::Release;
                op.env = 1023;
            }
            self.update_pitch(c, 0);
        }
        self.status = 0;
        self.busy_end = 0;
        self.keys = [None; 8];
        self.busy_writes = 0;
        self.lfo_counter = 0;
        ctx.cancel(self.id, EV_TA);
        ctx.cancel(self.id, EV_TB);
        self.update_irq(ctx);
    }
    fn io_regs(&self) -> u32 {
        2
    }
    fn io_read(&mut self, _reg: u32, ctx: &mut Ctx) -> u8 {
        if ctx.signal(self.connected) == 0 {
            return 0xFF;
        }
        let busy = if ctx.now() < self.busy_end { 0x80 } else { 0 };
        busy | (self.status & 3)
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        if ctx.signal(self.connected) == 0 {
            return;
        }
        if reg == 0 {
            self.addr = v;
        } else {
            let now = ctx.now();
            if now < self.busy_end {
                self.busy_writes = self.busy_writes.saturating_add(1);
            }
            self.render(now, ctx);
            self.write_reg(self.addr, v, ctx);
            self.busy_end = now + ctx.clock_freq(self.clock).cycles_to_time(BUSY_CLOCKS);
        }
    }
    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        let now = ctx.now();
        self.render(now, ctx);
        let ctrl = self.regs[0x14];
        if tag == EV_TA {
            if ctrl & 4 != 0 {
                self.status |= 1;
            }
            if ctrl & 0x80 != 0 {
                // CSM: key on every channel
                for ch in &mut self.ch {
                    for op in &mut ch.op {
                        op.key_off();
                        op.key_on();
                    }
                }
            }
            if ctrl & 1 != 0 {
                let p = self.timer_period(ctx, false);
                ctx.schedule_in(self.id, EV_TA, p);
            }
        } else {
            if ctrl & 8 != 0 {
                self.status |= 2;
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
        // "inc:c:i" phase increment of channel c operator i (tests)
        let mut p = key.strip_prefix("inc:")?.split(':');
        let c: usize = p.next()?.parse().ok()?;
        let i: usize = p.next()?.parse().ok()?;
        Some(self.ch.get(c)?.op.get(i)?.inc as i64)
    }
    fn debug_state(&self) -> String {
        let ms = |t: Time| format!("{}.{:03}ms", t / emu_core::MS, t % emu_core::MS / emu_core::US);
        let mut out = format!(
            "addr={:02X} status={:02X} r14={:02X}\nnow {}, writes while busy {}",
            self.addr,
            self.status,
            self.regs[0x14],
            ms(self.now),
            self.busy_writes
        );
        // operators in algorithm order (M1, C1, M2, C2); the carriers of each algorithm
        const NAME: [&str; 4] = ["M1", "C1", "M2", "C2"];
        const CARRIER: [u8; 8] = [1, 1, 1, 1, 5, 7, 7, 15];
        for (c, ch) in self.ch.iter().enumerate() {
            let key = match self.keys[c] {
                Some((v, t)) => format!("key {:02X} at {}", v, ms(t)),
                None => "no key write".into(),
            };
            let quiet = ch.op.iter().all(|o| !o.key && o.env >= 1023);
            out += &format!(
                "\nch{} KC {:02X} AL {} FB {} {}{} | {}{}",
                c,
                ch.kc,
                ch.alg,
                ch.fb,
                if ch.left { "L" } else { "-" },
                if ch.right { "R" } else { "-" },
                key,
                if quiet { " | silent" } else { "" }
            );
            if quiet {
                continue;
            }
            for (i, o) in ch.op.iter().enumerate() {
                let eg = match o.eg {
                    Eg::Attack => "att",
                    Eg::Decay => "dec",
                    Eg::Sustain => "sus",
                    Eg::Release => "rel",
                };
                out += &format!(
                    "\n  {}{} {} {} env {:4} TL {:02X} AR {:2} DR {:2} SR {:2} SL {:2} RR {:2}",
                    NAME[i],
                    if CARRIER[ch.alg as usize & 7] >> (3 - i) & 1 != 0 { "*" } else { " " },
                    if o.key { "on " } else { "off" },
                    eg,
                    o.env,
                    o.tl,
                    o.ar,
                    o.dr,
                    o.sr,
                    o.sl,
                    o.rr
                );
            }
        }
        out
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.addr);
        s.f(&mut self.regs);
        s.f(&mut self.ch);
        s.f(&mut self.eg_timer);
        s.f(&mut self.eg_counter);
        s.f(&mut self.lfo_counter);
        s.f(&mut self.lfo_lfsr);
        s.f(&mut self.lfo_am);
        s.f(&mut self.lfo_pm);
        s.f(&mut self.noise_lfsr);
        s.f(&mut self.noise_count);
        s.f(&mut self.noise_state);
        s.f(&mut self.status);
        s.f(&mut self.busy_end);
    }
}

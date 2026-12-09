//! Yamaha YM2203 (OPN): 3 FM channels + SSG (AY-3-8910 compatible) + 2 timers.
//!
//! regs:    0 = address (w) / status (r), 1 = data (w) / data read (r, SSG registers)
//!          with `bus_control = true` (the FM-7's FM sound card, FD15h/FD16h), a
//!          function register drives the bus instead: 0 = function (w; bits 3-0:
//!          0 inactive, 1 read the register into the data latch, 2 write the latch
//!          to the register, 3 latch the address, 4 status read, 9 joystick read),
//!          1 = data latch (w; in functions 2 and 3 writing it also writes the
//!          register / latches the address) and read (the latch, the status in
//!          function 4, port A in function 9 when register 0Eh is selected, else 0)
//! inputs:  porta, portb (SSG I/O ports when configured as inputs),
//!          enable (0 = the card is absent: reads FFh, writes ignored)
//! outputs: porta_out, portb_out (last values written to registers 0Eh / 0Fh)
//! outputs: irq
//! params:  fm_volume (1.0), ssg_volume (1.0), volume (overall)

use emu_core::audio::StreamId;
use emu_core::state::StateField;
use emu_core::{state_enum, BuildCtx, ClockId, Ctx, DevId, Device, Freq, SigId, StateIo, Time};
use std::sync::OnceLock;

/// The YM2608 (OPNA) shares the FM operators and the SSG with this chip.
pub mod opna;

struct Tables {
    sin: [u16; 256],
    exp: [u16; 256],
    ssg_vol: [f32; 32],
}

fn tables() -> &'static Tables {
    static T: OnceLock<Tables> = OnceLock::new();
    T.get_or_init(|| {
        let mut sin = [0u16; 256];
        let mut exp = [0u16; 256];
        for i in 0..256 {
            let a = (i as f64 + 0.5) * std::f64::consts::PI / 512.0;
            sin[i] = (-(a.sin().log2()) * 256.0).round() as u16;
            exp[i] = (8191.0 * 2f64.powf(-(i as f64) / 256.0)).round() as u16;
        }
        let mut ssg_vol = [0f32; 32];
        for (i, v) in ssg_vol.iter_mut().enumerate().skip(1) {
            *v = 10f32.powf((i as f32 - 31.0) * 1.5 / 20.0);
        }
        Tables { sin, exp, ssg_vol }
    })
}

#[rustfmt::skip]
static DT_TAB: [[u8; 32]; 4] = [
    [0; 32],
    [0,0,0,0,1,1,1,1,1,1,1,1,2,2,2,2,2,3,3,3,4,4,4,5,5,6,6,7,8,8,8,8],
    [1,1,1,1,2,2,2,2,2,3,3,3,4,4,4,5,5,6,6,7,8,8,9,10,11,12,13,14,16,16,16,16],
    [2,2,2,2,2,3,3,3,4,4,4,5,5,6,6,7,8,8,9,10,11,12,13,14,16,17,19,20,22,22,22,22],
];
static FK: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 3, 3, 3, 3, 3, 3];
#[rustfmt::skip]
static EG_INC: [[u8; 8]; 19] = [
    [0,1,0,1,0,1,0,1], [0,1,0,1,1,1,0,1], [0,1,1,1,0,1,1,1], [0,1,1,1,1,1,1,1],
    [1,1,1,1,1,1,1,1], [1,1,1,2,1,1,1,2], [1,2,1,2,1,2,1,2], [1,2,2,2,1,2,2,2],
    [2,2,2,2,2,2,2,2], [2,2,2,4,2,2,2,4], [2,4,2,4,2,4,2,4], [2,4,4,4,2,4,4,4],
    [4,4,4,4,4,4,4,4], [4,4,4,8,4,4,4,8], [4,8,4,8,4,8,4,8], [4,8,8,8,4,8,8,8],
    [8,8,8,8,8,8,8,8], [8,8,8,8,8,8,8,8], [0,0,0,0,0,0,0,0],
];

#[derive(Clone, Copy, PartialEq, Default)]
pub(crate) enum Eg {
    Attack,
    Decay,
    Sustain,
    #[default]
    Release,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Op {
    pub(crate) dt: u8,
    pub(crate) mul: u8,
    pub(crate) tl: u8,
    pub(crate) ks: u8,
    pub(crate) ar: u8,
    pub(crate) dr: u8,
    pub(crate) sr: u8,
    pub(crate) sl: u8,
    pub(crate) rr: u8,
    pub(crate) phase: u32,
    pub(crate) inc: u32,
    pub(crate) env: i32,
    pub(crate) eg: Eg,
    pub(crate) key: bool,
    pub(crate) kc: u8,
    /// OPNA: amplitude modulation on (AM-ON) and the LFO's attenuation now
    pub(crate) am: bool,
    pub(crate) am_att: i32,
}

impl Op {
    fn ksr(&self) -> u8 {
        self.kc >> (3 - self.ks)
    }
    fn rate(&self) -> u8 {
        let (r, rr) = match self.eg {
            Eg::Attack => (self.ar, false),
            Eg::Decay => (self.dr, false),
            Eg::Sustain => (self.sr, false),
            Eg::Release => (self.rr, true),
        };
        if rr {
            (r * 4 + 2 + self.ksr()).min(63)
        } else if r == 0 {
            0
        } else {
            (r * 2 + self.ksr()).min(63)
        }
    }
    fn sl_level(&self) -> i32 {
        if self.sl == 15 { 1023 } else { (self.sl as i32) << 5 }
    }
    pub(crate) fn key_on(&mut self) {
        if !self.key {
            self.key = true;
            self.phase = 0;
            self.eg = Eg::Attack;
            if self.rate() >= 62 {
                self.env = 0;
                self.eg = Eg::Decay;
            }
        }
    }
    pub(crate) fn key_off(&mut self) {
        if self.key {
            self.key = false;
            self.eg = Eg::Release;
        }
    }
    pub(crate) fn eg_step(&mut self, counter: u32) {
        let rate = self.rate() as u32;
        let shift = if rate < 48 { 11 - (rate >> 2).min(11) } else { 0 };
        if counter & ((1 << shift) - 1) != 0 {
            return;
        }
        // rates 60-63 all step by 8 (row 18 is the zero row of rates 0-1)
        let row = if rate < 2 {
            18
        } else if rate < 48 {
            (rate & 3) as usize
        } else {
            (4 + (rate - 48)).min(16) as usize
        };
        let inc = EG_INC[row][((counter >> shift) & 7) as usize] as i32;
        match self.eg {
            Eg::Attack => {
                if rate >= 62 {
                    self.env = 0;
                } else if inc > 0 {
                    self.env += ((!self.env) * inc) >> 4;
                }
                if self.env <= 0 {
                    self.env = 0;
                    self.eg = Eg::Decay;
                }
            }
            Eg::Decay => {
                self.env += inc;
                if self.env >= self.sl_level() {
                    self.eg = Eg::Sustain;
                }
            }
            Eg::Sustain | Eg::Release => {
                self.env = (self.env + inc).min(1023);
            }
        }
    }
    fn calc_inc(&mut self, fnum: u16, block: u8) {
        self.kc = (block << 2) | FK[(fnum >> 7) as usize & 15];
        let base = ((fnum as u32) << block) >> 1;
        let d = DT_TAB[(self.dt & 3) as usize][self.kc as usize] as u32;
        let fd = if self.dt & 4 != 0 { base.wrapping_sub(d) } else { base + d } & 0x1FFFF;
        self.inc = if self.mul == 0 { fd >> 1 } else { fd * self.mul as u32 };
    }
    #[inline]
    pub(crate) fn output(&self, modulation: i32) -> i32 {
        let att = (self.env + ((self.tl as i32) << 3) + self.am_att).min(1023);
        if att >= 1023 {
            return 0;
        }
        let t = tables();
        let p = ((self.phase >> 10) as i32 + modulation) as u32 & 1023;
        let q = (p & 255) as usize;
        let ls = t.sin[if p & 256 != 0 { 255 - q } else { q }] as i32;
        let total = ls + (att << 2);
        if total >= 13 * 256 {
            return 0;
        }
        let v = (t.exp[(total & 255) as usize] as i32) >> (total >> 8);
        if p & 512 != 0 { -v } else { v }
    }
}

state_enum!(Eg { Eg::Attack, Eg::Decay, Eg::Sustain, Eg::Release });

impl StateField for Op {
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.dt);
        s.f(&mut self.mul);
        s.f(&mut self.tl);
        s.f(&mut self.ks);
        s.f(&mut self.ar);
        s.f(&mut self.dr);
        s.f(&mut self.sr);
        s.f(&mut self.sl);
        s.f(&mut self.rr);
        s.f(&mut self.phase);
        s.f(&mut self.inc);
        s.f(&mut self.env);
        s.f(&mut self.eg);
        s.f(&mut self.key);
        s.f(&mut self.kc);
        s.f(&mut self.am);
        s.f(&mut self.am_att);
    }
}

#[derive(Clone, Copy, Default)]
struct Channel {
    op: [Op; 4],
    fnum: u16,
    block: u8,
    alg: u8,
    fb: u8,
    fb_buf: [i32; 2],
}

impl Channel {
    fn compute(&mut self) -> i32 {
        let fbm = if self.fb != 0 { (self.fb_buf[0] + self.fb_buf[1]) >> (10 - self.fb) } else { 0 };
        let o1 = self.op[0].output(fbm);
        self.fb_buf[0] = self.fb_buf[1];
        self.fb_buf[1] = o1;
        let m = |x: i32| x >> 1;
        let op = &self.op;
        let out = match self.alg {
            0 => {
                let o2 = op[1].output(m(o1));
                let o3 = op[2].output(m(o2));
                op[3].output(m(o3))
            }
            1 => {
                let o2 = op[1].output(0);
                let o3 = op[2].output(m(o1 + o2));
                op[3].output(m(o3))
            }
            2 => {
                let o2 = op[1].output(0);
                let o3 = op[2].output(m(o2));
                op[3].output(m(o1 + o3))
            }
            3 => {
                let o2 = op[1].output(m(o1));
                let o3 = op[2].output(0);
                op[3].output(m(o2 + o3))
            }
            4 => {
                let o2 = op[1].output(m(o1));
                let o3 = op[2].output(0);
                o2 + op[3].output(m(o3))
            }
            5 => op[1].output(m(o1)) + op[2].output(m(o1)) + op[3].output(m(o1)),
            6 => op[1].output(m(o1)) + op[2].output(0) + op[3].output(0),
            _ => o1 + op[1].output(0) + op[2].output(0) + op[3].output(0),
        };
        out.clamp(-8192, 8191)
    }
}

impl StateField for Channel {
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.op);
        s.f(&mut self.fnum);
        s.f(&mut self.block);
        s.f(&mut self.alg);
        s.f(&mut self.fb);
        s.f(&mut self.fb_buf);
    }
}

#[derive(Default)]
struct Ssg {
    regs: [u8; 16],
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
}

impl Ssg {
    fn tone_period(&self, ch: usize) -> u32 {
        ((self.regs[ch * 2] as u32) | ((self.regs[ch * 2 + 1] as u32 & 15) << 8)).max(1)
    }
    fn write(&mut self, r: usize, v: u8) {
        self.regs[r] = v;
        if r == 13 {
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
    }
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
                    if self.env_hold {
                        if self.env_alt {
                            self.env_attack ^= 31;
                        }
                        self.env_holding = true;
                        self.env_step = 0;
                    } else {
                        if self.env_alt {
                            self.env_attack ^= 31;
                        }
                        self.env_step &= 31;
                    }
                }
            }
        }
    }
    fn level(&self) -> f32 {
        let t = tables();
        let mix = self.regs[7];
        let noise = self.lfsr & 1 != 0;
        let env = (self.env_step ^ self.env_attack) as usize & 31;
        let mut sum = 0.0;
        for ch in 0..3 {
            let tone_on = mix & (1 << ch) == 0;
            let noise_on = mix & (8 << ch) == 0;
            let gate = (self.out[ch] || !tone_on) && (noise || !noise_on);
            if gate {
                let a = self.regs[8 + ch];
                let lv = if a & 0x10 != 0 { env } else { ((a & 15) as usize) * 2 + 1 };
                sum += t.ssg_vol[if a & 0x10 == 0 && a & 15 == 0 { 0 } else { lv }];
            }
        }
        sum
    }
}

impl StateField for Ssg {
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.regs);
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

pub struct Ym2203 {
    id: DevId,
    clock: ClockId,
    stream: StreamId,
    irq: SigId,
    port_in: [SigId; 2],
    port_out: [SigId; 2],
    addr: u8,
    regs: [u8; 256],
    prescaler: u32,
    ch: [Channel; 3],
    fnum_latch: u8,
    ch3_latch: u8,
    ch3_fnum: [u16; 3],
    ch3_block: [u8; 3],
    mode: u8,
    eg_timer: u32,
    eg_counter: u32,
    status: u8,
    ssg: Ssg,
    ssg_acc: u32,
    fm_vol: f32,
    ssg_vol: f32,
    /// BDIR/BC1 (and the joystick select) through a function register
    bus_control: bool,
    enable: SigId,
    func: u8,
    latch: u8,
}

const EV_TA: u32 = 0;
const EV_TB: u32 = 1;

impl Ym2203 {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let clock = bc.clock()?;
        let mut s = Ym2203 {
            id: bc.id,
            clock,
            stream: bc.add_stream(Freq::from_hz(3993600.0 / 72.0)),
            irq: bc.output("irq"),
            port_in: [bc.input("porta", 0xFF), bc.input("portb", 0xFF)],
            port_out: [bc.output("porta_out"), bc.output("portb_out")],
            addr: 0,
            regs: [0; 256],
            prescaler: 6,
            ch: [Channel::default(); 3],
            fnum_latch: 0,
            ch3_latch: 0,
            ch3_fnum: [0; 3],
            ch3_block: [0; 3],
            mode: 0,
            eg_timer: 0,
            eg_counter: 0,
            status: 0,
            ssg: Ssg::default(),
            ssg_acc: 0,
            fm_vol: bc.float("fm_volume", 1.0) as f32,
            ssg_vol: bc.float("ssg_volume", 1.0) as f32,
            bus_control: bc.bool("bus_control", false),
            enable: bc.input("enable", 1),
            func: 0,
            latch: 0,
        };
        s.ssg.lfsr = 1;
        Ok(s)
    }

    fn sample_rate(&self, ctx: &Ctx) -> Freq {
        let f = ctx.clock_freq(self.clock);
        Freq(f.0 / (12 * self.prescaler as u64))
    }

    fn render(&mut self, until: Time, ctx: &mut Ctx) {
        let n = ctx.stream_due(self.stream, until);
        // SSG clock = master / (prescaler * 2/3); tone tick = SSG clock / 8
        let ssg_clocks = 12 * self.prescaler / (self.prescaler * 2 / 3).max(1);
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
            let mut fm = 0i32;
            for ch in &mut self.ch {
                fm += ch.compute();
                for op in &mut ch.op {
                    op.phase = (op.phase + op.inc) & 0xFFFFF;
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
            let ssg = if ticks > 0 { ssg / ticks as f32 } else { self.ssg.level() };
            let v = fm as f32 / 8192.0 * 0.4 * self.fm_vol + ssg * 0.15 * self.ssg_vol;
            ctx.stream_push(self.stream, v, v);
        }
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

    fn update_irq(&self, ctx: &mut Ctx) {
        ctx.set_signal(self.irq, (self.status & 3 != 0) as u32);
    }

    fn timer_period(&self, ctx: &Ctx, b: bool) -> Time {
        let f = ctx.clock_freq(self.clock);
        let ticks = if b { (256 - self.regs[0x26] as u64) * 16 } else { 1024 - (((self.regs[0x24] as u64) << 2) | (self.regs[0x25] as u64 & 3)) };
        f.cycles_to_time(ticks * 12 * self.prescaler as u64)
    }

    fn write_reg(&mut self, r: u8, v: u8, ctx: &mut Ctx) {
        let old = self.regs[r as usize];
        self.regs[r as usize] = v;
        if r < 0x10 {
            self.ssg.write(r as usize, v);
            if r >= 0x0E {
                ctx.set_signal(self.port_out[r as usize - 0x0E], v as u32);
            }
            return;
        }
        match r {
            0x27 => {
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
            0x28 => {
                let c = (v & 3) as usize;
                if c < 3 {
                    for (i, bit) in [0x10u8, 0x20, 0x40, 0x80].iter().enumerate() {
                        if v & bit != 0 { self.ch[c].op[i].key_on() } else { self.ch[c].op[i].key_off() }
                    }
                }
            }
            0x2D => self.set_prescaler(6, ctx),
            0x2E => self.set_prescaler(3, ctx),
            0x2F => self.set_prescaler(2, ctx),
            0x30..=0x9F => {
                let c = (r & 3) as usize;
                if c == 3 {
                    return;
                }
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
                    0x60 => op.dr = v & 31,
                    0x70 => op.sr = v & 31,
                    0x80 => {
                        op.sl = v >> 4;
                        op.rr = v & 15;
                    }
                    _ => {}
                }
                self.update_channel(c);
            }
            0xA0..=0xA2 => {
                let c = (r & 3) as usize;
                self.ch[c].fnum = ((self.fnum_latch as u16 & 7) << 8) | v as u16;
                self.ch[c].block = (self.fnum_latch >> 3) & 7;
                self.update_channel(c);
            }
            0xA4..=0xA6 => self.fnum_latch = v & 0x3F,
            0xA8..=0xAA => {
                let k = (r & 3) as usize;
                self.ch3_fnum[k] = ((self.ch3_latch as u16 & 7) << 8) | v as u16;
                self.ch3_block[k] = (self.ch3_latch >> 3) & 7;
                self.update_channel(2);
            }
            0xAC..=0xAE => self.ch3_latch = v & 0x3F,
            0xB0..=0xB2 => {
                let c = (r & 3) as usize;
                self.ch[c].fb = (v >> 3) & 7;
                self.ch[c].alg = v & 7;
            }
            _ => {}
        }
    }

    /// The selected register, as the data port reads it.
    fn read_data(&self, ctx: &Ctx) -> u8 {
        match self.addr {
            0x0E | 0x0F => {
                let k = (self.addr - 0x0E) as usize;
                if self.ssg.regs[7] & (0x40 << k) == 0 { ctx.signal(self.port_in[k]) as u8 } else { self.ssg.regs[self.addr as usize] }
            }
            a if a < 0x10 => self.ssg.regs[a as usize],
            0xFF => 0x00,
            _ => 0xFF,
        }
    }

    fn write_addr(&mut self, v: u8, ctx: &mut Ctx) {
        self.addr = v;
        // the prescaler registers act on the address alone
        if (0x2D..=0x2F).contains(&v) {
            let now = ctx.now();
            self.render(now, ctx);
            self.write_reg(v, 0, ctx);
        }
    }

    fn write_data(&mut self, v: u8, ctx: &mut Ctx) {
        let now = ctx.now();
        self.render(now, ctx);
        self.write_reg(self.addr, v, ctx);
    }

    fn set_prescaler(&mut self, p: u32, ctx: &mut Ctx) {
        if self.prescaler != p {
            self.prescaler = p;
            let rate = self.sample_rate(ctx);
            ctx.set_stream_rate(self.stream, rate);
        }
    }
}

impl Device for Ym2203 {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.prescaler = 6;
        let rate = self.sample_rate(ctx);
        ctx.set_stream_rate(self.stream, rate);
        for r in 0..0x10u8 {
            self.write_reg(r, 0, ctx);
        }
        self.write_reg(7, 0x3F, ctx);
        for ch in &mut self.ch {
            for op in &mut ch.op {
                op.key = false;
                op.eg = Eg::Release;
                op.env = 1023;
            }
        }
        self.status = 0;
        self.mode = 0;
        self.regs[0x27] = 0;
        self.func = 0;
        self.latch = 0;
        ctx.cancel(self.id, EV_TA);
        ctx.cancel(self.id, EV_TB);
        self.update_irq(ctx);
    }
    fn io_regs(&self) -> u32 {
        2
    }
    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        if self.bus_control {
            if reg == 0 || ctx.signal(self.enable) == 0 {
                return 0xFF;
            }
            return match self.func {
                4 => self.status & 3,
                9 if self.addr == 0x0E => ctx.signal(self.port_in[0]) as u8,
                9 => 0x00,
                _ => self.latch,
            };
        }
        if ctx.signal(self.enable) == 0 {
            return 0xFF;
        }
        if reg == 0 {
            return self.status & 3;
        }
        self.read_data(ctx)
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        if self.bus_control {
            if ctx.signal(self.enable) == 0 {
                return;
            }
            if reg == 0 {
                self.func = v & 0x0F;
                match self.func {
                    1 => self.latch = self.read_data(ctx),
                    2 => self.write_data(self.latch, ctx),
                    3 => self.write_addr(self.latch, ctx),
                    _ => {}
                }
            } else {
                // the function stays on the bus: a new byte goes straight through
                self.latch = v;
                match self.func {
                    2 => self.write_data(v, ctx),
                    3 => self.write_addr(v, ctx),
                    _ => {}
                }
            }
            return;
        }
        if ctx.signal(self.enable) == 0 {
            return;
        }
        if reg == 0 {
            self.write_addr(v, ctx);
        } else {
            self.write_data(v, ctx);
        }
    }
    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        let now = ctx.now();
        self.render(now, ctx);
        let ctrl = self.regs[0x27];
        if tag == EV_TA {
            if ctrl & 4 != 0 {
                self.status |= 1;
            }
            if self.mode == 0x80 {
                // CSM: key on/off all operators of channel 3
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
    fn debug_state(&self) -> String {
        format!("addr={:02X} status={:02X} r27={:02X} prescaler={}", self.addr, self.status, self.regs[0x27], self.prescaler)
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
        s.f(&mut self.ssg);
        s.f(&mut self.ssg_acc);
        if self.bus_control {
            s.f(&mut self.func);
            s.f(&mut self.latch);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The envelope after `steps` envelope clocks of an operator released at
    /// `rr` (key code 0) from full volume.
    fn released(rr: u8, steps: u32) -> i32 {
        let mut op = Op { rr, ..Default::default() };
        op.key_on();
        op.env = 0;
        op.key_off();
        for c in 1..=steps {
            op.eg_step(c);
        }
        op.env
    }

    #[test]
    fn the_fastest_release_silences_at_once() {
        // RR 15 is rate 62 and more: 8 a step, silent within 128 steps
        assert_eq!(released(15, 128), 1023);
        assert_eq!(released(14, 2000), 1023);
        assert!(released(1, 2000) < 1023);
    }
}

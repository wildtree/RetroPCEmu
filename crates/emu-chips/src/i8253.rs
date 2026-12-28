//! Intel 8253/8254 programmable interval timer.
//!
//! regs:    0-2 counters, 3 control word
//! params:  clocks = ["clk0", "clk1", ""]  clock domain per counter ("" = clocked by the
//!          `clkN` input signal's rising edges, e.g. for cascades)
//!          audio = n or [n, ...]   counter(s) whose output is rendered as sound (square
//!          wave) instead of scheduled events; audio_rate (48000); volume
//!          rate = n or [n, ...]    counter(s) that clock a UART: `hzN` has the frequency
//!          instead of an event at every edge of `outN`
//! inputs:  gate0..gate2 (default 1), clk0..clk2 (edge-clocked counters),
//!          sound0..sound2 (default 1: 0 disconnects that counter from the speaker,
//!          e.g. the PCG-8100's per-channel key-on bits)
//! outputs: out0..out2; hz0..hz2 (`rate` counters: Hz, 0 while stopped)

use emu_core::audio::StreamId;
use emu_core::state::StateField;
use emu_core::{BuildCtx, ClockId, Ctx, DevId, Device, Freq, SigId, StateIo, Time};

#[derive(Default)]
struct Counter {
    mode: u8,
    rw: u8,
    bcd: bool,
    reload: u32,
    write_hi: bool,
    read_hi: bool,
    latch: Option<u16>,
    partial: u8,
    clock: Option<ClockId>,
    _clk_sig: Option<SigId>,
    gate: SigId,
    out_sig: SigId,
    running: bool,
    start: Time,
    count: u32, // edge-clocked counters only
    out: bool,
    phase_hi: bool,
}

impl StateField for Counter {
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.mode);
        s.f(&mut self.rw);
        s.f(&mut self.bcd);
        s.f(&mut self.reload);
        s.f(&mut self.write_hi);
        s.f(&mut self.read_hi);
        s.f(&mut self.latch);
        s.f(&mut self.partial);
        s.f(&mut self.running);
        s.f(&mut self.start);
        s.f(&mut self.count);
        s.f(&mut self.out);
        s.f(&mut self.phase_hi);
    }
}

pub struct I8253 {
    id: DevId,
    c: Vec<Counter>,
    audio: Vec<usize>,
    rate: Vec<(usize, SigId)>,
    stream: Option<StreamId>,
    audio_rate: f64,
    phase: [f64; 3],
    sound_en: [SigId; 3],
    /// (counter, phase step) of each sounding channel since the last change: what is
    /// rendered up to a change is as it was before it. None (at first, and after an old
    /// snapshot): to be found out.
    tones: Option<Vec<(usize, f64)>>,
}

fn n_of(c: &Counter) -> u64 {
    if c.reload == 0 { 0x10000 } else { c.reload as u64 }
}

impl I8253 {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let clocks: Vec<String> = bc
            .table
            .get("clocks")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect())
            .unwrap_or_default();
        let mut c = vec![];
        for i in 0..3 {
            let name = clocks.get(i).cloned().unwrap_or_default();
            let clock = if name.is_empty() {
                None
            } else {
                Some(bc.w.clocks.iter().position(|x| x.name == name).ok_or_else(|| format!("i8253 '{}': unknown clock '{}'", bc.name, name))? as ClockId)
            };
            let clk_sig = if clock.is_none() && bc.has_input(&format!("clk{}", i)) {
                Some(bc.input_listen(&format!("clk{}", i), 0, 10 + i as u32))
            } else {
                None
            };
            let gate = bc.input_listen(&format!("gate{}", i), 1, i as u32);
            c.push(Counter { clock, _clk_sig: clk_sig, gate, out_sig: bc.output(&format!("out{}", i)), out: true, ..Default::default() });
        }
        let list = |key: &str| -> Result<Vec<usize>, String> {
            let v: Vec<usize> = match bc.table.get(key) {
                Some(toml::Value::Integer(n)) => vec![*n as usize],
                Some(toml::Value::Array(a)) => a.iter().filter_map(|x| x.as_integer()).map(|n| n as usize).collect(),
                _ => vec![],
            };
            if v.iter().any(|&n| n > 2) {
                return Err(format!("i8253 '{}': {} counter out of range", bc.name, key));
            }
            Ok(v)
        };
        let audio = list("audio")?;
        let rate = list("rate")?.into_iter().map(|n| (n, bc.output(&format!("hz{}", n)))).collect();
        let audio_rate = bc.float("audio_rate", 48000.0);
        let stream = if audio.is_empty() { None } else { Some(bc.add_stream(Freq::from_hz(audio_rate))) };
        let sound_en = [0, 1, 2].map(|i| bc.input_listen(&format!("sound{}", i), 1, 20 + i as u32));
        Ok(I8253 { id: bc.id, c, audio, rate, stream, audio_rate, phase: [0.0; 3], sound_en, tones: None })
    }

    fn freq(&self, i: usize, ctx: &Ctx) -> Freq {
        self.c[i].clock.map(|c| ctx.clock_freq(c)).unwrap_or(Freq::STOPPED)
    }

    fn set_out(&mut self, i: usize, v: bool, ctx: &mut Ctx) {
        self.c[i].out = v;
        if !self.audio.contains(&i) {
            ctx.set_signal(self.c[i].out_sig, v as u32);
        }
    }

    /// Elapsed input clocks since the counter (re)started.
    fn elapsed(&self, i: usize, ctx: &Ctx) -> u64 {
        let f = self.freq(i, ctx);
        f.time_to_cycles(ctx.now().saturating_sub(self.c[i].start))
    }

    fn current_count(&self, i: usize, ctx: &Ctx) -> u16 {
        let c = &self.c[i];
        if !c.running {
            return c.reload as u16;
        }
        if c.clock.is_none() {
            return c.count as u16;
        }
        let n = n_of(c);
        let e = self.elapsed(i, ctx);
        let v = match c.mode {
            0 | 1 | 4 | 5 => n.wrapping_sub(e) & 0xFFFF,
            2 => n - (e % n),
            3 => {
                let half = n.div_ceil(2).max(1);
                (n - (e % half) * 2) & 0xFFFE
            }
            _ => 0,
        };
        v as u16
    }

    /// Schedule the next output transition of a clock-domain counter.
    fn schedule(&mut self, i: usize, ctx: &mut Ctx) {
        if self.rate.iter().any(|r| r.0 == i) {
            return self.update_rate(i, ctx);
        }
        let c = &self.c[i];
        if !c.running || c.clock.is_none() || self.audio.contains(&i) {
            ctx.cancel(self.id, i as u32);
            return;
        }
        let f = self.freq(i, ctx);
        if f.is_stopped() {
            return;
        }
        let n = n_of(c);
        let e = self.elapsed(i, ctx);
        let next = match c.mode {
            0 | 1 => {
                if e >= n {
                    return;
                }
                n
            }
            4 | 5 => {
                if e >= n {
                    return;
                }
                n
            }
            2 => (e / n + 1) * n,
            3 => {
                let half = n.div_ceil(2).max(1);
                (e / half + 1) * half
            }
            _ => return,
        };
        // round up so that, when the event fires, `elapsed` really has reached `next`
        let at = (c.start + f.cycles_to_time_ceil(next)).max(ctx.now() + 1);
        ctx.schedule(self.id, i as u32, at);
    }

    fn update_rate(&self, i: usize, ctx: &mut Ctx) {
        let Some(&(_, sig)) = self.rate.iter().find(|r| r.0 == i) else { return };
        let c = &self.c[i];
        let on = c.running && matches!(c.mode, 2 | 3);
        ctx.set_signal(sig, if on { (self.freq(i, ctx).hz() / n_of(c) as f64).round() as u32 } else { 0 });
    }

    fn start(&mut self, i: usize, ctx: &mut Ctx) {
        let gate = ctx.signal(self.c[i].gate) != 0;
        let c = &mut self.c[i];
        c.start = ctx.now();
        c.count = n_of(c) as u32;
        c.phase_hi = true;
        // modes 1 and 5 wait for a gate trigger
        c.running = !matches!(c.mode, 1 | 5) && (gate || matches!(c.mode, 0 | 4));
        let low = c.mode == 0;
        self.set_out(i, !low, ctx);
        self.schedule(i, ctx);
    }

    fn edge(&mut self, i: usize, ctx: &mut Ctx) {
        let gate = ctx.signal(self.c[i].gate) != 0;
        if !self.c[i].running || !gate {
            return;
        }
        let n = n_of(&self.c[i]) as u32;
        let c = &mut self.c[i];
        c.count = c.count.saturating_sub(1);
        match c.mode {
            0 | 1 | 4 | 5 => {
                if c.count == 0 {
                    c.running = false;
                    let m = c.mode;
                    if m == 4 || m == 5 {
                        self.set_out(i, false, ctx);
                        self.set_out(i, true, ctx);
                    } else {
                        self.set_out(i, true, ctx);
                    }
                }
            }
            2 => {
                if c.count == 0 {
                    c.count = n;
                    self.set_out(i, false, ctx);
                    self.set_out(i, true, ctx);
                }
            }
            3 => {
                let half = if c.phase_hi { n.div_ceil(2) } else { n / 2 };
                if n - c.count >= half {
                    c.count = n;
                    c.phase_hi = !c.phase_hi;
                    let o = c.phase_hi;
                    self.set_out(i, o, ctx);
                }
            }
            _ => {}
        }
    }

    /// What sounds from now on. Everything that may change it renders up to now first
    /// and calls this afterwards.
    fn tune(&mut self, ctx: &Ctx) {
        let mut tones = self.tones.take().unwrap_or_default();
        tones.clear();
        for &a in &self.audio {
            let c = &self.c[a];
            let gate = ctx.signal(c.gate) != 0;
            let en = ctx.signal(self.sound_en[a]) != 0;
            let f = self.freq(a, ctx).hz();
            if c.running && gate && en && c.mode == 3 && f > 0.0 {
                tones.push((a, f / n_of(c) as f64 / self.audio_rate));
            }
        }
        self.tones = Some(tones);
    }

    fn render(&mut self, until: Time, ctx: &mut Ctx) {
        let Some(s) = self.stream else { return };
        let due = ctx.stream_due(s, until);
        if due == 0 {
            return;
        }
        if self.tones.is_none() {
            self.tune(ctx);
        }
        for _ in 0..due {
            let mut v = 0.0f32;
            for &(a, step) in self.tones.iter().flatten() {
                self.phase[a] = (self.phase[a] + step) % 1.0;
                v += if self.phase[a] < 0.5 { 0.25 } else { -0.25 };
            }
            ctx.stream_push(s, v, v);
        }
    }

    fn write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        if reg == 3 {
            let i = (v >> 6) as usize;
            if i == 3 {
                return; // 8254 read-back: not supported
            }
            let rw = (v >> 4) & 3;
            if rw == 0 {
                let cur = self.current_count(i, ctx);
                self.c[i].latch = Some(cur);
                return;
            }
            let c = &mut self.c[i];
            c.rw = rw;
            c.mode = match (v >> 1) & 7 {
                6 => 2,
                7 => 3,
                m => m,
            };
            c.bcd = v & 1 != 0;
            c.write_hi = false;
            c.read_hi = false;
            c.running = false;
            let out = c.mode != 0;
            self.set_out(i, out, ctx);
            ctx.cancel(self.id, i as u32);
            self.update_rate(i, ctx);
            return;
        }
        let i = reg as usize;
        let c = &mut self.c[i];
        let done = match c.rw {
            1 => {
                c.reload = v as u32;
                true
            }
            2 => {
                c.reload = (v as u32) << 8;
                true
            }
            _ => {
                if c.write_hi {
                    c.reload = (c.partial as u32) | ((v as u32) << 8);
                    c.write_hi = false;
                    true
                } else {
                    c.partial = v;
                    c.write_hi = true;
                    false
                }
            }
        };
        if done {
            self.start(i, ctx);
        }
    }

    fn gate(&mut self, i: usize, value: u32, ctx: &mut Ctx) {
        let mode = self.c[i].mode;
        if value != 0 {
            if matches!(mode, 1 | 2 | 3 | 5) {
                self.c[i].running = true;
                self.c[i].start = ctx.now();
                self.c[i].count = n_of(&self.c[i]) as u32;
                if mode == 1 {
                    self.set_out(i, false, ctx);
                }
                self.schedule(i, ctx);
            }
        } else if matches!(mode, 2 | 3) {
            self.c[i].running = false;
            self.set_out(i, true, ctx);
            ctx.cancel(self.id, i as u32);
            self.update_rate(i, ctx);
        }
    }
}

impl Device for I8253 {
    fn reset(&mut self, ctx: &mut Ctx) {
        let now = ctx.now();
        self.render(now, ctx);
        for i in 0..3 {
            let c = &mut self.c[i];
            c.running = false;
            c.mode = 0;
            c.rw = 3;
            c.latch = None;
            c.write_hi = false;
            c.read_hi = false;
            self.set_out(i, true, ctx);
            ctx.cancel(self.id, i as u32);
            self.update_rate(i, ctx);
        }
        self.tune(ctx);
    }
    fn io_regs(&self) -> u32 {
        4
    }
    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        let i = reg as usize;
        if i >= 3 {
            return 0xFF;
        }
        let cur = self.c[i].latch.unwrap_or_else(|| self.current_count(i, ctx));
        let c = &mut self.c[i];
        match c.rw {
            1 => {
                c.latch = None;
                cur as u8
            }
            2 => {
                c.latch = None;
                (cur >> 8) as u8
            }
            _ => {
                let v = if c.read_hi { (cur >> 8) as u8 } else { cur as u8 };
                if c.read_hi {
                    c.latch = None;
                } else if c.latch.is_none() {
                    c.latch = Some(cur);
                }
                c.read_hi = !c.read_hi;
                v
            }
        }
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        let now = ctx.now();
        self.render(now, ctx);
        self.write(reg, v, ctx);
        self.tune(ctx);
    }
    fn on_signal(&mut self, input: u32, value: u32, ctx: &mut Ctx) {
        let now = ctx.now();
        self.render(now, ctx);
        match input {
            0..10 => self.gate(input as usize, value, ctx),
            10..20 if value != 0 => self.edge((input - 10) as usize, ctx),
            // (20 and up: a speaker connection)
            _ => {}
        }
        self.tune(ctx);
    }
    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        let i = tag as usize;
        if !self.c[i].running {
            return;
        }
        match self.c[i].mode {
            0 | 1 => {
                self.set_out(i, true, ctx);
                self.c[i].running = false;
            }
            4 | 5 => {
                self.set_out(i, false, ctx);
                self.set_out(i, true, ctx);
                self.c[i].running = false;
            }
            2 => {
                self.set_out(i, false, ctx);
                self.set_out(i, true, ctx);
            }
            3 => {
                let o = !self.c[i].out;
                self.set_out(i, o, ctx);
            }
            _ => {}
        }
        self.schedule(i, ctx);
    }
    fn on_clock_change(&mut self, ctx: &mut Ctx) {
        let now = ctx.now();
        self.render(now, ctx);
        for i in 0..3 {
            self.schedule(i, ctx);
        }
        self.tune(ctx);
    }
    fn sound_update(&mut self, until: Time, ctx: &mut Ctx) {
        self.render(until, ctx);
    }
    fn query(&self, key: &str) -> Option<i64> {
        // "reload0".."reload2": the count last written to a counter
        let i: usize = key.strip_prefix("reload")?.parse().ok()?;
        self.c.get(i).map(|c| c.reload as i64)
    }
    fn debug_state(&self) -> String {
        self.c
            .iter()
            .enumerate()
            .map(|(i, c)| format!("c{}: mode={} n={:#x} run={} out={}", i, c.mode, c.reload, c.running, c.out))
            .collect::<Vec<_>>()
            .join(" | ")
    }

    fn state(&mut self, s: &mut StateIo) {
        s.slice(&mut self.c);
        s.f(&mut self.phase);
        if s.loading() {
            self.tones = None; // (a snapshot from before it was kept leaves it so)
        }
        s.f(&mut self.tones);
    }
}

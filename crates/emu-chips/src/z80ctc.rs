//! Zilog Z80 CTC (four counter/timer channels) and a Z80 interrupt daisy chain.
//!
//! z80ctc
//! regs:    0-3 channels (w: control word / time constant / vector on channel 0;
//!          r: the down counter)
//! inputs:  trg0-trg3 (counter-mode clock / timer trigger, edge per channel's control),
//!          connected (default 1; 0: absent, reads FFh, writes ignored)
//! outputs: int, zc0-zc3 (a pulse when the channel reaches zero), hz0-hz3 (how many times
//!          a second it does, for whatever it is the clock of; 0: stopped, or clocked by
//!          `trg`)
//! params:  link = [[from, to], ...]: channel `from`'s zero count clocks channel `to`
//!          (the X1's FM board: [[0, 3]])
//!          trg_hz = [n, n, n, n]: a clock of n Hz is on the channel's CLK/TRG (0: what
//!          `trg` says). It is not counted edge by edge: `zc` pulses only for a channel
//!          that interrupts or clocks another
//! The clock domain is the CTC clock (timer mode counts it / 16 or / 256).
//! Interrupt acknowledge returns vector + channel * 2 of the highest pending channel.
//!
//! z80_daisy
//! A Z80 IM2 daisy chain: the CPU's `int_ack` names this device; it passes the
//! acknowledge on to the first device of `devices` whose interrupt input is active.
//! A device whose interrupt was acknowledged is under service until the CPU
//! executes a RETI: until then it and every device after it in the chain cannot
//! interrupt (IEO low), and only the ones before it can, so a handler that
//! enables interrupts again is never entered by a lower priority one.
//! params:  devices (names, highest priority first)
//! inputs:  int0, int1, ... (each device's interrupt line, in the same order)
//! outputs: int (any of them)

use emu_core::state::StateField;
use emu_core::{BuildCtx, ClockId, Ctx, DevId, Device, SigId, StateIo, Time, SEC};

const CTRL_INT: u8 = 0x80;
const CTRL_COUNTER: u8 = 0x40;
const CTRL_PRE256: u8 = 0x20;
const CTRL_RISING: u8 = 0x10;
const CTRL_TRIGGER: u8 = 0x08;
const CTRL_TC: u8 = 0x04;
const CTRL_RESET: u8 = 0x02;

#[derive(Clone, Copy, Default)]
struct Chan {
    ctrl: u8,
    tc: u32,
    down: u32,
    running: bool,
    want_tc: bool,
    /// timer mode: when the count was last (re)started, and its period
    start: Time,
    period: Time,
    trg: bool,
    pending: bool,
}

impl StateField for Chan {
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.ctrl);
        s.f(&mut self.tc);
        s.f(&mut self.down);
        s.f(&mut self.running);
        s.f(&mut self.want_tc);
        s.f(&mut self.start);
        s.f(&mut self.period);
        s.f(&mut self.trg);
        s.f(&mut self.pending);
    }
}

pub struct Z80Ctc {
    id: DevId,
    clock: ClockId,
    int: SigId,
    zc: [SigId; 4],
    hz: [SigId; 4],
    trg_hz: [u32; 4],
    _trg: [SigId; 4],
    connected: SigId,
    ch: [Chan; 4],
    vector: u8,
    links: Vec<(usize, usize)>,
}

const EV_ZC_END: u32 = 8;

impl Z80Ctc {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let mut links = vec![];
        if let Some(a) = bc.table.get("link").and_then(|v| v.as_array()) {
            for p in a {
                let p = p.as_array().ok_or("z80ctc: link entries are [from, to]")?;
                let (f, t) = (p.first().and_then(|v| v.as_integer()), p.get(1).and_then(|v| v.as_integer()));
                match (f, t) {
                    (Some(f @ 0..=3), Some(t @ 0..=3)) => links.push((f as usize, t as usize)),
                    _ => return Err("z80ctc: link channels are 0-3".into()),
                }
            }
        }
        let mut trg_hz = [0; 4];
        if let Some(a) = bc.table.get("trg_hz").and_then(|v| v.as_array()) {
            for (o, v) in trg_hz.iter_mut().zip(a) {
                *o = v.as_integer().and_then(|v| u32::try_from(v).ok()).ok_or("z80ctc: trg_hz takes four frequencies")?;
            }
        }
        Ok(Z80Ctc {
            id: bc.id,
            clock: bc.clock()?,
            int: bc.output("int"),
            zc: [bc.output("zc0"), bc.output("zc1"), bc.output("zc2"), bc.output("zc3")],
            hz: [bc.output("hz0"), bc.output("hz1"), bc.output("hz2"), bc.output("hz3")],
            trg_hz,
            _trg: [bc.input_listen("trg0", 0, 0), bc.input_listen("trg1", 0, 1), bc.input_listen("trg2", 0, 2), bc.input_listen("trg3", 0, 3)],
            connected: bc.input("connected", 1),
            ch: [Chan::default(); 4],
            vector: 0,
            links,
        })
    }

    fn update_int(&self, ctx: &mut Ctx) {
        let any = self.ch.iter().any(|c| c.pending);
        ctx.set_signal(self.int, any as u32);
    }

    /// The channel runs by itself: a timer, or a counter of a steady clock.
    fn timed(&self, c: usize) -> bool {
        self.ch[c].ctrl & CTRL_COUNTER == 0 || self.trg_hz[c] != 0
    }

    fn update_hz(&self, c: usize, ctx: &mut Ctx) {
        let ch = &self.ch[c];
        let hz = if !ch.running {
            0
        } else if ch.ctrl & CTRL_COUNTER != 0 {
            self.trg_hz[c] / ch.tc
        } else {
            (SEC / ch.period.max(1)) as u32
        };
        ctx.set_signal(self.hz[c], hz);
    }

    fn period(&self, c: usize, ctx: &Ctx) -> Time {
        if self.ch[c].ctrl & CTRL_COUNTER != 0 {
            return SEC * self.ch[c].tc as u64 / self.trg_hz[c] as u64;
        }
        let pre = if self.ch[c].ctrl & CTRL_PRE256 != 0 { 256 } else { 16 };
        ctx.clock_freq(self.clock).cycles_to_time(pre * self.ch[c].tc as u64)
    }

    fn start_timer(&mut self, c: usize, ctx: &mut Ctx) {
        let p = self.period(c, ctx);
        let ch = &mut self.ch[c];
        ch.running = true;
        ch.start = ctx.now();
        ch.period = p;
        let heard = ch.ctrl & (CTRL_COUNTER | CTRL_INT) != CTRL_COUNTER || self.links.iter().any(|l| l.0 == c);
        ctx.cancel(self.id, c as u32);
        if heard {
            ctx.schedule_in(self.id, c as u32, p);
        }
        self.update_hz(c, ctx);
    }

    /// The channel reached zero: interrupt, ZC pulse, linked channels.
    fn zero(&mut self, c: usize, ctx: &mut Ctx) {
        if self.ch[c].ctrl & CTRL_INT != 0 {
            self.ch[c].pending = true;
            self.update_int(ctx);
        }
        ctx.set_signal(self.zc[c], 1);
        ctx.schedule_in(self.id, EV_ZC_END + c as u32, 1);
        let links: Vec<usize> = self.links.iter().filter(|l| l.0 == c).map(|l| l.1).collect();
        for t in links {
            self.edge(t, ctx);
        }
    }

    /// An active edge on a channel's CLK/TRG input.
    fn edge(&mut self, c: usize, ctx: &mut Ctx) {
        let ch = self.ch[c];
        if ch.want_tc || ch.ctrl & CTRL_RESET != 0 {
            return;
        }
        if ch.ctrl & CTRL_COUNTER != 0 {
            if self.trg_hz[c] != 0 {
                return;
            }
            let d = self.ch[c].down.saturating_sub(1);
            if d == 0 {
                self.ch[c].down = self.ch[c].tc;
                self.zero(c, ctx);
            } else {
                self.ch[c].down = d;
            }
        } else if ch.ctrl & CTRL_TRIGGER != 0 && !ch.running {
            self.start_timer(c, ctx);
        }
    }
}

impl Device for Z80Ctc {
    fn reset(&mut self, ctx: &mut Ctx) {
        for c in 0..4 {
            ctx.cancel(self.id, c as u32);
            self.ch[c] = Chan { ctrl: CTRL_RESET, tc: 256, down: 256, ..Default::default() };
            ctx.set_signal(self.zc[c], 0);
            ctx.set_signal(self.hz[c], 0);
        }
        self.update_int(ctx);
    }
    fn io_regs(&self) -> u32 {
        4
    }
    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        if ctx.signal(self.connected) == 0 {
            return 0xFF;
        }
        let c = (reg & 3) as usize;
        let ch = self.ch[c];
        if self.timed(c) && ch.running && ch.period > 0 {
            // timer: what is left of the period, in prescaled counts
            let left = ch.period.saturating_sub((ctx.now() - ch.start) % ch.period);
            ((left * ch.tc as u64 / ch.period) as u32 + 1).min(256) as u8
        } else {
            ch.down as u8
        }
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        if ctx.signal(self.connected) == 0 {
            return;
        }
        let c = (reg & 3) as usize;
        if self.ch[c].want_tc {
            let tc = if v == 0 { 256 } else { v as u32 };
            let ch = &mut self.ch[c];
            ch.tc = tc;
            ch.down = tc;
            ch.want_tc = false;
            ch.ctrl &= !CTRL_RESET;
            let waits = ch.ctrl & CTRL_COUNTER == 0 && ch.ctrl & CTRL_TRIGGER != 0;
            if self.timed(c) && (!waits || self.ch[c].running) {
                self.start_timer(c, ctx);
            }
            return;
        }
        if v & 1 == 0 {
            if c == 0 {
                self.vector = v & 0xF8;
            }
            return;
        }
        let ch = &mut self.ch[c];
        ch.ctrl = v;
        if v & CTRL_INT == 0 {
            ch.pending = false;
        }
        if v & CTRL_TC != 0 {
            ch.want_tc = true;
        }
        if v & CTRL_RESET != 0 {
            ch.running = false;
            ctx.cancel(self.id, c as u32);
            self.update_hz(c, ctx);
        } else if v & (CTRL_TC | CTRL_COUNTER) == CTRL_COUNTER && ch.running && self.trg_hz[c] != 0 {
            self.start_timer(c, ctx); // it may interrupt from now on
        }
        self.update_int(ctx);
    }
    fn int_ack(&mut self, ctx: &mut Ctx) -> u8 {
        let c = self.ch.iter().position(|c| c.pending);
        let v = match c {
            Some(c) => {
                self.ch[c].pending = false;
                self.vector | (c as u8) << 1
            }
            None => self.vector,
        };
        self.update_int(ctx);
        v
    }
    fn on_signal(&mut self, input: u32, value: u32, ctx: &mut Ctx) {
        let c = input as usize;
        let level = value != 0;
        let rising = self.ch[c].ctrl & CTRL_RISING != 0;
        let was = self.ch[c].trg;
        self.ch[c].trg = level;
        if level != was && level == rising {
            self.edge(c, ctx);
        }
    }
    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        if tag >= EV_ZC_END {
            ctx.set_signal(self.zc[(tag - EV_ZC_END) as usize], 0);
            return;
        }
        let c = tag as usize;
        if !self.ch[c].running {
            return;
        }
        self.ch[c].start = ctx.now();
        ctx.schedule_in(self.id, c as u32, self.ch[c].period);
        self.zero(c, ctx);
    }
    fn on_clock_change(&mut self, ctx: &mut Ctx) {
        for c in 0..4 {
            if self.ch[c].running {
                self.start_timer(c, ctx);
            }
        }
    }
    fn debug_state(&self) -> String {
        let s: Vec<String> = self.ch.iter().map(|c| format!("{:02X}/{}{}", c.ctrl, c.tc, if c.pending { "*" } else { "" })).collect();
        format!("vec={:02X} {}", self.vector, s.join(" "))
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.ch);
        s.f(&mut self.vector);
    }
}

// ====================================================================== z80_daisy

pub struct Z80Daisy {
    devs: Vec<DevId>,
    ints: Vec<SigId>,
    int: SigId,
    /// the devices under service (bit = position in the chain)
    serving: u32,
}

impl Z80Daisy {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let names: Vec<String> = bc.str_list("devices").unwrap_or_default();
        if names.is_empty() {
            return Err("z80_daisy: devices = [..] is needed".into());
        }
        let devs = names.iter().map(|n| bc.device_named(n)).collect::<Result<Vec<_>, _>>()?;
        let ints = (0..names.len()).map(|i| bc.input_listen(&format!("int{}", i), 0, i as u32)).collect();
        if names.len() > 32 {
            return Err("z80_daisy: at most 32 devices".into());
        }
        Ok(Z80Daisy { devs, ints, int: bc.output("int"), serving: 0 })
    }

    /// The devices that may interrupt now: those before the first one under service.
    fn allowed(&self) -> usize {
        (self.serving.trailing_zeros() as usize).min(self.ints.len())
    }

    fn update(&self, ctx: &mut Ctx) {
        let any = self.ints[..self.allowed()].iter().any(|s| ctx.signal(*s) != 0);
        ctx.set_signal(self.int, any as u32);
    }
}

impl Device for Z80Daisy {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.serving = 0;
        self.update(ctx);
    }
    fn on_signal(&mut self, _input: u32, _value: u32, ctx: &mut Ctx) {
        self.update(ctx);
    }
    fn int_ack(&mut self, ctx: &mut Ctx) -> u8 {
        let Some(i) = (0..self.allowed()).find(|&i| ctx.signal(self.ints[i]) != 0) else { return 0xFF };
        self.serving |= 1 << i;
        let v = ctx.int_ack(Some(self.devs[i]));
        self.update(ctx);
        v
    }
    fn reti(&mut self, ctx: &mut Ctx) {
        // the RETI ends the interrupt of the device being served that is first in
        // the chain (any later one was interrupted by it)
        self.serving &= self.serving.wrapping_sub(1);
        self.update(ctx);
    }
    fn debug_state(&self) -> String {
        let serving: Vec<String> = (0..self.ints.len()).filter(|i| self.serving & (1 << i) != 0).map(|i| i.to_string()).collect();
        format!("under service: [{}]", serving.join(", "))
    }
    fn state(&mut self, s: &mut StateIo) {
        if s.loading() {
            self.serving = 0; // a snapshot from before this was kept: nothing under service
        }
        s.f(&mut self.serving);
    }
}

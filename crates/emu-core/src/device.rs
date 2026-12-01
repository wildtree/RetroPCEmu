//! Device trait and the runtime context handed to devices.

use crate::audio::{Audio, StreamId};
use crate::expr::{Expr, Vars, NO_VARS};
use crate::host::{Frame, KeyCode, Layer};
use crate::io::{IoId, IoRead, IoSpace, IoWrite};
use crate::media::{MediaCmd, MediaInfo, MediaStatus};
use crate::memory::{Memory, PAGE_DEV, PAGE_IO, PAGE_MEM, Space, SpaceId};
use crate::sched::Scheduler;
use crate::signal::{Listener, SigId, Signals};
use crate::time::{Freq, Time};
use std::cell::RefCell;

pub type DevId = u32;
pub type ClockId = u32;
pub type DevCell = RefCell<Box<dyn Device>>;

/// A hardware component. Every method has a default so a chip only implements
/// what it actually does.
pub trait Device {
    /// Called at power-on and on machine reset. Set initial outputs and timers here.
    fn reset(&mut self, _ctx: &mut Ctx) {}

    /// Number of I/O registers (consecutive ports) the device exposes.
    fn io_regs(&self) -> u32 {
        1
    }
    fn io_read(&mut self, _reg: u32, _ctx: &mut Ctx) -> u8 {
        0xFF
    }
    fn io_write(&mut self, _reg: u32, _v: u8, _ctx: &mut Ctx) {}

    /// Memory-mapped access (map rules with `read = "@device"`).
    fn mem_read(&mut self, _offset: u32, _ctx: &mut Ctx) -> u8 {
        0xFF
    }
    fn mem_write(&mut self, _offset: u32, _v: u8, _ctx: &mut Ctx) {}

    /// A listened input signal changed.
    fn on_signal(&mut self, _input: u32, _value: u32, _ctx: &mut Ctx) {}
    /// A scheduled event fired.
    fn on_event(&mut self, _tag: u32, _ctx: &mut Ctx) {}
    /// The device's clock domain changed frequency.
    fn on_clock_change(&mut self, _ctx: &mut Ctx) {}

    /// Called before an access to pages mapped with `hold = "<this device>"`: the
    /// device may hold the CPU (`Ctx::stall_cpu`), e.g. until the display blanks.
    fn bus_hold(&mut self, _ctx: &mut Ctx) {}

    /// Interrupt acknowledge cycle (interrupt controllers return the vector/opcode).
    fn int_ack(&mut self, _ctx: &mut Ctx) -> u8 {
        0xFF
    }

    /// Executing devices (CPUs) return true and implement `run`.
    fn is_cpu(&self) -> bool {
        false
    }
    /// Execute until `ctx.limit()` cycles (re-read every instruction: it can shrink).
    fn run(&mut self, _ctx: &mut Ctx) {}
    /// Current cycle counter of an executing device.
    fn cycles(&self) -> u64 {
        0
    }

    /// Display devices: draw the current picture into `out` (the device chooses the
    /// size). Called by a `screen` compositor once per frame.
    fn render(&mut self, _ctx: &mut Ctx, _out: &mut Layer) {}

    /// Sound devices: generate samples up to `until`.
    fn sound_update(&mut self, _until: Time, _ctx: &mut Ctx) {}

    /// Host keyboard event. Return true if consumed.
    fn key_event(&mut self, _key: KeyCode, _down: bool, _ctx: &mut Ctx) -> bool {
        false
    }

    /// Host key that produced the character `ch` with the host's own layout
    /// (character input mode). On release `ch` is None. Return true if consumed;
    /// otherwise the frontend's event is delivered as a plain [`key_event`](Self::key_event).
    fn char_event(&mut self, _key: KeyCode, _ch: Option<char>, _down: bool, _ctx: &mut Ctx) -> bool {
        false
    }

    /// Host gamepad `pad` now has `state` (bits: [`crate::host::PAD_UP`] ...).
    /// Return true if consumed.
    fn pad_event(&mut self, _pad: u32, _state: u32, _ctx: &mut Ctx) -> bool {
        false
    }

    /// Removable media (disk drives, tape decks...): one name per slot.
    fn media_slots(&self) -> Vec<String> {
        vec![]
    }
    fn media_info(&self, _slot: usize) -> MediaInfo {
        MediaInfo::default()
    }
    fn media_insert(&mut self, _slot: usize, _data: Vec<u8>, _name: &str, _ctx: &mut Ctx) -> Result<(), String> {
        Err("device has no media".into())
    }
    /// Remove the medium; returns its contents if they were modified (to write back).
    fn media_eject(&mut self, _slot: usize, _ctx: &mut Ctx) -> Option<Vec<u8>> {
        None
    }
    /// Current contents in the slot's save format (first extension of `media_info`).
    fn media_save(&self, _slot: usize) -> Option<Vec<u8>> {
        None
    }
    fn media_status(&self, _slot: usize) -> MediaStatus {
        MediaStatus::default()
    }
    fn media_command(&mut self, _slot: usize, _cmd: MediaCmd, _ctx: &mut Ctx) -> Result<(), String> {
        Err("not supported by this device".into())
    }

    /// Loosely-coupled introspection between devices (e.g. "ch2.addr" on a DMA controller).
    fn query(&self, _key: &str) -> Option<i64> {
        None
    }
    /// Human-readable state for debugging.
    fn debug_state(&self) -> String {
        String::new()
    }
}

pub struct ClockDomain {
    pub name: String,
    pub freq: Freq,
    pub expr: Expr,
    pub devices: Vec<DevId>,
}

/// Bookkeeping for an executing device: its local time is
/// `base_time + freq.cycles_to_time(cycles - cycle_base)`.
pub struct CpuSlot {
    pub dev: DevId,
    pub clock: ClockId,
    pub base_time: Time,
    pub cycle_base: u64,
    pub cycles: u64,
}

pub struct SwitchInfo {
    pub name: String,
    /// The ROM only reads this at power-on: changing it should reset the machine.
    pub reset: bool,
    pub label: String,
    pub label_ja: String,
    pub group: String,
    pub sig: SigId,
    pub default: u32,
    pub choices: Vec<(String, u32)>,
    pub choices_ja: Vec<String>,
}

/// Host-side shortcut declared by the machine definition.
#[derive(Clone, Debug)]
pub struct Hotkey {
    pub key: String,
    /// "reset", "toggle", "cycle", "set", or a frontend action ("filter", "fullscreen")
    pub action: String,
    pub switch: String,
    pub value: u32,
}

pub struct Derived {
    pub sig: SigId,
    pub expr: u32,
}

/// Everything except the devices themselves.
#[derive(Default)]
pub struct World {
    pub signals: Signals,
    pub mem: Memory,
    pub spaces: Vec<Space>,
    pub iospaces: Vec<IoSpace>,
    pub exprs: Vec<Expr>,
    pub derived: Vec<Derived>,
    pub clocks: Vec<ClockDomain>,
    pub sched: Scheduler,
    pub cpus: Vec<CpuSlot>,
    pub audio: Audio,
    pub screens: Vec<Frame>,
    pub switches: Vec<SwitchInfo>,
    pub hotkeys: Vec<Hotkey>,
    /// Some keyboard can type host characters (see `Device::char_event`).
    pub char_input: bool,
    /// Number of emulated joystick ports (devices taking `pad_event`).
    pub joysticks: u32,
    /// Gamepad-to-keyboard choices of the definition.
    pub gamepad_keys: Vec<crate::config::GamepadCfg>,
    /// On-screen keyboard of the definition, if it has one.
    pub keyboard: Option<crate::config::KeyboardLayout>,
    pub now: Time,
    pub pending: Vec<(DevId, u32, u32)>,
    pub dev_names: Vec<String>,
    pub trace_io: bool,
}

pub struct RunInfo {
    pub cpu: usize,
    pub cycles: u64,
    pub limit: u64,
    pub slice_end: Time,
}

/// Runtime context passed to every device callback.
pub struct Ctx<'a> {
    pub w: &'a mut World,
    pub devs: &'a [DevCell],
    pub run: Option<RunInfo>,
    /// Wait states accumulated by memory accesses (consumed by CPUs).
    pub wait: u32,
    /// The full port address of the I/O access being handled (before the space's
    /// mask), for devices that decode the upper address lines (Z80 `IN r,(C)`).
    pub io_port: u32,
    depth: u32,
}


impl<'a> Ctx<'a> {
    pub fn new(w: &'a mut World, devs: &'a [DevCell]) -> Ctx<'a> {
        Ctx { w, devs, run: None, wait: 0, io_port: 0, depth: 0 }
    }

    // ------------------------------------------------------------ time

    pub fn now(&self) -> Time {
        match &self.run {
            Some(r) => {
                let slot = &self.w.cpus[r.cpu];
                let f = self.w.clocks[slot.clock as usize].freq;
                if f.is_stopped() {
                    slot.base_time
                } else {
                    slot.base_time + f.cycles_to_time(r.cycles - slot.cycle_base)
                }
            }
            None => self.w.now,
        }
    }

    pub fn clock_freq(&self, c: ClockId) -> Freq {
        self.w.clocks[c as usize].freq
    }

    /// Running CPU only: report the current cycle counter before a bus access.
    #[inline]
    pub fn sync_cycles(&mut self, cycles: u64) {
        if let Some(r) = &mut self.run {
            r.cycles = cycles;
        }
    }

    /// Cycle limit for the running CPU (re-read every instruction).
    #[inline]
    pub fn limit(&self) -> u64 {
        self.run.as_ref().map(|r| r.limit).unwrap_or(0)
    }

    pub fn recompute_limit(&mut self) {
        if let Some(r) = &mut self.run {
            let slot = &self.w.cpus[r.cpu];
            let f = self.w.clocks[slot.clock as usize].freq;
            r.limit = if f.is_stopped() || r.slice_end <= slot.base_time {
                slot.cycle_base.max(r.cycles.min(r.limit))
            } else {
                slot.cycle_base + f.time_to_cycles_ceil(r.slice_end - slot.base_time)
            };
        }
    }

    #[cold]
    fn bus_hold(&mut self, hold: u16) {
        let devs = self.devs;
        if let Ok(mut d) = devs[hold as usize - 1].try_borrow_mut() {
            d.bus_hold(self);
        }
    }

    /// Hold an executing device (CPU) off the bus for `cycles` of its clock, as a
    /// bus request (DMA) or a WAIT line does. From the CPU's own bus accesses the
    /// cycles are added after the current instruction; from an event, the CPU's
    /// next instructions start that much later.
    pub fn stall_cpu(&mut self, dev: DevId, cycles: u64) {
        let Some(i) = self.w.cpus.iter().position(|s| s.dev == dev) else { return };
        if self.run.as_ref().is_some_and(|r| r.cpu == i) {
            self.wait = self.wait.saturating_add(cycles.min(u32::MAX as u64) as u32);
        } else {
            self.w.cpus[i].cycles += cycles;
        }
    }

    /// End the running CPU's slice right after the current instruction so other
    /// executing devices catch up (used by inter-CPU communication chips).
    pub fn yield_now(&mut self) {
        let now = self.now();
        if let Some(r) = &mut self.run {
            if now < r.slice_end {
                r.slice_end = now;
                r.limit = r.cycles;
            }
        }
    }

    // ------------------------------------------------------------ events

    pub fn schedule(&mut self, dev: DevId, tag: u32, at: Time) {
        self.w.sched.schedule(dev, tag, at);
        let shrink = matches!(&self.run, Some(r) if at < r.slice_end);
        if shrink {
            let now = self.now();
            if let Some(r) = &mut self.run {
                r.slice_end = at.max(now);
            }
            self.recompute_limit();
        }
    }

    pub fn schedule_in(&mut self, dev: DevId, tag: u32, delay: Time) {
        let at = self.now().saturating_add(delay);
        self.schedule(dev, tag, at);
    }

    pub fn cancel(&mut self, dev: DevId, tag: u32) {
        self.w.sched.cancel(dev, tag);
    }

    pub fn is_scheduled(&self, dev: DevId, tag: u32) -> bool {
        self.w.sched.pending(dev, tag).is_some()
    }

    // ------------------------------------------------------------ signals

    /// Evaluate a device-owned expression (see `BuildCtx::expr`).
    #[inline]
    pub fn eval(&self, expr: u32, vars: &Vars) -> i64 {
        self.w.exprs[expr as usize].eval(&self.w.signals.values, vars)
    }

    #[inline]
    pub fn signal(&self, id: SigId) -> u32 {
        self.w.signals.values[id as usize]
    }

    pub fn set_signal(&mut self, id: SigId, v: u32) {
        if self.w.signals.values[id as usize] == v {
            return;
        }
        self.w.signals.values[id as usize] = v;
        if self.depth > 64 {
            eprintln!("signal loop detected at {}", self.w.signals.name(id));
            return;
        }
        self.depth += 1;
        let n = self.w.signals.listeners[id as usize].len();
        for i in 0..n {
            let l = self.w.signals.listeners[id as usize][i];
            match l {
                Listener::Device { dev, input } => {
                    let devs = self.devs;
                    match devs[dev as usize].try_borrow_mut() {
                        Ok(mut d) => d.on_signal(input, v, self),
                        Err(_) => self.w.pending.push((dev, input, v)),
                    }
                }
                Listener::Derived(k) => {
                    let d = &self.w.derived[k as usize];
                    let (sig, e) = (d.sig, d.expr);
                    let nv = self.w.exprs[e as usize].eval(&self.w.signals.values, &NO_VARS) as u32;
                    self.set_signal(sig, nv);
                }
                Listener::MapRule { space, rule } => {
                    let w = &mut *self.w;
                    let sp = &mut w.spaces[space as usize];
                    if sp.eval_rule(rule, &w.signals.values) {
                        sp.rebuild_rule_pages(rule, &w.mem);
                    }
                }
                Listener::Clock(c) => self.update_clock(c),
                Listener::SpaceWait(s) => {
                    let w = &mut *self.w;
                    w.spaces[s as usize].eval_bus_wait(&w.signals.values);
                }
                Listener::IoWait(s) => {
                    let w = &mut *self.w;
                    let io = &mut w.iospaces[s as usize];
                    io.wait_val = io.wait.as_ref().map(|e| e.eval(&w.signals.values, &NO_VARS).max(0) as u32).unwrap_or(0);
                }
            }
        }
        self.depth -= 1;
        if self.depth == 0 {
            self.flush_pending();
        }
    }

    /// Deliver notifications that were deferred because the target was busy.
    pub fn flush_pending(&mut self) {
        if self.w.pending.is_empty() {
            return;
        }
        let list = std::mem::take(&mut self.w.pending);
        let devs = self.devs;
        for (dev, input, v) in list {
            match devs[dev as usize].try_borrow_mut() {
                Ok(mut d) => d.on_signal(input, v, self),
                Err(_) => self.w.pending.push((dev, input, v)),
            }
        }
    }

    pub fn update_clock(&mut self, c: ClockId) {
        let hz = self.w.clocks[c as usize].expr.eval(&self.w.signals.values, &NO_VARS);
        let newf = Freq::from_hz(hz as f64);
        let oldf = self.w.clocks[c as usize].freq;
        if newf == oldf {
            return;
        }
        let running = self.run.as_ref().map(|r| (r.cpu, r.cycles));
        for (i, slot) in self.w.cpus.iter_mut().enumerate() {
            if slot.clock != c {
                continue;
            }
            let cycles = match running {
                Some((ri, rc)) if ri == i => rc,
                _ => slot.cycles,
            };
            if !oldf.is_stopped() {
                slot.base_time += oldf.cycles_to_time(cycles - slot.cycle_base);
            }
            slot.cycle_base = cycles;
        }
        self.w.clocks[c as usize].freq = newf;
        self.recompute_limit();
        let devs = self.devs;
        let list = self.w.clocks[c as usize].devices.clone();
        for d in list {
            if let Ok(mut dev) = devs[d as usize].try_borrow_mut() {
                dev.on_clock_change(self);
            }
        }
    }

    // ------------------------------------------------------------ memory

    #[inline]
    pub fn read(&mut self, space: SpaceId, addr: u32) -> u8 {
        let sp = &self.w.spaces[space as usize];
        let a = addr & sp.addr_mask;
        let pg = sp.rpages[(a >> sp.page_bits) as usize];
        let off = a & ((1 << sp.page_bits) - 1);
        let unm = sp.unmapped;
        self.wait += pg.wait as u32 + sp.bus_wait_val;
        if pg.hold != 0 {
            self.bus_hold(pg.hold);
        }
        match pg.kind {
            PAGE_MEM => self.w.mem.data[(pg.base + off) as usize],
            PAGE_IO => self.io_read(pg.dev as u32, pg.base + off),
            PAGE_DEV => {
                let devs = self.devs;
                match devs[pg.dev as usize].try_borrow_mut() {
                    Ok(mut d) => d.mem_read(pg.base + off, self),
                    Err(_) => unm,
                }
            }
            _ => unm,
        }
    }

    #[inline]
    pub fn write(&mut self, space: SpaceId, addr: u32, v: u8) {
        let sp = &self.w.spaces[space as usize];
        let a = addr & sp.addr_mask;
        let pg = sp.wpages[(a >> sp.page_bits) as usize];
        let off = a & ((1 << sp.page_bits) - 1);
        self.wait += pg.wait as u32 + sp.bus_wait_val;
        if pg.hold != 0 {
            self.bus_hold(pg.hold);
        }
        match pg.kind {
            PAGE_MEM => self.w.mem.data[(pg.base + off) as usize] = v,
            PAGE_IO => self.io_write(pg.dev as u32, pg.base + off, v),
            PAGE_DEV => {
                let devs = self.devs;
                if let Ok(mut d) = devs[pg.dev as usize].try_borrow_mut() {
                    d.mem_write(pg.base + off, v, self);
                }
            }
            _ => {}
        }
    }

    /// Side-effect-free view of a space (DMA observers, debuggers).
    pub fn peek(&self, space: SpaceId, addr: u32) -> u8 {
        self.w.spaces[space as usize].peek(&self.w.mem, addr)
    }

    // ------------------------------------------------------------ I/O

    pub fn io_read(&mut self, io: IoId, port: u32) -> u8 {
        if let Some((dev, sig)) = self.w.iospaces[io as usize].hook {
            if self.signal(sig) != 0 {
                let devs = self.devs;
                self.io_port = port;
                if let Ok(mut d) = devs[dev as usize].try_borrow_mut() {
                    d.io_read(crate::io::IO_HOOK | port, self);
                }
            }
        }
        let sp = &self.w.iospaces[io as usize];
        let p = port & sp.mask;
        let h = sp.read[p as usize];
        let unm = sp.unmapped;
        self.wait += sp.wait_val;
        let v = match h {
            IoRead::None => unm,
            IoRead::Dev { dev, reg } => {
                let devs = self.devs;
                self.io_port = port;
                match devs[dev as usize].try_borrow_mut() {
                    Ok(mut d) => d.io_read(reg, self),
                    Err(_) => unm,
                }
            }
            IoRead::Expr(e) => {
                let vars = [0, p as i64, 0, port as i64, 0, 0, 0, 0];
                self.w.exprs[e as usize].eval(&self.w.signals.values, &vars) as u8
            }
        };
        if self.w.trace_io {
            eprintln!("[{:>12}] IN  {}:{:02X} -> {:02X}", self.now() / 1000, self.w.iospaces[io as usize].name, port, v);
        }
        v
    }

    pub fn io_write(&mut self, io: IoId, port: u32, v: u8) {
        if let Some((dev, sig)) = self.w.iospaces[io as usize].hook {
            if self.signal(sig) != 0 {
                let devs = self.devs;
                self.io_port = port;
                if let Ok(mut d) = devs[dev as usize].try_borrow_mut() {
                    d.io_write(crate::io::IO_HOOK | port, v, self);
                }
                self.flush_pending();
                return;
            }
        }
        let sp = &self.w.iospaces[io as usize];
        let p = port & sp.mask;
        let h = sp.write[p as usize];
        self.wait += sp.wait_val;
        if self.w.trace_io {
            eprintln!("[{:>12}] OUT {}:{:02X} <- {:02X}", self.now() / 1000, sp.name, port, v);
        }
        match h {
            IoWrite::None => {}
            IoWrite::Dev { dev, reg } => {
                let devs = self.devs;
                self.io_port = port;
                if let Ok(mut d) = devs[dev as usize].try_borrow_mut() {
                    d.io_write(reg, v, self);
                }
            }
            IoWrite::Assign { sig, expr } => {
                let old = self.signal(sig) as i64;
                let vars = [v as i64, p as i64, old, port as i64, 0, 0, 0, 0];
                let nv = self.w.exprs[expr as usize].eval(&self.w.signals.values, &vars) as u32;
                self.set_signal(sig, nv);
            }
        }
        self.flush_pending();
    }

    /// Interrupt acknowledge, routed to the device named by the CPU's `int_ack` parameter.
    pub fn int_ack(&mut self, dev: Option<DevId>) -> u8 {
        let Some(dev) = dev else { return 0xFF };
        let devs = self.devs;
        let v = match devs[dev as usize].try_borrow_mut() {
            Ok(mut d) => d.int_ack(self),
            Err(_) => 0xFF,
        };
        self.flush_pending();
        v
    }

    // ------------------------------------------------------------ outputs

    pub fn stream_due(&self, s: StreamId, until: Time) -> usize {
        self.w.audio.streams[s as usize].due(until)
    }
    pub fn stream_push(&mut self, s: StreamId, l: f32, r: f32) {
        self.w.audio.streams[s as usize].push(l, r);
    }
    pub fn set_stream_rate(&mut self, s: StreamId, rate: Freq) {
        let now = self.now();
        self.w.audio.set_stream_rate(s, rate, now);
    }
    pub fn audio(&mut self) -> &mut Audio {
        &mut self.w.audio
    }
    pub fn screen(&mut self, idx: u32) -> &mut Frame {
        &mut self.w.screens[idx as usize]
    }
    pub fn mem(&mut self) -> &mut Memory {
        &mut self.w.mem
    }

    /// A device by its `[[device]] name` (for parts that pass accesses on to another part).
    pub fn find_device(&self, name: &str) -> Option<DevId> {
        self.w.dev_names.iter().position(|n| n == name).map(|i| i as DevId)
    }

    /// Read through another device's `mem_read` (FFh while it is busy in this call chain).
    pub fn dev_mem_read(&mut self, dev: DevId, offset: u32) -> u8 {
        let devs = self.devs;
        match devs[dev as usize].try_borrow_mut() {
            Ok(mut d) => d.mem_read(offset, self),
            Err(_) => 0xFF,
        }
    }

    /// Write through another device's `mem_write` (dropped while it is busy).
    pub fn dev_mem_write(&mut self, dev: DevId, offset: u32, v: u8) {
        let devs = self.devs;
        if let Ok(mut d) = devs[dev as usize].try_borrow_mut() {
            d.mem_write(offset, v, self);
        }
    }

    /// Ask another device a question (it must not be busy in the current call chain).
    pub fn query(&self, dev: DevId, key: &str) -> Option<i64> {
        self.devs[dev as usize].try_borrow().ok().and_then(|d| d.query(key))
    }

    /// Ask a display device to draw its layer. Returns false if the device is busy.
    pub fn render_device(&mut self, dev: DevId, out: &mut Layer) -> bool {
        let devs = self.devs;
        match devs[dev as usize].try_borrow_mut() {
            Ok(mut d) => {
                d.render(self, out);
                true
            }
            Err(_) => false,
        }
    }
}

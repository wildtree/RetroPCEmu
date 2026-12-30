//! Device trait and the runtime context handed to devices.

use crate::audio::{Audio, StreamId};
use crate::debug::{BpKind, Step, StopReason, HISTORY, STEP_LIMIT};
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
    /// The same for a CPU with a 16 bit bus, at an even address (`Ctx::read16`): for
    /// devices that tell a word from two bytes.
    fn mem_read16(&mut self, offset: u32, ctx: &mut Ctx) -> u16 {
        let lo = self.mem_read(offset, ctx);
        u16::from_le_bytes([lo, self.mem_read(offset + 1, ctx)])
    }
    fn mem_write16(&mut self, offset: u32, v: u16, ctx: &mut Ctx) {
        self.mem_write(offset, v as u8, ctx);
        self.mem_write(offset + 1, (v >> 8) as u8, ctx);
    }
    /// The same with 32 bits, at a multiple of 4 (`Ctx::read32`).
    fn mem_read32(&mut self, offset: u32, ctx: &mut Ctx) -> u32 {
        let lo = self.mem_read16(offset, ctx) as u32;
        lo | (self.mem_read16(offset + 2, ctx) as u32) << 16
    }
    fn mem_write32(&mut self, offset: u32, v: u32, ctx: &mut Ctx) {
        self.mem_write16(offset, v as u16, ctx);
        self.mem_write16(offset + 2, (v >> 16) as u16, ctx);
    }

    /// A listened input signal changed.
    fn on_signal(&mut self, _input: u32, _value: u32, _ctx: &mut Ctx) {}
    /// A scheduled event fired.
    fn on_event(&mut self, _tag: u32, _ctx: &mut Ctx) {}
    /// The device's clock domain changed frequency.
    fn on_clock_change(&mut self, _ctx: &mut Ctx) {}

    /// Called before an access to pages mapped with `hold = "<this device>"`, or to a
    /// space with it: the device may hold the CPU (`Ctx::stall_cpu`), e.g. until the
    /// display blanks.
    fn bus_hold(&mut self, _ctx: &mut Ctx) {}

    /// Interrupt acknowledge cycle (interrupt controllers return the vector/opcode).
    fn int_ack(&mut self, _ctx: &mut Ctx) -> u8 {
        0xFF
    }
    /// The CPU executed a return from interrupt (the Z80's RETI), which ends the
    /// interrupt a daisy chain is serving.
    fn reti(&mut self, _ctx: &mut Ctx) {}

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

    /// What the device keeps on a battery while the machine is off (a clock chip's
    /// RAM, the time it was set to): name the fields as in [`state`](Self::state).
    fn battery(&mut self, _s: &mut crate::state::StateIo) {}
    /// What the user interface calls that, in English and Japanese, where the
    /// `[[device]]` has no `battery_label` / `battery_label_ja`.
    fn battery_label(&self) -> [&'static str; 2] {
        ["", ""]
    }

    /// Host keyboard event. Return true if consumed.
    fn key_event(&mut self, _key: KeyCode, _down: bool, _ctx: &mut Ctx) -> bool {
        false
    }

    /// The user resets the machine: forget every key held down, before
    /// [`reset`](Self::reset) (keys still held are pressed again after it). Locks of
    /// the keyboard's own (CAPS, かな) stay. Nothing to do where `reset` forgets them.
    fn release_keys(&mut self) {}

    /// Host key that produced the character `ch` with the host's own layout
    /// (character input mode). On release `ch` is None. Return true if consumed;
    /// otherwise the frontend's event is delivered as a plain [`key_event`](Self::key_event).
    fn char_event(&mut self, _key: KeyCode, _ch: Option<char>, _down: bool, _ctx: &mut Ctx) -> bool {
        false
    }

    /// A script is about to type `ch`: put SHIFT and CAPS where that character needs
    /// them, whatever the host's keys are doing, or leave them to those keys again
    /// (None). Return true if that changed anything the machine can see: the script
    /// then gives it time before the key.
    fn char_ahead(&mut self, _ch: Option<char>, _ctx: &mut Ctx) -> bool {
        false
    }

    /// Host gamepad `pad` now has `state` (bits: [`crate::host::PAD_UP`] ...).
    /// Return true if consumed.
    fn pad_event(&mut self, _pad: u32, _state: u32, _ctx: &mut Ctx) -> bool {
        false
    }

    /// The host mouse moved by (`dx`, `dy`) (host pixels, right and down positive)
    /// and its buttons are now `buttons` (bits: [`crate::host::MOUSE_LEFT`] ...).
    /// Return true if consumed. A device that takes these sets `World::mouse` when
    /// it is built.
    fn mouse_event(&mut self, _dx: i32, _dy: i32, _buttons: u32, _ctx: &mut Ctx) -> bool {
        false
    }

    /// The host did something at this device's serial plug (`World::serial`): plugged in
    /// or out, changed a line, or handed over characters.
    fn serial_event(&mut self, _ctx: &mut Ctx) {}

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
    /// What `media_save` gave is in the slot's file now: not modified until the next write.
    fn media_saved(&mut self, _slot: usize) {}
    fn media_status(&self, _slot: usize) -> MediaStatus {
        MediaStatus::default()
    }
    fn media_command(&mut self, _slot: usize, _cmd: MediaCmd, _ctx: &mut Ctx) -> Result<(), String> {
        Err("not supported by this device".into())
    }
    /// The sizes (MB) of the new hard disks `MediaCmd::NewHardDisk` makes in this slot.
    fn media_blank_sizes(&self, _slot: usize) -> Vec<u32> {
        vec![]
    }

    /// Loosely-coupled introspection between devices (e.g. "ch2.addr" on a DMA controller).
    fn query(&self, _key: &str) -> Option<i64> {
        None
    }
    /// Human-readable state for debugging.
    fn debug_state(&self) -> String {
        String::new()
    }

    /// Executing devices: the debugger's view of the processor (registers, the
    /// program counter, a disassembler). See [`crate::debug::CpuDebug`].
    fn cpu_debug(&self) -> Option<&dyn crate::debug::CpuDebug> {
        None
    }
    fn cpu_debug_mut(&mut self) -> Option<&mut dyn crate::debug::CpuDebug> {
        None
    }

    /// Save and restore everything the device needs to carry on exactly where it
    /// left off. The same code does both (see [`crate::state`]); a device with no
    /// state of its own leaves it out, and one whose state is only its registers
    /// hands them over one by one:
    ///
    /// ```ignore
    /// fn state(&mut self, s: &mut StateIo) {
    ///     s.f(&mut self.mode);
    ///     s.f(&mut self.counter);
    /// }
    /// ```
    fn state(&mut self, _s: &mut crate::state::StateIo) {}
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
    /// The switch of an earlier definition this one was part of (`was`).
    pub was: Option<crate::config::SwitchWas>,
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
    pub switch_groups: Vec<crate::config::SwitchGroupCfg>,
    pub hotkeys: Vec<Hotkey>,
    /// Some keyboard can type host characters (see `Device::char_event`).
    pub char_input: bool,
    /// Number of emulated joystick ports (devices taking `pad_event`).
    pub joysticks: u32,
    /// Some device takes the host mouse (`mouse_event`).
    pub mouse: bool,
    /// The machine's serial ports (a `serial_port` device adds its own).
    pub serial: Vec<crate::serial::SerialPlug>,
    /// Host pads whose joystick port reads SELECT and START itself; on the
    /// others they press keys instead (`host::PAD_SELECT_KEY`, `PAD_START_KEY`).
    pub pad_select_start: Vec<u32>,
    /// The last state `Machine::pad` passed on, by host pad.
    pub pad_last: Vec<u32>,
    /// Keys to hold through a reset, of the definition.
    pub boot_keys: Vec<crate::config::BootKeyCfg>,
    /// Gamepad-to-keyboard choices of the definition.
    pub gamepad_keys: Vec<crate::config::GamepadCfg>,
    /// The keyboard's lamps lit by ports (`[machine] keyboard_lamps`): an expression
    pub keyboard_lamps: Option<u32>,
    /// On-screen keyboard of the definition, if it has one.
    pub keyboard: Option<crate::config::KeyboardLayout>,
    pub now: Time,
    pub pending: Vec<(DevId, u32, u32)>,
    pub dev_names: Vec<String>,
    /// The `[[device]] type` of each device, in the same order as `dev_names`.
    pub dev_types: Vec<String>,
    pub trace_io: bool,
    /// Memory kept by a battery, and everything so kept (devices too) by name.
    pub battery: Vec<crate::battery::BatteryRegion>,
    pub battery_items: Vec<crate::battery::BatteryItem>,
    /// Breakpoints and stepping. Costs nothing while `debug.active` is false.
    pub debug: crate::debug::DebugCtl,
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
        // whether the debugger is watching this space, from the same cache line as
        // the rest of it: the flag costs nothing when no watchpoint is set
        let watched = sp.watched;
        let hold = sp.bus_hold;
        self.wait += pg.wait as u32 + sp.bus_wait_val;
        if hold != 0 {
            self.bus_hold(hold);
        }
        if pg.hold != 0 {
            self.bus_hold(pg.hold);
        }
        let v = match pg.kind {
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
        };
        if watched {
            self.dbg_access(BpKind::Read, space, a, v);
        }
        v
    }

    #[inline]
    pub fn write(&mut self, space: SpaceId, addr: u32, v: u8) {
        let sp = &self.w.spaces[space as usize];
        let a = addr & sp.addr_mask;
        let pg = sp.wpages[(a >> sp.page_bits) as usize];
        let off = a & ((1 << sp.page_bits) - 1);
        let watched = sp.watched;
        let hold = sp.bus_hold;
        self.wait += pg.wait as u32 + sp.bus_wait_val;
        if hold != 0 {
            self.bus_hold(hold);
        }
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
        if watched {
            self.dbg_access(BpKind::Write, space, a, v);
        }
    }

    /// A little-endian word at an even address: one access for a memory-mapped device
    /// (`Device::mem_read16`), two for everything else.
    pub fn read16(&mut self, space: SpaceId, addr: u32) -> u16 {
        let sp = &self.w.spaces[space as usize];
        let a = addr & sp.addr_mask & !1;
        let pg = sp.rpages[(a >> sp.page_bits) as usize];
        if pg.kind != PAGE_DEV || pg.hold != 0 || sp.bus_hold != 0 {
            return u16::from_le_bytes([self.read(space, a), self.read(space, a + 1)]);
        }
        let off = a & ((1 << sp.page_bits) - 1);
        let (unm, watched) = (sp.unmapped, sp.watched);
        self.wait += pg.wait as u32 + sp.bus_wait_val;
        let devs = self.devs;
        let v = match devs[pg.dev as usize].try_borrow_mut() {
            Ok(mut d) => d.mem_read16(pg.base + off, self),
            Err(_) => u16::from_le_bytes([unm, unm]),
        };
        if watched {
            self.dbg_access(BpKind::Read, space, a, v as u8);
            self.dbg_access(BpKind::Read, space, a + 1, (v >> 8) as u8);
        }
        v
    }

    pub fn write16(&mut self, space: SpaceId, addr: u32, v: u16) {
        let sp = &self.w.spaces[space as usize];
        let a = addr & sp.addr_mask & !1;
        let pg = sp.wpages[(a >> sp.page_bits) as usize];
        if pg.kind != PAGE_DEV || pg.hold != 0 || sp.bus_hold != 0 {
            self.write(space, a, v as u8);
            self.write(space, a + 1, (v >> 8) as u8);
            return;
        }
        let off = a & ((1 << sp.page_bits) - 1);
        let watched = sp.watched;
        self.wait += pg.wait as u32 + sp.bus_wait_val;
        let devs = self.devs;
        if let Ok(mut d) = devs[pg.dev as usize].try_borrow_mut() {
            d.mem_write16(pg.base + off, v, self);
        }
        if watched {
            self.dbg_access(BpKind::Write, space, a, v as u8);
            self.dbg_access(BpKind::Write, space, a + 1, (v >> 8) as u8);
        }
    }

    /// 32 bits at a multiple of 4.
    pub fn read32(&mut self, space: SpaceId, addr: u32) -> u32 {
        let sp = &self.w.spaces[space as usize];
        let a = addr & sp.addr_mask & !3;
        let pg = sp.rpages[(a >> sp.page_bits) as usize];
        if pg.kind != PAGE_DEV || pg.hold != 0 || sp.bus_hold != 0 || sp.watched {
            return self.read16(space, a) as u32 | (self.read16(space, a + 2) as u32) << 16;
        }
        let off = a & ((1 << sp.page_bits) - 1);
        let unm = sp.unmapped;
        self.wait += pg.wait as u32 + sp.bus_wait_val;
        let devs = self.devs;
        match devs[pg.dev as usize].try_borrow_mut() {
            Ok(mut d) => d.mem_read32(pg.base + off, self),
            Err(_) => u32::from_le_bytes([unm; 4]),
        }
    }

    pub fn write32(&mut self, space: SpaceId, addr: u32, v: u32) {
        let sp = &self.w.spaces[space as usize];
        let a = addr & sp.addr_mask & !3;
        let pg = sp.wpages[(a >> sp.page_bits) as usize];
        if pg.kind != PAGE_DEV || pg.hold != 0 || sp.bus_hold != 0 || sp.watched {
            self.write16(space, a, v as u16);
            self.write16(space, a + 2, (v >> 16) as u16);
            return;
        }
        let off = a & ((1 << sp.page_bits) - 1);
        self.wait += pg.wait as u32 + sp.bus_wait_val;
        let devs = self.devs;
        if let Ok(mut d) = devs[pg.dev as usize].try_borrow_mut() {
            d.mem_write32(pg.base + off, v, self);
        }
    }

    /// Side-effect-free view of a space (DMA observers, debuggers).
    pub fn peek(&self, space: SpaceId, addr: u32) -> u8 {
        self.w.spaces[space as usize].peek(&self.w.mem, addr)
    }

    // ------------------------------------------------------------ debugger

    /// True while the debug window is open: an executing device must then take
    /// its single-instruction path and call [`dbg_insn`](Self::dbg_insn) before
    /// each instruction. False is the normal case and costs one load.
    #[inline]
    pub fn dbg_active(&self) -> bool {
        self.w.debug.active
    }

    /// True once something has stopped the machine (a watchpoint fired during an
    /// instruction, or the user asked): the device must leave its `run`.
    #[inline]
    pub fn dbg_stopped(&self) -> bool {
        self.w.debug.stopped
    }

    /// Called by an executing device before the instruction at `pc` (`sp` is its
    /// stack pointer, used by step over and step out). True means the device must
    /// stop *without* executing it.
    pub fn dbg_insn(&mut self, pc: u32, sp: u32) -> bool {
        let Some(ci) = self.run.as_ref().map(|r| r.cpu) else { return false };
        let dev = self.w.cpus.get(ci).map(|s| s.dev);
        let mut stop: Option<StopReason> = None;
        {
            let d = &mut self.w.debug;
            if d.stopped {
                return true;
            }
            if d.cpus.len() <= ci {
                d.cpus.resize_with(ci + 1, Default::default);
            }
            // the instruction the machine stopped at must not break again at once
            let skip = std::mem::replace(&mut d.cpus[ci].skip_bp, false);
            if !skip {
                if let Some(i) = d.bps.iter().position(|b| b.enabled && b.kind == BpKind::Exec && b.covers(pc)) {
                    d.bps[i].hits += 1;
                    if d.bps[i].hits > d.bps[i].pass as u64 {
                        let (id, once) = (d.bps[i].id, d.bps[i].once);
                        if once {
                            d.bps.remove(i);
                            d.refresh();
                        }
                        stop = Some(StopReason::Breakpoint { id, kind: BpKind::Exec, addr: pc, value: None, dev });
                    }
                }
            }
            if stop.is_none() {
                let c = &mut d.cpus[ci];
                match c.step {
                    None => {}
                    Some(Step::Count(0)) => stop = Some(StopReason::Step),
                    Some(Step::Count(n)) => {
                        c.step = Some(Step::Count(n - 1));
                        c.step_insns += 1;
                    }
                    Some(Step::Until { pc: want, min_sp }) => {
                        c.step_insns += 1;
                        if c.step_insns > 1 && want.is_none_or(|t| t == pc) && min_sp.is_none_or(|m| sp >= m) {
                            stop = Some(StopReason::Step);
                        } else if c.step_insns > STEP_LIMIT {
                            stop = Some(StopReason::StepLimit);
                        }
                    }
                }
            }
        }
        if let Some(r) = stop {
            self.w.debug.stop(r);
            self.dbg_end_slice();
            return true;
        }
        // this one is going to run: it belongs in the history
        let d = &mut self.w.debug;
        if d.keep_history {
            let h = &mut d.cpus[ci].history;
            if h.len() >= HISTORY {
                h.pop_front();
            }
            h.push_back(pc);
        }
        false
    }

    /// A bus access matched an access breakpoint: stop after this instruction.
    #[cold]
    fn dbg_access(&mut self, kind: BpKind, space: u32, addr: u32, v: u8) {
        let Some(i) = self.w.debug.match_access(kind, space, addr, v) else { return };
        let dev = self.run.as_ref().map(|r| self.w.cpus[r.cpu].dev);
        let d = &mut self.w.debug;
        d.bps[i].hits += 1;
        if d.bps[i].hits <= d.bps[i].pass as u64 {
            return;
        }
        let (id, once) = (d.bps[i].id, d.bps[i].once);
        if once {
            d.bps.remove(i);
            d.refresh();
        }
        d.stop(StopReason::Breakpoint { id, kind, addr, value: Some(v), dev });
        self.dbg_end_slice();
    }

    /// End the running device's slice at once (the current instruction still finishes).
    fn dbg_end_slice(&mut self) {
        let now = self.now();
        if let Some(r) = &mut self.run {
            r.limit = r.cycles;
            if now < r.slice_end {
                r.slice_end = now;
            }
        }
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
        if self.w.debug.access_bps {
            // by the port number the space decodes, which is what a breakpoint names
            // (a Z80 `OUT (n),A` also drives A on the upper address lines)
            self.dbg_access(BpKind::IoRead, io, p, v);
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
                if self.w.debug.access_bps {
                    let p = port & self.w.iospaces[io as usize].mask;
                    self.dbg_access(BpKind::IoWrite, io, p, v);
                }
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
        if self.w.debug.access_bps {
            self.dbg_access(BpKind::IoWrite, io, p, v);
        }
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

    /// Return from interrupt, passed to the device named by the CPU's `int_ack` parameter.
    pub fn reti(&mut self, dev: Option<DevId>) {
        let Some(dev) = dev else { return };
        let devs = self.devs;
        if let Ok(mut d) = devs[dev as usize].try_borrow_mut() {
            d.reti(self);
        }
        self.flush_pending();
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

//! A running machine: the scheduler loop plus the host-facing API.

use crate::config::MachineInfo;
use crate::debug::{Bp, BpKind, DebugCtl, Insn, InsnKind, Reg, Step, StepAction, StopReason};
use crate::device::*;
use crate::expr::NO_VARS;
use crate::host::{Frame, KeyCode};
use crate::io::IoId;
use crate::media::{MediaCmd, MediaInfo, MediaStatus};
use crate::memory::SpaceId;
use crate::signal::{SigId, SigKind};
use crate::serial::{SerialIn, SerialPlug};
use crate::state::{StateHeader, StateIo, MAGIC, VERSION};
use crate::time::Time;
use std::collections::{BTreeMap, HashMap};

/// Characters kept for a serial port before the frontend has to hold on to the rest.
const SERIAL_QUEUE: usize = 1024;

pub struct Machine {
    pub w: World,
    pub devs: Vec<DevCell>,
    pub dev_ids: HashMap<String, DevId>,
    pub info: MachineInfo,
    pub quantum: Time,
    sound_devs: Vec<DevId>,
    /// keys held since a reset with a boot key, and when they are let go
    boot_hold: Option<(Time, Vec<KeyCode>)>,
    /// The battery-backed memory of a machine never used (for `clear_battery`).
    pub(crate) battery_factory: Vec<u8>,
}

pub struct MediaSlot {
    pub name: String,
    pub dev: DevId,
    pub index: usize,
    pub info: MediaInfo,
}


impl Machine {
    pub(crate) fn from_parts(
        w: World,
        devs: Vec<DevCell>,
        dev_ids: HashMap<String, DevId>,
        info: MachineInfo,
        quantum: Time,
        sound_devs: Vec<DevId>,
    ) -> Machine {
        let mut m = Machine { w, devs, dev_ids, info, quantum, sound_devs, boot_hold: None, battery_factory: vec![] };
        let cpus = m.w.cpus.iter().map(|s| crate::debug::CpuDbg { dev: s.dev, ..Default::default() }).collect();
        m.w.debug.cpus = cpus;
        m.battery_factory = m.save_battery();
        m
    }

    pub fn now(&self) -> Time {
        self.w.now
    }

    fn settle(&mut self) {
        let w = &mut self.w;
        // derived signals: iterate to a fixed point (they may chain)
        for _ in 0..=w.derived.len() {
            let mut changed = false;
            for d in &w.derived {
                let v = w.exprs[d.expr as usize].eval(&w.signals.values, &NO_VARS) as u32;
                if w.signals.values[d.sig as usize] != v {
                    w.signals.values[d.sig as usize] = v;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        for sp in &mut w.spaces {
            sp.rebuild_all(&w.signals.values, &w.mem);
        }
        for io in &mut w.iospaces {
            io.wait_val = io.wait.as_ref().map(|e| e.eval(&w.signals.values, &NO_VARS).max(0) as u32).unwrap_or(0);
        }
        for c in &mut w.clocks {
            c.freq = crate::time::Freq::from_hz(c.expr.eval(&w.signals.values, &NO_VARS) as f64);
        }
        let now = w.now;
        for slot in &mut w.cpus {
            slot.base_time = now;
            slot.cycle_base = slot.cycles;
        }
    }

    /// Tell each address space whether the debugger is watching it, so that a bus
    /// access can see it without reaching into the debugger's own data.
    fn sync_watchpoints(&mut self) {
        self.w.debug.dirty = false;
        let w = &mut self.w;
        for i in 0..w.spaces.len() {
            w.spaces[i].watched = w.debug.watches_space(i as u32);
        }
    }

    /// Hardware reset (latches return to their reset values; switches keep their setting).
    pub fn reset(&mut self) {
        self.boot_hold = None;
        let s = &mut self.w.signals;
        for i in 0..s.len() {
            if matches!(s.kinds[i], SigKind::Latch | SigKind::Wire) {
                s.values[i] = s.reset_values[i];
            }
        }
        self.w.sched.clear();
        self.w.pending.clear();
        self.settle();
        let devs = &self.devs[..];
        let mut ctx = Ctx::new(&mut self.w, devs);
        for d in devs {
            d.borrow_mut().reset(&mut ctx);
        }
        ctx.flush_pending();
    }

    /// [`reset`](Self::reset) by the user: no key stays down (one latched on the
    /// on-screen keyboard, one whose release was lost, one down in a snapshot) but
    /// `held`, those the user is really holding.
    pub fn reset_keys(&mut self, held: &[KeyCode]) {
        for d in &self.devs {
            d.borrow_mut().release_keys();
        }
        self.reset();
        for &k in held {
            self.key_event(k, true);
        }
    }

    /// The keys that do something held down while the machine starts (`[[boot_key]]`).
    pub fn boot_keys(&self) -> &[crate::config::BootKeyCfg] {
        &self.w.boot_keys
    }

    /// [`reset_keys`](Self::reset_keys) with the boot key `i` held down until the ROM
    /// has looked at it; it is let go by itself.
    pub fn reset_with_boot_key(&mut self, i: usize, held: &[KeyCode]) {
        self.reset_keys(held);
        let Some(b) = self.w.boot_keys.get(i) else { return };
        let until = self.w.now + b.hold_ms as Time * crate::MS;
        let keys: Vec<KeyCode> = b.keys.iter().filter_map(|k| crate::host::key_code(k)).filter(|k| !held.contains(k)).collect();
        for &k in &keys {
            self.key_event(k, true);
        }
        self.boot_hold = Some((until, keys));
    }

    /// Advance emulated time by `dt` picoseconds.
    pub fn run_for(&mut self, dt: Time) {
        let end = self.w.now.saturating_add(dt);
        self.run_until(end);
    }

    pub fn run_until(&mut self, t_end: Time) {
        if let Some((until, _)) = self.boot_hold {
            if until <= t_end {
                self.run_to(until);
                // (the debugger may have stopped it before)
                if self.w.now < until {
                    return;
                }
                for k in self.boot_hold.take().map_or(vec![], |h| h.1) {
                    self.key_event(k, false);
                }
            }
        }
        self.run_to(t_end);
    }

    fn run_to(&mut self, t_end: Time) {
        if self.w.debug.dirty {
            self.sync_watchpoints();
        }
        while self.w.now < t_end {
            // the debugger froze emulated time (a breakpoint, or the user)
            if self.w.debug.stopped {
                break;
            }
            let now = self.w.now;
            let mut slice_end = t_end.min(now.saturating_add(self.quantum)).min(self.w.sched.next_time().max(now));
            let devs = &self.devs[..];
            for ci in 0..self.w.cpus.len() {
                let (dev, cycles) = {
                    let s = &mut self.w.cpus[ci];
                    if s.cycles - s.cycle_base > (1 << 36) {
                        let f = self.w.clocks[s.clock as usize].freq;
                        s.base_time += f.cycles_to_time(s.cycles - s.cycle_base);
                        s.cycle_base = s.cycles;
                    }
                    (s.dev, s.cycles)
                };
                let mut cpu = devs[dev as usize].borrow_mut();
                let mut ctx = Ctx::new(&mut self.w, devs);
                ctx.run = Some(RunInfo { cpu: ci, cycles, limit: cycles, slice_end });
                // compute the cycle limit for this slice
                ctx.recompute_limit();
                cpu.run(&mut ctx);
                let r = ctx.run.take().unwrap();
                drop(cpu);
                ctx.flush_pending();
                self.w.cpus[ci].cycles = r.cycles;
                slice_end = slice_end.min(r.slice_end);
            }
            self.w.now = slice_end.max(now);
            // fire due events
            let devs = &self.devs[..];
            while let Some(ev) = self.w.sched.pop_due(self.w.now) {
                let keep = self.w.now;
                self.w.now = ev.time.max(now);
                let mut ctx = Ctx::new(&mut self.w, devs);
                if let Ok(mut d) = devs[ev.dev as usize].try_borrow_mut() {
                    d.on_event(ev.tag, &mut ctx);
                }
                ctx.flush_pending();
                self.w.now = keep;
            }
        }
        // sound and mixing (only up to where the machine really got: a breakpoint
        // may have stopped it early, and sound must not run ahead of it)
        let t_end = t_end.min(self.w.now);
        let devs = &self.devs[..];
        let mut ctx = Ctx::new(&mut self.w, devs);
        for &d in &self.sound_devs {
            devs[d as usize].borrow_mut().sound_update(t_end, &mut ctx);
        }
        self.w.audio.mix_until(t_end);
    }

    // ---------------------------------------------------------------- host API

    pub fn screen(&self, idx: usize) -> Option<&Frame> {
        self.w.screens.get(idx)
    }

    pub fn set_audio_rate(&mut self, hz: f64) {
        let now = self.w.now;
        self.w.audio.set_out_rate(hz, now);
    }

    /// Take the interleaved stereo samples produced so far.
    pub fn take_audio(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.w.audio.out)
    }

    pub fn key_event(&mut self, key: KeyCode, down: bool) {
        // (a key that typed a character, let go with Ctrl or Alt down)
        if !down && self.char_typed(key, None, false) {
            return;
        }
        let devs = &self.devs[..];
        let mut ctx = Ctx::new(&mut self.w, devs);
        for d in devs {
            if let Ok(mut d) = d.try_borrow_mut() {
                if d.key_event(key, down, &mut ctx) {
                    break;
                }
            }
        }
        ctx.flush_pending();
    }

    /// Character input: `ch` is what the host keyboard layout produced for `key`
    /// (None on release). A keyboard with a `[chars]` table types that character;
    /// otherwise this is the same as [`key_event`](Self::key_event).
    pub fn char_event(&mut self, key: KeyCode, ch: Option<char>, down: bool) {
        if !self.char_typed(key, ch, down) {
            self.key_event(key, down);
        }
    }

    /// [`char_event`](Self::char_event) for a character alone: false, and nothing is
    /// pressed, when no keyboard can type it.
    pub fn char_typed(&mut self, key: KeyCode, ch: Option<char>, down: bool) -> bool {
        let devs = &self.devs[..];
        let mut ctx = Ctx::new(&mut self.w, devs);
        let mut done = false;
        for d in devs {
            if let Ok(mut d) = d.try_borrow_mut() {
                if d.char_event(key, ch, down, &mut ctx) {
                    done = true;
                    break;
                }
            }
        }
        ctx.flush_pending();
        done
    }

    /// Set SHIFT and CAPS for the character a script types next (see
    /// [`Device::char_ahead`](crate::Device::char_ahead)); None gives them back to the
    /// host's keys. Returns true when they changed.
    pub fn char_ahead(&mut self, ch: Option<char>) -> bool {
        let devs = &self.devs[..];
        let mut ctx = Ctx::new(&mut self.w, devs);
        let done = devs.iter().any(|d| d.try_borrow_mut().is_ok_and(|mut d| d.char_ahead(ch, &mut ctx)));
        ctx.flush_pending();
        done
    }

    /// Host gamepad `pad` (0-based) changed; `state` uses the `host::PAD_*` bits.
    /// Returns false when no emulated joystick takes that pad.
    pub fn pad(&mut self, pad: u32, state: u32) -> bool {
        let devs = &self.devs[..];
        let mut ctx = Ctx::new(&mut self.w, devs);
        let mut done = false;
        for d in devs {
            if let Ok(mut d) = d.try_borrow_mut() {
                if d.pad_event(pad, state, &mut ctx) {
                    done = true;
                    break;
                }
            }
        }
        ctx.flush_pending();
        // SELECT and START on a joystick port that has no such buttons: keys
        if done && !self.w.pad_select_start.contains(&pad) {
            let i = pad as usize;
            if self.w.pad_last.len() <= i {
                self.w.pad_last.resize(i + 1, 0);
            }
            let old = std::mem::replace(&mut self.w.pad_last[i], state);
            use crate::host::{key_code, PAD_SELECT, PAD_SELECT_KEY, PAD_START, PAD_START_KEY};
            for (bit, key) in [(PAD_SELECT, PAD_SELECT_KEY), (PAD_START, PAD_START_KEY)] {
                if (old ^ state) & bit != 0 {
                    if let Some(k) = key_code(key) {
                        self.key_event(k, state & bit != 0);
                    }
                }
            }
        }
        done
    }

    /// Number of joystick ports the machine has.
    pub fn joysticks(&self) -> u32 {
        self.w.joysticks
    }

    /// True when the machine has a mouse (frontends then offer to capture the host's).
    pub fn has_mouse(&self) -> bool {
        self.w.mouse
    }

    /// The host mouse moved by (`dx`, `dy`) (right and down positive) and its
    /// buttons are `buttons` (`host::MOUSE_*` bits). Returns false when the machine
    /// has no mouse.
    pub fn mouse(&mut self, dx: i32, dy: i32, buttons: u32) -> bool {
        let devs = &self.devs[..];
        let mut ctx = Ctx::new(&mut self.w, devs);
        let mut done = false;
        for d in devs {
            if let Ok(mut d) = d.try_borrow_mut() {
                if d.mouse_event(dx, dy, buttons, &mut ctx) {
                    done = true;
                    break;
                }
            }
        }
        ctx.flush_pending();
        done
    }

    /// The machine's serial ports. The frontend plugs into them by their place here.
    pub fn serial_ports(&self) -> &[SerialPlug] {
        &self.w.serial
    }

    /// Something is plugged into serial port `i`, or taken out of it (what was on its
    /// way is gone). `lines`: what the other side drives.
    pub fn serial_connect(&mut self, i: usize, on: bool, lines: SerialIn) {
        let Some(p) = self.w.serial.get_mut(i) else { return };
        if (p.connected, p.lines_in) == (on, lines) {
            return;
        }
        if p.connected != on {
            p.rx.clear();
            p.tx.clear();
        }
        p.connected = on;
        p.lines_in = lines;
        self.serial_event(i);
    }

    /// Serial port `i` obeys the machine's XOFF and XON itself, or passes them on.
    pub fn serial_xon_xoff(&mut self, i: usize, on: bool) {
        let Some(p) = self.w.serial.get_mut(i) else { return };
        if std::mem::replace(&mut p.xon_xoff, on) != on {
            self.serial_event(i);
        }
    }

    /// How many more characters serial port `i` takes for now.
    pub fn serial_room(&self, i: usize) -> usize {
        self.w.serial.get(i).filter(|p| p.connected).map_or(0, |p| SERIAL_QUEUE.saturating_sub(p.rx.len()))
    }

    /// Characters arrive at serial port `i`: the machine gets them at its own speed.
    pub fn serial_receive(&mut self, i: usize, data: &[u8]) {
        let Some(p) = self.w.serial.get_mut(i) else { return };
        if p.connected && !data.is_empty() {
            p.rx.extend(data);
            self.serial_event(i);
        }
    }

    /// What the machine sent on serial port `i` since the last call.
    pub fn serial_take(&mut self, i: usize) -> Vec<u8> {
        self.w.serial.get_mut(i).map(|p| std::mem::take(&mut p.tx)).unwrap_or_default()
    }

    fn serial_event(&mut self, i: usize) {
        let dev = self.w.serial[i].dev as usize;
        let mut ctx = Ctx::new(&mut self.w, &self.devs[..]);
        self.devs[dev].borrow_mut().serial_event(&mut ctx);
        ctx.flush_pending();
    }

    /// Ways the definition offers to drive the keyboard with a gamepad.
    pub fn gamepad_keys(&self) -> &[crate::config::GamepadCfg] {
        &self.w.gamepad_keys
    }

    /// The definition's on-screen keyboard (`[machine] keyboard`), if any.
    pub fn keyboard(&self) -> Option<&crate::config::KeyboardLayout> {
        self.w.keyboard.as_ref()
    }

    /// The keyboard's lamps that are lit, a bit each (`led` of the on-screen
    /// keyboard's keys): those the devices tell of and those of the definition's
    /// `keyboard_lamps`; 0 for a keyboard without any.
    pub fn keyboard_lamps(&self) -> u32 {
        let ports = self.w.keyboard_lamps.map_or(0, |e| self.w.exprs[e as usize].eval(&self.w.signals.values, &NO_VARS) as u32);
        self.devs.iter().filter_map(|d| d.try_borrow().ok()?.query("lamps")).fold(ports, |a, v| a | v as u32)
    }

    /// True when some keyboard has a character table (character input is useful).
    pub fn has_char_input(&self) -> bool {
        self.w.char_input
    }

    pub fn switches(&self) -> &[SwitchInfo] {
        &self.w.switches
    }

    pub fn switch_value(&self, name: &str) -> Option<u32> {
        self.w.switches.iter().find(|s| s.name == name).map(|s| self.w.signals.get(s.sig))
    }

    /// Change a switch at runtime (e.g. the CPU clock switch): takes effect immediately.
    pub fn set_switch(&mut self, name: &str, value: u32) -> Result<(), String> {
        let sets: Vec<(SigId, u32)> = match self.w.switches.iter().find(|s| s.name == name) {
            Some(s) => vec![(s.sig, value)],
            None => self.switch_parts(name, value).map(|(s, v)| (s.sig, v)).collect(),
        };
        if sets.is_empty() {
            return Err(format!("no switch '{}'", name));
        }
        let devs = &self.devs[..];
        let mut ctx = Ctx::new(&mut self.w, devs);
        for (sig, v) in sets {
            ctx.set_signal(sig, v);
        }
        ctx.flush_pending();
        Ok(())
    }

    /// The switches that were part of `name` in an earlier definition, with what
    /// `value` of the old one sets them to.
    fn switch_parts<'a>(&'a self, name: &'a str, value: u32) -> impl Iterator<Item = (&'a SwitchInfo, u32)> {
        self.w.switches.iter().filter_map(move |s| {
            let was = s.was.as_ref().filter(|w| w.switch == name)?;
            Some((s, value.checked_shr(was.shift).unwrap_or(0) & was.mask))
        })
    }

    /// Saved switch settings in today's names: a switch that has been split into
    /// several is replaced by them, but for those that have a setting already.
    pub fn upgrade_switches(&self, saved: &BTreeMap<String, u32>) -> BTreeMap<String, u32> {
        let mut out = saved.clone();
        for (name, v) in saved {
            if self.w.switches.iter().any(|s| s.name == *name) {
                continue;
            }
            for (s, v) in self.switch_parts(name, *v) {
                out.remove(name);
                out.entry(s.name.clone()).or_insert(v);
            }
        }
        out
    }

    /// Groups of switches with a page of their own in the settings menu.
    pub fn switch_groups(&self) -> &[crate::config::SwitchGroupCfg] {
        &self.w.switch_groups
    }

    pub fn media_slots(&self) -> Vec<MediaSlot> {
        let mut out = vec![];
        for (i, d) in self.devs.iter().enumerate() {
            let d = d.borrow();
            for (k, n) in d.media_slots().into_iter().enumerate() {
                out.push(MediaSlot { name: n, dev: i as DevId, index: k, info: d.media_info(k) });
            }
        }
        out
    }

    fn slot(&self, slot: &str) -> Result<MediaSlot, String> {
        self.media_slots().into_iter().find(|s| s.name == slot).ok_or_else(|| format!("no media slot '{}'", slot))
    }

    pub fn insert_media(&mut self, slot: &str, data: Vec<u8>, name: &str) -> Result<(), String> {
        let s = self.slot(slot)?;
        let devs = &self.devs[..];
        let mut ctx = Ctx::new(&mut self.w, devs);
        let r = devs[s.dev as usize].borrow_mut().media_insert(s.index, data, name, &mut ctx);
        ctx.flush_pending();
        r
    }

    /// Eject media; returns the (modified) image so the host can write it back.
    pub fn eject_media(&mut self, slot: &str) -> Option<Vec<u8>> {
        let s = self.slot(slot).ok()?;
        let devs = &self.devs[..];
        let mut ctx = Ctx::new(&mut self.w, devs);
        let r = devs[s.dev as usize].borrow_mut().media_eject(s.index, &mut ctx);
        ctx.flush_pending();
        r
    }

    /// Current contents of a slot in its save format.
    pub fn save_media(&self, slot: &str) -> Option<Vec<u8>> {
        let s = self.slot(slot).ok()?;
        self.devs[s.dev as usize].borrow().media_save(s.index)
    }

    /// The slot's contents (`save_media`) are in its file now: `modified` goes off
    /// until the machine writes to the medium again.
    pub fn media_saved(&mut self, slot: &str) {
        if let Ok(s) = self.slot(slot) {
            let (dev, index) = (s.dev as usize, s.index);
            self.devs[dev].borrow_mut().media_saved(index);
        }
    }

    pub fn media_status(&self, slot: &str) -> Option<MediaStatus> {
        let s = self.slot(slot).ok()?;
        Some(self.devs[s.dev as usize].borrow().media_status(s.index))
    }

    pub fn media_command(&mut self, slot: &str, cmd: MediaCmd) -> Result<(), String> {
        let s = self.slot(slot)?;
        let devs = &self.devs[..];
        let mut ctx = Ctx::new(&mut self.w, devs);
        let r = devs[s.dev as usize].borrow_mut().media_command(s.index, cmd, &mut ctx);
        ctx.flush_pending();
        r
    }

    /// Write-protect every image of what is in the slot (one opened from a
    /// read-only file): `MediaCmd::WriteProtect` sets the current image's tab only,
    /// each disk of a multi-disk D88 having its own.
    pub fn protect_all_images(&mut self, slot: &str) -> Result<(), String> {
        let st = self.media_status(slot).ok_or_else(|| format!("no media slot '{}'", slot))?;
        if !st.loaded {
            return Ok(());
        }
        if st.images.len() <= 1 {
            return self.media_command(slot, MediaCmd::WriteProtect(true));
        }
        self.media_command(slot, MediaCmd::WriteProtectAll(true))
    }

    /// The sizes (MB) of the new hard disks the slot can make (`MediaCmd::NewHardDisk`).
    pub fn media_blank_sizes(&self, slot: &str) -> Vec<u32> {
        let Ok(s) = self.slot(slot) else { return vec![] };
        self.devs[s.dev as usize].borrow().media_blank_sizes(s.index)
    }

    pub fn media_name(&self, slot: &str) -> Option<String> {
        self.media_status(slot).filter(|m| m.loaded).map(|m| m.name)
    }

    pub fn device_id(&self, name: &str) -> Option<DevId> {
        self.dev_ids.get(name).copied()
    }

    pub fn debug_state(&self, name: &str) -> Option<String> {
        let id = self.device_id(name)?;
        Some(self.devs[id as usize].borrow().debug_state())
    }

    pub fn signal_value(&self, name: &str) -> Option<u32> {
        self.w.signals.find(name).map(|s| self.w.signals.get(s))
    }

    /// Host shortcuts declared by the machine definition.
    pub fn hotkeys(&self) -> &[Hotkey] {
        &self.w.hotkeys
    }

    /// Name and current clock of every executing device, in definition order.
    pub fn cpus(&self) -> Vec<(String, f64)> {
        self.w.cpus.iter().map(|s| (self.w.dev_names[s.dev as usize].clone(), self.w.clocks[s.clock as usize].freq.hz())).collect()
    }

    /// Cycles executed so far by an executing device.
    pub fn cpu_cycles(&self, name: &str) -> Option<u64> {
        let id = self.device_id(name)?;
        self.w.cpus.iter().find(|s| s.dev == id).map(|s| s.cycles)
    }

    /// Debugger/test access: side-effect-free read through an address space.
    pub fn peek(&self, space: &str, addr: u32) -> Option<u8> {
        let sp = self.w.spaces.iter().find(|s| s.name == space)?;
        Some(sp.peek(&self.w.mem, addr))
    }

    /// Debugger/test access: a memory read as a CPU would do it (devices see it).
    pub fn mem_read(&mut self, space: &str, addr: u32) -> Option<u8> {
        let sp = self.w.spaces.iter().position(|s| s.name == space)? as crate::memory::SpaceId;
        let devs = &self.devs[..];
        let mut ctx = Ctx::new(&mut self.w, devs);
        let v = ctx.read(sp, addr);
        ctx.flush_pending();
        Some(v)
    }

    /// Debugger/test access: a memory write as a CPU would do it.
    pub fn mem_write(&mut self, space: &str, addr: u32, v: u8) -> Option<()> {
        let sp = self.w.spaces.iter().position(|s| s.name == space)? as crate::memory::SpaceId;
        let devs = &self.devs[..];
        let mut ctx = Ctx::new(&mut self.w, devs);
        ctx.write(sp, addr, v);
        ctx.flush_pending();
        Some(())
    }

    /// Debugger/test access: perform an I/O read as a CPU would.
    pub fn io_read(&mut self, iospace: &str, port: u32) -> Option<u8> {
        let io = self.w.iospaces.iter().position(|s| s.name == iospace)? as u32;
        let devs = &self.devs[..];
        let mut ctx = Ctx::new(&mut self.w, devs);
        let v = ctx.io_read(io, port);
        ctx.flush_pending();
        Some(v)
    }

    /// Debugger/test access: perform an I/O write as a CPU would.
    pub fn io_write(&mut self, iospace: &str, port: u32, v: u8) -> Option<()> {
        let io = self.w.iospaces.iter().position(|s| s.name == iospace)? as u32;
        let devs = &self.devs[..];
        let mut ctx = Ctx::new(&mut self.w, devs);
        ctx.io_write(io, port, v);
        ctx.flush_pending();
        Some(())
    }

    /// Cycle counter and clock of each executing device (for speed displays).
    pub fn cpu_clock_hz(&self, name: &str) -> Option<f64> {
        let id = self.device_id(name)?;
        let slot = self.w.cpus.iter().find(|s| s.dev == id)?;
        Some(self.w.clocks[slot.clock as usize].freq.hz())
    }

    // ---------------------------------------------------------------- debugger

    pub fn debug(&self) -> &DebugCtl {
        &self.w.debug
    }
    pub fn debug_mut(&mut self) -> &mut DebugCtl {
        &mut self.w.debug
    }

    /// Is the debugger switched on (its window open)?
    pub fn debug_active(&self) -> bool {
        self.w.debug.active
    }

    /// Switch the debugger on or off. While it is on, executing devices take a
    /// slower path that checks breakpoints before every instruction; switching it
    /// off lets the machine run again at full speed.
    pub fn set_debug_active(&mut self, on: bool) {
        if self.w.debug.cpus.len() != self.w.cpus.len() {
            self.w.debug.cpus = self.w.cpus.iter().map(|s| crate::debug::CpuDbg { dev: s.dev, ..Default::default() }).collect();
        }
        self.w.debug.set_active(on);
    }

    /// Emulated time is frozen (a breakpoint was hit, or the user stopped it).
    pub fn debug_stopped(&self) -> bool {
        self.w.debug.stopped
    }

    pub fn debug_break(&mut self) {
        self.w.debug.stop(StopReason::User);
    }

    pub fn debug_resume(&mut self) {
        self.w.debug.resume();
    }

    /// Why the machine stopped, in words.
    pub fn stop_reason(&self) -> Option<String> {
        self.w.debug.reason.as_ref().map(|r| r.text())
    }

    /// Number of executing devices. A machine with a sub-CPU (the PC-80S31 disk
    /// unit, say) has more than one, each with its own memory and I/O space.
    pub fn cpu_count(&self) -> usize {
        self.w.cpus.len()
    }

    pub fn cpu_name(&self, cpu: usize) -> Option<&str> {
        let slot = self.w.cpus.get(cpu)?;
        Some(&self.w.dev_names[slot.dev as usize])
    }

    /// Everything the register view needs about one executing device.
    pub fn cpu_view(&self, cpu: usize) -> Option<CpuView> {
        let slot = self.w.cpus.get(cpu)?;
        let d = self.devs[slot.dev as usize].try_borrow().ok()?;
        let c = d.cpu_debug()?;
        let space = c.space();
        Some(CpuView {
            name: self.w.dev_names[slot.dev as usize].clone(),
            arch: c.arch(),
            addr_bits: c.addr_bits(),
            pc: c.pc(),
            sp: c.sp(),
            halted: c.halted(),
            space,
            space_name: self.w.spaces.get(space as usize).map(|s| s.name.clone()).unwrap_or_default(),
            iospace: c.iospace(),
            iospace_name: c.iospace().and_then(|i| self.w.iospaces.get(i as usize)).map(|s| s.name.clone()).unwrap_or_default(),
            regs: c.regs(),
            cycles: slot.cycles,
            clock_hz: self.w.clocks[slot.clock as usize].freq.hz(),
        })
    }

    /// Change one of an executing device's registers.
    pub fn set_cpu_reg(&mut self, cpu: usize, name: &str, v: u32) -> bool {
        let Some(slot) = self.w.cpus.get(cpu) else { return false };
        let Ok(mut d) = self.devs[slot.dev as usize].try_borrow_mut() else { return false };
        d.cpu_debug_mut().is_some_and(|c| c.set_reg(name, v))
    }

    /// Disassemble `count` instructions from `addr` through the device's own
    /// memory space, without disturbing anything.
    pub fn disasm(&self, cpu: usize, addr: u32, count: usize) -> Vec<Insn> {
        let Some(slot) = self.w.cpus.get(cpu) else { return vec![] };
        let Ok(d) = self.devs[slot.dev as usize].try_borrow() else { return vec![] };
        let Some(c) = d.cpu_debug() else { return vec![] };
        let mask = addr_mask(c.addr_bits());
        let Some(sp) = self.w.spaces.get(c.space() as usize) else { return vec![] };
        let mem = &self.w.mem;
        let mut out = Vec::with_capacity(count);
        let mut a = addr & mask;
        for _ in 0..count {
            let mut i = c.disasm(a, &mut |x| sp.peek(mem, x & mask));
            i.addr = a;
            a = a.wrapping_add(i.len.max(1)) & mask;
            out.push(i);
        }
        out
    }

    /// An address to start disassembling from so that `addr` comes out `lines`
    /// rows down and on an instruction boundary. Instructions have no fixed
    /// length, so this decodes from as far back as it can, which lets the stream
    /// find the real boundaries, and then drops the rows above the `lines` wanted.
    pub fn disasm_start(&self, cpu: usize, addr: u32, lines: u32) -> u32 {
        let Some(slot) = self.w.cpus.get(cpu) else { return addr };
        let Ok(d) = self.devs[slot.dev as usize].try_borrow() else { return addr };
        let Some(c) = d.cpu_debug() else { return addr };
        let mask = addr_mask(c.addr_bits());
        let Some(sp) = self.w.spaces.get(c.space() as usize) else { return addr };
        let mem = &self.w.mem;
        let want = addr & mask;
        let maxlen = c.max_insn_len().max(1);
        for back in (1..=lines.saturating_mul(maxlen)).rev() {
            if back > want {
                continue;
            }
            let start = want - back;
            let mut a = start;
            let mut rows = vec![];
            while a < want {
                rows.push(a);
                let i = c.disasm(a, &mut |x| sp.peek(mem, x & mask));
                a += i.len.max(1);
            }
            if a == want {
                let n = rows.len() as u32;
                return if n > lines { rows[(n - lines) as usize] } else { start };
            }
        }
        want
    }

    /// The words on the stack from the stack pointer up: (address, value).
    pub fn cpu_stack(&self, cpu: usize, count: usize) -> Vec<(u32, u32)> {
        let Some(slot) = self.w.cpus.get(cpu) else { return vec![] };
        let Ok(d) = self.devs[slot.dev as usize].try_borrow() else { return vec![] };
        let Some(c) = d.cpu_debug() else { return vec![] };
        let mask = addr_mask(c.addr_bits());
        let Some(sp) = self.w.spaces.get(c.space() as usize) else { return vec![] };
        let mem = &self.w.mem;
        let w = c.stack_width().max(1);
        let be = c.big_endian();
        (0..count as u32)
            .map(|k| {
                let a = c.sp().wrapping_add(k * w) & mask;
                let mut v = 0u32;
                for i in 0..w {
                    let b = if be { i } else { w - 1 - i };
                    v = (v << 8) | sp.peek(mem, (a + b) & mask) as u32;
                }
                (a, v)
            })
            .collect()
    }

    /// The program counters of the instructions last executed, oldest first
    /// (only collected while [`DebugCtl::keep_history`] is set).
    pub fn cpu_history(&self, cpu: usize) -> Vec<u32> {
        self.w.debug.cpus.get(cpu).map(|c| c.history.iter().copied().collect()).unwrap_or_default()
    }

    /// Start a step on one executing device. The step is carried out by the normal
    /// `run_for` the frontend already calls, so the interface stays responsive
    /// even when stepping over a long subroutine.
    pub fn debug_step(&mut self, cpu: usize, action: StepAction) {
        use crate::debug::StepAction as A;
        let step = match action {
            A::Into => Step::Count(1),
            A::Count(n) => Step::Count(n.max(1)),
            A::Out => {
                let Some(v) = self.cpu_view(cpu) else { return };
                Step::Until { pc: None, min_sp: Some(v.sp.saturating_add(1)) }
            }
            A::Over => {
                let Some(v) = self.cpu_view(cpu) else { return };
                let i = self.disasm(cpu, v.pc, 1).into_iter().next().unwrap_or_default();
                if i.kind == InsnKind::Call {
                    let mask = addr_mask(v.addr_bits);
                    Step::Until { pc: Some(v.pc.wrapping_add(i.len) & mask), min_sp: Some(v.sp) }
                } else {
                    Step::Count(1)
                }
            }
        };
        self.w.debug.start_step(cpu, step);
    }

    /// Run until the given address is reached ("run to cursor"): a breakpoint that
    /// removes itself once it fires.
    pub fn debug_run_to(&mut self, cpu: usize, addr: u32) {
        let space = self.cpu_view(cpu).map(|v| v.space).unwrap_or(0);
        self.w.debug.add_bp(Bp {
            id: 0,
            kind: BpKind::Exec,
            addr,
            len: 1,
            space,
            enabled: true,
            value: None,
            pass: 0,
            once: true,
            hits: 0,
        });
        self.w.debug.resume();
    }

    // ---------------------------------------------------------------- spaces

    /// Names of the machine's address spaces, in definition order.
    pub fn space_names(&self) -> Vec<String> {
        self.w.spaces.iter().map(|s| s.name.clone()).collect()
    }

    pub fn space_id(&self, name: &str) -> Option<SpaceId> {
        self.w.spaces.iter().position(|s| s.name == name).map(|i| i as SpaceId)
    }

    /// The highest address a space has.
    pub fn space_mask(&self, space: SpaceId) -> u32 {
        self.w.spaces.get(space as usize).map(|s| s.addr_mask).unwrap_or(0xFFFF)
    }

    /// Side-effect-free read of a space by id (the debugger's memory view).
    pub fn peek_at(&self, space: SpaceId, addr: u32) -> u8 {
        self.w.spaces.get(space as usize).map(|s| s.peek(&self.w.mem, addr)).unwrap_or(0xFF)
    }

    /// Write straight into the RAM or ROM behind an address, without letting any
    /// device see it. False when the address is not plain memory (use
    /// [`mem_write`](Self::mem_write) to go through the device instead).
    pub fn poke_at(&mut self, space: SpaceId, addr: u32, v: u8) -> bool {
        let w = &mut self.w;
        w.spaces.get(space as usize).is_some_and(|s| s.poke(&mut w.mem, addr, v))
    }

    pub fn iospace_names(&self) -> Vec<String> {
        self.w.iospaces.iter().map(|s| s.name.clone()).collect()
    }

    /// Every device of the machine, in definition order.
    pub fn device_names(&self) -> Vec<String> {
        self.w.dev_names.clone()
    }

    /// Name and `[[device]] type` of every device, in definition order.
    pub fn device_types(&self) -> Vec<(String, String)> {
        self.w.dev_names.iter().cloned().zip(self.w.dev_types.iter().cloned()).collect()
    }

    /// What an address currently is: the region it lands in, the device that
    /// answers for it, or nothing at all (the memory view's "what am I looking at").
    pub fn page_desc(&self, space: SpaceId, addr: u32) -> String {
        use crate::memory::{PAGE_DEV, PAGE_IO, PAGE_MEM};
        let Some(sp) = self.w.spaces.get(space as usize) else { return String::new() };
        let a = addr & sp.addr_mask;
        let page = (a >> sp.page_bits) as usize;
        let name = |pg: crate::memory::Page| -> String {
            match pg.kind {
                PAGE_MEM => self
                    .w
                    .mem
                    .regions
                    .iter()
                    .find(|r| pg.base >= r.start && pg.base < r.start + r.size)
                    .map(|r| format!("{}+{:04X}", r.name, pg.base - r.start + (a & (sp.page_size() - 1))))
                    .unwrap_or_else(|| "memory".into()),
                PAGE_DEV => format!("@{}", self.w.dev_names.get(pg.dev as usize).map(|s| s.as_str()).unwrap_or("?")),
                PAGE_IO => format!("io:{}", self.w.iospaces.get(pg.dev as usize).map(|s| s.name.as_str()).unwrap_or("?")),
                _ => "-".into(),
            }
        };
        let r = name(sp.rpages[page]);
        let w = name(sp.wpages[page]);
        if r == w { format!("r/w {}", r) } else { format!("r {} / w {}", r, w) }
    }

    // ---------------------------------------------------------------- snapshots

    /// Everything needed to put the machine back exactly where it is now. Media
    /// images are not part of it (only the drives' own state), so a snapshot stays
    /// small; the names of the inserted media are recorded in the header.
    pub fn save_state(&mut self) -> Vec<u8> {
        let mut s = StateIo::writer();
        let mut magic = *MAGIC;
        s.raw(&mut magic);
        let media = self.media_slots().iter().map(|m| (m.name.clone(), self.media_status(&m.name).map(|st| st.name).unwrap_or_default())).collect();
        let mut h = StateHeader {
            version: VERSION,
            machine: self.info.name.clone(),
            emu_version: env!("CARGO_PKG_VERSION").to_string(),
            now: self.w.now,
            wall: wall_clock(),
            media,
        };
        s.f(&mut h);
        self.state_body(&mut s);
        s.into_bytes()
    }

    /// Put the machine back into the state a snapshot holds. On success it returns
    /// the notes worth telling the user about (a device the machine no longer has,
    /// different media in a slot).
    ///
    /// The file's own marker, its version and the machine it was taken from are
    /// checked before anything is touched, so the usual mistakes (another
    /// machine's snapshot, some other file) change nothing. A file that gets past
    /// those and then turns out to be damaged can leave the machine part-way
    /// loaded; reset it in that case.
    pub fn load_state(&mut self, data: &[u8]) -> Result<Vec<String>, String> {
        let h = Machine::state_header(data)?;
        if h.machine != self.info.name {
            return Err(format!("this snapshot is of '{}', not '{}'", h.machine, self.info.name));
        }
        let mut s = StateIo::reader(data);
        let mut magic = [0u8; 8];
        s.raw(&mut magic);
        let mut hh = StateHeader::default();
        s.f(&mut hh);
        self.boot_hold = None;
        self.w.sched.clear();
        self.w.pending.clear();
        self.w.now = h.now;
        self.state_body(&mut s);
        if let Some(e) = s.error() {
            return Err(e.to_string());
        }
        // what is plugged in here has not changed: the machine sees it as it is now
        for i in 0..self.w.serial.len() {
            self.serial_event(i);
        }
        // the host's side of the mixer starts afresh: emulated time has jumped
        let now = self.w.now;
        self.w.audio.rebase_output(now);
        let mut notes = s.take_warnings();
        for (slot, name) in &h.media {
            let now_in = self.media_status(slot).map(|st| st.name).unwrap_or_default();
            if *name != now_in {
                notes.push(match (name.is_empty(), now_in.is_empty()) {
                    (true, _) => format!("{}: the snapshot was taken with the slot empty", slot),
                    (_, true) => format!("{}: the snapshot was taken with '{}' in the slot", slot, name),
                    _ => format!("{}: the snapshot was taken with '{}', not '{}'", slot, name, now_in),
                });
            }
        }
        Ok(notes)
    }

    /// How many bytes of state each device writes into a snapshot, in definition
    /// order. A device with no state of its own writes none; this is what the
    /// snapshot tests check, so that a new chip is not forgotten.
    pub fn state_report(&mut self) -> Vec<(String, String, usize)> {
        self.device_types()
            .into_iter()
            .enumerate()
            .map(|(i, (name, ty))| {
                let mut s = StateIo::writer();
                if let Ok(mut d) = self.devs[i].try_borrow_mut() {
                    d.state(&mut s);
                }
                (name, ty, s.into_bytes().len())
            })
            .collect()
    }

    /// Read just the header of a snapshot (to show what it is, before loading it).
    pub fn state_header(data: &[u8]) -> Result<StateHeader, String> {
        if data.len() < 8 || &data[..8] != MAGIC {
            return Err("not an emu state file".into());
        }
        let mut s = StateIo::reader(data);
        let mut magic = [0u8; 8];
        s.raw(&mut magic);
        let mut h = StateHeader::default();
        s.f(&mut h);
        if let Some(e) = s.error() {
            return Err(e.to_string());
        }
        if h.version != VERSION {
            return Err(format!("this snapshot is version {}, and this emulator reads version {}", h.version, VERSION));
        }
        Ok(h)
    }

    /// The body of a snapshot, written and read by the same code so the two can
    /// never fall out of step.
    fn state_body(&mut self, s: &mut StateIo) {
        s.chunk("signals", |s| {
            let mut n = self.w.signals.values.len() as u32;
            s.f(&mut n);
            if s.loading() && n as usize != self.w.signals.values.len() {
                s.fail("snapshot: the machine has a different number of signals");
                return;
            }
            for v in self.w.signals.values.iter_mut() {
                s.f(v);
            }
        });
        s.chunk("memory", |s| {
            let mut n = self.w.mem.regions.len() as u32;
            s.f(&mut n);
            let count = if s.saving() { self.w.mem.regions.len() } else { n as usize };
            for i in 0..count {
                let mut name = if s.saving() { self.w.mem.regions[i].name.clone() } else { String::new() };
                s.f(&mut name);
                let mut size = if s.saving() { self.w.mem.regions[i].size } else { 0 };
                s.f(&mut size);
                let here = self.w.mem.find(&name).map(|id| self.w.mem.regions[id as usize].clone());
                match here {
                    Some(r) if r.size == size => {
                        let (a, b) = (r.start as usize, (r.start + r.size) as usize);
                        s.raw(&mut self.w.mem.data[a..b]);
                    }
                    other => {
                        if s.saving() {
                            s.fail("snapshot: a memory region vanished while saving");
                            return;
                        }
                        // skip a region this machine does not have (or whose size changed)
                        let mut skip = vec![0u8; size as usize];
                        s.raw(&mut skip);
                        match other {
                            Some(_) => s.warn(format!("memory region '{}' has a different size and was not restored", name)),
                            None => s.warn(format!("memory region '{}' is not in this machine", name)),
                        }
                    }
                }
            }
        });
        if s.loading() {
            // rebuild the page tables, clock frequencies and derived signals from
            // the signal values that were just restored
            self.settle();
        }
        s.chunk("cpus", |s| {
            let mut n = self.w.cpus.len() as u32;
            s.f(&mut n);
            if s.loading() && n as usize != self.w.cpus.len() {
                s.fail("snapshot: the machine has a different number of CPUs");
                return;
            }
            for slot in self.w.cpus.iter_mut() {
                s.f(&mut slot.base_time);
                s.f(&mut slot.cycle_base);
                s.f(&mut slot.cycles);
            }
        });
        s.chunk("audio", |s| self.w.audio.state(s));
        s.chunk("sched", |s| {
            let mut evs: Vec<(u64, u64)> = if s.saving() { self.w.sched.events().iter().map(|e| (e.time, ((e.dev as u64) << 32) | e.tag as u64)).collect() } else { vec![] };
            s.f(&mut evs);
            if s.loading() {
                self.w.sched.clear();
                for (time, k) in evs {
                    self.w.sched.schedule((k >> 32) as u32, k as u32, time);
                }
            }
        });
        let names = self.w.dev_names.clone();
        let mut count = names.len() as u32;
        s.f(&mut count);
        if s.saving() {
            for (i, n) in names.iter().enumerate() {
                let tag = format!("dev:{}", n);
                s.chunk(&tag, |s| {
                    if let Ok(mut d) = self.devs[i].try_borrow_mut() {
                        d.state(s);
                    }
                });
            }
        } else {
            let mut done = vec![false; names.len()];
            for _ in 0..count {
                let Some((tag, _)) = s.peek_chunk() else { break };
                let found = tag.strip_prefix("dev:").and_then(|x| names.iter().position(|n| n == x));
                match found {
                    Some(i) => {
                        done[i] = true;
                        s.chunk(&tag, |s| {
                            if let Ok(mut d) = self.devs[i].try_borrow_mut() {
                                d.state(s);
                            }
                        });
                    }
                    None => {
                        s.skip_chunk();
                        s.warn(format!("'{}' is not a device of this machine; its state was skipped", tag.trim_start_matches("dev:")));
                    }
                }
                if s.error().is_some() {
                    return;
                }
            }
            for (i, d) in done.iter().enumerate() {
                if !d {
                    s.warn(format!("the snapshot has no state for '{}'", names[i]));
                }
            }
        }
    }
}

/// The highest address a bus of `bits` lines can carry.
fn addr_mask(bits: u32) -> u32 {
    if bits >= 32 { u32::MAX } else { (1u32 << bits) - 1 }
}

/// Seconds since the Unix epoch, or 0 where the host has no clock (the browser
/// build has no `SystemTime`).
fn wall_clock() -> u64 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
    }
    #[cfg(target_arch = "wasm32")]
    {
        0
    }
}

/// What the debugger shows about one executing device.
#[derive(Clone, Debug)]
pub struct CpuView {
    /// Its `[[device]] name`.
    pub name: String,
    /// The processor, e.g. `"Z80"`.
    pub arch: &'static str,
    pub addr_bits: u32,
    pub pc: u32,
    pub sp: u32,
    pub halted: bool,
    pub space: SpaceId,
    pub space_name: String,
    pub iospace: Option<IoId>,
    pub iospace_name: String,
    pub regs: Vec<Reg>,
    pub cycles: u64,
    pub clock_hz: f64,
}

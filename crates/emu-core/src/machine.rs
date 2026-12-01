//! A running machine: the scheduler loop plus the host-facing API.

use crate::config::MachineInfo;
use crate::device::*;
use crate::expr::NO_VARS;
use crate::host::{Frame, KeyCode};
use crate::media::{MediaCmd, MediaInfo, MediaStatus};
use crate::signal::SigKind;
use crate::time::Time;
use std::collections::HashMap;

pub struct Machine {
    pub w: World,
    pub devs: Vec<DevCell>,
    pub dev_ids: HashMap<String, DevId>,
    pub info: MachineInfo,
    pub quantum: Time,
    sound_devs: Vec<DevId>,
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
        Machine { w, devs, dev_ids, info, quantum, sound_devs }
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

    /// Hardware reset (latches return to their reset values; switches keep their setting).
    pub fn reset(&mut self) {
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

    /// Advance emulated time by `dt` picoseconds.
    pub fn run_for(&mut self, dt: Time) {
        let end = self.w.now.saturating_add(dt);
        self.run_until(end);
    }

    pub fn run_until(&mut self, t_end: Time) {
        while self.w.now < t_end {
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
        // sound and mixing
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
        if !done {
            self.key_event(key, down);
        }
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
        done
    }

    /// Number of joystick ports the machine has.
    pub fn joysticks(&self) -> u32 {
        self.w.joysticks
    }

    /// Ways the definition offers to drive the keyboard with a gamepad.
    pub fn gamepad_keys(&self) -> &[crate::config::GamepadCfg] {
        &self.w.gamepad_keys
    }

    /// The definition's on-screen keyboard (`[machine] keyboard`), if any.
    pub fn keyboard(&self) -> Option<&crate::config::KeyboardLayout> {
        self.w.keyboard.as_ref()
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
        let sig = self.w.switches.iter().find(|s| s.name == name).map(|s| s.sig).ok_or_else(|| format!("no switch '{}'", name))?;
        let devs = &self.devs[..];
        let mut ctx = Ctx::new(&mut self.w, devs);
        ctx.set_signal(sig, value);
        ctx.flush_pending();
        Ok(())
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
}

//! Battery-backed memory: what a machine keeps while its power is off.
//!
//! Two kinds of thing take part. A `[[region]]` with a `battery` table (the X68000's
//! SRAM, or the few bytes of the PC-9801's text VRAM that are its memory switches),
//! and a device whose [`Device::battery`](crate::Device::battery) names fields (a
//! clock chip's RAM and the time it was set to).
//!
//! The frontend owns the file: it hands the bytes it stored to
//! [`Machine::load_battery`] after building the machine, and stores
//! [`Machine::save_battery`] whenever they differ from what it stored last.
//! [`Machine::clear_battery`] is taking the battery out.

use crate::machine::Machine;
use crate::memory::RegionId;
use crate::state::StateIo;

const MAGIC: &[u8; 8] = b"emu-batt";
const VERSION: u32 = 1;

/// The part of a memory region that the battery keeps: `count` bytes, `step` apart.
#[derive(Clone, Debug)]
pub struct BatteryRegion {
    pub region: RegionId,
    pub start: u32,
    pub step: u32,
    pub count: u32,
}

/// One thing the battery keeps, for the user interface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatteryItem {
    /// The region's or the device's name in the definition.
    pub name: String,
    pub label: String,
    pub label_ja: String,
}

impl Machine {
    /// What this machine keeps while it is off (empty: nothing).
    pub fn battery_items(&self) -> &[BatteryItem] {
        &self.w.battery_items
    }

    /// Everything the battery keeps, as the bytes of a file. The same contents give
    /// the same bytes, so comparing them tells whether there is anything to store.
    pub fn save_battery(&mut self) -> Vec<u8> {
        let mut s = StateIo::writer();
        s.raw(&mut { *MAGIC });
        s.f(&mut { VERSION });
        s.f(&mut self.info.name.clone());
        for i in 0..self.w.battery.len() {
            let name = self.battery_region_chunk(i);
            s.chunk(&name, |s| self.battery_region(i, s));
        }
        for i in 0..self.devs.len() {
            let mut body = StateIo::writer();
            self.devs[i].borrow_mut().battery(&mut body);
            let mut body = body.into_bytes();
            if !body.is_empty() {
                s.chunk(&format!("device:{}", self.w.dev_names[i]), |s| s.raw(&mut body));
            }
        }
        s.into_bytes()
    }

    /// Put back what [`save_battery`](Self::save_battery) gave. Parts this machine
    /// does not have are left out, and what the file lacks keeps its value. A file
    /// that is damaged or belongs to another machine changes nothing.
    pub fn load_battery(&mut self, data: &[u8]) -> Result<(), String> {
        if data.len() < 8 || &data[..8] != MAGIC {
            return Err("not a battery memory file".into());
        }
        let keep = self.save_battery();
        let r = self.read_battery(data);
        if r.is_err() {
            let _ = self.read_battery(&keep);
        }
        r
    }

    /// The battery taken out: everything it kept is as in a machine never used. The
    /// program running does not notice; reset the machine to have it start over.
    pub fn clear_battery(&mut self) {
        let factory = std::mem::take(&mut self.battery_factory);
        let r = self.read_battery(&factory);
        debug_assert!(r.is_ok());
        self.battery_factory = factory;
    }

    fn read_battery(&mut self, data: &[u8]) -> Result<(), String> {
        let mut s = StateIo::reader(data);
        s.raw(&mut [0u8; 8]);
        let (mut version, mut machine) = (0u32, String::new());
        s.f(&mut version);
        s.f(&mut machine);
        if let Some(e) = s.error() {
            return Err(e.to_string());
        }
        if version != VERSION {
            return Err(format!("battery memory file version {}, and this emulator reads version {}", version, VERSION));
        }
        if machine != self.info.name {
            return Err(format!("this battery memory is of '{}', not '{}'", machine, self.info.name));
        }
        while s.left() > 0 {
            let Some((name, len)) = s.peek_chunk() else { return Err("battery memory file damaged".into()) };
            let region = (0..self.w.battery.len()).find(|&i| self.battery_region_chunk(i) == name);
            let device = name.strip_prefix("device:").and_then(|n| self.w.dev_names.iter().position(|d| d == n));
            match (region, device) {
                // (another size is another layout: not this memory's contents)
                (Some(i), _) if len == self.w.battery[i].count as usize => s.chunk(&name, |s| self.battery_region(i, s)),
                (_, Some(i)) => s.chunk(&name, |s| self.devs[i].borrow_mut().battery(s)),
                _ => s.skip_chunk(),
            }
            if let Some(e) = s.error() {
                return Err(e.to_string());
            }
        }
        Ok(())
    }

    fn battery_region_chunk(&self, i: usize) -> String {
        format!("region:{}", self.w.mem.regions[self.w.battery[i].region as usize].name)
    }

    fn battery_region(&mut self, i: usize, s: &mut StateIo) {
        let b = self.w.battery[i].clone();
        let mem = self.w.mem.region_mut(b.region);
        let mut v: Vec<u8> = (0..b.count).map(|k| mem[(b.start + k * b.step) as usize]).collect();
        s.raw(&mut v);
        if s.loading() {
            for (k, x) in v.into_iter().enumerate() {
                mem[(b.start + k as u32 * b.step) as usize] = x;
            }
        }
    }
}

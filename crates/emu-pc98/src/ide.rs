//! The hard disk interface built into the PC-98s from the 9801BA / 9821 on: ATA drives
//! (emu-chips' `ata`) at 640h-64Eh.
//!
//! regs:    0 = data, low byte (640h), 1 = data, high byte (641h; the word goes with
//!          it), 2 = error / features (642h), 3 = sector count (644h), 4 = sector
//!          (646h), 5, 6 = cylinder (648h, 64Ah), 7 = drive / head (64Ch), 8 = status /
//!          command (64Eh), 9 = alternate status / device control (74Ch), 10 = drive
//!          address (74Eh)
//! outputs: irq (INT3 / IR9), present (a disk is there and so is the BIOS for it: what
//!          bit 5 of port F0h tells the start-up test; taken at a reset)
//! params:  drives (2), slot_prefix ("ide"), rom (optional: the region of the IDE BIOS, by whose
//!          55h AAh at 9 it is known)
//!
//! Images: HDI, NHD, or raw sectors, of 512 bytes a sector. New disks have the sizes
//! of NEC's drives, in the shape the BIOS gives them (8 heads, 17 sectors).

use emu_chips::ata::{AtaBus, SECTOR};
use emu_chips::hdimage::{BlankSpec, Geometry, HdFormat};
use emu_core::memory::RegionId;
use emu_core::{BuildCtx, Ctx, DevId, Device, MediaCmd, MediaInfo, MediaStatus, SigId, StateIo};

/// (MB, cylinders): with 8 heads and 17 sectors, as the IDE BIOS has them.
const SIZES: [(u32, u32); 5] = [(40, 615), (80, 1222), (120, 1814), (240, 3519), (500, 7540)];

fn geometry(cyl: u32) -> Geometry {
    Geometry::new(cyl, 8, 17, SECTOR as u32)
}

/// A raw image's shape from its size.
fn raw_geometry(n: usize) -> Option<Geometry> {
    let total = n / SECTOR;
    if total == 0 || n % SECTOR != 0 {
        return None;
    }
    Some([(8, 17), (16, 63), (1, 1)].iter().find(|(h, s)| total % (h * s) == 0).map(|&(h, s)| Geometry::new((total / (h * s)) as u32, h as u32, s as u32, SECTOR as u32))?)
}

pub struct Pc98Ide {
    id: DevId,
    bus: AtaBus,
    prefix: String,
    rom: Option<RegionId>,
    /// the word on its way through the data port
    word: u16,
    irq: SigId,
    present: SigId,
}

impl Pc98Ide {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let blanks = SIZES.iter().map(|&(mb, c)| BlankSpec { mb, geometry: geometry(c), format: HdFormat::Hdi }).collect();
        Ok(Pc98Ide {
            id: bc.id,
            bus: AtaBus::new(bc.int("drives", 2) as usize, blanks, raw_geometry),
            prefix: bc.str("slot_prefix").unwrap_or("ide").to_string(),
            rom: bc.region_opt("rom")?,
            word: 0xFFFF,
            irq: bc.output("irq"),
            present: bc.output("present"),
        })
    }

    fn update(&mut self, ctx: &mut Ctx) {
        if let Some(t) = self.bus.take_delay() {
            ctx.schedule_in(self.id, 0, t);
        }
        ctx.set_signal(self.irq, self.bus.irq() as u32);
    }

    fn has_bios(&self, ctx: &Ctx) -> bool {
        self.rom.is_none_or(|r| {
            let o = ctx.w.mem.regions[r as usize].start as usize;
            ctx.w.mem.data[o + 9..o + 11] == [0x55, 0xAA]
        })
    }
}

impl Device for Pc98Ide {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.bus.reset();
        self.word = 0xFFFF;
        ctx.cancel(self.id, 0);
        let on = self.bus.any() && self.has_bios(ctx);
        ctx.set_signal(self.present, on as u32);
        self.update(ctx);
    }

    fn io_regs(&self) -> u32 {
        11
    }

    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        let v = match reg {
            0 => {
                self.word = self.bus.data_read();
                self.word as u8
            }
            1 => (self.word >> 8) as u8,
            2..=8 => self.bus.read(reg - 1),
            9 => self.bus.alt_status(),
            _ => 0xFF,
        };
        self.update(ctx);
        v
    }

    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        match reg {
            0 => self.word = v as u16,
            1 => self.bus.data_write(self.word & 0xFF | (v as u16) << 8),
            2..=8 => self.bus.write(reg - 1, v),
            9 => {
                ctx.cancel(self.id, 0);
                self.bus.control(v);
            }
            _ => {}
        }
        self.update(ctx);
    }

    fn on_event(&mut self, _tag: u32, ctx: &mut Ctx) {
        self.bus.tick();
        self.update(ctx);
    }

    fn media_slots(&self) -> Vec<String> {
        self.bus.slot_names(&self.prefix)
    }
    fn media_info(&self, slot: usize) -> MediaInfo {
        self.bus.media_info(slot, &["hdi", "nhd", "hdd", "img"])
    }
    fn media_insert(&mut self, slot: usize, data: Vec<u8>, name: &str, _ctx: &mut Ctx) -> Result<(), String> {
        self.bus.media_insert(slot, data, name)
    }
    fn media_eject(&mut self, slot: usize, _ctx: &mut Ctx) -> Option<Vec<u8>> {
        self.bus.media_eject(slot)
    }
    fn media_save(&self, slot: usize) -> Option<Vec<u8>> {
        self.bus.media_save(slot)
    }
    fn media_saved(&mut self, slot: usize) {
        self.bus.media_saved(slot)
    }
    fn media_status(&self, slot: usize) -> MediaStatus {
        self.bus.media_status(slot)
    }
    fn media_command(&mut self, slot: usize, cmd: MediaCmd, _ctx: &mut Ctx) -> Result<(), String> {
        self.bus.media_command(slot, cmd)
    }
    fn media_blank_sizes(&self, _slot: usize) -> Vec<u32> {
        self.bus.blank_sizes()
    }

    fn debug_state(&self) -> String {
        self.bus.debug()
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.word);
        self.bus.state(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_sizes() {
        assert_eq!(raw_geometry(geometry(615).bytes()), Some(geometry(615)));
        assert_eq!(raw_geometry(100 * 16 * 63 * 512), Some(Geometry::new(100, 16, 63, 512)));
        assert_eq!(raw_geometry(1009 * 512), Some(Geometry::new(1009, 1, 1, 512)));
        assert_eq!(raw_geometry(1000), None);
    }
}

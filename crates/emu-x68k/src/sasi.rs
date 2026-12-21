//! The X68000's SASI hard disk port (E96001h-E96007h), on the first models (up
//! to the PRO / SUPER's SCSI). The bus and the drives are emu-chips' `SasiBus`.
//!
//! regs:    0 data (E96001h, r/w: a byte to or from the target; DMA channel 1
//!          moves the data phase through here), 1 status (E96003h, r: bit 4 MSG,
//!          3 C/D, 2 I/O, 1 BSY, 0 REQ; w: SEL off), 2 reset (E96005h, w: RST),
//!          3 select (E96007h, w: the ID bits on the data bus and SEL on)
//! outputs: int (the IOC's HDD request: the bus is in the status phase), drq
//!          (DMA channel 1: the bus is in a data phase)
//! params:  slot_prefix ("hdd"), drives (4: hdd0 / hdd1 are LUN 0 / 1 of ID 0,
//!          hdd2 / hdd3 of ID 1, and so on up to 16)
//!
//! Disks: 256-byte blocks; the images are the sectors alone (HDF: 10MB 40788
//! blocks, 20MB 81048, 40MB 162096; another size whole tracks of 33 sectors), or
//! the PC-98 formats `hdimage` reads.

use emu_chips::hdimage::{BlankSpec, Geometry, HdFormat};
use emu_chips::sasi::{Phase, SasiBus};
use emu_core::{BuildCtx, Ctx, Device, MediaCmd, MediaInfo, MediaStatus, SigId, StateIo};

/// The drives Sharp sold: (MB, cylinders, heads), 33 sectors of 256 bytes a track.
const SIZES: [(u32, u32, u32); 3] = [(10, 309, 4), (20, 307, 8), (40, 614, 8)];

fn geometry(cyl: u32, heads: u32) -> Geometry {
    Geometry::new(cyl, heads, 33, 256)
}

/// A raw image's shape from its size: a known drive, or whole tracks.
fn raw_geometry(n: usize) -> Option<Geometry> {
    if let Some(&(_, c, h)) = SIZES.iter().find(|&&(_, c, h)| geometry(c, h).bytes() == n) {
        return Some(geometry(c, h));
    }
    for h in [8, 4, 1] {
        let cyl = 33 * 256 * h as usize;
        if n > 0 && n % cyl == 0 {
            return Some(geometry((n / cyl) as u32, h));
        }
    }
    None
}

pub struct X68kSasi {
    bus: SasiBus,
    prefix: String,
    int: SigId,
    drq: SigId,
}

impl X68kSasi {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let n = bc.int("drives", 4).clamp(1, 16) as u8;
        let units: Vec<(u8, u8)> = (0..n).map(|i| (i / 2, i % 2)).collect();
        let blanks = SIZES.iter().map(|&(mb, c, h)| BlankSpec { mb, geometry: geometry(c, h), format: HdFormat::Raw }).collect();
        Ok(X68kSasi {
            bus: SasiBus::new(&units, blanks, raw_geometry),
            prefix: bc.str("slot_prefix").unwrap_or("hdd").to_string(),
            int: bc.output("int"),
            drq: bc.output("drq"),
        })
    }

    fn update(&mut self, ctx: &mut Ctx) {
        ctx.set_signal(self.int, (self.bus.phase() == Phase::Status) as u32);
        ctx.set_signal(self.drq, self.bus.data_phase() as u32);
    }

    fn status(&self) -> u8 {
        let b = &self.bus;
        (b.msg() as u8) << 4 | (b.cd() as u8) << 3 | (b.io() as u8) << 2 | (b.bsy() as u8) << 1 | b.req() as u8
    }
}

impl Device for X68kSasi {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.bus.reset();
        self.update(ctx);
    }

    fn io_regs(&self) -> u32 {
        4
    }

    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        let v = match reg {
            0 => {
                if self.bus.io() {
                    self.bus.read()
                } else {
                    0
                }
            }
            1 => self.status(),
            _ => 0xFF,
        };
        self.update(ctx);
        v
    }

    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        match reg {
            0 => {
                if matches!(self.bus.phase(), Phase::Command | Phase::DataOut) {
                    self.bus.write(v);
                }
            }
            2 => self.bus.reset(),
            3 => {
                self.bus.select(v);
            }
            _ => {}
        }
        self.update(ctx);
    }

    fn media_slots(&self) -> Vec<String> {
        self.bus.slot_names(&self.prefix)
    }
    fn media_info(&self, slot: usize) -> MediaInfo {
        self.bus.media_info(slot, &["hdf", "hdi", "nhd", "img"])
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
        format!("status={:02X} phase={:?} target={}", self.status(), self.bus.phase(), self.bus.target())
    }

    fn state(&mut self, s: &mut StateIo) {
        self.bus.state(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_sizes() {
        assert_eq!(raw_geometry(10441728), Some(geometry(309, 4)));
        assert_eq!(raw_geometry(20748288), Some(geometry(307, 8)));
        assert_eq!(raw_geometry(41496576), Some(geometry(614, 8)));
        assert_eq!(raw_geometry(1000), None);
    }
}

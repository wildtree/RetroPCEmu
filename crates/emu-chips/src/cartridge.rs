//! A ROM cartridge slot: the inserted image is copied into a region (padded with
//! FFh, cut at the region's size) that the machine definition maps wherever the
//! cartridge appears. Ejecting fills the region with FFh again (an empty slot).
//!
//! params: region, label (slot name in the menus), extensions (accepted file types)

use emu_core::memory::RegionId;
use emu_core::{BuildCtx, Ctx, Device, MediaInfo, MediaKind, MediaStatus, StateIo};

pub struct RomCartridge {
    region: RegionId,
    label: String,
    extensions: Vec<String>,
    name: String,
    loaded: bool,
}

impl RomCartridge {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(RomCartridge {
            region: bc.region("region")?,
            label: bc.str("label").unwrap_or("Cartridge").to_string(),
            extensions: bc.str_list("extensions").unwrap_or_else(|| vec!["rom".into(), "bin".into()]),
            name: String::new(),
            loaded: false,
        })
    }
}

impl Device for RomCartridge {
    fn media_slots(&self) -> Vec<String> {
        vec!["cart".into()]
    }
    fn media_info(&self, _slot: usize) -> MediaInfo {
        MediaInfo { kind: MediaKind::Other, label: self.label.clone(), extensions: self.extensions.clone() }
    }
    fn media_insert(&mut self, _slot: usize, data: Vec<u8>, name: &str, ctx: &mut Ctx) -> Result<(), String> {
        if data.is_empty() {
            return Err("empty ROM image".into());
        }
        let r = ctx.w.mem.region_mut(self.region);
        r.fill(0xFF);
        let n = data.len().min(r.len());
        r[..n].copy_from_slice(&data[..n]);
        self.name = name.to_string();
        self.loaded = true;
        Ok(())
    }
    fn media_eject(&mut self, _slot: usize, ctx: &mut Ctx) -> Option<Vec<u8>> {
        ctx.w.mem.region_mut(self.region).fill(0xFF);
        self.name.clear();
        self.loaded = false;
        None
    }
    fn media_status(&self, _slot: usize) -> MediaStatus {
        MediaStatus { loaded: self.loaded, name: self.name.clone(), ..Default::default() }
    }
}

// ====================================================================== a ROM read through a port

/// A ROM card read one byte at a time through an I/O port, with an address counter on
/// the card: the EXAS-FM compiler's card for the FM-7 (I/O magazine, April 1984, whose
/// boot loader listing shows its ports, FDFCh-FDFEh). No card, and past the end of
/// its ROM: FFh.
///
/// regs:    0 = the byte at the counter (r), 1 = the counter one on (w, any value),
///          2 = the counter to 0 (w, any value)
/// params:  label (slot name in the menus), extensions (accepted file types),
///          max_size (the largest image; default 64KB)
pub struct PortRom {
    label: String,
    extensions: Vec<String>,
    max_size: usize,
    rom: Vec<u8>,
    name: String,
    pos: u32,
}

impl PortRom {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(PortRom {
            label: bc.str("label").unwrap_or("ROM card").to_string(),
            extensions: bc.str_list("extensions").unwrap_or_else(|| vec!["rom".into(), "bin".into()]),
            max_size: bc.int("max_size", 0x10000) as usize,
            rom: vec![],
            name: String::new(),
            pos: 0,
        })
    }
}

impl Device for PortRom {
    fn io_regs(&self) -> u32 {
        3
    }
    fn reset(&mut self, _ctx: &mut Ctx) {
        self.pos = 0;
    }
    fn io_read(&mut self, reg: u32, _ctx: &mut Ctx) -> u8 {
        if reg == 0 { self.rom.get(self.pos as usize).copied().unwrap_or(0xFF) } else { 0xFF }
    }
    fn io_write(&mut self, reg: u32, _v: u8, _ctx: &mut Ctx) {
        match reg {
            1 => self.pos = (self.pos + 1) & 0xFFFF,
            2 => self.pos = 0,
            _ => {}
        }
    }
    fn media_slots(&self) -> Vec<String> {
        vec!["cart".into()]
    }
    fn media_info(&self, _slot: usize) -> MediaInfo {
        MediaInfo { kind: MediaKind::Other, label: self.label.clone(), extensions: self.extensions.clone() }
    }
    fn media_insert(&mut self, _slot: usize, data: Vec<u8>, name: &str, _ctx: &mut Ctx) -> Result<(), String> {
        if data.is_empty() {
            return Err("empty ROM image".into());
        }
        if data.len() > self.max_size {
            return Err("ROM image too large".into());
        }
        self.rom = data;
        self.name = name.to_string();
        self.pos = 0;
        Ok(())
    }
    fn media_eject(&mut self, _slot: usize, _ctx: &mut Ctx) -> Option<Vec<u8>> {
        self.rom.clear();
        self.name.clear();
        self.pos = 0;
        None
    }
    fn media_status(&self, _slot: usize) -> MediaStatus {
        MediaStatus { loaded: !self.rom.is_empty(), name: self.name.clone(), ..Default::default() }
    }
    fn debug_state(&self) -> String {
        format!("{} {} bytes, at {:04X}", self.name, self.rom.len(), self.pos)
    }

    /// The counter. The ROM image is the medium.
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.pos);
    }
}

//! A ROM cartridge slot: the inserted image is copied into a region (padded with
//! FFh, cut at the region's size) that the machine definition maps wherever the
//! cartridge appears. Ejecting fills the region with FFh again (an empty slot).
//!
//! params: region, label (slot name in the menus), extensions (accepted file types)

use emu_core::memory::RegionId;
use emu_core::{BuildCtx, Ctx, Device, MediaInfo, MediaKind, MediaStatus};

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

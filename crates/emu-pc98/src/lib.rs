//! NEC PC-9801 parts: the display (two uPD7220 GDCs, text and graphic VRAM,
//! palettes, character generator), the keyboard, the bus mouse, the SASI hard disk
//! interface (PC-9801-27; its drives are emu-chips' SASI bus) and the SCSI one
//! (PC-9801-55; emu-chips' WD33C93 and SCSI bus). The other chips of the
//! machine (8259, 8237, 8253, 8255, uPD765, YM2203) are the generic ones in
//! emu-chips; machines/pc9801vm2.toml wires them.

pub mod gdc;
pub mod keyboard;
pub mod mouse;
pub mod sasi;
pub mod scsi;
pub mod video;

use emu_core::Registry;

pub fn register(reg: &mut Registry) {
    reg.add("pc98_video", "NEC PC-9801 display: uPD7220 x2, text / graphic VRAM, digital and 16-colour palettes, CG ports, CRTV", |bc| Ok(Box::new(video::Pc98Video::new(bc)?)));
    reg.add("pc98_mouse", "NEC PC-9801 bus mouse interface (8255 at 7FD9h-7FDFh, movement counters, the interrupt timer)", |bc| Ok(Box::new(mouse::Pc98Mouse::new(bc)?)));
    reg.add("pc98_sasi", "NEC PC-9801-27 SASI hard disk interface (80h / 82h, DMA channel 0, two drives: HDI / NHD / THD / raw images)", |bc| Ok(Box::new(sasi::Pc98Sasi::new(bc)?)));
    reg.add("pc98_scsi", "NEC PC-9801-55 SCSI interface (WD33C93 at CC0h / CC2h / CC4h, DMA channel 0, hard disks: HDI / NHD / THD / raw images)", |bc| Ok(Box::new(scsi::Pc98Scsi::new(bc)?)));
    reg.add("pc98_keyboard", "NEC PC-9801 keyboard with its 8251 (key codes, lock keys, repeat)", |bc| Ok(Box::new(keyboard::Pc98Keyboard::new(bc)?)));
}

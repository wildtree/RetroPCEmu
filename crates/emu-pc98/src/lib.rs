//! NEC PC-9801 parts: the display (two uPD7220 GDCs, text and graphic VRAM,
//! palettes, character generator), the keyboard, the bus mouse, the SASI hard disk
//! interface (PC-9801-27; its drives are emu-chips' SASI bus), the IDE one of the later
//! machines (emu-chips' ATA bus) and the SCSI one
//! (PC-9801-55; emu-chips' WD33C93 and SCSI bus). The other chips of the
//! machine (8259, 8237, 8253, 8255, uPD765, YM2203) are the generic ones in
//! emu-chips; machines/pc9801vm2.toml wires them.

pub mod egc;
pub mod gdc;
pub mod ide;
pub mod keyboard;
pub mod mouse;
pub mod pcm86;
pub mod pegc;
pub mod sasi;
pub mod scsi;
pub mod softdip;
pub mod video;

use emu_core::Registry;

pub fn register(reg: &mut Registry) {
    reg.add("pc98_video", "NEC PC-9801 display: uPD7220 x2, text / graphic VRAM, GRCG, EGC and PEGC, digital, 16- and 256-colour palettes, CG ports, CRTV", |bc| Ok(Box::new(video::Pc98Video::new(bc)?)));
    reg.add("pc98_mouse", "NEC PC-9801 bus mouse interface (8255 at 7FD9h-7FDFh, movement counters, the interrupt timer)", |bc| Ok(Box::new(mouse::Pc98Mouse::new(bc)?)));
    reg.add("pc98_sasi", "NEC PC-9801-27 SASI hard disk interface (80h / 82h, DMA channel 0, two drives: HDI / NHD / THD / raw images)", |bc| Ok(Box::new(sasi::Pc98Sasi::new(bc)?)));
    reg.add("pc98_ide", "NEC PC-98 built-in IDE hard disk interface (640h-64Eh, 74Ch, one or two drives: HDI / NHD / raw images)", |bc| Ok(Box::new(ide::Pc98Ide::new(bc)?)));
    reg.add("pc98_scsi", "NEC PC-9801-55 SCSI interface (WD33C93 at CC0h / CC2h / CC4h, DMA channel 0, hard disks: HDI / NHD / THD / raw images)", |bc| Ok(Box::new(scsi::Pc98Scsi::new(bc)?)));
    reg.add("pcm86", "PC-9801-86 PCM converter (A460h-A46Eh, A66Eh, 32KB FIFO)", |bc| Ok(Box::new(pcm86::Pcm86::new(bc)?)));
    reg.add("pc98_softdip", "NEC PC-98 software DIP switches (841Eh-8F1Eh, two banks) and time stamp counter (5Ch-5Fh)", |bc| Ok(Box::new(softdip::SoftDip::new(bc)?)));
    reg.add("pc98_keyboard", "NEC PC-9801 keyboard with its 8251 (key codes, lock keys, repeat)", |bc| Ok(Box::new(keyboard::Pc98Keyboard::new(bc)?)));
}

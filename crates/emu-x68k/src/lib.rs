//! SHARP X68000 parts: the display (CRTC, video controller, graphic and text
//! VRAM, sprites and BG), the I/O controller with the floppy drives' ports, and
//! the keyboard, the SASI hard disk port. The CPU is emu-m68k's; the MFP, DMAC, FDC, OPM, ADPCM, SCC, RTC
//! and PPI are the generic chips in emu-chips; machines/x68000.toml wires them.

pub mod ioc;
pub mod keyboard;
pub mod sasi;
pub mod video;

use emu_core::Registry;

pub fn register(reg: &mut Registry) {
    reg.add("x68k_video", "SHARP X68000 display: CRTC, video controller, graphic / text VRAM, sprites and BG", |bc| Ok(Box::new(video::X68kVideo::new(bc)?)));
    reg.add("x68k_ioc", "SHARP X68000 I/O controller (level 1 interrupts) and floppy drive ports", |bc| Ok(Box::new(ioc::X68kIoc::new(bc)?)));
    reg.add("x68k_sasi", "SHARP X68000 SASI hard disk port (E96001h-E96007h) and its drives", |bc| Ok(Box::new(sasi::X68kSasi::new(bc)?)));
    reg.add("x68k_keyboard", "SHARP X68000 keyboard (key codes to the MFP's USART, repeat)", |bc| Ok(Box::new(keyboard::X68kKeyboard::new(bc)?)));
}

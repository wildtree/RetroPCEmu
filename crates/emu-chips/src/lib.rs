//! Generic chip library. Nothing in here knows which machine it is part of; every
//! machine-specific detail comes from the definition file (ports, wiring, parameters).

pub mod ay8910;
pub mod crtc;
pub mod d88;
pub mod i8253;
pub mod i8255;
pub mod mb8877;
pub mod misc;
pub mod msx;
pub mod pc6001;
pub mod pcg;
pub mod quickdisk;
pub mod rp5c01;
pub mod sn76489;
pub mod upd1990;
pub mod upd7752;
pub mod pc6031;
pub mod cartridge;
pub mod p6cart;
pub mod tape;
pub mod upd765;
pub mod v99x8;
pub mod video;
pub mod ym2203;
pub mod ym2413;
pub mod z80pio;

use emu_core::Registry;

pub fn register(reg: &mut Registry) {
    reg.add("i8255", "Intel 8255 programmable peripheral interface", |bc| Ok(Box::new(i8255::I8255::new(bc)?)));
    reg.add("i8251", "Intel 8251 USART", |bc| Ok(Box::new(misc::I8251::new(bc)?)));
    reg.add("i8257", "Intel 8257 DMA controller (register model)", |bc| Ok(Box::new(crtc::I8257::new(bc)?)));
    reg.add("upd3301", "NEC uPD3301 CRT controller + frame timing", |bc| Ok(Box::new(crtc::Upd3301::new(bc)?)));
    reg.add("upd765", "NEC uPD765A floppy disk controller with D88 drives", |bc| Ok(Box::new(upd765::Upd765::new(bc)?)));
    reg.add("mb8877", "Fujitsu MB8877/MB8876 (WD1793 family) floppy disk controller with D88 drives", |bc| Ok(Box::new(mb8877::Mb8877::new(bc)?)));
    reg.add("upd1990", "NEC uPD1990A calendar clock", |bc| Ok(Box::new(upd1990::Upd1990::new(bc)?)));
    reg.add("ym2608", "Yamaha YM2608 OPNA (FM 6ch, SSG, rhythm, ADPCM)", |bc| Ok(Box::new(ym2203::opna::Ym2608::new(bc)?)));
    reg.add("ym2203", "Yamaha YM2203 OPN (FM + SSG)", |bc| Ok(Box::new(ym2203::Ym2203::new(bc)?)));
    reg.add("priority_intc", "Priority interrupt controller (i8214 style)", |bc| Ok(Box::new(misc::PriorityIntc::new(bc)?)));
    reg.add("periodic", "Periodic pulse generator", |bc| Ok(Box::new(misc::Periodic::new(bc)?)));
    reg.add("matrix_keyboard", "Keyboard matrix scanned through I/O ports", |bc| Ok(Box::new(misc::MatrixKeyboard::new(bc)?)));
    reg.add("pcg8100", "PCG-8100/8200/8800 programmable character generator", |bc| Ok(Box::new(pcg::Pcg::new(bc)?)));
    reg.add("p6_sub", "PC-6001 sub-CPU (keyboard, cassette) and interrupt logic", |bc| Ok(Box::new(pc6001::P6Sub::new(bc)?)));
    reg.add("p6_video", "PC-6001mkII screen", |bc| Ok(Box::new(pc6001::P6Video::new(bc)?)));
    reg.add("pc6031", "NEC PC-6031 mini floppy disk unit (command level, ports D0h-D3h)", |bc| Ok(Box::new(pc6031::Pc6031::new(bc)?)));
    reg.add("p6_cartridge", "PC-6001 cartridge slot: plain ROM or soldier cartridge (bank-switched)", |bc| Ok(Box::new(p6cart::P6Cartridge::new(bc)?)));
    reg.add("rom_cartridge", "ROM cartridge slot (image copied into a region)", |bc| Ok(Box::new(cartridge::RomCartridge::new(bc)?)));
    reg.add("upd7752", "NEC uPD7752 formant voice synthesizer", |bc| Ok(Box::new(upd7752::Upd7752::new(bc)?)));
    reg.add("joystick", "Host gamepad as a joystick port", |bc| Ok(Box::new(misc::Joystick::new(bc)?)));
    reg.add("kanji_rom", "Kanji ROM behind an address latch", |bc| Ok(Box::new(misc::KanjiRom::new(bc)?)));
    reg.add("beeper", "Square-wave beeper", |bc| Ok(Box::new(misc::Beeper::new(bc)?)));
    reg.add("sn76489", "TI SN76489 sound generator (one or more chips)", |bc| Ok(Box::new(sn76489::Sn76489::new(bc)?)));
    reg.add("z80pio", "Zilog Z80 PIO (modes 0, 1, 3; mode 2 interrupts)", |bc| Ok(Box::new(z80pio::Z80Pio::new(bc)?)));
    reg.add("quickdisk", "Sharp Quick Disk drive with its Z80 SIO (.qdf/.mzt)", |bc| Ok(Box::new(quickdisk::QuickDisk::new(bc)?)));
    reg.add("i8253", "Intel 8253/8254 interval timer", |bc| Ok(Box::new(i8253::I8253::new(bc)?)));
    reg.add("screen", "Virtual display: composites layer devices", |bc| Ok(Box::new(video::Screen::new(bc)?)));
    reg.add("palette", "Colour table from signals/expressions", |bc| Ok(Box::new(video::Palette::new(bc)?)));
    reg.add("bitplane", "Planar or packed bitmap layer", |bc| Ok(Box::new(video::Bitplane::new(bc)?)));
    reg.add("char_display", "Character-cell text layer (VRAM + attributes + font)", |bc| Ok(Box::new(video::CharDisplay::new(bc)?)));
    reg.add("upd3301_text", "uPD3301 text layer (rows with attribute pairs via DMA)", |bc| Ok(Box::new(video::Upd3301Text::new(bc)?)));
    reg.add("serial_tape", "Cassette deck read through a UART (.cmt/.t88)", |bc| Ok(Box::new(tape::SerialTape::new(bc)?)));
    reg.add("pulse_tape", "Pulse-width cassette deck (Sharp MZ .mzf/.mzt)", |bc| Ok(Box::new(tape::PulseTape::new(bc)?)));
    reg.add("blank_wait", "Memory the CPU may only access during horizontal blanking (WAIT until then)", |bc| Ok(Box::new(video::BlankWait::new(bc)?)));
    reg.add("tms9918a", "TI TMS9918A video display processor", |bc| Ok(Box::new(v99x8::Vdp::new(bc, v99x8::Variant::Tms9918a)?)));
    reg.add("v9938", "Yamaha V9938 video display processor (MSX2)", |bc| Ok(Box::new(v99x8::Vdp::new(bc, v99x8::Variant::V9938)?)));
    reg.add("v9958", "Yamaha V9958 video display processor (MSX2+)", |bc| Ok(Box::new(v99x8::Vdp::new(bc, v99x8::Variant::V9958)?)));
    reg.add("ay8910", "GI AY-3-8910 / Yamaha YM2149 sound generator with two I/O ports", |bc| Ok(Box::new(ay8910::Ay8910::new(bc)?)));
    reg.add("ym2413", "Yamaha YM2413 OPLL (FM, built-in instruments, rhythm)", |bc| Ok(Box::new(ym2413::Ym2413::new(bc)?)));
    reg.add("rp5c01", "Ricoh RP5C01 real-time clock with RAM", |bc| Ok(Box::new(rp5c01::Rp5c01::new(bc)?)));
    reg.add("msx_cartridge", "MSX cartridge slot (plain ROM, ASCII 8/16KB, Konami, Konami SCC)", |bc| Ok(Box::new(msx::MsxCartridge::new(bc)?)));
    reg.add("msx_slot_register", "Secondary slot register of an MSX expanded slot (FFFFh)", |bc| Ok(Box::new(msx::MsxSlotReg::new(bc)?)));
    reg.add("msx_kanji", "MSX kanji ROM interface (JIS level 1 and 2)", |bc| Ok(Box::new(msx::MsxKanji::new(bc)?)));
    reg.add("msx_tape", "MSX cassette interface (.cas, FSK 1200 baud)", |bc| Ok(Box::new(msx::MsxTape::new(bc)?)));
    reg.add("rom_ports", "ROM page with I/O registers inside it", |bc| Ok(Box::new(msx::RomPorts::new(bc)?)));
    reg.add("video_timing", "Frame timing generator (vblank)", |bc| Ok(Box::new(video::VideoTiming::new(bc)?)));
}

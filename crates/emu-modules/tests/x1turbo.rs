//! Sharp X1turbo end to end. Needs ROM/X1/IPLROM.X1T or the X1's IPLROM.x1 (skipped
//! with a note without either); the fonts come from the built-in ones.

use emu_modules::emu_core::{self, FileSystem, Machine, StdFs, MS, SEC};
use std::path::PathBuf;

struct Fs(StdFs);

impl FileSystem for Fs {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        self.0.read(path)
    }
    fn read_rom(&self, _machine: &str, rom_dir: &str, file: &str) -> Result<Vec<u8>, String> {
        self.0.read(&format!("{}/{}", rom_dir, file)).or_else(|e| emu_modules::builtin_file(file).map(|d| d.to_vec()).ok_or(e))
    }
}

fn machine() -> Option<Machine> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    if !root.join("ROM/X1/IPLROM.X1T").exists() && !root.join("ROM/X1/IPLROM.x1").exists() {
        eprintln!("X1 / X1turbo IPL ROM not found; skipping");
        return None;
    }
    let fs = Fs(StdFs::new(root.join("machines")));
    let mut m = emu_core::build("x1turbo.toml", &fs, &emu_modules::registry()).expect("machine builds");
    m.set_audio_rate(48000.0);
    m.reset();
    Some(m)
}

/// The text VRAM as lines of `cols` characters.
fn screen(m: &mut Machine) -> Vec<String> {
    let id = m.device_id("video").unwrap();
    let cols = m.devs[id as usize].borrow().query("cols").unwrap() as u32;
    let mut out = vec![];
    for row in 0..25 {
        let mut s = String::new();
        for c in 0..cols {
            let v = m.io_read("io", 0x3000 + row * cols + c).unwrap();
            s.push(if (0x20..0x7F).contains(&v) { v as char } else { '~' });
        }
        out.push(s.trim_end().to_string());
    }
    out
}

#[test]
fn x1turbo_ipl_shows_its_menu() {
    let Some(mut m) = machine() else { return };
    m.run_for(3 * SEC);
    let s = screen(&mut m);
    assert!(s.iter().any(|l| l.contains("Press selected key")), "IPL menu not found: {:?}", s);
}

#[test]
fn x1turbo_ports() {
    let Some(mut m) = machine() else { return };
    m.run_for(500 * MS);
    // DIP switches: interlace off, boot from 2D; then 2HD
    assert_eq!(m.io_read("io", 0x1FF0), Some(0x01));
    m.set_switch("boot_device", 2).unwrap();
    assert_eq!(m.io_read("io", 0x1FF0), Some(0x05));
    // kanji VRAM and the second graphic page are there
    m.io_write("io", 0x3800, 0x84);
    assert_eq!(m.io_read("io", 0x3800), Some(0x84));
    m.io_write("io", 0x1FD0, 0x10);
    m.io_write("io", 0x4000, 0x5A);
    m.io_write("io", 0x1FD0, 0x00);
    assert_ne!(m.io_read("io", 0x4000), Some(0x5A));
    m.io_write("io", 0x1FD0, 0x10);
    assert_eq!(m.io_read("io", 0x4000), Some(0x5A));
    m.io_write("io", 0x1FD0, 0x00);
    // the DMA answers its status read
    m.io_write("io", 0x1F80, 0xBF);
    assert_eq!(m.io_read("io", 0x1F80).map(|v| v & 0x38), Some(0x38));
}

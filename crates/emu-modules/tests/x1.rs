//! Sharp X1 end to end. Needs ROM/X1/IPLROM.x1 (skipped with a note without it); the
//! fonts come from the built-in ones.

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
    if !root.join("ROM/X1/IPLROM.x1").exists() {
        eprintln!("X1 IPL ROM not found; skipping");
        return None;
    }
    let fs = Fs(StdFs::new(root.join("machines")));
    let mut m = emu_core::build("x1.toml", &fs, &emu_modules::registry()).expect("machine builds");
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
fn x1_ipl_shows_its_menu() {
    let Some(mut m) = machine() else { return };
    m.run_for(3 * SEC);
    let s = screen(&mut m);
    assert!(s.iter().any(|l| l.contains("Press selected key")), "IPL menu not found: {:?}", s);
    // nothing written to the graphic VRAM on the way (no stray simultaneous write)
    assert!((0x4000u32..0x10000).step_by(97).all(|a| m.io_read("io", a) == Some(0)));
}

fn char_type(m: &mut Machine, text: &str) {
    let any = emu_core::key_code("KeyA").unwrap();
    for c in text.chars() {
        m.char_event(any, Some(c), true);
        m.run_for(60 * MS);
        m.char_event(any, None, false);
        m.run_for(60 * MS);
    }
}

#[test]
fn x1_monitor_takes_keys() {
    let Some(mut m) = machine() else { return };
    m.run_for(2 * SEC);
    char_type(&mut m, "M");
    m.run_for(SEC);
    assert_eq!(screen(&mut m)[0], "*", "no monitor prompt");
}

#[test]
fn x1_video_simultaneous_write_and_pcg() {
    let Some(mut m) = machine() else { return };
    m.run_for(SEC);
    m.io_write("io", 0x1A03, 0x82);
    // PC5 high then low: the next writes go to all three graphic planes
    m.io_write("io", 0x1A02, 0x20);
    m.io_write("io", 0x1A02, 0x00);
    m.io_write("io", 0x0123, 0x5A);
    m.io_read("io", 0x1A01); // any read ends the mode
    assert_eq!([m.io_read("io", 0x4123), m.io_read("io", 0x8123), m.io_read("io", 0xC123)], [Some(0x5A); 3]);
    m.io_write("io", 0x0124, 0x11);
    assert_eq!(m.io_read("io", 0x4124), Some(0), "the mode ended");
}

//! PC-6001mkIISR and PC-6601SR end to end. They need the ROM sets in
//! ROM/PC-6001mk2SR and ROM/PC-6601SR (the compatible SYSTEMROMs will do) and are
//! skipped (with a note) when those are missing. Without CGROM68 the mkII fonts of
//! ROM/PC-6001mk2 stand in, as the machine files allow.

use emu_modules::emu_core::{self, Machine, MemFs, MS, SEC};
use std::path::PathBuf;

fn load(file: &str, rom_dir: &str, cg: &str) -> Option<Machine> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let roms = root.join("ROM").join(rom_dir);
    if !roms.exists() {
        eprintln!("{} ROMs not found; skipping", rom_dir);
        return None;
    }
    let mut fs = MemFs::default();
    for e in std::fs::read_dir(root.join("machines")).unwrap().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.ends_with(".toml") {
            fs.files.insert(name, std::fs::read(e.path()).unwrap());
        }
    }
    let key = |f: &str| format!("../ROM/{}/{}", rom_dir, f);
    for e in std::fs::read_dir(&roms).unwrap().flatten() {
        fs.files.insert(key(&e.file_name().to_string_lossy()), std::fs::read(e.path()).unwrap());
    }
    if !roms.join(cg).exists() {
        let mk2 = root.join("ROM/PC-6001mk2");
        for f in ["CGROM60.62", "CGROM60m.62"] {
            let Ok(d) = std::fs::read(mk2.join(f)) else {
                eprintln!("no {} and no mkII fonts to stand in; skipping", cg);
                return None;
            };
            fs.files.insert(key(f), d);
        }
    }
    let mut m = emu_core::build(file, &fs, &emu_modules::registry()).expect("machine builds");
    m.set_audio_rate(48000.0);
    m.reset();
    Some(m)
}

fn ram_text(m: &Machine) -> String {
    let r = m.w.mem.find("ram").unwrap();
    m.w.mem.region(r).iter().map(|&v| if (0x20..0x7F).contains(&v) { v as char } else { ' ' }).collect()
}

fn squeeze(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn char_type(m: &mut Machine, text: &str) {
    let enter = emu_core::key_code("Enter").unwrap();
    let any = emu_core::key_code("KeyA").unwrap();
    for c in text.chars() {
        if c == '\n' {
            m.key_event(enter, true);
            m.run_for(60 * MS);
            m.key_event(enter, false);
        } else {
            m.char_event(any, Some(c), true);
            m.run_for(60 * MS);
            m.char_event(any, None, false);
        }
        m.run_for(60 * MS);
    }
}

/// Boot menu, mode 5 (N66 BASIC), and a PRINT.
fn boots_to_n66(m: &mut Machine) {
    m.run_for(3 * SEC);
    assert!(ram_text(m).contains("SELECT BASIC MODE"), "boot menu not found: {}", squeeze(&ram_text(m)));
    char_type(m, "5");
    m.run_for(3 * SEC);
    if ram_text(m).contains("How Many Files?") {
        // a disk unit is connected
        char_type(m, "\n");
        m.run_for(2 * SEC);
    }
    char_type(m, "\n");
    m.run_for(2 * SEC);
    char_type(m, "print 6*7\n");
    m.run_for(SEC);
    let t = ram_text(m);
    assert!(t.contains("Bytes free") && t.contains(" 42 "), "N66 BASIC: {}", squeeze(&t));
}

#[test]
fn pc6001mk2sr_boots_to_n66_basic() {
    let Some(mut m) = load("pc6001mk2sr.toml", "PC-6001mk2SR", "CGROM68.64") else { return };
    boots_to_n66(&mut m);
}

#[test]
fn pc6601sr_boots_to_n66_basic() {
    let Some(mut m) = load("pc6601sr.toml", "PC-6601SR", "CGROM68.68") else { return };
    boots_to_n66(&mut m);
}

/// Disk BASIC on a blank disk (SAVE, NEW, LOAD, RUN) through `fdd0`.
fn disk_round_trip(m: &mut Machine) {
    m.media_command("fdd0", emu_core::MediaCmd::NewBlank).unwrap();
    m.reset();
    m.run_for(3 * SEC);
    char_type(m, "5");
    m.run_for(2 * SEC);
    assert!(ram_text(m).contains("How Many Files?"), "no files prompt: the ROM found no drive");
    char_type(m, "\n");
    m.run_for(SEC);
    char_type(m, "\n"); // pages
    m.run_for(2 * SEC);
    char_type(m, "10 print 6*7\n");
    char_type(m, "save\"ab\"\n");
    m.run_for(5 * SEC);
    char_type(m, "new\nfiles\n");
    m.run_for(3 * SEC);
    char_type(m, "load\"ab\"\n");
    m.run_for(5 * SEC);
    char_type(m, "run\n");
    m.run_for(SEC);
    let t = ram_text(m);
    assert!(t.contains(" 42 "), "program did not come back from the disk: {}", squeeze(&t));
}

#[test]
fn pc6601sr_disk_basic_on_a_blank_1dd_disk() {
    let Some(mut m) = load("pc6601sr.toml", "PC-6601SR", "CGROM68.68") else { return };
    disk_round_trip(&mut m);
}

#[test]
fn pc6001mk2sr_disk_basic_on_the_pc6031sr() {
    let Some(mut m) = load("pc6001mk2sr.toml", "PC-6001mk2SR", "CGROM68.64") else { return };
    disk_round_trip(&mut m);
}

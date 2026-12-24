//! PC-6001 and PC-6601 end to end. They need the ROM sets in ROM/PC-6001 and
//! ROM/PC-6601 and are skipped (with a note) when those are missing.

use emu_modules::emu_core::{self, Machine, StdFs, MS, SEC};
use std::path::PathBuf;

fn load(file: &str, rom_dir: &str) -> Option<Machine> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    if !root.join("ROM").join(rom_dir).exists() {
        eprintln!("{} ROMs not found; skipping", rom_dir);
        return None;
    }
    let fs = StdFs::new(root.join("machines"));
    let mut m = emu_core::build(file, &fs, &emu_modules::registry()).expect("machine builds");
    m.set_audio_rate(48000.0);
    Some(m)
}

/// All of the RAM as text (VRAM can be in any 16K page).
fn ram_text(m: &Machine) -> String {
    let r = m.w.mem.find("ram").unwrap();
    m.w.mem.region(r).iter().map(|&v| if (0x20..0x7F).contains(&v) { v as char } else { ' ' }).collect()
}

fn squeeze(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Type through character input only (the sub-CPU takes ASCII).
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

#[test]
fn pc6001_boots_and_runs_basic() {
    let Some(mut m) = load("pc6001.toml", "PC-6001") else { return };
    m.run_for(3 * SEC);
    assert!(ram_text(&m).contains("How Many Pages"), "no page prompt: {}", squeeze(&ram_text(&m)));
    char_type(&mut m, "\n");
    m.run_for(2 * SEC);
    char_type(&mut m, "print 6*7\n");
    m.run_for(SEC);
    assert!(ram_text(&m).contains(" 42 "), "PRINT result missing: {}", squeeze(&ram_text(&m)));
}

/// INS, PAGE, MODE and CAPS, and the page key that makes the kana katakana: the
/// BASIC answers each. The かな lamp.
#[test]
fn pc6001mk2_editing_and_mode_keys() {
    let Some(mut m) = load("pc6001mk2.toml", "PC-6001mk2") else { return };
    let press = |m: &mut Machine, keys: &[&str]| {
        for down in [true, false] {
            for k in keys {
                m.key_event(emu_core::key_code(k).unwrap(), down);
            }
            m.run_for(80 * MS);
        }
    };
    m.run_for(4 * SEC);
    char_type(&mut m, "1");
    m.run_for(2 * SEC);
    char_type(&mut m, "2\n");
    m.run_for(2 * SEC);
    press(&mut m, &["CapsLock"]);
    m.run_for(300 * MS);
    for k in ["KeyQ", "KeyW", "KeyE", "ArrowLeft", "ArrowLeft", "Insert", "KeyZ", "KeyZ"] {
        press(&mut m, &[k]);
    }
    m.run_for(200 * MS);
    assert!(ram_text(&m).contains("QZZWE"), "CAPS and INS: {}", squeeze(&ram_text(&m)));
    press(&mut m, &["PageUp"]);
    m.run_for(500 * MS);
    assert!(ram_text(&m).contains("MODE 1"), "MODE: {}", squeeze(&ram_text(&m)));
    // GRAPH: ♠ ♣ ♥, which the function keys' vector brings (in the screen's memory)
    let graphics = [0x80, 0x82, 0x81];
    let before = m.w.mem.region(m.w.mem.find("ram").unwrap()).windows(3).any(|w| w == graphics);
    for k in ["Slash", "Semicolon", "Quote"] {
        press(&mut m, &["AltLeft", k]);
    }
    m.run_for(200 * MS);
    let after = m.w.mem.region(m.w.mem.find("ram").unwrap()).windows(3).any(|w| w == graphics);
    assert_eq!((before, after), (false, true), "GRAPH");
    let ram = |m: &Machine| m.w.mem.region(m.w.mem.find("ram").unwrap()).to_vec();
    let has = |m: &Machine, s: &[u8]| ram(m).windows(s.len()).any(|w| w == s);
    let lamp = m.keyboard_lamps();
    press(&mut m, &["KanaMode"]);
    assert_eq!((lamp, m.keyboard_lamps()), (0, 1));
    // た て ち, then タ テ チ
    for (kana, codes) in [("hiragana", [0xE0, 0xE3, 0xE1]), ("katakana", [0xC0, 0xC3, 0xC1])] {
        assert!(!has(&m, &codes), "{} before", kana);
        for k in ["KeyQ", "KeyW", "KeyA"] {
            press(&mut m, &[k]);
        }
        m.run_for(200 * MS);
        assert!(has(&m, &codes), "{}", kana);
        press(&mut m, &["ShiftLeft", "PageDown"]);
    }
}

#[test]
fn pc6601_disk_basic_saves_and_loads() {
    let Some(mut m) = load("pc6601.toml", "PC-6601") else { return };
    m.media_command("fdd0", emu_core::MediaCmd::NewBlank).unwrap();
    m.reset();
    m.run_for(3 * SEC);
    assert!(ram_text(&m).contains("SELECT BASIC MODE"), "boot menu not found");
    char_type(&mut m, "5");
    m.run_for(2 * SEC);
    assert!(ram_text(&m).contains("How Many Files?"), "no files prompt: the ROM found no drive");
    char_type(&mut m, "\n");
    m.run_for(SEC);
    char_type(&mut m, "\n"); // pages
    m.run_for(2 * SEC);
    char_type(&mut m, "10 print 6*7\n");
    char_type(&mut m, "save\"ab\"\n");
    m.run_for(5 * SEC);
    char_type(&mut m, "new\nfiles\n");
    m.run_for(3 * SEC);
    char_type(&mut m, "load\"ab\"\n");
    m.run_for(5 * SEC);
    char_type(&mut m, "run\n");
    m.run_for(SEC);
    let t = ram_text(&m);
    eprintln!("{}", squeeze(&t));
    assert!(t.contains(" 42 "), "program did not come back from the disk");
}

#[test]
fn pc6001_ram32_gives_more_pages() {
    // BASIC puts the screen pages in the extension RAM: 4 pages need 32KB
    let Some(mut m) = load("pc6001.toml", "PC-6001") else { return };
    m.run_for(3 * SEC);
    char_type(&mut m, "4\n");
    m.run_for(2 * SEC);
    assert!(ram_text(&m).contains("?FC Error"), "16KB: 4 pages accepted: {}", squeeze(&ram_text(&m)));
    m.set_switch("ram32", 1).unwrap();
    m.reset();
    m.run_for(3 * SEC);
    char_type(&mut m, "4\n");
    m.run_for(2 * SEC);
    let t = ram_text(&m);
    assert!(t.contains("Bytes free") && !t.contains("?FC Error"), "32KB: {}", squeeze(&t));
}

#[test]
fn pc6001_tape_round_trip() {
    let boot = |m: &mut Machine| {
        m.run_for(3 * SEC);
        char_type(m, "\n");
        m.run_for(2 * SEC);
    };
    let Some(mut m) = load("pc6001.toml", "PC-6001") else { return };
    boot(&mut m);
    m.media_command("tape", emu_core::MediaCmd::Record).unwrap();
    char_type(&mut m, "10 print 6*7\ncsave\"ab\"\n");
    m.run_for(5 * SEC);
    let tape = m.save_media("tape").expect("recorded tape");
    assert!(tape.starts_with(&[0xD3; 10]) && &tape[10..12] == b"ab", "CSAVE header missing: {:02X?}", &tape[..tape.len().min(16)]);

    let Some(mut m) = load("pc6001.toml", "PC-6001") else { return };
    m.insert_media("tape", tape, "ab.p6").unwrap();
    boot(&mut m);
    char_type(&mut m, "cload\n");
    m.run_for(8 * SEC);
    char_type(&mut m, "run\n");
    m.run_for(SEC);
    let t = ram_text(&m);
    assert!(t.contains("Found:ab"), "CLOAD did not find the file");
    assert!(t.contains(" 42 "), "program did not run after CLOAD");
}

#[test]
fn pc6001_cartridge_starts_from_ab_header() {
    let Some(mut m) = load("pc6001.toml", "PC-6001") else { return };
    // "AB", start address 4004h: write 5Ah to 0C000h and stop there
    let rom = vec![b'A', b'B', 0x04, 0x40, 0x3E, 0x5A, 0x32, 0x00, 0xC0, 0x18, 0xFE];
    m.insert_media("cart", rom, "test.rom").unwrap();
    m.reset();
    m.run_for(2 * SEC);
    assert_eq!(m.peek("main", 0xC000), Some(0x5A), "cartridge did not start");
}

#[test]
fn pc6601_boots_to_n66_mode_without_a_disk() {
    let Some(mut m) = load("pc6601.toml", "PC-6601") else { return };
    m.run_for(3 * SEC);
    assert!(ram_text(&m).contains("SELECT BASIC MODE"), "boot menu not found");
    char_type(&mut m, "5");
    m.run_for(3 * SEC);
    // no disk in the drive: no "How Many Files?", only the pages
    assert!(!ram_text(&m).contains("How Many Files?"), "asked for files without a disk");
    char_type(&mut m, "\n");
    m.run_for(2 * SEC);
    char_type(&mut m, "print 6*7\n");
    m.run_for(SEC);
    let t = ram_text(&m);
    assert!(t.contains("Bytes free") && t.contains(" 42 "), "N66 BASIC: {}", squeeze(&t));
}

//! End-to-end tests of the PC-8801FH definition. They need the ROM set in
//! ROM/PC-8801FH and are skipped (with a note) when it is missing.

use emu_modules::emu_core::{self, Machine, StdFs, MS, SEC};
use std::path::PathBuf;

fn machine() -> Option<Machine> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    if !root.join("ROM/PC-8801FH/n88.rom").exists() {
        eprintln!("PC-8801FH ROMs not found; skipping");
        return None;
    }
    let fs = StdFs::new(root.join("machines"));
    Some(emu_core::build("pc8801fh.toml", &fs, &emu_modules::registry()).expect("machine builds"))
}

fn screen_text(m: &Machine) -> String {
    let mut s = String::new();
    for a in 0xF300u32..0x10000 {
        let v = m.peek("textdma", a).unwrap();
        s.push(if (0x20..0x7F).contains(&v) { v as char } else { ' ' });
    }
    s
}

#[test]
fn boots_to_n88_basic() {
    let Some(mut m) = machine() else { return };
    m.run_for(3 * SEC);
    assert!(screen_text(&m).contains("How many files(0-15)?"), "BASIC prompt not found");
}

/// A 2D disk whose only formatted track (track 0, 16 x 256 bytes) starts with a
/// boot sector that returns straight away: N88-BASIC calls it and goes on.
fn boot_disk_that_returns() -> Vec<u8> {
    let mut track = vec![];
    for s in 1..=16u8 {
        let mut hdr = [0u8; 16];
        hdr[2] = s;
        hdr[3] = 1;
        hdr[4] = 16;
        hdr[15] = 0x01; // 256 bytes
        track.extend_from_slice(&hdr);
        let mut data = [0u8; 256];
        if s == 1 {
            data[0] = 0xC9; // RET
        }
        track.extend_from_slice(&data);
    }
    let mut out = vec![0u8; 0x2B0];
    out[0x20..0x24].copy_from_slice(&0x2B0u32.to_le_bytes());
    out[0x1C..0x20].copy_from_slice(&(0x2B0 + track.len() as u32).to_le_bytes());
    out.extend_from_slice(&track);
    out
}

/// N88-BASIC counts the drives that the disk unit's INITIALIZE found (command 07h)
/// and keeps the count at EC7Dh, where programs such as XFILES read it. An empty
/// drive 2 is still a drive. (With no disk to boot at all, BASIC sets the count
/// to 0 itself and starts without the disk.)
#[test]
fn n88_basic_counts_an_empty_drive_too() {
    let Some(mut m) = machine() else { return };
    m.insert_media("fdd0", boot_disk_that_returns(), "boot.d88").unwrap();
    m.run_for(3 * SEC);
    assert!(screen_text(&m).contains("How many files(0-15)?"), "disk BASIC did not start");
    assert_eq!(m.peek("main", 0xEC7D), Some(2), "drives with a disk in drive 1 only");
}

/// A key held through a reset is still down for the ROM (the matrix is only
/// switches), and a second press of a host key does not make it stick.
#[test]
fn keys_held_through_a_reset_stay_down() {
    let Some(mut m) = machine() else { return };
    let stop = emu_core::key_code("Pause").unwrap();
    let pc = emu_core::key_code("AltRight").unwrap();
    m.run_for(100 * MS);
    m.key_event(stop, true);
    m.key_event(pc, true);
    m.reset();
    assert_eq!(m.io_read("main_io", 0x09).unwrap() & 0x01, 0, "STOP let go by the reset");
    assert_eq!(m.io_read("main_io", 0x0D).unwrap() & 0x04, 0, "PC let go by the reset");
    // a release that never arrived: pressing and releasing the key lets it go
    m.key_event(stop, true);
    m.key_event(stop, false);
    m.key_event(pc, false);
    assert_eq!(m.io_read("main_io", 0x09).unwrap() & 0x01, 0x01, "STOP still down");
    assert_eq!(m.io_read("main_io", 0x0D).unwrap() & 0x04, 0x04, "PC still down");
}

#[test]
fn cpu_clock_switch_takes_effect_without_restart() {
    let Some(mut m) = machine() else { return };
    m.run_for(500 * MS);
    let measure = |m: &mut Machine| {
        let c0 = m.cpu_cycles("maincpu").unwrap();
        m.run_for(200 * MS);
        (m.cpu_cycles("maincpu").unwrap() - c0) as f64 / 0.2
    };
    let fast = measure(&mut m);
    assert!((fast / 7_987_200.0 - 1.0).abs() < 0.01, "8MHz mode ran at {} Hz", fast);
    assert_eq!(m.io_read("main_io", 0x6E).unwrap() & 0x80, 0x00);

    m.set_switch("clock8m", 0).unwrap();
    let slow = measure(&mut m);
    assert!((slow / 3_993_600.0 - 1.0).abs() < 0.01, "4MHz mode ran at {} Hz", slow);
    assert_eq!(m.io_read("main_io", 0x6E).unwrap() & 0x80, 0x80, "port 6E must report the switch");

    // and back, still without any rebuild/reset
    m.set_switch("clock8m", 1).unwrap();
    let fast2 = measure(&mut m);
    assert!((fast2 / 7_987_200.0 - 1.0).abs() < 0.01);
    // the machine kept running throughout and still reaches the BASIC prompt
    m.run_for(3 * SEC);
    assert!(screen_text(&m).contains("How many files"));
}

#[test]
fn declarative_bank_switching() {
    let Some(mut m) = machine() else { return };
    m.run_for(10 * MS);
    let n88 = std::fs::read(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../ROM/PC-8801FH/n88.rom")).unwrap();
    let n80 = std::fs::read(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../ROM/PC-8801FH/n80.rom")).unwrap();
    let ext1 = std::fs::read(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../ROM/PC-8801FH/n88_1.rom")).unwrap();

    // port 31: N88 ROM / N-BASIC ROM / all RAM
    m.io_write("main_io", 0x31, 0x00);
    assert_eq!(m.peek("main", 0x0100), Some(n88[0x100]));
    m.io_write("main_io", 0x31, 0x04);
    assert_eq!(m.peek("main", 0x0100), Some(n80[0x100]));
    m.io_write("main_io", 0x31, 0x02);
    let ram = m.peek("main", 0x0100).unwrap();
    m.io_write("main_io", 0x31, 0x00);

    // extended ROM bank 1 at 6000h: port 71 bit0 = 0 and port 32 bits 0-1 = 1
    m.io_write("main_io", 0x32, 0x01);
    m.io_write("main_io", 0x71, 0xFE);
    assert_eq!(m.peek("main", 0x6010), Some(ext1[0x10]));
    m.io_write("main_io", 0x71, 0xFF);
    assert_eq!(m.peek("main", 0x6010), Some(n88[0x6010]));

    // GVRAM plane select (ports 5C-5F) overlays C000-FFFF
    m.io_write("main_io", 0x32, 0x00);
    let main_c000 = m.peek("main", 0xC000).unwrap();
    m.io_write("main_io", 0x5D, 0); // red plane
    let gv = m.w.mem.find("gvram").unwrap();
    m.w.mem.region_mut(gv)[0x4000] = 0xA5;
    assert_eq!(m.peek("main", 0xC000), Some(0xA5));
    assert_eq!(m.io_read("main_io", 0x5C).unwrap() & 7, 2);
    m.io_write("main_io", 0x5F, 0); // back to main RAM
    assert_eq!(m.peek("main", 0xC000), Some(main_c000));
    let _ = ram;
}

fn load(file: &str, rom_dir: &str) -> Option<Machine> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    if !root.join("ROM").join(rom_dir).exists() {
        eprintln!("{} ROMs not found; skipping", rom_dir);
        return None;
    }
    let fs = StdFs::new(root.join("machines"));
    Some(emu_core::build(file, &fs, &emu_modules::registry()).expect("machine builds"))
}

#[test]
fn mz700_boots_to_monitor() {
    let Some(mut m) = load("mz700.toml", "MZ-700") else { return };
    m.run_for(2 * SEC);
    // MZ display codes: A=01h .. Z=1Ah
    let want: Vec<u8> = "MONITOR".bytes().map(|c| c - b'A' + 1).collect();
    let vram: Vec<u8> = (0xD000u32..0xD3E8).map(|a| m.peek("main", a).unwrap()).collect();
    assert!(vram.windows(want.len()).any(|w| w == want.as_slice()), "monitor banner not in VRAM");
    // white on blue
    assert_eq!(m.peek("main", 0xD800), Some(0x71));
}

#[test]
fn pc8001mk2_boots_to_n80_basic() {
    let Some(mut m) = load("pc8001mk2.toml", "PC-8001mk2") else { return };
    m.run_for(3 * SEC);
    let text: String = (0xF300u32..0x10000)
        .map(|a| m.peek("main", a).unwrap())
        .filter(|v| (0x20..0x7F).contains(v)) // 40-column mode interleaves 00h bytes
        .map(|v| v as char)
        .collect();
    assert!(text.contains("NEC N-80 BASIC"), "N80-BASIC banner not found");
}

/// Type ASCII text through host key codes (JIS layout keymaps).
fn type_text(m: &mut Machine, text: &str) {
    use emu_core::key_code;
    for c in text.chars() {
        let (shift, key) = match c {
            'a'..='z' | 'A'..='Z' => (false, format!("Key{}", c.to_ascii_uppercase())),
            '0'..='9' => (false, format!("Digit{}", c)),
            ' ' => (false, "Space".to_string()),
            '\n' => (false, "Enter".to_string()),
            '"' => (true, "Digit2".to_string()),
            '*' => (true, "Quote".to_string()),
            ',' => (false, "Comma".to_string()),
            _ => panic!("no key for {:?}", c),
        };
        let k = key_code(&key).unwrap();
        let sh = key_code("ShiftLeft").unwrap();
        if shift {
            m.key_event(sh, true);
        }
        m.key_event(k, true);
        m.run_for(60 * MS);
        m.key_event(k, false);
        if shift {
            m.key_event(sh, false);
        }
        m.run_for(60 * MS);
    }
}

fn text_vram(m: &Machine) -> String {
    (0xF300u32..0x10000)
        .map(|a| m.peek("main", a).unwrap())
        .filter(|v| (0x20..0x7F).contains(v))
        .map(|v| v as char)
        .collect()
}

#[test]
fn pc8001mk2_tape_round_trip() {
    let Some(mut m) = load("pc8001mk2.toml", "PC-8001mk2") else { return };
    m.run_for(3 * SEC);
    m.media_command("tape", emu_core::MediaCmd::Record).unwrap();
    type_text(&mut m, "10 print 6*7\ncsave \"t\"\n");
    m.run_for(5 * SEC);
    let tape = m.save_media("tape").expect("recorded tape");
    assert!(tape.starts_with(&[0xD3; 10]), "CSAVE header missing: {:02X?}", &tape[..tape.len().min(16)]);

    let Some(mut m) = load("pc8001mk2.toml", "PC-8001mk2") else { return };
    m.insert_media("tape", tape, "t.cmt").unwrap();
    m.run_for(3 * SEC);
    type_text(&mut m, "cload \"t\"\n");
    m.run_for(6 * SEC);
    type_text(&mut m, "run\n");
    m.run_for(SEC);
    let txt = text_vram(&m);
    assert!(txt.contains("Found:t"), "CLOAD did not find the file: {}", txt);
    let after_run = txt.find("Found:t").and_then(|i| txt[i..].find("run").map(|j| &txt[i + j..])).unwrap_or("");
    assert!(after_run.contains(" 42 "), "program did not run after CLOAD: {}", txt);
}

#[test]
fn mz700_loads_mzf_from_tape() {
    let Some(mut m) = load("mz700.toml", "MZ-700") else { return };
    // LD DE,msg / CALL MSG / CALL LETNL / JP $ ; msg: "TAPE LOAD OK" CR
    let mut code = vec![0x11, 0x0C, 0x12, 0xCD, 0x15, 0x00, 0xCD, 0x06, 0x00, 0xC3, 0x09, 0x12];
    code.extend_from_slice(b"TAPE LOAD OK\r");
    let mut mzf = vec![0u8; 128];
    mzf[0] = 1;
    mzf[1..7].copy_from_slice(b"HELLO\r");
    mzf[0x12..0x14].copy_from_slice(&(code.len() as u16).to_le_bytes());
    mzf[0x14..0x16].copy_from_slice(&0x1200u16.to_le_bytes());
    mzf[0x16..0x18].copy_from_slice(&0x1200u16.to_le_bytes());
    mzf.extend_from_slice(&code);
    m.insert_media("tape", mzf, "hello.mzf").unwrap();
    m.run_for(2 * SEC);
    type_text(&mut m, "L\n");
    m.run_for(25 * SEC);
    // MZ display codes: A=01h.., space=00h
    let want: Vec<u8> = "LOAD OK".bytes().map(|c| if c == b' ' { 0 } else { c - b'A' + 1 }).collect();
    let vram: Vec<u8> = (0xD000u32..0xD3E8).map(|a| m.peek("main", a).unwrap()).collect();
    assert!(vram.windows(want.len()).any(|w| w == want.as_slice()), "loaded program did not run");
    // the monitor switched the motor off with M-ON (PC3) after loading
    let tape = m.media_status("tape").unwrap().tape.unwrap();
    assert!(!tape.moving, "the tape still runs after loading");
    assert_eq!(m.signal_value("tape_motor"), Some(0), "PC4 still says the motor runs");
}

fn press(m: &mut Machine, key: &str) {
    let k = emu_core::key_code(key).unwrap();
    m.key_event(k, true);
    m.run_for(60 * MS);
    m.key_event(k, false);
    m.run_for(60 * MS);
}

#[test]
fn pc8801_cursor_left_and_down() {
    let Some(mut m) = machine() else { return };
    m.run_for(3 * SEC);
    type_text(&mut m, "
");
    m.run_for(2 * SEC);
    type_text(&mut m, "abc");
    press(&mut m, "ArrowLeft");
    press(&mut m, "ArrowLeft");
    type_text(&mut m, "x");
    press(&mut m, "ArrowUp");
    press(&mut m, "ArrowDown");
    type_text(&mut m, "q");
    m.run_for(200 * MS);
    let t = screen_text(&m);
    // "abc", left twice, "x" overwrites b; up then down returns to the same column
    // and "q" overwrites c
    assert!(t.contains("Ok") && t.contains(" axq "), "cursor keys misbehaved: {}", t.trim());
}

/// Type through character input as a US-layout host would deliver it: the
/// physical key (with host Shift held where US needs it) plus the character.
fn us_type(m: &mut Machine, text: &str) {
    use emu_core::key_code;
    let sh = key_code("ShiftLeft").unwrap();
    for c in text.chars() {
        let (shift, key) = match c {
            'a'..='z' => (false, format!("Key{}", c.to_ascii_uppercase())),
            '0'..='9' => (false, format!("Digit{}", c)),
            ' ' => (false, "Space".into()),
            '\n' => (false, "Enter".into()),
            '"' => (true, "Quote".into()),
            '@' => (true, "Digit2".into()),
            ':' => (true, "Semicolon".into()),
            '*' => (true, "Digit8".into()),
            '(' => (true, "Digit9".into()),
            ')' => (true, "Digit0".into()),
            '=' => (false, "Equal".into()),
            '+' => (true, "Equal".into()),
            '_' => (true, "Minus".into()),
            '[' => (false, "BracketLeft".into()),
            ']' => (false, "BracketRight".into()),
            '{' => (true, "BracketLeft".into()),
            '}' => (true, "BracketRight".into()),
            '|' => (true, "Backslash".into()),
            '\\' => (false, "Backslash".into()),
            '~' => (true, "Backquote".into()),
            '`' => (false, "Backquote".into()),
            '^' => (true, "Digit6".into()),
            '&' => (true, "Digit7".into()),
            '\'' => (false, "Quote".into()),
            ';' => (false, "Semicolon".into()),
            '<' => (true, "Comma".into()),
            '>' => (true, "Period".into()),
            '?' => (true, "Slash".into()),
            '-' => (false, "Minus".into()),
            _ => panic!("no US key for {:?}", c),
        };
        let k = key_code(&key).unwrap();
        let ch = if c == '\n' { None } else { Some(c) };
        if shift {
            m.char_event(sh, None, true);
        }
        m.char_event(k, ch, true);
        m.run_for(60 * MS);
        m.char_event(k, None, false);
        if shift {
            m.char_event(sh, None, false);
        }
        m.run_for(60 * MS);
    }
}

#[test]
fn pc8801_us_layout_character_input() {
    let Some(mut m) = machine() else { return };
    assert!(m.has_char_input());
    m.run_for(3 * SEC);
    type_text(&mut m, "\n");
    m.run_for(2 * SEC);
    // (the PC-8801 has no ` key)
    let sym = r"@:*()=+_[]{}|\~^&';<>?-";
    us_type(&mut m, &format!("print \"{}\"\n", sym));
    m.run_for(300 * MS);
    let t = screen_text(&m);
    // typed once on the command line, printed once below it
    assert_eq!(t.matches(sym).count(), 2, "US layout symbols wrong: {}", t.trim());
}

#[test]
fn pc8801_joystick_on_opn_ports() {
    use emu_core::host::{PAD_B0, PAD_LEFT, PAD_UP};
    let Some(mut m) = machine() else { return };
    m.run_for(500 * MS);
    assert_eq!(m.joysticks(), 1);
    let read = |m: &mut Machine, reg: u8| {
        m.io_write("main_io", 0x44, reg);
        m.io_read("main_io", 0x45).unwrap()
    };
    assert_eq!(read(&mut m, 0x0E) & 0x0F, 0x0F);
    assert!(m.pad(0, PAD_UP | PAD_LEFT | PAD_B0));
    assert_eq!(read(&mut m, 0x0E), 0xFA, "up+left should read active low on port A");
    assert_eq!(read(&mut m, 0x0F) & 0x03, 0x02, "trigger 1 should read active low");
    m.pad(0, 0);
    assert_eq!(read(&mut m, 0x0E) & 0x0F, 0x0F);
    assert!(!m.pad(1, PAD_UP), "no second joystick port");
}

/// Store one pattern byte the way the PCG manuals do: data, address low, then the
/// control port with the write strobe (bit 4) set and cleared.
fn pcg_store(m: &mut Machine, addr: u16, v: u8, copy: bool) {
    let hi = (addr >> 8) as u8 & 3 | if copy { 0x20 } else { 0 };
    m.io_write("main_io", 0x00, v);
    m.io_write("main_io", 0x01, addr as u8);
    m.io_write("main_io", 0x02, hi | 0x10);
    m.io_write("main_io", 0x02, hi);
}

#[test]
fn pcg_replaces_character_patterns() {
    for (file, dir, n) in [("pc8801fh.toml", "PC-8801FH", 2u32), ("pc8001mk2.toml", "PC-8001mk2", 2)] {
        let Some(mut m) = load(file, dir) else { continue };
        let rom80 = m.peek("cgrom", 0x400).unwrap();
        m.set_switch("pcg_model", 1).unwrap();
        m.reset();
        m.run_for(100 * MS);
        assert_eq!(m.peek("cgfont", 0x400), Some(rom80), "{}: PCG RAM starts as a copy of the ROM", file);
        // code 80h, line 0
        pcg_store(&mut m, 0x000, 0xA5, false);
        assert_eq!(m.peek("cgfont", 0x400), Some(0xA5), "{}: pattern not stored", file);
        assert_eq!(m.peek("cgrom", 0x400), Some(rom80));
        // copy back from ROM
        pcg_store(&mut m, 0x000, 0, true);
        assert_eq!(m.peek("cgfont", 0x400), Some(rom80), "{}: copy from ROM", file);
        // codes 00h-7Fh only on the 256-character models
        m.io_write("main_io", 0x03, 0x13);
        pcg_store(&mut m, 0x041 * 8, 0xFF, false); // 'A', line 0
        assert_ne!(m.peek("cgfont", 0x208), Some(0xFF), "{}: PCG-8100 has no low codes", file);
        m.set_switch("pcg_model", n).unwrap();
        m.io_write("main_io", 0x03, 0x13);
        pcg_store(&mut m, 0x041 * 8, 0xFF, false);
        assert_eq!(m.peek("cgfont", 0x208), Some(0xFF), "{}: 256-character model", file);
        // not fitted: the ROM again
        m.set_switch("pcg_model", 0).unwrap();
        assert_eq!(m.peek("cgfont", 0x208), m.peek("cgrom", 0x208));
    }
}

/// All of the PC-6001's RAM as text (VRAM can be in any 16K page).
fn ram_text(m: &Machine) -> String {
    let r = m.w.mem.find("ram").unwrap();
    m.w.mem.region(r).iter().map(|&v| if (0x20..0x7F).contains(&v) { v as char } else { ' ' }).collect()
}

/// Type through character input only (the PC-6001's sub-CPU takes ASCII).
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

/// PC-6001mkII as without the PC-6031 (no "How Many Files?" at start-up).
fn without_disk_unit(m: &mut Machine) {
    m.set_switch("disk_drives", 0).expect("disk_drives switch");
    m.reset();
}

#[test]
fn pc6001mk2_boots_and_runs_n60m_basic() {
    let Some(mut m) = load("pc6001mk2.toml", "PC-6001mk2") else { return };
    without_disk_unit(&mut m);
    m.run_for(3 * SEC);
    assert!(ram_text(&m).contains("SELECT BASIC MODE"), "boot menu not found");
    char_type(&mut m, "5");
    m.run_for(SEC);
    char_type(&mut m, "\n"); // pages: default
    m.run_for(3 * SEC);
    assert!(ram_text(&m).contains("N60m-BASIC"), "N60m-BASIC banner not found");
    char_type(&mut m, "print 6*7\n");
    m.run_for(SEC);
    assert!(ram_text(&m).contains(" 42 "), "PRINT result missing: {}", ram_text(&m).split_whitespace().collect::<Vec<_>>().join(" "));
}

#[test]
fn pc6001mk2_tape_round_trip() {
    let boot = |m: &mut Machine| {
        m.run_for(3 * SEC);
        char_type(m, "1");
        m.run_for(SEC);
        char_type(m, "\n");
        m.run_for(2 * SEC);
    };
    let Some(mut m) = load("pc6001mk2.toml", "PC-6001mk2") else { return };
    boot(&mut m);
    m.media_command("tape", emu_core::MediaCmd::Record).unwrap();
    char_type(&mut m, "10 print 6*7\ncsave\"ab\"\n");
    m.run_for(5 * SEC);
    let tape = m.save_media("tape").expect("recorded tape");
    assert!(tape.starts_with(&[0xD3; 10]) && &tape[10..12] == b"ab", "CSAVE header missing: {:02X?}", &tape[..tape.len().min(16)]);

    let Some(mut m) = load("pc6001mk2.toml", "PC-6001mk2") else { return };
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
fn mz700_saves_to_tape_and_loads_back() {
    let Some(mut m) = load("mz700.toml", "MZ-700") else { return };
    // copy a header template to the monitor's buffer (10F0h), then WRINF + WRDAT
    let code = [
        0x21, 0x00, 0x13, 0x11, 0xF0, 0x10, 0x01, 0x80, 0x00, 0xED, 0xB0, // LD HL/DE/BC, LDIR
        0xCD, 0x21, 0x00, 0xCD, 0x24, 0x00, 0xC3, 0x11, 0x12, // CALL WRINF, CALL WRDAT, JP $
    ];
    // header: a 16-byte file "SAVED" whose body is a program printing "OK"
    let mut hdr = vec![0u8; 128];
    hdr[0] = 1;
    hdr[1..7].copy_from_slice(b"SAVED\r");
    // body (loaded at 1300h): LD DE,130Bh / CALL MSG / CALL LETNL / JP $ ; "SAVE OK\r"
    let body: Vec<u8> = [0x11, 0x0B, 0x13, 0xCD, 0x15, 0x00, 0xCD, 0x06, 0x00, 0xC3, 0x09]
        .into_iter()
        .chain([0x13])
        .chain(*b"SAVE OK\r")
        .collect();
    hdr[0x12..0x14].copy_from_slice(&(body.len() as u16).to_le_bytes());
    hdr[0x14..0x16].copy_from_slice(&0x1380u16.to_le_bytes()); // data source for WRDAT
    hdr[0x16..0x18].copy_from_slice(&0x1300u16.to_le_bytes());
    m.run_for(2 * SEC);
    let ram = m.w.mem.find("ram").unwrap();
    {
        let r = m.w.mem.region_mut(ram);
        r[0x1200..0x1200 + code.len()].copy_from_slice(&code);
        r[0x1300..0x1380].copy_from_slice(&hdr);
        r[0x1380..0x1380 + body.len()].copy_from_slice(&body);
    }
    m.media_command("tape", emu_core::MediaCmd::Record).unwrap();
    type_text(&mut m, "J1200\n");
    m.run_for(20 * SEC);
    let state = m.debug_state("cmt").unwrap_or_default();
    m.media_command("tape", emu_core::MediaCmd::Stop).unwrap();
    let tape = m.save_media("tape").unwrap_or_else(|| panic!("nothing recorded: {}", state));
    assert_eq!(tape.len(), 128 + body.len(), "recorded MZF has the wrong size");
    assert_eq!(&tape[128..], &body[..], "recorded body differs");

    // load it into a fresh machine with the monitor's L command; the load address
    // comes from the header (1380h): run it from there
    let mut tape = tape;
    tape[0x14..0x16].copy_from_slice(&0x1300u16.to_le_bytes());
    let Some(mut m) = load("mz700.toml", "MZ-700") else { return };
    m.insert_media("tape", tape, "saved.mzf").unwrap();
    m.run_for(2 * SEC);
    type_text(&mut m, "L\n");
    m.run_for(25 * SEC);
    let want: Vec<u8> = "SAVE OK".bytes().map(|c| if c == b' ' { 0 } else { c - b'A' + 1 }).collect();
    let vram: Vec<u8> = (0xD000u32..0xD3E8).map(|a| m.peek("main", a).unwrap()).collect();
    assert!(vram.windows(want.len()).any(|w| w == want.as_slice()), "saved program did not run after loading");
}

/// PLAY pressed straight after recording (no STOP first) plays what was just
/// recorded, which follows the files already on the tape.
#[test]
fn mz700_plays_back_right_after_recording() {
    let Some(mut m) = load("mz700.toml", "MZ-700") else { return };
    let mut first = vec![0u8; 128];
    first[0] = 1;
    first[1..7].copy_from_slice(b"FIRST\r");
    first[0x12] = 4;
    first[0x14..0x16].copy_from_slice(&0x2000u16.to_le_bytes());
    first.extend_from_slice(&[1, 2, 3, 4]);
    m.insert_media("tape", first.clone(), "first.mzt").unwrap();
    m.media_command("tape", emu_core::MediaCmd::Stop).unwrap();
    m.run_for(2 * SEC);
    // the monitor's WRINF + WRDAT write 32 bytes from 1380h as "REC"
    let code = [
        0x21, 0x00, 0x13, 0x11, 0xF0, 0x10, 0x01, 0x80, 0x00, 0xED, 0xB0, // LD HL/DE/BC, LDIR
        0xCD, 0x21, 0x00, 0xCD, 0x24, 0x00, 0xC3, 0x11, 0x12, // CALL WRINF, CALL WRDAT, JP $
    ];
    let mut hdr = vec![0u8; 128];
    hdr[0] = 1;
    hdr[1..5].copy_from_slice(b"REC\r");
    hdr[0x12] = 32;
    hdr[0x14..0x16].copy_from_slice(&0x1380u16.to_le_bytes());
    let body: Vec<u8> = (0..32u8).map(|i| i.wrapping_mul(37) ^ 0x5A).collect();
    let ram = m.w.mem.find("ram").unwrap();
    {
        let r = m.w.mem.region_mut(ram);
        r[0x1200..0x1200 + code.len()].copy_from_slice(&code);
        r[0x1300..0x1380].copy_from_slice(&hdr);
        r[0x1380..0x13A0].copy_from_slice(&body);
    }
    m.media_command("tape", emu_core::MediaCmd::Record).unwrap();
    type_text(&mut m, "J1200\n");
    m.run_for(20 * SEC);
    assert!(m.media_status("tape").unwrap().modified);
    // saved with the deck still recording: stopping it changes nothing more
    m.media_saved("tape");
    assert!(!m.media_status("tape").unwrap().modified);
    m.media_command("tape", emu_core::MediaCmd::Play).unwrap();
    assert!(!m.media_status("tape").unwrap().modified);
    let tape = m.save_media("tape").unwrap();
    assert_eq!(&tape[..first.len()], &first[..], "the file already on the tape is kept");
    assert_eq!(&tape[tape.len() - 32..], &body[..], "the recording follows it");
    // the monitor's L reads the next file on the tape: the one just recorded
    m.reset();
    m.w.mem.region_mut(ram)[0x1380..0x13A0].fill(0);
    m.run_for(2 * SEC);
    type_text(&mut m, "L\n");
    m.run_for(25 * SEC);
    let got = m.w.mem.region_mut(ram)[0x1380..0x13A0].to_vec();
    assert_eq!(got, body, "the recording did not play back: {}", m.debug_state("cmt").unwrap_or_default());
}

#[test]
fn pc6001mk2_talk_speaks_and_returns() {
    let Some(mut m) = load("pc6001mk2.toml", "PC-6001mk2") else { return };
    without_disk_unit(&mut m);
    m.set_audio_rate(48000.0);
    m.run_for(3 * SEC);
    char_type(&mut m, "5");
    m.run_for(SEC);
    char_type(&mut m, "\n");
    m.run_for(3 * SEC);
    let _ = m.take_audio();
    char_type(&mut m, "talk\"m2 aiueo.\"\n");
    // collect the sound in small steps, as a frontend does
    let mut peak = 0.0f32;
    for _ in 0..500 {
        m.run_for(10 * MS);
        peak = m.take_audio().iter().fold(peak, |a, v| a.max(v.abs()));
    }
    assert!(peak > 0.05, "TALK made no sound (peak {})", peak);
    char_type(&mut m, "print 6*7\n");
    m.run_for(SEC);
    assert!(ram_text(&m).contains(" 42 "), "BASIC did not come back after TALK");
}

/// Serves a generated recording of built-in voice 0 (f40.wav) next to the real ROMs.
struct PhraseFs(StdFs);

impl emu_core::FileSystem for PhraseFs {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        if !path.ends_with("f40.wav") {
            return self.0.read(path);
        }
        // 0.5 s of a 440 Hz tone, 16-bit mono 22050 Hz
        let rate = 22050u32;
        let data: Vec<u8> = (0..rate / 2)
            .flat_map(|i| (((i as f64 * 440.0 * std::f64::consts::TAU / rate as f64).sin() * 16000.0) as i16).to_le_bytes())
            .collect();
        let mut w = b"RIFF".to_vec();
        w.extend((36 + data.len() as u32).to_le_bytes());
        w.extend(b"WAVEfmt ");
        w.extend(16u32.to_le_bytes());
        w.extend(1u16.to_le_bytes());
        w.extend(1u16.to_le_bytes());
        w.extend(rate.to_le_bytes());
        w.extend((rate * 2).to_le_bytes());
        w.extend(2u16.to_le_bytes());
        w.extend(16u16.to_le_bytes());
        w.extend(b"data");
        w.extend((data.len() as u32).to_le_bytes());
        w.extend(data);
        Ok(w)
    }
}

#[test]
fn pc6001mk2_talk_plays_builtin_voice_recording() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    if !root.join("ROM/PC-6001mk2").exists() {
        return;
    }
    let fs = PhraseFs(StdFs::new(root.join("machines")));
    let mut m = emu_core::build("pc6001mk2.toml", &fs, &emu_modules::registry()).expect("machine builds");
    without_disk_unit(&mut m);
    m.set_audio_rate(48000.0);
    m.run_for(3 * SEC);
    char_type(&mut m, "5");
    m.run_for(SEC);
    char_type(&mut m, "\n");
    m.run_for(3 * SEC);
    let _ = m.take_audio();
    // "f" + speed digit, then a digit 0-4 selects a built-in voice
    char_type(&mut m, "talk\"f20.\"\n");
    let mut peak = 0.0f32;
    for _ in 0..300 {
        m.run_for(10 * MS);
        peak = m.take_audio().iter().fold(peak, |a, v| a.max(v.abs()));
    }
    assert!(peak > 0.2, "built-in voice recording not played (peak {})", peak);
    char_type(&mut m, "print 6*7\n");
    m.run_for(SEC);
    assert!(ram_text(&m).contains(" 42 "), "BASIC did not come back after TALK \"0\"");
}

#[test]
fn pc6001mk2_space_typed_as_character_is_a_game_key() {
    let Some(mut m) = load("pc6001mk2.toml", "PC-6001mk2") else { return };
    without_disk_unit(&mut m);
    m.run_for(3 * SEC);
    char_type(&mut m, "5");
    m.run_for(SEC);
    char_type(&mut m, "\n");
    m.run_for(3 * SEC);
    char_type(&mut m, "10 if strig(0) then print \"PRE\"+\"SSED\":end\n20 goto 10\nrun\n");
    m.run_for(SEC);
    assert!(!ram_text(&m).contains("PRESSED"), "STRIG(0) true without a key");
    // a frontend with character input sends Space as the character ' '
    let space = emu_core::key_code("Space").unwrap();
    m.char_event(space, Some(' '), true);
    m.run_for(500 * MS);
    m.char_event(space, None, false);
    m.run_for(500 * MS);
    assert!(ram_text(&m).contains("PRESSED"), "STRIG(0) did not see Space typed as a character");
}

#[test]
fn pc8001_boots_to_n_basic_with_ram_at_6000() {
    let Some(mut m) = load("pc8001.toml", "PC-8001") else { return };
    m.run_for(3 * SEC);
    let screen = |m: &Machine| -> String {
        (0xF300u32..0x10000).map(|a| m.peek("main", a).unwrap()).filter(|v| (0x20..0x7F).contains(v)).map(|v| v as char).collect()
    };
    assert!(screen(&m).contains("NEC PC-8001 BASIC"), "N-BASIC banner not found");
    // 6000h-7FFFh is RAM in this definition (the expansion-ROM socket on the real machine)
    type_text(&mut m, "poke 24576,165\n");
    m.run_for(SEC);
    assert_eq!(m.peek("main", 0x6000), Some(0xA5), "6000h is not RAM");
}

#[test]
fn pc6001mk2_disk_basic_saves_and_loads() {
    let Some(mut m) = load("pc6001mk2.toml", "PC-6001mk2") else { return };
    // a new blank disk comes formatted for disk BASIC
    m.media_command("fdd0", emu_core::MediaCmd::NewBlank).expect("blank disk");
    m.run_for(3 * SEC);
    char_type(&mut m, "5");
    m.run_for(SEC);
    char_type(&mut m, "\n"); // How Many Files?
    m.run_for(SEC);
    char_type(&mut m, "\n"); // How Many Pages?
    m.run_for(3 * SEC);
    char_type(&mut m, "10 print \"DISK\"+\"OK\"\nsave\"t1\"\n");
    m.run_for(3 * SEC);
    assert!(m.media_status("fdd0").is_some_and(|s| s.modified), "nothing written to the disk");
    char_type(&mut m, "new\nload\"t1\"\n");
    m.run_for(3 * SEC);
    char_type(&mut m, "run\n");
    m.run_for(SEC);
    assert!(ram_text(&m).contains("DISKOK"), "program did not come back from the disk");
    // the image written out reads back the same
    let saved = m.save_media("fdd0").expect("disk image");
    m.eject_media("fdd0");
    m.insert_media("fdd0", saved, "t.d88").unwrap();
    m.reset();
    m.run_for(3 * SEC);
    char_type(&mut m, "5");
    m.run_for(SEC);
    char_type(&mut m, "\n");
    m.run_for(SEC);
    char_type(&mut m, "\n");
    m.run_for(3 * SEC);
    char_type(&mut m, "load\"t1\"\nrun\n");
    m.run_for(3 * SEC);
    assert!(ram_text(&m).matches("DISKOK").count() >= 1, "saved image lost the program");
}

#[test]
fn pc6001mk2_cartridge_starts_from_ab_header() {
    let Some(mut m) = load("pc6001mk2.toml", "PC-6001mk2") else { return };
    without_disk_unit(&mut m);
    // "AB", start address 4004h: write 5Ah to 0C000h and stop there
    let rom = vec![b'A', b'B', 0x04, 0x40, 0x3E, 0x5A, 0x32, 0x00, 0xC0, 0x18, 0xFE];
    m.insert_media("cart", rom, "test.rom").unwrap();
    m.reset();
    m.run_for(2 * SEC);
    assert_eq!(m.peek("main", 0xC000), Some(0x5A), "cartridge did not start");
    // ejected: the slot reads FFh again and BASIC starts normally
    m.eject_media("cart");
    m.reset();
    m.run_for(3 * SEC);
    assert!(ram_text(&m).contains("SELECT BASIC MODE"), "boot menu not found after eject");
}

#[test]
fn pc6001mk2_soldier_cartridge_switches_banks_and_has_ram() {
    let Some(mut m) = load("pc6001mk2.toml", "PC-6001mk2") else { return };
    without_disk_unit(&mut m);
    // 32KB image -> the original soldier cartridge (8KB ROM banks at 4000h from
    // port 7Fh, RAM at 6000h). Banks 0 and 1 carry the same code, so it keeps
    // running after the switch; only their first byte differs.
    let code = [
        0x3E, 0x01, 0xD3, 0x7F, // ld a,1 / out (7Fh),a
        0x3A, 0x00, 0x40, 0x32, 0x00, 0xC0, // ld a,(4000h) / ld (0C000h),a
        0x3E, 0x77, 0x32, 0x00, 0x60, // ld a,77h / ld (6000h),a
        0x3A, 0x00, 0x60, 0x32, 0x01, 0xC0, // ld a,(6000h) / ld (0C001h),a
        0x18, 0xFE, // jr $
    ];
    let mut rom = vec![0xFFu8; 0x8000];
    for bank in 0..2 {
        let b = &mut rom[bank * 0x2000..];
        b[..4].copy_from_slice(&[b'A', b'B', 0x04, 0x40]);
        b[4..4 + code.len()].copy_from_slice(&code);
    }
    rom[0x2000] = 0x5A;
    m.insert_media("cart", rom, "sol.rom").unwrap();
    m.reset();
    m.run_for(2 * SEC);
    assert_eq!(m.peek("main", 0xC000), Some(0x5A), "port 7Fh did not switch the ROM bank");
    assert_eq!(m.peek("main", 0xC001), Some(0x77), "cartridge RAM at 6000h did not keep the value");
}

/// A bare Z80 machine for timing tests: the loop at 0000h counts in BC and stores
/// it at 8000h (per pass: 5 opcode fetches, 11 memory accesses, one OUT, 49 T-states).
fn wait_machine(extra: &str) -> Machine {
    let prog: Vec<u8> = vec![
        0x01, 0x00, 0x00, // ld bc,0
        0x03, // loop: inc bc
        0xED, 0x43, 0x00, 0x80, // ld (8000h),bc
        0xD3, 0x10, // out (10h),a
        0x18, 0xF7, // jr loop
    ];
    let toml = format!(
        r#"
[machine]
name = "waits"
[clock.cpu]
hz = 4000000
[[region]]
name = "rom"
size = 0x100
files = [{{ file = "prog.bin", offset = 0 }}]
[[region]]
name = "ram"
size = 0x100
[[space]]
name = "main"
{space}
[[iospace]]
name = "io"
{io}
[[switch]]
name = "w"
label = "w"
default = 0
choices = [{{ label = "0", value = 0 }}, {{ label = "1", value = 1 }}, {{ label = "2", value = 2 }}]
[[map]]
space = "main"
range = [0x0000, 0x00FF]
read = "rom"
{rule}
[[map]]
space = "main"
range = [0x8000, 0x80FF]
rw = "ram"
{hold}
{rule}
[[device]]
name = "cpu"
type = "z80"
clock = "cpu"
space = "main"
iospace = "io"
{cpu}
[[device]]
name = "timing"
type = "video_timing"
hblank = 0.25
inputs = {{ line_hz = 15625, lines = 312, vblank_lines = 112 }}
outputs = {{ vblank = "vblank", hblank = "hblank" }}
[[device]]
name = "vw"
type = "blank_wait"
clock = "cpu"
cpu = "cpu"
inputs = {{ hblank = "hblank", line_hz = 15625 }}
"#,
        hold = if extra == "blank" { "hold = \"vw\"" } else { "" },
        space = if extra == "space" { "wait = \"w\"" } else { "" },
        io = if extra == "io" { "wait = \"w\"" } else { "" },
        rule = if extra == "rule" { "wait = \"w\"" } else { "" },
        cpu = if extra == "m1" { "inputs = { m1_wait = \"w\" }" } else { "" },
    );
    let mut fs = emu_core::MemFs::default();
    fs.files.insert("waits.toml".into(), toml.into_bytes());
    fs.files.insert("prog.bin".into(), prog);
    emu_core::build("waits.toml", &fs, &emu_modules::registry()).expect("timing machine builds")
}

fn loop_passes(m: &mut Machine) -> u32 {
    m.run_for(10 * MS);
    m.peek("main", 0x8000).unwrap() as u32 | (m.peek("main", 0x8001).unwrap() as u32) << 8
}

#[test]
fn wait_states_slow_the_cpu_as_declared() {
    // 10ms at 4MHz = 40000 T-states; 49 T-states per pass without waits
    for (kind, per_pass) in [("rule", 11), ("space", 11), ("m1", 5), ("io", 1)] {
        let mut m = wait_machine(kind);
        let base = loop_passes(&mut m);
        assert!((800..=830).contains(&base), "{}: {} passes without waits", kind, base);
        // the wait follows its expression (here a switch) while running
        m.set_switch("w", 2).unwrap();
        let before = loop_passes(&mut m);
        let slow = loop_passes(&mut m) - before;
        let expect = 40000 / (49 + 2 * per_pass);
        assert!(slow.abs_diff(expect) <= expect / 50, "{}: {} passes with 2 waits, expected about {}", kind, slow, expect);
    }
}

#[test]
fn blank_wait_holds_the_cpu_until_horizontal_blanking() {
    // every pass writes to "VRAM" that may only be touched in the blanking: at most
    // a couple of passes fit in each blanking (64us line, 16us blanking = 64 clocks)
    let mut m = wait_machine("blank");
    let passes = loop_passes(&mut m);
    let lines = 15625 / 100; // lines in 10ms
    assert!(passes >= lines / 2 && passes <= lines * 2, "{} passes for {} lines", passes, lines);
}

/// MZ display codes of upper-case text (A=01h.., 0=20h.., space=00h).
fn mz_codes(s: &str) -> Vec<u8> {
    s.bytes()
        .map(|c| match c {
            b'A'..=b'Z' => c - b'A' + 1,
            b'0'..=b'9' => c - b'0' + 0x20,
            _ => 0,
        })
        .collect()
}

fn mz_screen_has(m: &Machine, s: &str) -> bool {
    let want = mz_codes(s);
    // the region itself: the program may have banked VRAM out
    let vram = &m.w.mem.region(m.w.mem.find("vram").unwrap())[..1000];
    vram.windows(want.len()).any(|w| w == want.as_slice())
}

/// Press a key at the MZ-1500 boot menu, which debounces each row it scans for
/// over 20ms (about 70ms for its three rows).
fn mz_menu_key(m: &mut Machine, key: &str) {
    let k = emu_core::key_code(key).unwrap();
    m.key_event(k, true);
    m.run_for(300 * MS);
    m.key_event(k, false);
    m.run_for(100 * MS);
}

/// One tape-style file (128-byte header + data) that prints `msg` and stops.
fn mz_hello(name: &str, msg: &str) -> Vec<u8> {
    // LD DE,msg / CALL MSG / CALL LETNL / JP $ ; msg ... CR
    let mut code = vec![0x11, 0x0C, 0x12, 0xCD, 0x15, 0x00, 0xCD, 0x06, 0x00, 0xC3, 0x09, 0x12];
    code.extend_from_slice(msg.as_bytes());
    code.push(0x0D);
    let mut f = vec![0u8; 128];
    f[0] = 1;
    f[1..1 + name.len()].copy_from_slice(name.as_bytes());
    f[1 + name.len()] = 0x0D;
    f[0x12..0x14].copy_from_slice(&(code.len() as u16).to_le_bytes());
    f[0x14..0x16].copy_from_slice(&0x1200u16.to_le_bytes());
    f[0x16..0x18].copy_from_slice(&0x1200u16.to_le_bytes());
    f.extend_from_slice(&code);
    f
}

#[test]
fn mz1500_boots_to_the_menu() {
    let Some(mut m) = load("mz1500.toml", "MZ-1500") else { return };
    m.run_for(4 * SEC);
    // "Make ready QD" (no disk), then the boot menu
    assert!(mz_screen_has(&m, "QD"), "no Quick Disk message");
    // M: the monitor
    mz_menu_key(&mut m, "KeyM");
    m.run_for(SEC);
    assert!(mz_screen_has(&m, "MONITOR 9Z"), "monitor banner not in VRAM");
}

#[test]
fn mz1500_boots_from_quick_disk() {
    let Some(mut m) = load("mz1500.toml", "MZ-1500") else { return };
    m.insert_media("qd", mz_hello("HELLO", "QD LOAD OK"), "hello.mzt").unwrap();
    m.run_for(4 * SEC);
    assert!(mz_screen_has(&m, "QD LOAD OK"), "program from the Quick Disk did not run");
}

#[test]
fn mz1500_saves_to_quick_disk_and_loads_back() {
    let Some(mut m) = load("mz1500.toml", "MZ-1500") else { return };
    // start the monitor, then insert a disk with one file and save a second one
    // after it (QS)
    m.run_for(4 * SEC);
    mz_menu_key(&mut m, "KeyM");
    m.run_for(SEC);
    m.insert_media("qd", mz_hello("FIRST", "ONE"), "disk.mzt").unwrap();
    // put a program at 3000h: the hello program moved there
    let mut prog = mz_hello("X", "SAVED OK")[128..].to_vec();
    prog[2] = 0x30; // LD DE,300Ch
    prog[11] = 0x30; // JP 3009h
    let ram = m.w.mem.find("ram").unwrap();
    m.w.mem.region_mut(ram)[0x3000..0x3000 + prog.len()].copy_from_slice(&prog);
    type_text(&mut m, "QS\n");
    m.run_for(SEC);
    type_text(&mut m, "SECOND\n3000\n3020\n3000\n");
    m.run_for(10 * SEC);
    let st = m.media_status("qd").unwrap();
    assert!(st.modified, "nothing written to the Quick Disk: {}", m.debug_state("qd").unwrap());
    let disk = m.save_media("qd").unwrap();
    // the image now holds both files, the new one as written
    let first = mz_hello("FIRST", "ONE");
    assert_eq!(&disk[..first.len()], &first[..]);
    let second = &disk[first.len()..];
    assert_eq!(&second[1..8], b"SECOND\r");
    assert_eq!(u16::from_le_bytes([second[0x12], second[0x13]]), 0x21);
    assert_eq!(u16::from_le_bytes([second[0x14], second[0x15]]), 0x3000);
    assert_eq!(&second[128..128 + prog.len()], &prog[..]);

    // boot a fresh machine from it and load the second file
    let Some(mut m) = load("mz1500.toml", "MZ-1500") else { return };
    m.insert_media("qd", disk, "disk.mzt").unwrap();
    m.run_for(4 * SEC);
    assert!(mz_screen_has(&m, "ONE"), "first file did not boot");
}

#[test]
fn mz1500_pio_interrupts_in_mode_2() {
    let Some(mut m) = load("mz1500.toml", "MZ-1500") else { return };
    // 8253: counter 1 divides the line rate (15.7kHz) by 157, counter 2 halves that:
    // OUT2 rises 50 times a second. PIO port A (bit control) interrupts on OUT2
    // (PA5) going high; the handler counts at 1400h.
    #[rustfmt::skip]
    let code: Vec<u8> = vec![
        0xF3,                               // DI
        0x3E, 0x13, 0xED, 0x47, 0xED, 0x5E, // LD A,13h / LD I,A / IM 2
        0x21, 0x80, 0x12, 0x22, 0x00, 0x13, // LD HL,1280h / LD (1300h),HL
        0x21, 0x00, 0x00, 0x22, 0x00, 0x14, // LD HL,0 / LD (1400h),HL
        0x21, 0x03, 0xE0, 0x36, 0x04,       // LD HL,E003h / LD (HL),04h: 8255 PC2 = 0 (no direct INT)
        0x3E, 0x00, 0xD3, 0xFC,             // PIO A: vector 00h
        0x3E, 0xCF, 0xD3, 0xFC,             //        mode 3
        0x3E, 0xFF, 0xD3, 0xFC,             //        all inputs
        0x3E, 0xB7, 0xD3, 0xFC,             //        interrupt on, OR, active high, mask follows
        0x3E, 0xDF, 0xD3, 0xFC,             //        watch PA5 only
        0x21, 0x07, 0xE0, 0x36, 0x74,       // 8253 counter 1: mode 2
        0x21, 0x05, 0xE0, 0x36, 0x9D, 0x36, 0x00, //  count 157
        0x21, 0x07, 0xE0, 0x36, 0xB6,       // counter 2: mode 3
        0x21, 0x06, 0xE0, 0x36, 0x02, 0x36, 0x00, //  count 2
        0xFB,                               // EI
        0x18, 0xFE,                         // JR $
    ];
    #[rustfmt::skip]
    let handler: Vec<u8> = vec![
        0xE5, 0x2A, 0x00, 0x14, 0x23, 0x22, 0x00, 0x14, 0xE1, // PUSH HL / count / POP HL
        0xFB, 0xED, 0x4D,                   // EI / RETI
    ];
    let mut body = code.clone();
    body.resize(0x80, 0);
    body.extend_from_slice(&handler);
    let mut f = vec![0u8; 128];
    f[0] = 1;
    f[1..5].copy_from_slice(b"INT\r");
    f[0x12..0x14].copy_from_slice(&(body.len() as u16).to_le_bytes());
    f[0x14..0x16].copy_from_slice(&0x1200u16.to_le_bytes());
    f[0x16..0x18].copy_from_slice(&0x1200u16.to_le_bytes());
    f.extend_from_slice(&body);
    m.insert_media("qd", f, "int.mzt").unwrap();
    m.run_for(4 * SEC);
    let ram = m.w.mem.find("ram").unwrap();
    let count = |m: &Machine| u16::from_le_bytes([m.w.mem.region(ram)[0x1400], m.w.mem.region(ram)[0x1401]]);
    let c0 = count(&m);
    assert!(c0 > 0, "no PIO interrupt: {}", m.debug_state("pio").unwrap());
    m.run_for(SEC);
    let n = count(&m) - c0;
    assert!((45..=55).contains(&n), "{} interrupts in a second", n);
}

/// A D88 image as the MZ-1500 sees it through the MZ-1E05: 40 cylinders, two sides,
/// 16 x 256-byte sectors, every byte stored complemented (MB8876). `records` are the
/// logical 256-byte records in the monitor's order (logical track = cylinder * 2 +
/// side; the head line is the complement of the side, as in EmuZ-1500).
fn mz_d88(records: &[(usize, Vec<u8>)]) -> Vec<u8> {
    let mut img = vec![0u8; 0x2B0];
    let mut offsets = vec![];
    for idx in 0..80usize {
        offsets.push(img.len() as u32);
        let (cyl, head) = (idx / 2, idx % 2);
        let logical_track = cyl * 2 + (1 - head);
        for r in 1..=16u8 {
            let rec = logical_track * 16 + r as usize - 1;
            let mut data = vec![0u8; 256];
            if let Some((_, d)) = records.iter().find(|(n, _)| *n == rec) {
                data[..d.len()].copy_from_slice(d);
            }
            img.extend_from_slice(&[cyl as u8, (1 - head) as u8, r, 1]);
            img.extend_from_slice(&16u16.to_le_bytes());
            img.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]);
            img.extend_from_slice(&256u16.to_le_bytes());
            img.extend(data.iter().map(|b| !b));
        }
    }
    let size = img.len() as u32;
    img[0x1C..0x20].copy_from_slice(&size.to_le_bytes());
    for (i, o) in offsets.iter().enumerate() {
        img[0x20 + i * 4..0x24 + i * 4].copy_from_slice(&o.to_le_bytes());
    }
    img
}

#[test]
fn mz1500_boots_from_floppy() {
    let Some(mut m) = load("mz1500.toml", "MZ-1500") else { return };
    m.set_switch("fdd_unit", 1).unwrap();
    // the boot record (IPLPRO) names a program of two records from record 16 on
    let prog = mz_hello("X", "FD LOAD OK")[128..].to_vec();
    let mut big = prog.clone();
    big.resize(300, 0x55); // spans two records
    let mut ipl = vec![0u8; 0x20];
    ipl[0] = 3;
    ipl[1..7].copy_from_slice(b"IPLPRO");
    ipl[7..13].copy_from_slice(b"HELLO\r");
    ipl[0x14..0x16].copy_from_slice(&(big.len() as u16).to_le_bytes());
    ipl[0x16..0x18].copy_from_slice(&0x1200u16.to_le_bytes());
    ipl[0x18..0x1A].copy_from_slice(&0x1200u16.to_le_bytes());
    ipl[0x1E..0x20].copy_from_slice(&16u16.to_le_bytes());
    let disk = mz_d88(&[(0, ipl), (16, big[..256].to_vec()), (17, big[256..].to_vec())]);
    m.insert_media("fd0", disk, "boot.d88").unwrap();
    m.reset();
    m.run_for(6 * SEC);
    assert!(mz_screen_has(&m, "FD LOAD OK"), "program from the floppy did not run: {}", m.debug_state("fdd.fdc").unwrap());
    let ram = m.w.mem.find("ram").unwrap();
    assert_eq!(m.w.mem.region(ram)[0x1200 + 299], 0x55, "second record not loaded");
}

#[test]
fn mz1500_without_the_floppy_unit_boots_quick_disk() {
    let Some(mut m) = load("mz1500.toml", "MZ-1500") else { return };
    // the unit's ports read FFh: the monitor finds no floppy and goes on to the QD
    assert_eq!(m.io_read("io", 0xD9), Some(0xFF));
    m.insert_media("qd", mz_hello("HELLO", "QD LOAD OK"), "hello.mzt").unwrap();
    m.run_for(4 * SEC);
    assert!(mz_screen_has(&m, "QD LOAD OK"));
}

#[test]
fn mz1500_writes_a_floppy_sector() {
    let Some(mut m) = load("mz1500.toml", "MZ-1500") else { return };
    m.set_switch("fdd_unit", 1).unwrap();
    // booted from the floppy: motor on, seek to cylinder 1, write sector 3 of head 1
    // with 0, 1, 2 .. FFh, driving the FDC as the monitor does (complemented bus)
    #[rustfmt::skip]
    let prog: Vec<u8> = vec![
        0x3E, 0x84, 0xD3, 0xDC,             // motor on, drive 0 (the monitor stopped it)
        0xDB, 0xD8, 0x07, 0x30, 0xFB,       // wait for ready
        0x3E, 0xFE, 0xD3, 0xDB,             // data = 1
        0x3E, 0xE4, 0xD3, 0xD8,             // seek (1Bh)
        0xDB, 0xD8, 0x0F, 0x30, 0xFB,       // wait while busy
        0x3E, 0xFF, 0xD3, 0xDD,             // head line 1
        0x3E, 0xFE, 0xD3, 0xD9,             // track register 1
        0x3E, 0xFC, 0xD3, 0xDA,             // sector 3
        0x3E, 0x5B, 0xD3, 0xD8,             // write sector (A4h)
        0x06, 0x00,                         // B = 0
        0xDB, 0xD8, 0x0F, 0x38, 0x0A,       // loop: not busy -> done
        0x0F, 0x38, 0xF8,                   //       no DRQ -> loop
        0x78, 0x2F, 0xD3, 0xDB, 0x04,       //       data = B, B++
        0x18, 0xF1,                         //       -> loop
        0x18, 0xFE,                         // done
    ];
    let mut ipl = vec![0u8; 0x20];
    ipl[0] = 3;
    ipl[1..7].copy_from_slice(b"IPLPRO");
    ipl[7..9].copy_from_slice(b"W\r");
    ipl[0x14..0x16].copy_from_slice(&(prog.len() as u16).to_le_bytes());
    ipl[0x16..0x18].copy_from_slice(&0x1200u16.to_le_bytes());
    ipl[0x18..0x1A].copy_from_slice(&0x1200u16.to_le_bytes());
    ipl[0x1E..0x20].copy_from_slice(&16u16.to_le_bytes());
    m.insert_media("fd0", mz_d88(&[(0, ipl), (16, prog)]), "w.d88").unwrap();
    m.reset();
    m.run_for(6 * SEC);
    assert!(m.media_status("fd0").unwrap().modified, "nothing written: {}", m.debug_state("fdd.fdc").unwrap());
    let img = m.save_media("fd0").unwrap();
    // track 3 (cylinder 1, head 1), sector R=3
    let off = u32::from_le_bytes(img[0x20 + 3 * 4..0x24 + 3 * 4].try_into().unwrap()) as usize + 2 * (16 + 256);
    assert_eq!(&img[off..off + 4], &[1, 0, 3, 1], "sector header");
    let data = &img[off + 16..off + 16 + 256];
    assert!(data.iter().enumerate().all(|(i, &b)| b == i as u8), "sector data {:02X?}", &data[..8]);
}

#[test]
fn pc8801_sound_board2_switch() {
    let Some(mut m) = machine() else { return };
    m.run_for(100 * MS);
    m.io_write("main_io", 0xA8, 0xFF);
    assert_eq!(m.io_read("main_io", 0xA9), Some(0xFF), "no board by default");
    assert_eq!(m.io_read("main_io", 0xAA), Some(0xFF), "nor does anything answer its mask port");
    m.set_switch("sound_board2", 1).unwrap();
    m.io_write("main_io", 0xA8, 0xFF);
    assert_eq!(m.io_read("main_io", 0xA9), Some(0x01), "YM2608 ID at A9h");

    // The chip's second pair of registers is not next to the first: the board's own
    // interrupt mask sits at AAh between them and ABh is nothing.
    assert_ne!(m.io_read("main_io", 0xAC), Some(0xFF), "ADPCM / FM 4-6 are at ACh");
    assert_eq!(m.io_read("main_io", 0xAB), Some(0xFF), "ABh is not the chip's");
    m.io_write("main_io", 0xAA, 0x00);
    assert_eq!(m.io_read("main_io", 0xAA), Some(0x7F), "the mask reads back as bit 7");
    m.io_write("main_io", 0xAA, 0x80);
    assert_eq!(m.io_read("main_io", 0xAA), Some(0xFF));

    // its timer interrupt reaches the sound interrupt (level 4), once let through
    m.io_write("main_io", 0xA8, 0x26);
    m.io_write("main_io", 0xA9, 0xF0);
    m.io_write("main_io", 0xA8, 0x27);
    m.io_write("main_io", 0xA9, 0x2A);
    m.run_for(10 * MS);
    assert_eq!(m.signal_value("sb2_irq"), Some(0), "AAh bit 7 holds the interrupt back");
    m.io_write("main_io", 0xAA, 0x00);
    assert_eq!(m.signal_value("sb2_irq"), Some(1));
}

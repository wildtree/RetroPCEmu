//! End-to-end tests of the MSX2 definition. They need the ROM set in ROM/MSX2 and
//! are skipped (with a note) when it is missing.

use emu_modules::emu_core::{self, key_code, FileSystem, Machine, MediaCmd, StdFs, MS, SEC};
use std::path::PathBuf;

/// The source tree's files, with the built-in ROMs (machines/roms) as the
/// frontends find them.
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
    if !root.join("ROM/MSX2/BIOS2.rom").exists() {
        eprintln!("MSX2 ROMs not found; skipping");
        return None;
    }
    let fs = Fs(StdFs::new(root.join("machines")));
    Some(emu_core::build("msx2.toml", &fs, &emu_modules::registry()).expect("machine builds"))
}

fn query(m: &Machine, dev: &str, key: &str) -> Option<i64> {
    let id = m.device_id(dev)?;
    m.devs[id as usize].borrow().query(key)
}

/// The text screen (SCREEN 0 / 1) as lines.
fn screen(m: &Machine) -> String {
    let mode = query(m, "vdp", "mode").unwrap();
    let r2 = query(m, "vdp", "r2").unwrap();
    // Mode::T1 = 3, Mode::T2 = 4, else 32 columns
    let (cols, base) = match mode {
        3 => (40, (r2 & 0x7F) << 10),
        4 => (80, (r2 & 0x7C) << 10),
        _ => (32, (r2 & 0x7F) << 10),
    };
    let mut s = String::new();
    for row in 0..24 {
        for c in 0..cols {
            let v = query(m, "vdp", &format!("vram:{:X}", base + row * cols + c)).unwrap() as u8;
            s.push(if (0x20..0x7F).contains(&v) { v as char } else { ' ' });
        }
        s.push('\n');
    }
    s
}

fn key(m: &mut Machine, name: &str, shift: bool) {
    let k = key_code(name).unwrap();
    let sh = key_code("ShiftLeft").unwrap();
    if shift {
        m.key_event(sh, true);
    }
    m.key_event(k, true);
    m.run_for(50 * MS);
    m.key_event(k, false);
    if shift {
        m.key_event(sh, false);
    }
    m.run_for(50 * MS);
}

/// Type ASCII text on the JIS layout.
fn type_text(m: &mut Machine, text: &str) {
    for c in text.chars() {
        let (name, shift) = match c {
            'A'..='Z' => (format!("Key{}", c), false),
            'a'..='z' => (format!("Key{}", c.to_ascii_uppercase()), false),
            '0'..='9' => (format!("Digit{}", c), false),
            ' ' => ("Space".into(), false),
            '\n' => ("Enter".into(), false),
            '"' => ("Digit2".into(), true),
            '(' => ("Digit8".into(), true),
            ')' => ("Digit9".into(), true),
            '=' => ("Minus".into(), true),
            '-' => ("Minus".into(), false),
            '+' => ("Semicolon".into(), true),
            '*' => ("Quote".into(), true),
            ':' => ("Quote".into(), false),
            ';' => ("Semicolon".into(), false),
            ',' => ("Comma".into(), false),
            '.' => ("Period".into(), false),
            '/' => ("Slash".into(), false),
            '&' => ("Digit6".into(), true),
            '$' => ("Digit4".into(), true),
            _ => panic!("no key for {:?}", c),
        };
        key(m, &name, shift);
    }
}

fn booted() -> Option<Machine> {
    let mut m = machine()?;
    m.run_for(12 * SEC);
    Some(m)
}

/// The CAPS and かな lamps, lit by the ports of the PPI and the PSG.
#[test]
fn msx2_keyboard_lamps() {
    let Some(mut m) = booted() else { return };
    assert_eq!(m.keyboard_lamps(), 0);
    for (name, lamp) in [("CapsLock", 1), ("KanaMode", 2)] {
        for lit in [lamp, 0] {
            key(&mut m, name, false);
            m.run_for(200 * MS);
            assert_eq!(m.keyboard_lamps(), lit, "{}", name);
        }
    }
}

#[test]
fn msx2_boots_to_disk_basic() {
    let Some(m) = booted() else { return };
    let s = screen(&m);
    assert!(s.contains("MSX BASIC version 2.0"), "{}", s);
    assert!(s.contains("Disk BASIC version 1.0"), "{}", s);
}

#[test]
fn msx2_runs_typed_basic() {
    let Some(mut m) = booted() else { return };
    type_text(&mut m, "PRINT 12*3+4\n");
    m.run_for(500 * MS);
    let s = screen(&m);
    assert!(s.contains(" 40 "), "{}", s);
}

/// Sound level while `f` runs for `t`.
fn peak_during(m: &mut Machine, t: u64) -> f32 {
    let _ = m.take_audio();
    let mut peak = 0.0f32;
    for _ in 0..t / (10 * MS) {
        m.run_for(10 * MS);
        peak = m.take_audio().iter().fold(peak, |a, v| a.max(v.abs()));
    }
    peak
}

fn asm(src: &str) -> Vec<u8> {
    let a = emu_asm::assemble(src).expect("test ROM assembles");
    a.bytes
}

/// INIT code that prints the zero-terminated string at `msg` with CHPUT and stays.
const PRINT_AND_STAY: &str = "
        ld hl, msg
.loop:  ld a, (hl)
        or a
        jr z, .done
        call 00A2h
        inc hl
        jr .loop
.done:  jr .done
";

#[test]
fn msx2_disk_format_save_and_load() {
    let Some(mut m) = booted() else { return };
    m.media_command("fdd0", MediaCmd::NewBlank).unwrap();
    type_text(&mut m, "CALL FORMAT\n");
    m.run_for(SEC);
    type_text(&mut m, "A");
    m.run_for(SEC);
    type_text(&mut m, "2");
    m.run_for(SEC);
    type_text(&mut m, " ");
    m.run_for(40 * SEC);
    assert!(screen(&m).contains("Format complete"), "{}", screen(&m));
    type_text(&mut m, "10 PRINT 6*7\nSAVE\"TEST\"\n");
    m.run_for(3 * SEC);
    let image = m.eject_media("fdd0").expect("written disk comes back");
    // a fresh machine reads it
    let Some(mut m) = booted() else { return };
    m.insert_media("fdd0", image, "test.d88").unwrap();
    type_text(&mut m, "FILES\nRUN\"TEST\"\n");
    m.run_for(3 * SEC);
    let s = screen(&m);
    assert!(s.contains("TEST    BAS") || s.contains("TEST"), "{}", s);
    assert!(s.contains(" 42 "), "{}", s);
}

#[test]
fn msx2_boots_autoexec_from_disk() {
    let Some(mut m) = booted() else { return };
    m.media_command("fdd0", MediaCmd::NewBlank).unwrap();
    type_text(&mut m, "CALL FORMAT\n");
    m.run_for(SEC);
    type_text(&mut m, "A");
    m.run_for(SEC);
    type_text(&mut m, "2");
    m.run_for(SEC);
    type_text(&mut m, " ");
    m.run_for(40 * SEC);
    type_text(&mut m, "10 PRINT 6*9\nSAVE\"AUTOEXEC.BAS\"\n");
    m.run_for(3 * SEC);
    let image = m.eject_media("fdd0").expect("written disk comes back");
    // as a raw .dsk image (720KB) in a fresh machine, from power-on and after a reset
    let Some(mut m) = machine() else { return };
    let raw = raw_dsk(&image);
    assert_eq!(raw.len(), 737_280);
    m.insert_media("fdd0", raw, "boot.dsk").unwrap();
    m.reset();
    m.run_for(15 * SEC);
    let s = screen(&m);
    eprintln!("{}\n{}", s, m.debug_state("fdc").unwrap());
    assert!(s.contains(" 54 "), "AUTOEXEC.BAS did not run:\n{}", s);
}

/// A D88 image of an MSX 2DD disk as a raw sector dump (80 x 2 x 9 x 512).
fn raw_dsk(d88: &[u8]) -> Vec<u8> {
    let rd32 = |o: usize| u32::from_le_bytes([d88[o], d88[o + 1], d88[o + 2], d88[o + 3]]) as usize;
    let mut out = vec![0u8; 737_280];
    for t in 0..160 {
        let mut p = rd32(0x20 + t * 4);
        if p == 0 {
            continue;
        }
        let n = u16::from_le_bytes([d88[p + 4], d88[p + 5]]) as usize;
        for _ in 0..n {
            let (c, h, r) = (d88[p] as usize, d88[p + 1] as usize, d88[p + 2] as usize);
            let len = u16::from_le_bytes([d88[p + 14], d88[p + 15]]) as usize;
            let at = ((c * 2 + h) * 9 + r - 1) * 512;
            out[at..at + 512].copy_from_slice(&d88[p + 16..p + 16 + 512.min(len)]);
            p += 16 + len;
        }
    }
    out
}

#[test]
fn msx2_tape_save_and_load() {
    let Some(mut m) = booted() else { return };
    m.media_command("tape", MediaCmd::NewBlank).unwrap();
    m.media_command("tape", MediaCmd::Record).unwrap();
    type_text(&mut m, "10 PRINT 7*8\nCSAVE\"PROG\"\n");
    m.run_for(15 * SEC);
    assert!(screen(&m).matches("Ok").count() >= 2, "{}", screen(&m));
    m.media_command("tape", MediaCmd::Rewind).unwrap();
    let cas = m.save_media("tape").expect("recording");
    assert!(cas.len() > 16, "nothing recorded");
    m.media_command("tape", MediaCmd::Play).unwrap();
    type_text(&mut m, "NEW\nCLOAD\n");
    m.run_for(20 * SEC);
    type_text(&mut m, "RUN\n");
    m.run_for(SEC);
    let s = screen(&m);
    assert!(s.to_uppercase().contains("FOUND:PROG"), "{}", s);
    assert!(s.contains(" 56 "), "{}", s);
}

#[test]
fn msx2_plain_cartridge_starts() {
    let Some(mut m) = machine() else { return };
    let mut rom = asm(&format!("org 4000h\n db \"AB\"\n dw init\n ds 12, 0\ninit:{}\nmsg: db \"CART OK\", 0\n", PRINT_AND_STAY));
    rom.resize(0x4000, 0xFF);
    m.insert_media("carta", rom, "test.rom").unwrap();
    m.reset();
    m.run_for(12 * SEC);
    assert!(screen(&m).contains("CART OK"), "{}", screen(&m));
}

#[test]
fn msx2_ascii8_megarom_switches_banks() {
    let Some(mut m) = machine() else { return };
    let code = asm(&format!(
        "org 4000h\n db \"AB\"\n dw init\n ds 12, 0\ninit: ld a, 5\n ld (6800h), a\n ld hl, 6000h\n jr print\n ld (7800h), a\n ld (7000h), a\nprint: ld a, (hl)\n or a\n jr z, $\n call 00A2h\n inc hl\n jr print\n"
    ));
    let mut rom = vec![0xFFu8; 0x20000];
    rom[..code.len()].copy_from_slice(&code);
    rom[5 * 0x2000..5 * 0x2000 + 10].copy_from_slice(b"BANK5 OK\0\0");
    m.insert_media("cartb", rom, "mega.rom").unwrap();
    m.set_audio_rate(48000.0);
    m.reset();
    m.run_for(12 * SEC);
    assert!(screen(&m).contains("BANK5 OK"), "{}", screen(&m));
    assert!(m.debug_state("cartb").unwrap().contains("ASCII 8KB"));
}

#[test]
fn msx2_konami_scc_plays() {
    let Some(mut m) = machine() else { return };
    // put the cartridge's slot in page 2 too, then a square wave on channel 1
    let code = asm("
        org 4000h
        db \"AB\"
        dw init
        ds 12, 0
init:   in a, (0A8h)
        and 0CFh
        ld b, a
        and 0Ch
        rlca
        rlca
        or b
        out (0A8h), a
        ld a, 3Fh
        ld (9000h), a
        ld hl, 9800h
        ld b, 16
.hi:    ld (hl), 7Fh
        inc hl
        djnz .hi
        ld b, 16
.lo:    ld (hl), 80h
        inc hl
        djnz .lo
        ld a, 0FFh
        ld (9880h), a
        xor a
        ld (9881h), a
        ld a, 15
        ld (988Ah), a
        ld a, 1
        ld (988Fh), a
        di
        jr $
        ld (5000h), a
        ld (7000h), a
        ld (0B000h), a
    ");
    let mut rom = vec![0xFFu8; 0x20000];
    rom[..code.len()].copy_from_slice(&code);
    m.insert_media("carta", rom, "scc.rom").unwrap();
    m.set_audio_rate(48000.0);
    m.reset();
    m.run_for(10 * SEC);
    assert!(m.debug_state("carta").unwrap().contains("Konami SCC"), "{}", m.debug_state("carta").unwrap());
    let p = peak_during(&mut m, 200 * MS);
    assert!(p > 0.05, "SCC silent ({})", p);
}

#[test]
fn msx2_psg_and_opll_make_sound() {
    let Some(mut m) = booted() else { return };
    m.set_audio_rate(48000.0);
    let quiet = peak_during(&mut m, 200 * MS);
    assert!(quiet < 0.02, "noise at rest ({})", quiet);
    type_text(&mut m, "SOUND 0,200:SOUND 1,0:SOUND 8,15:SOUND 7,&B10111110\n");
    let psg = peak_during(&mut m, 300 * MS);
    assert!(psg > 0.05, "PSG silent ({})", psg);
    type_text(&mut m, "SOUND 8,0\n");
    m.run_for(200 * MS);
    // OPLL: piano on channel 0, key on
    type_text(&mut m, "OUT &H7C,&H30:OUT &H7D,&H30:OUT &H7C,&H10:OUT &H7D,&HAC:OUT &H7C,&H20:OUT &H7D,&H18\n");
    let fm = peak_during(&mut m, 300 * MS);
    assert!(fm > 0.02, "OPLL silent ({})", fm);
}

#[test]
fn msx2_joystick_and_trigger() {
    let Some(mut m) = booted() else { return };
    use emu_core::host::{PAD_B0, PAD_RIGHT, PAD_UP};
    m.pad(0, PAD_UP | PAD_RIGHT | PAD_B0);
    m.run_for(100 * MS);
    type_text(&mut m, "PRINT STICK(1);STRIG(1)\n");
    m.run_for(500 * MS);
    assert!(screen(&m).contains(" 2 -1"), "{}", screen(&m));
}

#[test]
fn msx2_screen5_drawing_uses_vdp_commands() {
    let Some(mut m) = booted() else { return };
    type_text(&mut m, "10 SCREEN 5:LINE(10,10)-(100,50),8,BF:COPY(10,10)-(100,50) TO (120,100):PSET(200,180),3\n20 GOTO 20\nRUN\n");
    m.run_for(2 * SEC);
    // SCREEN 5: 4 bits per dot, 128 bytes per line
    let at = |x: i64, y: i64| {
        let b = query(&m, "vdp", &format!("vram:{:X}", y * 128 + x / 2)).unwrap();
        if x % 2 == 0 { b >> 4 } else { b & 15 }
    };
    assert_eq!(at(10, 10), 8);
    assert_eq!(at(100, 50), 8);
    assert_eq!(at(55, 30), 8);
    assert_eq!(at(101, 30), 4, "background (COLOR 15,4)");
    assert_eq!(at(165, 120), 8, "COPY");
    assert_eq!(at(200, 180), 3, "PSET");
    // on the screen: (55, 30) is red, below the 14-line border, 16-dot border, doubled
    let px = query(&m, "vdp", &format!("pixel:{},{}", 16 + 55 * 2, 14 + 30)).unwrap();
    assert!((px >> 16) & 0xFF > 0xC0 && (px & 0xFF) < 0x60, "pixel {:06X}", px);
}

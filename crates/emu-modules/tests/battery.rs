//! Battery-backed memory: what each machine keeps while it is off comes back in a
//! machine built anew, and clearing it gives a machine never used.
//!
//! The PC-9801VM2-COMPAT and FM-7-COMPAT run with their built-in ROMs, the X68000
//! with a stand-in IPL ROM. The parts with SHARP's IPL ROM and the MSX2's BIOS are
//! skipped when those are not in ROM/.

use emu_modules::emu_core::{self, key_code, FileSystem, Machine, StdFs, MS, SEC};
use std::path::PathBuf;

/// The definitions from the source tree; ROMs: `ipl` as the X68000's, else the
/// user's ROM folder (when `real`), else the built-in set.
struct Fs {
    std: StdFs,
    ipl: Option<Vec<u8>>,
    real: bool,
}

impl FileSystem for Fs {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        self.std.read(path)
    }
    fn read_rom(&self, _machine: &str, rom_dir: &str, file: &str) -> Result<Vec<u8>, String> {
        if let (Some(d), "IPLROM.DAT") = (&self.ipl, file) {
            return Ok(d.clone());
        }
        let path = format!("{}/{}", rom_dir, file);
        if self.real {
            if let Ok(d) = self.std.read(&path) {
                return Ok(d);
            }
        }
        emu_modules::builtin_file(&path).or_else(|| emu_modules::builtin_file(file)).map(|d| d.to_vec()).ok_or_else(|| format!("{}: not found", file))
    }
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn build(file: &str, real: bool, ipl: Option<Vec<u8>>) -> Machine {
    let fs = Fs { std: StdFs::new(root().join("machines")), ipl, real };
    emu_core::build(file, &fs, &emu_modules::registry()).expect("machine builds")
}

/// The machine switched on with what the battery kept.
fn power_on(file: &str, real: bool, battery: &[u8]) -> Machine {
    let mut m = build(file, real, None);
    m.load_battery(battery).unwrap();
    assert_eq!(m.save_battery(), battery, "loading and saving give the same bytes");
    m
}

fn labels(m: &Machine) -> Vec<&str> {
    m.battery_items().iter().map(|i| i.label.as_str()).collect()
}

fn mem(m: &Machine, addrs: impl Iterator<Item = u32>) -> Vec<u8> {
    addrs.map(|a| m.peek("main", a).unwrap()).collect()
}

// ------------------------------------------------------------------ PC-9801

const PC98: &str = "pc9801vm2_compat.toml";
const SHIPPED: [u8; 8] = [0x48, 0x05, 0x04, 0x00, 0x01, 0x00, 0x00, 0x26];

fn switches(m: &Machine) -> Vec<u8> {
    mem(m, (0..8).map(|n| 0xA3FE2 + 4 * n))
}

#[test]
fn the_pc98_keeps_its_memory_switches() {
    let mut m = build(PC98, false, None);
    assert_eq!(labels(&m), ["Memory switches", "Clock"]);
    m.run_for(2 * SEC);
    assert_eq!(switches(&m), SHIPPED, "the BIOS writes the ones as shipped");

    // write protected until 68h allows it; the bytes around them are plain VRAM
    m.mem_write("main", 0xA3FEA, 0x14);
    m.mem_write("main", 0xA3FE8, 0x55);
    assert_eq!(switches(&m), SHIPPED);
    assert_eq!(m.peek("main", 0xA3FE8), Some(0x55));
    m.io_write("io", 0x68, 0x0D);
    m.mem_write("main", 0xA3FEA, 0x14);
    m.io_write("io", 0x68, 0x0C);
    m.mem_write("main", 0xA3FEA, 0x24);
    let mut set = SHIPPED;
    set[2] = 0x14;
    assert_eq!(switches(&m), set);

    let kept = m.save_battery();
    let mut m = power_on(PC98, false, &kept);
    m.run_for(2 * SEC);
    assert_eq!(switches(&m), set, "kept through the BIOS's start");

    m.clear_battery();
    assert_eq!(switches(&m), [0; 8]);
    m.reset();
    m.run_for(2 * SEC);
    assert_eq!(switches(&m), SHIPPED, "cleared: as shipped again");
}

#[test]
fn a_wrong_or_damaged_file_changes_nothing() {
    let mut m = build(PC98, false, None);
    m.run_for(2 * SEC);
    let good = m.save_battery();
    let other = build("fm7_compat.toml", false, None).save_battery();
    for bad in [&other[..], &good[..good.len() - 1], &good[..10], b"something else", b""] {
        assert!(m.load_battery(bad).is_err());
        assert_eq!(m.save_battery(), good);
    }
}

// ------------------------------------------------------------------ clock chips

/// The FM-7's RP5C01: FD60h the register number, FD61h its data.
fn rtc(m: &mut Machine, block: u8, r: u8, v: Option<u8>) -> u8 {
    m.io_write("main_io", 0xFD60, 0x0D);
    m.io_write("main_io", 0xFD61, 8 | block);
    m.io_write("main_io", 0xFD60, r);
    if let Some(v) = v {
        m.io_write("main_io", 0xFD61, v);
    }
    m.io_read("main_io", 0xFD61).unwrap() & 15
}

#[test]
fn a_clock_chip_keeps_its_ram_and_the_time_set() {
    const FILE: &str = "fm7_compat.toml";
    let mut m = build(FILE, false, None);
    assert_eq!(labels(&m), ["Clock"]);
    let fresh = m.save_battery();
    let year = (rtc(&mut m, 0, 12, None), rtc(&mut m, 0, 11, None));
    rtc(&mut m, 2, 5, Some(0xA));
    rtc(&mut m, 0, 12, Some(1)); // 1980 + 1x: a year of the 1990s
    assert_ne!(m.save_battery(), fresh);

    let kept = m.save_battery();
    m.reset();
    assert_eq!(m.save_battery(), kept, "a reset is not a flat battery");
    let mut m = power_on(FILE, false, &kept);
    assert_eq!(rtc(&mut m, 2, 5, None), 0xA);
    assert_eq!(rtc(&mut m, 0, 12, None), 1, "the time set runs on");

    m.clear_battery();
    assert_eq!(m.save_battery(), fresh);
    assert_eq!(rtc(&mut m, 2, 5, None), 0);
    assert_eq!((rtc(&mut m, 0, 12, None), rtc(&mut m, 0, 11, None)), year, "the host's time again");
}

#[test]
fn an_msx2_keeps_its_set_screen() {
    if !root().join("ROM/MSX2/BIOS2.rom").exists() {
        eprintln!("MSX2 ROMs not found; skipping");
        return;
    }
    let mode = |m: &Machine| m.devs[m.device_id("vdp").unwrap() as usize].borrow().query("mode");
    let mut m = build("msx2.toml", true, None);
    m.run_for(12 * SEC);
    let first = mode(&m);
    for k in "SCREEN 1\nSET SCREEN\n".chars() {
        let name = match k {
            ' ' => "Space".to_string(),
            '\n' => "Enter".to_string(),
            '1' => "Digit1".to_string(),
            c => format!("Key{}", c),
        };
        let code = key_code(&name).unwrap();
        m.key_event(code, true);
        m.run_for(50 * MS);
        m.key_event(code, false);
        m.run_for(50 * MS);
    }
    m.run_for(SEC);
    let set = mode(&m);
    assert_ne!(set, first, "SCREEN 1 changes the mode");
    let kept = m.save_battery();
    let mut m = power_on("msx2.toml", true, &kept);
    m.run_for(12 * SEC);
    assert_eq!(mode(&m), set, "BASIC starts in the screen that was SET");
    m.clear_battery();
    m.reset();
    m.run_for(12 * SEC);
    assert_eq!(mode(&m), first);
}

// ------------------------------------------------------------------ X68000

#[test]
fn the_x68000_keeps_its_sram() {
    // a stand-in IPL: SSP 2000h, PC FE0000h, STOP #2700h
    let mut ipl = vec![0xFFu8; 0x20000];
    ipl[..4].copy_from_slice(&[0x4E, 0x72, 0x27, 0x00]);
    ipl[0x10000..0x10008].copy_from_slice(&[0, 0, 0x20, 0, 0, 0xFE, 0, 0]);
    let mut m = build("x68000.toml", false, Some(ipl.clone()));
    assert_eq!(labels(&m), ["SRAM (SWITCH settings)", "Clock"]);
    m.mem_write("main", 0xE8E00D, 0x31);
    m.mem_write("main", 0xED0000, 0x12);
    m.mem_write("main", 0xED3FFF, 0x34);
    let kept = m.save_battery();
    let mut m = build("x68000.toml", false, Some(ipl));
    m.load_battery(&kept).unwrap();
    assert_eq!(mem(&m, [0xED0000, 0xED3FFF].into_iter()), [0x12, 0x34]);
    m.clear_battery();
    assert_eq!(mem(&m, [0xED0000, 0xED3FFF].into_iter()), [0, 0]);
}

#[test]
fn sharps_ipl_leaves_the_kept_sram_alone_and_fills_a_cleared_one() {
    if !root().join("ROM/X68000/IPLROM.DAT").exists() {
        eprintln!("X68000 IPL ROM not found; skipping");
        return;
    }
    let sram = |m: &Machine| mem(m, 0xED0000..0xED0100);
    let mut m = build("x68000.toml", true, None);
    m.run_for(5 * SEC);
    let first = sram(&m);
    assert!(first.iter().any(|b| *b != 0), "the IPL writes its settings");
    // the key repeat's first delay, as SWITCH sets it
    m.mem_write("main", 0xE8E00D, 0x31);
    m.mem_write("main", 0xED003A, 9);
    m.mem_write("main", 0xE8E00D, 0);
    let set = sram(&m);
    assert_ne!(set, first);
    let kept = m.save_battery();
    let mut m = power_on("x68000.toml", true, &kept);
    m.run_for(5 * SEC);
    // (the IPL counts the starts and the hours in use at ED0040h-ED0047h)
    let same = |a: &[u8], b: &[u8]| a[..0x40] == b[..0x40];
    assert!(same(&sram(&m), &set), "\n{:02X?}\n{:02X?}", sram(&m), set);
    m.clear_battery();
    m.reset();
    m.run_for(5 * SEC);
    assert!(same(&sram(&m), &first), "\n{:02X?}\n{:02X?}", sram(&m), first);
}

//! The start-up settings of the machines with DIP switches or a setup menu: what the
//! ports read, and settings saved while they were two numbers.

use emu_modules::emu_core::{self, FileSystem, Machine, StdFs, SEC};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq)]
enum Roms {
    /// the user's ROM folder
    Real,
    BuiltIn,
    /// ones that stop a Z80 at once
    Halt,
}

/// The definitions from the source tree.
struct Fs {
    std: StdFs,
    roms: Roms,
}

impl FileSystem for Fs {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        self.std.read(path)
    }
    fn read_rom(&self, _machine: &str, rom_dir: &str, file: &str) -> Result<Vec<u8>, String> {
        let path = format!("{}/{}", rom_dir, file);
        match self.roms {
            Roms::Real => self.std.read(&path),
            Roms::BuiltIn => emu_modules::builtin_file(&path).map(|d| d.to_vec()).ok_or_else(|| format!("{}: not built in", path)),
            Roms::Halt => Ok([vec![0xF3, 0x76], vec![0; 0x1FFE]].concat()), // DI; HALT
        }
    }
}

fn machine(name: &str, roms: Roms) -> Result<Machine, String> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../machines");
    emu_core::build(name, &Fs { std: StdFs::new(root), roms }, &emu_modules::registry())
}

fn inp(m: &mut Machine, port: u32) -> u8 {
    m.io_read("main_io", port).unwrap()
}

#[test]
fn pc8801_settings_are_the_bits_software_reads() {
    let mut m = machine("pc8801fh.toml", Roms::Halt).unwrap();
    // as shipped: BASIC, 80 x 20, disk, no S / X parameter, 8 bits, 1 stop bit, no
    // parity, full duplex, 9600 baud (N88 V2)
    assert_eq!((inp(&mut m, 0x30), inp(&mut m, 0x31), inp(&mut m, 0x40) & 8, inp(&mut m, 0x6F)), (0xDB, 0x79, 0, 7));
    let bits = [
        ("boot_mode", 0x30, 1),
        ("text_columns", 0x30, 2),
        ("text_lines", 0x30, 3),
        ("s_param", 0x30, 4),
        ("del_code", 0x30, 5),
        ("rs_parity", 0x31, 0),
        ("rs_parity_odd", 0x31, 1),
        ("rs_data_bits", 0x31, 2),
        ("rs_stop_bits", 0x31, 3),
        ("x_param", 0x31, 4),
        ("rs_duplex", 0x31, 5),
        ("boot_from", 0x40, 3),
    ];
    for (name, port, bit) in bits {
        let v = m.switch_value(name).unwrap();
        let before = inp(&mut m, port);
        m.set_switch(name, v ^ 1).unwrap();
        assert_eq!(inp(&mut m, port) ^ before, 1 << bit, "{}", name);
        m.set_switch(name, v).unwrap();
    }
    m.set_switch("rs_baud", 3).unwrap();
    assert_eq!(inp(&mut m, 0x6F), 3);
    m.io_write("main_io", 0x6F, 5);
    assert_eq!(inp(&mut m, 0x6F), 5, "a program's own speed counts");
    m.reset();
    assert_eq!(inp(&mut m, 0x6F), 3, "until a reset");
    let pages: Vec<&str> = m.switch_groups().iter().map(|g| g.name.as_str()).collect();
    assert_eq!(pages, ["setup", "rs232c"]);
}

#[test]
fn settings_saved_as_dip_switch_numbers_still_count() {
    let mut m = machine("pc8801fh.toml", Roms::Halt).unwrap();
    // 25 lines, 40 columns; two stop bits; and one set again since under its new name
    let saved: BTreeMap<String, u32> = [("dipsw1", 0x06), ("dipsw2", 0x31), ("mem_wait", 1), ("text_columns", 0), ("gone", 1)].iter().map(|(k, v)| (k.to_string(), *v)).collect();
    let now = m.upgrade_switches(&saved);
    let get = |k: &str| now.get(k).copied();
    assert_eq!((get("dipsw1"), get("dipsw2")), (None, None));
    assert_eq!((get("boot_mode"), get("text_lines"), get("rs_stop_bits"), get("rs_duplex")), (Some(1), Some(0), Some(0), Some(1)));
    assert_eq!((get("text_columns"), get("mem_wait"), get("gone")), (Some(0), Some(1), Some(1)));
    assert_eq!(m.upgrade_switches(&now), now);
    // --set and the MCP server take the old names too
    m.set_switch("dipsw1", 0x06).unwrap();
    assert_eq!(inp(&mut m, 0x30), 0xC7);
    assert!(m.set_switch("gone", 1).is_err());
}

fn screen_text(m: &Machine) -> String {
    let mut s = String::new();
    for y in 0..25u32 {
        for x in 0..80 {
            let b = m.peek("main", 0xF3C8 + y * 120 + x).unwrap();
            s.push(if (0x20..0x7F).contains(&b) { b as char } else { ' ' });
        }
        s.push('\n');
    }
    s
}

/// A 2D disk (D88) whose boot sector writes 5Ah to D000h and stops.
fn boot_disk() -> Vec<u8> {
    let tracks = 80;
    let len = 16 * (16 + 256);
    let mut d = vec![0u8; 0x2B0 + tracks * len];
    let size = d.len() as u32;
    d[0x1C..0x20].copy_from_slice(&size.to_le_bytes());
    for t in 0..tracks {
        let at = 0x2B0 + t * len;
        d[0x20 + t * 4..][..4].copy_from_slice(&(at as u32).to_le_bytes());
        for r in 0..16 {
            let h = [(t / 2) as u8, (t % 2) as u8, r as u8 + 1, 1, 16, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
            d[at + r * 272..][..16].copy_from_slice(&h);
        }
    }
    d[0x2B0 + 16..][..7].copy_from_slice(&[0xF3, 0x3E, 0x5A, 0x32, 0x00, 0xD0, 0x76]);
    d
}

#[test]
fn pc8801_starts_from_the_disk_or_the_rom() {
    for (set, disk) in [(None, true), (Some(("boot_from", 1)), false), (Some(("fdd_if", 0)), false)] {
        let mut m = match machine("pc8801fh.toml", Roms::Real) {
            Ok(m) => m,
            Err(e) if e.contains("n88") => return eprintln!("skipped: {}", e),
            Err(e) => panic!("{}", e),
        };
        m.insert_media("fdd0", boot_disk(), "BOOT.D88").unwrap();
        if let Some((name, v)) = set {
            m.set_switch(name, v).unwrap();
        }
        m.reset();
        m.run_for(12 * SEC); // (BASIC waits 9 s for a unit that does not answer)
        let t = screen_text(&m);
        assert_eq!(m.peek("main", 0xD000) == Some(0x5A), disk, "{:?}: {}", set, t);
        assert_eq!(t.contains("How many files"), !disk, "{:?}: {}", set, t);
    }
}

/// 80 / 40 columns, 25 / 20 lines, and whether the memory switches are kept.
#[test]
fn pc98_dip_switch_2_counts_at_reset() {
    let mut m = machine("pc9801vm2_compat.toml", Roms::BuiltIn).unwrap();
    assert_eq!(m.io_read("io", 0x31), Some(0xE3), "as shipped");
    let msw = |m: &mut Machine, v: Option<u8>| {
        if let Some(v) = v {
            m.io_write("io", 0x68, 0x0D);
            m.mem_write("main", 0xA3FE2, v);
            m.io_write("io", 0x68, 0x0C);
        }
        m.peek("main", 0xA3FE2).unwrap()
    };
    m.run_for(2 * SEC);
    let first = msw(&mut m, None);
    msw(&mut m, Some(first ^ 0x10));
    m.reset();
    m.run_for(2 * SEC);
    assert_eq!(msw(&mut m, None), first ^ 0x10, "kept");
    m.set_switch("memsw_init", 1).unwrap();
    m.reset();
    m.run_for(2 * SEC);
    assert_eq!(msw(&mut m, None), first, "set to the defaults");

    let crt = |m: &Machine| (m.peek("main", 0x53C).unwrap() & 3, m.peek("main", 0x53B).unwrap());
    assert_eq!(crt(&m), (0, 0x0F));
    m.set_switch("text_columns", 1).unwrap();
    m.set_switch("text_lines", 1).unwrap();
    assert_eq!(m.io_read("io", 0x31), Some(0xFF));
    m.reset();
    m.run_for(2 * SEC);
    assert_eq!(crt(&m), (3, 0x13), "40 columns, rows of 20 lines");
}

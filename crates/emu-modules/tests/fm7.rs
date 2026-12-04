//! End-to-end tests of the FM-7 definition with the ROM set in ROM/FM7 (XM7's file
//! names; the compatible "XM7 BOOT LOADER" set boots disks only). Skipped, with a
//! note, when the ROMs are missing.

use emu_modules::emu_core::{self, Machine, StdFs, SEC};
use std::path::PathBuf;

fn machine() -> Option<Machine> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    if !root.join("ROM/FM7/subsys_c.rom").exists() {
        eprintln!("FM-7 ROMs not found; skipping");
        return None;
    }
    let fs = StdFs::new(root.join("machines"));
    Some(emu_core::build("fm7.toml", &fs, &emu_modules::registry()).expect("machine builds"))
}

/// Lit dots of the 640x200 picture in rows `y0..y1` (any plane).
fn lit(m: &mut Machine, y0: u32, y1: u32) -> u32 {
    let mut n = 0;
    for a in y0 * 80..y1 * 80 {
        for plane in 0..3 {
            n += m.mem_read("sub", plane * 0x4000 + a).unwrap().count_ones();
        }
    }
    n
}

/// A D88 image of a 2D disk with only track 0 side 0: 16 sectors of 256 bytes,
/// sector 1 holding `boot`.
fn boot_disk(boot: &[u8]) -> Vec<u8> {
    let mut tr = vec![];
    for r in 1..=16u8 {
        let mut h = [0u8; 16];
        h[2] = r;
        h[3] = 1;
        h[4..6].copy_from_slice(&16u16.to_le_bytes());
        h[0x0E..0x10].copy_from_slice(&256u16.to_le_bytes());
        tr.extend_from_slice(&h);
        let mut data = vec![0u8; 256];
        if r == 1 {
            data[..boot.len()].copy_from_slice(boot);
        }
        tr.extend_from_slice(&data);
    }
    let mut out = vec![0u8; 0x2B0];
    out[0x20..0x24].copy_from_slice(&0x2B0u32.to_le_bytes());
    out.extend_from_slice(&tr);
    let size = out.len() as u32;
    out[0x1C..0x20].copy_from_slice(&size.to_le_bytes());
    out
}

#[test]
fn compatible_rom_shows_its_boot_screen_and_waits_for_a_disk() {
    let Some(mut m) = machine() else { return };
    m.run_for(2 * SEC);
    // "XM7 BOOT LOADER V1.20" / copyright on rows 0-15, "PLEASE INSERT DISKETTE!!"
    // on rows 24-31, nothing below
    assert!(lit(&mut m, 0, 16) > 500, "no title");
    assert!(lit(&mut m, 24, 32) > 200, "no prompt");
    assert_eq!(lit(&mut m, 40, 200), 0);
    // in green: only the green plane is set on the prompt's rows
    let green: u32 = (24 * 80..32 * 80).map(|a| m.mem_read("sub", 0x8000 + a).unwrap().count_ones()).sum();
    let blue: u32 = (24 * 80..32 * 80).map(|a| m.mem_read("sub", a).unwrap().count_ones()).sum();
    assert!(green > 200 && blue == 0, "green {} blue {}", green, blue);
    // the main CPU polls the FDC for a ready drive
    let pc = m.cpu_view(0).unwrap().pc;
    assert!((0xFE29..0xFE2D).contains(&pc), "main CPU at {:04X}", pc);
    assert_eq!(m.signal_value("crt_on"), Some(1));
}

/// The boot sector: LDA #$5A / STA $2000 / BRA *
const BOOT: &[u8] = &[0x86, 0x5A, 0xB7, 0x20, 0x00, 0x20, 0xFE];

#[test]
fn boots_sector_1_into_0100h_in_basic_mode() {
    let Some(mut m) = machine() else { return };
    m.insert_media("fdd0", boot_disk(BOOT), "boot.d77").unwrap();
    m.run_for(3 * SEC);
    assert_eq!(m.peek("main", 0x2000), Some(0x5A), "boot sector did not run");
    assert_eq!(m.cpu_view(0).unwrap().pc, 0x0105);
    assert_eq!(m.signal_value("basic_rom"), Some(1));
}

#[test]
fn dos_mode_boots_into_0300h_with_the_rom_off() {
    let Some(mut m) = machine() else { return };
    m.set_switch("dos", 1).unwrap();
    m.reset();
    m.insert_media("fdd0", boot_disk(BOOT), "boot.d77").unwrap();
    m.run_for(3 * SEC);
    assert_eq!(m.peek("main", 0x2000), Some(0x5A), "boot sector did not run");
    assert_eq!(m.cpu_view(0).unwrap().pc, 0x0305);
    assert_eq!(m.signal_value("basic_rom"), Some(0));
}

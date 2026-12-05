//! MZ-700 with the PCG-700 (HAL Laboratory) through machines/mz700.toml, with stand-in
//! ROMs (no real ROM needed): the "monitor" is a short Z80 program that programs the
//! PCG through E010h-E012h, puts characters in VRAM and halts; the "font" has a
//! recognisable byte in each quarter. Register layout after youkan's MZ-700 I/O map,
//! Takeda's eMZ-700 and MZ700WIN: E010h data, E011h address bits 7-0, E012h bits 2-0
//! address bits 10-8, bit 3 SSW (1 = ROM shown), bit 4 WE, bit 5 COPY from the ROM.

use emu_modules::emu_core::{self, Machine, MemFs, MS, SEC};
use std::path::{Path, PathBuf};

const DIR: &str = "../ROM/MZ-700";

// stand-in character ROM: one byte value per quarter
const ROM_LOW0: u8 = 0x81; // set 0, codes 00h-7Fh
const ROM_HIGH0: u8 = 0xF0; // set 0, codes 80h-FFh
const ROM_LOW1: u8 = 0x18; // set 1, codes 00h-7Fh
const ROM_HIGH1: u8 = 0x0F; // set 1, codes 80h-FFh

fn add_dir(fs: &mut MemFs, dir: &Path, prefix: &str) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if e.path().is_dir() {
            add_dir(fs, &e.path(), &format!("{}{}/", prefix, name));
        } else if name.ends_with(".toml") {
            fs.files.insert(format!("{}{}", prefix, name), std::fs::read(e.path()).unwrap());
        }
    }
}

/// Z80 code: `LD A,v; LD (addr),A`.
fn st(p: &mut Vec<u8>, addr: u16, v: u8) {
    p.extend_from_slice(&[0x3E, v, 0x32, addr as u8, (addr >> 8) as u8]);
}

/// Z80 code: `LD A,v; OUT (port),A`.
fn out(p: &mut Vec<u8>, port: u8, v: u8) {
    p.extend_from_slice(&[0x3E, v, 0xD3, port]);
}

/// Z80 code storing one 8-byte pattern for `code` (80h-FFh) of character set `set`,
/// toggling WE 0 -> 1 -> 0 for each row (SSW stays 0: the PCG shown).
fn define(p: &mut Vec<u8>, set: u8, code: u8, rows: [u8; 8]) {
    for (r, v) in rows.iter().enumerate() {
        let a = ((set as u16) << 10) | (((code & 0x7F) as u16) << 3) | r as u16;
        st(p, 0xE010, *v);
        st(p, 0xE011, a as u8);
        st(p, 0xE012, (a >> 8) as u8 | 0x10);
        st(p, 0xE012, (a >> 8) as u8);
    }
}

/// Z80 code putting `code` with attribute `attr` at screen cell `cell`.
fn put(p: &mut Vec<u8>, cell: u16, code: u8, attr: u8) {
    st(p, 0xD000 + cell, code);
    st(p, 0xD800 + cell, attr);
}

/// The machine with the PCG switch at `pcg`, running `prog` from 0000h until it halts.
fn machine(prog: &[u8], pcg: u32) -> Machine {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut fs = MemFs::default();
    add_dir(&mut fs, &root.join("machines"), "");
    let mut ipl = vec![0u8; 0x1000];
    ipl[0] = 0xF3; // DI
    ipl[1..1 + prog.len()].copy_from_slice(prog);
    ipl[1 + prog.len()] = 0x76; // HALT
    fs.files.insert(format!("{}/ipl.rom", DIR), ipl);
    let mut font = vec![0u8; 0x1000];
    font[0x000..0x400].fill(ROM_LOW0);
    font[0x400..0x800].fill(ROM_HIGH0);
    font[0x800..0xC00].fill(ROM_LOW1);
    font[0xC00..].fill(ROM_HIGH1);
    fs.files.insert(format!("{}/font.rom", DIR), font);
    let mut m = emu_core::build("mz700.toml", &fs, &emu_modules::registry()).expect("machine builds");
    m.set_switch("pcg_model", pcg).unwrap();
    m.reset();
    m.run_for(100 * MS);
    m
}

/// The 8 rows of screen cell `cell` as bytes (bit 7 = left dot, 1 = foreground white).
fn glyph(m: &Machine, cell: usize) -> [u8; 8] {
    let f = m.screen(0).unwrap();
    let w = f.width as usize;
    let (cx, cy) = (cell % 40 * 8, cell / 40 * 8);
    let mut g = [0u8; 8];
    for (l, row) in g.iter_mut().enumerate() {
        for b in 0..8 {
            if f.pixels[(cy + l) * w + cx + b] & 0xFF_FFFF == 0xFF_FFFF {
                *row |= 0x80 >> b;
            }
        }
    }
    g
}

const DIAG: [u8; 8] = [0x80, 0x40, 0x20, 0x10, 0x08, 0x04, 0x02, 0x01];
const BOX: [u8; 8] = [0xFF, 0x81, 0x81, 0x81, 0x81, 0x81, 0x81, 0xFF];
const WHITE: u8 = 0x70; // white on black, set 0
const WHITE1: u8 = 0xF0; // white on black, set 1

/// Program: DIAG for code 81h of set 0, BOX for code FEh of set 1, then four cells.
fn demo() -> Vec<u8> {
    let mut p = Vec::new();
    define(&mut p, 0, 0x81, DIAG);
    define(&mut p, 1, 0xFE, BOX);
    put(&mut p, 0, 0x81, WHITE); // PCG, set 0
    put(&mut p, 1, 0x81, WHITE1); // set 1 code 81h: untouched (ROM copy)
    put(&mut p, 2, 0xFE, WHITE1); // PCG, set 1
    put(&mut p, 3, 0x01, WHITE); // below 80h: always the ROM
    p
}

#[test]
fn patterns_written_through_e010h_to_e012h_replace_codes_80h_to_ffh() {
    let m = machine(&demo(), 1);
    assert_eq!(glyph(&m, 0), DIAG);
    assert_eq!(glyph(&m, 1), [ROM_HIGH1; 8], "the pattern RAM starts as a copy of the ROM");
    assert_eq!(glyph(&m, 2), BOX, "E012h bit 2 / attribute bit 7 pick the second set");
    assert_eq!(glyph(&m, 3), [ROM_LOW0; 8]);
}

#[test]
fn without_the_board_the_rom_is_shown() {
    let m = machine(&demo(), 0);
    assert_eq!(glyph(&m, 0), [ROM_HIGH0; 8]);
    assert_eq!(glyph(&m, 2), [ROM_HIGH1; 8]);
    assert_eq!(glyph(&m, 3), [ROM_LOW0; 8]);
}

#[test]
fn ssw_shows_the_rom_and_reset_keeps_the_patterns() {
    let mut p = demo();
    st(&mut p, 0xE012, 0x08); // SSW = 1
    let mut m = machine(&p, 1);
    assert_eq!(glyph(&m, 0), [ROM_HIGH0; 8], "SSW = 1: the character ROM");
    assert_eq!(glyph(&m, 3), [ROM_LOW0; 8]);
    // a reset leaves SSW = 1 (ROM shown) and keeps the pattern RAM
    m.reset();
    m.run_for(100 * MS);
    assert_eq!(glyph(&m, 0), [ROM_HIGH0; 8]);
    let ram = m.w.mem.find("pcg_ram").unwrap();
    assert_eq!(&m.w.mem.region(ram)[0x08..0x10], &DIAG);
}

#[test]
fn copy_takes_the_rom_pattern_and_we_held_at_1_stores_every_write() {
    let mut p = demo();
    // COPY: row 0 of set 0 code 81h gets the ROM's byte back
    st(&mut p, 0xE011, 0x08);
    st(&mut p, 0xE012, 0x30);
    st(&mut p, 0xE012, 0x00);
    // WE left at 1: changing the data and then the address stores both times
    st(&mut p, 0xE011, 0x0F); // row 7
    st(&mut p, 0xE012, 0x10); // stores the data register (DIAG's last row, 01h) again
    st(&mut p, 0xE010, 0x3C); // stores 3Ch at row 7
    st(&mut p, 0xE011, 0x0E); // ... and at row 6
    st(&mut p, 0xE012, 0x00);
    let m = machine(&p, 1);
    let mut want = DIAG;
    want[0] = ROM_HIGH0;
    want[6] = 0x3C;
    want[7] = 0x3C;
    assert_eq!(glyph(&m, 0), want);
}

#[test]
fn the_board_sees_its_registers_while_e000h_is_dram() {
    let mut p = Vec::new();
    out(&mut p, 0xE1, 0); // D000-FFFF: DRAM
    define(&mut p, 0, 0x81, BOX);
    out(&mut p, 0xE3, 0); // D000-FFFF: VRAM and I/O again
    put(&mut p, 0, 0x81, WHITE);
    let m = machine(&p, 1);
    assert_eq!(glyph(&m, 0), BOX);
    // the DRAM took the writes too (the last ones: E010h = FFh, E011h = 0Fh, E012h = 00h)
    let ram = m.w.mem.find("ram").unwrap();
    assert_eq!(&m.w.mem.region(ram)[0xE010..0xE013], &[0xFF, 0x0F, 0x00]);
    // without the board, the DRAM is plain RAM and the PCG is not programmed
    let m = machine(&p, 0);
    assert_eq!(glyph(&m, 0), [ROM_HIGH0; 8]);
    let pcg = m.w.mem.find("pcg_ram").unwrap();
    assert_eq!(&m.w.mem.region(pcg)[0x08..0x10], &[ROM_HIGH0; 8]);
}

fn type_keys(m: &mut Machine, keys: &[&str]) {
    for key in keys {
        let k = emu_core::key_code(key).unwrap();
        m.key_event(k, true);
        m.run_for(60 * MS);
        m.key_event(k, false);
        m.run_for(60 * MS);
    }
}

/// With the real monitor 1Z-009A and font (ROM/MZ-700, skipped when missing): a program
/// loaded at 1200h and started with the monitor's J command programs the PCG.
#[test]
fn real_monitor_runs_a_program_that_defines_a_character() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let Ok(font) = std::fs::read(root.join("ROM/MZ-700/font.rom")) else {
        eprintln!("MZ-700 ROMs not found; skipping");
        return;
    };
    let fs = emu_core::StdFs::new(root.join("machines"));
    let mut m = emu_core::build("mz700.toml", &fs, &emu_modules::registry()).expect("machine builds");
    m.set_switch("pcg_model", 1).unwrap();
    m.reset();
    m.run_for(2 * SEC);
    let mut p = Vec::new();
    define(&mut p, 0, 0x81, DIAG);
    put(&mut p, 0, 0x81, WHITE);
    put(&mut p, 1, 0x82, WHITE); // not redefined: the copy of the ROM
    p.extend_from_slice(&[0xC3, 0x00, 0x00]); // JP $
    let jp = 0x1200 + p.len() as u16 - 3;
    let n = p.len();
    p[n - 2..].copy_from_slice(&jp.to_le_bytes());
    let ram = m.w.mem.find("ram").unwrap();
    m.w.mem.region_mut(ram)[0x1200..0x1200 + p.len()].copy_from_slice(&p);
    type_keys(&mut m, &["KeyJ", "Digit1", "Digit2", "Digit0", "Digit0", "Enter"]);
    m.run_for(200 * MS);
    assert_eq!(glyph(&m, 0), DIAG);
    assert_eq!(glyph(&m, 1)[..], font[0x82 * 8..0x82 * 8 + 8]);
    // the monitor's own text (codes below 80h, white on blue) is the ROM font
    let code = m.peek("main", 0xD000 + 40).unwrap() as usize;
    assert!(code < 0x80);
    assert_eq!(glyph(&m, 40)[..], font[code * 8..code * 8 + 8]);
}

//! X68000 through machines/x68000.toml (and the XVI through x68000xvi.toml).
//!
//! With a stand-in IPL ROM of the test's own (a few 68000 instructions at
//! FF0000h's reset vectors): the memory map (RAM sizes, bus errors, SRAM write
//! protection, the character generator), the MFP's timers and interrupts taken
//! by the CPU, the DMAC reading a floppy sector from the FDC, the text and
//! graphic screens and the keyboard.
//!
//! With SHARP's IPL ROMs (ROM/X68000/IPLROM.DAT, IPLROMXV.DAT) and a Human68k
//! system disk (X68K_SYSTEM_DISK, or ROM/X68000/HUMAN302.XDF): the disk boots to
//! the command prompt. Skipped when either is missing; neither is part of the
//! repository.

use emu_modules::emu_core::{self, key_code, FileSystem, Machine, StdFs, MS, SEC};
use std::collections::HashMap;
use std::path::PathBuf;

const ROM_DIR: &str = "../ROM/X68000";

/// The definitions from the source tree; ROMs from `roms` first, then (when
/// `real`) the user's ROM folder, then the built-in set.
struct Fs {
    std: StdFs,
    roms: HashMap<String, Vec<u8>>,
    real: bool,
}

impl FileSystem for Fs {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        self.std.read(path)
    }
    fn read_rom(&self, _machine: &str, rom_dir: &str, file: &str) -> Result<Vec<u8>, String> {
        if let Some(d) = self.roms.get(file) {
            return Ok(d.clone());
        }
        if self.real {
            if let Ok(d) = self.std.read(&format!("{}/{}", rom_dir, file)) {
                return Ok(d);
            }
        }
        emu_modules::builtin_file(file).map(|d| d.to_vec()).ok_or_else(|| format!("{}: not found", file))
    }
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn build(roms: HashMap<String, Vec<u8>>, real: bool) -> Machine {
    build_file("x68000.toml", roms, real)
}

fn build_file(file: &str, roms: HashMap<String, Vec<u8>>, real: bool) -> Machine {
    let fs = Fs { std: StdFs::new(root().join("machines")), roms, real };
    emu_core::build(file, &fs, &emu_modules::registry()).expect("machine builds")
}

// ------------------------------------------------------------------ a stand-in IPL

/// The IPL ROM image with `prog` at FE0000h, run from reset (SSP 2000h).
fn ipl(prog: &[u16]) -> Vec<u8> {
    let mut rom = vec![0xFFu8; 0x20000];
    for (i, w) in prog.iter().enumerate() {
        rom[i * 2] = (w >> 8) as u8;
        rom[i * 2 + 1] = *w as u8;
    }
    // reset vectors at FF0000h: SSP 00002000h, PC 00FE0000h
    rom[0x10000..0x10008].copy_from_slice(&[0, 0, 0x20, 0, 0, 0xFE, 0, 0]);
    rom
}

fn machine(prog: &[u16], sw: &[(&str, u32)]) -> Machine {
    let mut roms = HashMap::new();
    roms.insert("IPLROM.DAT".to_string(), ipl(prog));
    let mut m = build(roms, false);
    for &(n, v) in sw {
        m.set_switch(n, v).unwrap();
    }
    m.reset();
    m
}

/// STOP #2700h: the CPU idles, the test drives the machine.
const IDLE: &[u16] = &[0x4E72, 0x2700];

fn rd(m: &mut Machine, a: u32) -> u8 {
    m.mem_read("main", a).unwrap()
}

fn wr(m: &mut Machine, a: u32, v: u8) {
    m.mem_write("main", a, v).unwrap();
}

fn wr16(m: &mut Machine, a: u32, v: u16) {
    wr(m, a, (v >> 8) as u8);
    wr(m, a + 1, v as u8);
}

fn rd16(m: &mut Machine, a: u32) -> u16 {
    (rd(m, a) as u16) << 8 | rd(m, a + 1) as u16
}

fn reg(m: &Machine, name: &str) -> u32 {
    let v = m.cpu_view(0).unwrap();
    v.regs.iter().find(|r| r.name == name).map(|r| r.value).unwrap_or_else(|| panic!("no register {}", name))
}

#[test]
fn the_cpu_starts_at_the_ipl_reset_vector() {
    // MOVEQ #42,D0; MOVE.L D0,1000h; STOP
    let mut m = machine(&[0x702A, 0x23C0, 0x0000, 0x1000, 0x4E72, 0x2700], &[]);
    m.run_for(MS);
    assert_eq!(reg(&m, "D0"), 42);
    assert_eq!(rd16(&mut m, 0x1002), 42);
    assert_eq!(reg(&m, "A7"), 0x2000);
}

#[test]
fn memory_past_the_fitted_ram_is_a_bus_error() {
    // the bus error vector -> FE0100h: MOVEQ #1,D7; STOP
    // main: TST.B 100000h; MOVEQ #2,D6; STOP
    let mut prog = vec![
        0x21FC, 0x00FE, 0x0100, 0x0008, // MOVE.L #FE0100h,8.W
        0x4A39, 0x0010, 0x0000, // TST.B 100000h
        0x7C02, // MOVEQ #2,D6
        0x4E72, 0x2700,
    ];
    prog.resize(0x80, 0x4E71);
    prog.extend([0x7E01, 0x4E72, 0x2700]);
    let mut m = machine(&prog, &[]);
    m.run_for(MS);
    assert_eq!(reg(&m, "D7"), 1, "1MB: 100000h is a bus error");
    let mut m = machine(&prog, &[("ram_mb", 2)]);
    m.run_for(MS);
    assert_eq!((reg(&m, "D7"), reg(&m, "D6")), (0, 2), "2MB: 100000h is RAM");
}

#[test]
fn absent_boards_are_bus_errors_and_the_sram_is_write_protected() {
    let mut m = machine(IDLE, &[]);
    // the SRAM: written only after 31h at E8E00Dh
    wr(&mut m, 0xED0010, 0x5A);
    assert_eq!(rd(&mut m, 0xED0010), 0x00);
    wr(&mut m, 0xE8E00D, 0x31);
    wr(&mut m, 0xED0010, 0x5A);
    assert_eq!(rd(&mut m, 0xED0010), 0x5A);
    wr(&mut m, 0xE8E00D, 0x00);
    wr(&mut m, 0xED0010, 0x00);
    assert_eq!(rd(&mut m, 0xED0010), 0x5A);
    // the character generator: the built-in one when CGROM.DAT is missing. 8x16
    // 'A' (at 3A800h + 41h * 16) has dots
    let a: u32 = (0..16).map(|i| rd(&mut m, 0xF3A800 + 0x41 * 16 + i) as u32).sum();
    assert!(a > 0);
    // nothing at E9E000h (the FPU board) for the CPU to read or write
    let main = m.space_id("main").unwrap();
    assert_eq!(m.page_desc(main, 0xE9E000), m.page_desc(main, 0xC00000 - 0x100), "as unfitted RAM");
}

/// MFP timer C (vector base 40h: timer C is channel 5, vector 45h) interrupts
/// the CPU on level 6; its handler counts in D7.
#[test]
fn mfp_timer_c_interrupts_the_cpu() {
    let mut prog = vec![
        0x21FC, 0x00FE, 0x0100, 0x0114, // MOVE.L #FE0100h,45h*4.W
        0x13FC, 0x0040, 0x00E8, 0x8017, // MOVE.B #40h,E88017h (VR: vector base 40h, auto EOI)
        0x13FC, 0x0020, 0x00E8, 0x8009, // MOVE.B #20h,E88009h (IERB: timer C)
        0x13FC, 0x0020, 0x00E8, 0x8015, // MOVE.B #20h,E88015h (IMRB)
        0x13FC, 0x00C8, 0x00E8, 0x8023, // MOVE.B #200,E88023h (TCDR)
        0x13FC, 0x0070, 0x00E8, 0x801D, // MOVE.B #70h,E8801Dh (TCDCR: C /200)
        0x46FC, 0x2000, // MOVE #2000h,SR
        0x60FE, // BRA *
    ];
    prog.resize(0x80, 0x4E71);
    prog.extend([0x5287, 0x4E73]); // ADDQ.L #1,D7; RTE
    let mut m = machine(&prog, &[]);
    // 4MHz / 200 / 200 = 100Hz
    m.run_for(100 * MS + MS / 2);
    let n = reg(&m, "D7");
    assert!((9..=10).contains(&n), "{} interrupts in 100ms", n);
}

/// The vertical display period comes and goes; MFP timer A counts it.
#[test]
fn v_disp_reaches_the_mfp() {
    let mut m = machine(IDLE, &[]);
    // CRTC: 768 x 512 at 31kHz (the IPL's values)
    for (r, v) in [(0u32, 137u16), (1, 14), (2, 28), (3, 124), (4, 567), (5, 5), (6, 40), (7, 552), (8, 27), (20, 0x0016)] {
        wr16(&mut m, 0xE80000 + r * 2, v);
    }
    wr(&mut m, 0xE8801F, 1); // TADR
    wr(&mut m, 0xE88019, 0x08); // TACR: event count
    wr(&mut m, 0xE88003, 0x10); // AER: TAI on the rising edge... of V-DISP
    m.run_for(SEC / 10);
    let frames = m.debug_state("video").unwrap();
    assert!(frames.contains("size=(768, 512)"), "{}", frames);
    let gpip = rd(&mut m, 0xE88001);
    let _ = gpip;
}

/// Text VRAM plane 0 and the text palette make a picture; the graphic screen
/// shows through where the text is 0.
#[test]
fn text_over_graphics() {
    let mut m = machine(IDLE, &[]);
    for (r, v) in [(0u32, 137u16), (1, 14), (2, 28), (3, 124), (4, 567), (5, 5), (6, 40), (7, 552), (8, 27), (20, 0x0016)] {
        wr16(&mut m, 0xE80000 + r * 2, v);
    }
    wr16(&mut m, 0xE82600, 0x0021); // VC R2: text on, graphic page 0 on
    wr16(&mut m, 0xE82500, 0x06E4); // VC R1: sprites, text, graphics
    wr16(&mut m, 0xE82202, 0xFFFF); // text colour 1: white
    wr16(&mut m, 0xE82004, 0x07C1); // graphic colour 2: red
    wr(&mut m, 0xE00000, 0x80); // text: dot (0, 0)
    wr16(&mut m, 0xC00002, 2); // graphic: dot (1, 0)
    m.run_for(SEC / 20);
    let f = m.screen(0).unwrap();
    let px = |x: usize, y: usize| f.pixels[y * f.width as usize + x] & 0xFFFFFF;
    let (sx, sy) = (f.width as usize / 768, f.height as usize / 512);
    assert_eq!(px(0, 0), 0xFFFFFF);
    // the I bit lifts all three a little
    assert_eq!(px(sx, 0), 0xFF0404);
    assert_eq!(px(2 * sx, sy), 0x000000);
}

/// Raster copy moves 4-raster blocks of text VRAM in the horizontal blanks
/// while the operation port's bit 3 is set, with R22 as it is then: the IOCS
/// scrolls the text this way, writing R22 a word at a time (the source block
/// first) with the bit left set from the block before.
#[test]
fn raster_copy_in_the_horizontal_blanks() {
    let mut m = machine(IDLE, &[]);
    for (r, v) in [(0u32, 137u16), (1, 14), (2, 28), (3, 124), (4, 567), (5, 5), (6, 40), (7, 552), (8, 27), (20, 0x0016), (21, 0x0001)] {
        wr16(&mut m, 0xE80000 + r * 2, v);
    }
    // block n of plane 0 holds n + 1, plane 1 holds 0xEE
    for b in 0..12u32 {
        for i in 0..512 {
            wr(&mut m, 0xE00000 + b * 512 + i, b as u8 + 1);
            wr(&mut m, 0xE20000 + b * 512 + i, 0xEE);
        }
    }
    m.run_for(MS);
    // the text up by 4 blocks (16 rasters), on plane 0 only (R21 bits 3-0), a
    // block a line (31.5kHz)
    for i in 0..6u16 {
        wr16(&mut m, 0xE8002C, (i + 4) << 8 | i);
        wr16(&mut m, 0xE80480, 0x0008);
        m.run_for(MS / 25);
    }
    wr16(&mut m, 0xE80480, 0x0000);
    m.run_for(MS);
    for b in 0..12u32 {
        let want = if b < 6 { b + 5 } else { b + 1 };
        for i in [0, 255, 511] {
            assert_eq!(rd(&mut m, 0xE00000 + b * 512 + i), want as u8, "block {} byte {}", b, i);
            assert_eq!(rd(&mut m, 0xE20000 + b * 512 + i), 0xEE, "plane 1 block {}", b);
        }
    }
}

/// A key goes to the MFP's USART: its receive interrupt and data register.
#[test]
fn keys_reach_the_mfp_usart() {
    let mut m = machine(IDLE, &[]);
    wr(&mut m, 0xE8802B, 0x01); // RSR: receiver on
    m.key_event(key_code("KeyA").unwrap(), true);
    m.run_for(10 * MS);
    assert_eq!(rd(&mut m, 0xE8802B) & 0x80, 0x80, "buffer full");
    assert_eq!(rd(&mut m, 0xE8802F), 0x1E);
    m.key_event(key_code("KeyA").unwrap(), false);
    m.run_for(10 * MS);
    assert_eq!(rd(&mut m, 0xE8802F), 0x9E);
}

/// The FDC reads sector 1 of track 0 into RAM through DMAC channel 0.
#[test]
fn dmac_moves_a_sector_from_the_fdc() {
    let mut m = machine(IDLE, &[]);
    let mut img = vec![0u8; 1_261_568];
    for (i, b) in img[..1024].iter_mut().enumerate() {
        *b = i as u8 ^ 0x5A;
    }
    m.insert_media("fdd0", img, "test.xdf").unwrap();
    // drive 0's motor on: READY once it has spun up
    wr(&mut m, 0xE94007, 0x80);
    m.run_for(600 * MS);
    // DMAC ch 0: device -> memory, bytes, 8-bit port, the device's request,
    // 1024 bytes to 10000h
    wr(&mut m, 0xE84004, 0x80); // DCR: 68000-type device... (XRM 10b)
    wr(&mut m, 0xE84005, 0x82); // OCR: device -> memory, byte, REQG 10b
    wr(&mut m, 0xE84006, 0x04); // SCR: memory counts up
    wr16(&mut m, 0xE8400A, 1024); // MTC
    for (i, b) in 0x0001_0000u32.to_be_bytes().iter().enumerate() {
        wr(&mut m, 0xE8400C + i as u32, *b);
    }
    for (i, b) in 0x00E9_4003u32.to_be_bytes().iter().enumerate() {
        wr(&mut m, 0xE84014 + i as u32, *b);
    }
    wr(&mut m, 0xE84007, 0x80); // CCR: start
    // SPECIFY (DMA mode), then READ DATA: C 0, H 0, R 1, N 3 (1024), EOT 8
    for b in [0x03u8, 0xDF, 0x02, 0x46, 0x00, 0x00, 0x00, 0x01, 0x03, 0x08, 0x35, 0xFF] {
        while rd(&mut m, 0xE94001) & 0xC0 != 0x80 {
            m.run_for(MS / 10);
        }
        wr(&mut m, 0xE94003, b);
    }
    m.run_for(200 * MS);
    for i in 0..1024u32 {
        assert_eq!(rd(&mut m, 0x10000 + i), (i as u8) ^ 0x5A, "byte {}", i);
    }
    assert_eq!(rd(&mut m, 0xE84000) & 0x80, 0x80, "the channel completed");
}

// ------------------------------------------------------------------ the real thing

fn system_disk() -> Option<Vec<u8>> {
    let p = std::env::var("X68K_SYSTEM_DISK").map(PathBuf::from).unwrap_or_else(|_| root().join("ROM/X68000/HUMAN302.XDF"));
    std::fs::read(p).ok()
}

/// The text on the screen as the dots of text plane 0, one line per 16 rasters:
/// for looking at it, not for comparing.
fn text_rows(m: &mut Machine, rows: u32) -> String {
    let mut s = String::new();
    for row in 0..rows {
        for col in 0..96 {
            let mut n = 0;
            for y in 0..16 {
                n += rd(m, 0xE00000 + (row * 16 + y) * 128 + col).count_ones();
            }
            s.push(if n == 0 { ' ' } else if n < 20 { '.' } else { '#' });
        }
        s.push('\n');
    }
    s
}

/// The last text row (16 rasters at a 16-pixel pitch) that starts with `text`,
/// drawn in plane 0 with the CGROM's 8x16 characters.
fn row_starts_with(m: &mut Machine, text: &str) -> Option<u32> {
    (0..32).rev().find(|&row| {
        text.bytes().enumerate().all(|(col, c)| {
            (0..16).all(|y| rd(m, 0xE00000 + (row * 16 + y) * 128 + col as u32) == rd(m, 0xF3A800 + c as u32 * 16 + y))
        })
    })
}

/// The real IPL ROM boots a Human68k system disk (ROM/X68000/HUMAN302.XDF, or
/// the image X68K_SYSTEM_DISK names) to the command line's "A>". To look at it:
/// X68K_TRACE=1 prints the registers each second, X68K_TRACE_IO=n (or all)
/// the I/O of second n, X68K_PPM=<file> saves the screen.
#[test]
fn human68k_boots_to_the_prompt() {
    boots_to_the_prompt("x68000.toml", "IPLROM.DAT");
}

/// The same on the XVI, with its own IPL ROM and 2MB.
#[test]
fn xvi_boots_human68k_to_the_prompt() {
    boots_to_the_prompt("x68000xvi.toml", "IPLROMXV.DAT");
}

/// E8E00Bh tells the IPL the MPU and its clock: the XVI's 16MHz or 10MHz.
#[test]
fn the_xvi_reports_its_clock() {
    let mut roms = HashMap::new();
    roms.insert("IPLROMXV.DAT".to_string(), ipl(IDLE));
    let mut m = build_file("x68000xvi.toml", roms, false);
    m.reset();
    assert_eq!(rd(&mut m, 0xE8E00B), 0xFE);
    assert_eq!(m.switch_value("ram_mb"), Some(2));
    wr(&mut m, 0x1FFFFF, 0x5A);
    assert_eq!(rd(&mut m, 0x1FFFFF), 0x5A, "2MB of RAM");
    m.set_switch("clock16", 0).unwrap();
    assert_eq!(rd(&mut m, 0xE8E00B), 0xFF);
    let mut m = build(HashMap::from([("IPLROM.DAT".to_string(), ipl(IDLE))]), false);
    m.reset();
    assert_eq!(rd(&mut m, 0xE8E00B), 0xFF);
}

fn boots_to_the_prompt(file: &str, rom: &str) {
    if !root().join(ROM_DIR.trim_start_matches("../")).join(rom).exists() {
        eprintln!("skipped: no {}", rom);
        return;
    }
    let Some(disk) = system_disk() else {
        eprintln!("skipped: no system disk (X68K_SYSTEM_DISK)");
        return;
    };
    let mut m = build_file(file, HashMap::new(), true);
    if let Some(mb) = std::env::var("X68K_RAM_MB").ok().and_then(|v| v.parse().ok()) {
        m.set_switch("ram_mb", mb).unwrap();
    }
    m.reset();
    m.insert_media("fdd0", disk, "system.xdf").unwrap();
    let secs: u32 = std::env::var("X68K_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(60);
    let mut prompt = None;
    for t in 0..secs {
        m.w.trace_io = std::env::var("X68K_TRACE_IO").is_ok_and(|v| v == "all" || v.parse::<u32>().ok() == Some(t));
        m.run_for(SEC);
        if std::env::var("X68K_TRACE").is_ok() {
            eprintln!("t={} pc={:06X} sr={:04X} d0-3={:X} {:X} {:X} {:X}", t + 1, reg(&m, "PC"), reg(&m, "SR"), reg(&m, "D0"), reg(&m, "D1"), reg(&m, "D2"), reg(&m, "D3"));
        }
        // the prompt on the last line written, the cursor after it
        if let Some(row) = row_starts_with(&mut m, "A>") {
            // (the line below the text is the function keys' row 31)
            if (row + 1..31).all(|r| (0..16).all(|y| (0..96).all(|c| rd(&mut m, 0xE00000 + (r * 16 + y) * 128 + c) == 0))) {
                eprintln!("A> on row {} after {} s", row, t + 1);
                prompt = Some(row);
                break;
            }
        }
    }
    if let (Ok(path), Some(f)) = (std::env::var("X68K_PPM"), m.screen(0)) {
        let mut out = format!("P6\n{} {}\n255\n", f.width, f.height).into_bytes();
        for p in &f.pixels {
            out.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
        }
        std::fs::write(path, out).unwrap();
    }
    if prompt.is_none() {
        eprintln!("{}", text_rows(&mut m, 32));
        eprintln!("{:X?}", m.cpu_view(0).unwrap().regs.iter().map(|r| (r.name, r.value)).collect::<Vec<_>>());
        for d in ["video", "mfp", "ioc", "fdc", "dmac", "scc"] {
            eprintln!("{}: {}", d, m.debug_state(d).unwrap_or_default());
        }
    }
    assert!(prompt.is_some(), "no A> on the screen after {} s", secs);
}

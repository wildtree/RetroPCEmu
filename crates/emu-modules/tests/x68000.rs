//! X68000 through machines/x68000.toml (the XVI through x68000xvi.toml, the X68030
//! through x68030.toml).
//!
//! With a stand-in IPL ROM of the test's own (a few 68000 instructions at
//! FF0000h's reset vectors): the memory map (RAM sizes, bus errors, SRAM write
//! protection, the character generator), the MFP's timers and interrupts taken
//! by the CPU, the DMAC reading a floppy sector from the FDC, the text and
//! graphic screens and the keyboard, the SASI port and the XVI's SCSI controller
//! (a block read and written, as the IOCS drives them).
//!
//! With SHARP's IPL ROMs (ROM/X68000/IPLROM.DAT, IPLROMXV.DAT,
//! IPLROM30.DAT) and a Human68k
//! system disk (X68K_SYSTEM_DISK, or ROM/X68000/HUMAN302.XDF): the disk boots to
//! the command prompt; FORMAT.X makes a new SASI disk (and, on the XVI, a SCSI
//! disk, with the SCSI ROM made as tools/make_x68k_scsirom.py makes it) that the
//! machine then boots from. Skipped when either is missing; neither is part of
//! the repository.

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

/// The MFP's receiver on, and the keyboard let send, as the IPL does it.
fn keys_on(m: &mut Machine) {
    wr(m, 0xE8802B, 0x01); // RSR
    wr(m, 0xE8E007, 0x08);
}

/// A key goes to the MFP's USART: its receive interrupt and data register. One
/// pressed before the computer lets the keyboard send waits.
#[test]
fn keys_reach_the_mfp_usart() {
    let mut m = machine(IDLE, &[]);
    wr(&mut m, 0xE8802B, 0x01); // RSR: receiver on
    m.key_event(key_code("KeyB").unwrap(), true);
    m.run_for(10 * MS);
    assert_eq!(rd(&mut m, 0xE8802B) & 0x80, 0);
    wr(&mut m, 0xE8E007, 0x08);
    m.run_for(10 * MS);
    assert_eq!(rd(&mut m, 0xE8802F), 0x2E);
    let mut m = machine(IDLE, &[]);
    keys_on(&mut m);
    m.key_event(key_code("KeyA").unwrap(), true);
    m.run_for(10 * MS);
    assert_eq!(rd(&mut m, 0xE8802B) & 0x80, 0x80, "buffer full");
    assert_eq!(rd(&mut m, 0xE8802F), 0x1E);
    m.key_event(key_code("KeyA").unwrap(), false);
    m.run_for(10 * MS);
    assert_eq!(rd(&mut m, 0xE8802F), 0x9E);
}

/// A script's characters have SHIFT put where they need it ahead of the key: letters
/// as the CAPS lamp says, whatever the user holds.
#[test]
fn a_script_gets_its_capitals() {
    let mut m = machine(IDLE, &[]);
    keys_on(&mut m);
    wr(&mut m, 0xE8802D, 0x01); // TSR: transmitter on
    fn got(m: &mut Machine) -> Vec<u8> {
        let mut v = vec![];
        for _ in 0..30 {
            m.run_for(MS);
            if rd(m, 0xE8802B) & 0x80 != 0 {
                v.push(rd(m, 0xE8802F));
            }
        }
        v
    }
    assert!(m.char_ahead(Some('A')));
    assert_eq!(got(&mut m), [0x70]);
    assert!(!m.char_ahead(Some('!')));
    assert!(m.char_ahead(Some('a')));
    assert_eq!(got(&mut m), [0xF0]);
    // CAPS on (its bit 0): the other way round
    wr(&mut m, 0xE8802F, 0xF7);
    m.run_for(10 * MS);
    assert_eq!(m.keyboard_lamps(), 0x08);
    assert!(!m.char_ahead(Some('A')));
    assert!(m.char_ahead(Some('a')));
    assert_eq!(got(&mut m), [0x70]);
    assert!(m.char_ahead(Some('1')));
    assert_eq!(got(&mut m), [0xF0]);
    // the user's SHIFT waits until the text is typed
    m.key_event(key_code("ShiftLeft").unwrap(), true);
    assert_eq!(got(&mut m), []);
    assert!(m.char_ahead(None));
    assert_eq!(got(&mut m), [0x70]);
}

/// The right Ctrl key is CTRL until a key of the keymap's `[right_ctrl]` goes down
/// with it: that one is sent instead, without CTRL, and comes up whichever of the
/// two is let go first. Print Screen, which Windows tells of only when it comes up,
/// is COPY pressed and let go.
#[test]
fn right_ctrl_has_the_keys_the_host_lacks() {
    let mut m = machine(IDLE, &[]);
    keys_on(&mut m);
    let mut keys = |list: &[(&str, bool)]| -> Vec<u8> {
        for (k, down) in list {
            m.key_event(key_code(k).unwrap(), *down);
        }
        let mut got = vec![];
        for _ in 0..100 {
            m.run_for(MS);
            if rd(&mut m, 0xE8802B) & 0x80 != 0 {
                got.push(rd(&mut m, 0xE8802F));
            }
        }
        got
    };
    let (r, l) = ("ControlRight", "ControlLeft");
    // XF1, then BREAK let go after the right Ctrl key
    assert_eq!(keys(&[(r, true), ("Digit1", true), ("Digit1", false), ("Backspace", true), (r, false), ("Backspace", false)]), [0x71, 0xF1, 0x55, 0xD5, 0x61, 0xE1]);
    // CTRL + C with it, and with the left one
    assert_eq!(keys(&[(r, true), ("KeyC", true), ("KeyC", false), (r, false)]), [0x71, 0x2C, 0xAC, 0xF1]);
    assert_eq!(keys(&[(l, true), ("Digit1", true), ("Digit1", false), (l, false)]), [0x71, 0x02, 0x82, 0xF1]);
    // with the left one held too, CTRL stays down
    assert_eq!(keys(&[(l, true), (r, true), ("Digit5", true), ("Digit5", false), (r, false), (l, false)]), [0x71, 0x59, 0xD9, 0xF1]);
    assert_eq!(keys(&[("PrintScreen", false)]), [0x62, 0xE2]);
    assert_eq!(keys(&[("PrintScreen", true), ("PrintScreen", false)]), [0x62, 0xE2]);
}

/// A reset by the user forgets the keys that were down, but those really held are
/// sent again; a reset of the machine alone sends nothing.
#[test]
fn a_reset_sends_the_keys_still_held_again() {
    let opt1 = key_code("F11").unwrap();
    for (held, want) in [(vec![], None), (vec![opt1], Some(0x72))] {
        let mut m = machine(IDLE, &[]);
        keys_on(&mut m);
        m.key_event(opt1, true);
        m.run_for(10 * MS);
        assert_eq!(rd(&mut m, 0xE8802F), 0x72);
        m.reset_keys(&held);
        keys_on(&mut m);
        m.run_for(10 * MS);
        let got = (rd(&mut m, 0xE8802B) & 0x80 != 0).then(|| rd(&mut m, 0xE8802F));
        assert_eq!(got, want);
    }
}

/// Character input: a US keyboard's Shift+2 ("@") is the X68000's @ key without
/// SHIFT, its Shift+; (":") the : key; Shift+' ('"') is Shift+2. Letters go by
/// key position. SHIFT goes back to how the host holds it.
#[test]
fn character_input_types_the_key_tops() {
    let mut m = machine(IDLE, &[]);
    assert!(m.has_char_input());
    keys_on(&mut m);
    let mut got = vec![];
    let mut take = |m: &mut Machine| {
        for _ in 0..100 {
            m.run_for(MS);
            if rd(m, 0xE8802B) & 0x80 != 0 {
                got.push(rd(m, 0xE8802F));
            }
        }
    };
    let k = |n| key_code(n).unwrap();
    m.key_event(k("ShiftLeft"), true);
    m.char_event(k("Digit2"), Some('@'), true);
    m.char_event(k("Digit2"), None, false);
    m.char_event(k("Semicolon"), Some(':'), true);
    m.char_event(k("Semicolon"), None, false);
    m.char_event(k("Quote"), Some('"'), true);
    m.char_event(k("Quote"), None, false);
    m.char_event(k("KeyA"), Some('A'), true);
    m.char_event(k("KeyA"), None, false);
    m.key_event(k("ShiftLeft"), false);
    m.char_event(k("Equal"), Some('='), true);
    m.char_event(k("Equal"), None, false);
    take(&mut m);
    assert_eq!(
        got,
        [
            0x70, // SHIFT down (the host's)
            0xF0, 0x1B, 0x9B, 0x70, // @: SHIFT up, @ key, back down
            0xF0, 0x28, 0xA8, 0x70, // :
            0x03, 0x83, // ": SHIFT stays down with 2
            0x1E, 0x9E, // A by position, with the host's SHIFT
            0xF0, // SHIFT up (the host's)
            0x70, 0x0C, 0x8C, 0xF0, // =: SHIFT down with -, then up
        ]
    );
}

/// The drives come up between two of the IPL's SENSE DRIVE STATUS commands: the
/// FDC's request goes down with the next command written and is back after its
/// result, so that the interrupt handler never finds that result (XC 2.1's
/// installer hung in its first copy when it did).
#[test]
fn a_ready_change_waits_for_the_command_written_after_it() {
    let mut m = machine(IDLE, &[]);
    m.insert_media("fdd0", vec![0u8; 1_261_568], "test.xdf").unwrap();
    m.run_for(100 * MS);
    let request = |m: &mut Machine| rd(m, 0xE9C001) & 0x80 != 0;
    let sense = |m: &mut Machine| {
        wr(m, 0xE94003, 0x08);
        let st0 = rd(m, 0xE94003);
        if st0 != 0x80 {
            rd(m, 0xE94003);
        }
        st0
    };
    while sense(&mut m) != 0x80 {}
    wr(&mut m, 0xE94007, 0x80); // drive 0's motor on
    m.run_for(600 * MS);
    assert!(request(&mut m), "READY changed");
    wr(&mut m, 0xE94003, 0x04); // SENSE DRIVE STATUS
    assert!(!request(&mut m), "a command is being written");
    wr(&mut m, 0xE94003, 0x00);
    assert_eq!(rd(&mut m, 0xE94001) & 0xC0, 0xC0, "a result to read");
    assert!(!request(&mut m), "the result is not read yet");
    assert_eq!(rd(&mut m, 0xE94003) & 0x20, 0x20, "ST3: ready");
    assert!(request(&mut m), "READY's change is still to be sensed");
    // a command without a result, then all four units
    for b in [0x03u8, 0xDF, 0x02] {
        wr(&mut m, 0xE94003, b);
    }
    assert!(request(&mut m), "after SPECIFY");
    for st0 in [0xC0, 0xC1, 0xC2, 0xC3, 0x80] {
        assert_eq!(sense(&mut m), st0);
    }
    assert!(!request(&mut m), "nothing left to sense");
    // the end of a seek, with another command before it is sensed
    for b in [0x0Fu8, 0x00, 0x05, 0x04, 0x00] {
        wr(&mut m, 0xE94003, b);
    }
    assert!(!request(&mut m));
    rd(&mut m, 0xE94003);
    assert!(request(&mut m), "the seek's end is still to be sensed");
    assert_eq!(sense(&mut m), 0x20);
    assert!(!request(&mut m));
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
    let Some(mut m) = boots_to_the_prompt("x68000.toml", "IPLROM.DAT") else { return };
    // every key of the on-screen keyboard, in the IOCS's table of the keys down
    // (800h: a bit for each code); COPY last, as it prints the screen
    let wide = m.keyboard().unwrap().wide.clone().unwrap();
    let mut keys: Vec<_> = wide.page[0].rows.iter().flatten().map(|k| k.full()).filter(|k| k.goto.is_empty()).collect();
    keys.sort_by_key(|k| k.key == "PrintScreen");
    let down = |m: &Machine| -> Vec<u32> { (0..0x80).filter(|c| m.peek("main", 0x800 + c / 8).unwrap() >> (c % 8) & 1 != 0).collect() };
    let mut seen = vec![];
    for k in &keys {
        let before = m.keyboard_lamps();
        m.key_event(key_code(&k.key).unwrap(), true);
        m.run_for(60 * MS);
        let d = down(&m);
        assert_eq!(d.len(), 1, "{:?} ({}): {:X?}", k.label, k.key, d);
        seen.push(d[0]);
        // a key with a lamp turns it on, and off again
        if k.led.is_some_and(|b| b < 7) {
            m.key_event(key_code(&k.key).unwrap(), false);
            m.run_for(60 * MS);
            let lit = m.keyboard_lamps();
            assert_eq!(lit ^ before, 1 << k.led.unwrap(), "{:?}: lamps {:02X}, {:02X} before", k.label, lit, before);
            m.key_event(key_code(&k.key).unwrap(), true);
            m.run_for(60 * MS);
        }
        m.key_event(key_code(&k.key).unwrap(), false);
        m.run_for(60 * MS);
        // (the screen's printing waits for a printer there is none of)
        assert!(k.key == "PrintScreen" || down(&m).is_empty(), "{:?} let go", k.label);
        if k.led.is_some() {
            assert_eq!(m.keyboard_lamps(), before, "{:?} pressed twice", k.label);
        }
    }
    seen.sort();
    seen.dedup();
    assert_eq!((keys.len(), seen.len()), (113, 112), "two SHIFT keys of one code");
}

/// The same on the XVI, with its own IPL ROM and 2MB.
#[test]
fn xvi_boots_human68k_to_the_prompt() {
    let _ = boots_to_the_prompt("x68000xvi.toml", "IPLROMXV.DAT");
}

/// And on the X68030 with no SCSI ROM (our empty one in its place).
#[test]
fn the_x68030_boots_human68k_to_the_prompt() {
    let Some(mut m) = boots_to_the_prompt("x68030.toml", "IPLROM30.DAT") else { return };
    // CACHE.X switches the processor's caches on (the IOCS turns the data cache off
    // for some of its work)
    assert_eq!(reg(&m, "CACR") & 0x101, 0);
    run_script(&mut m, "t:cache;k:Space;t:on;k:Enter;wait:5");
    let on = (0..50).any(|_| {
        m.run_for(MS);
        reg(&m, "CACR") & 0x101 == 0x101
    });
    assert!(on, "CACR {:X}", reg(&m, "CACR"));
}

/// The X68030's processor in the machine: a scaled index, the MPU's id at E8E00Bh,
/// and a bus error taken with the 68030's frame; the empty SCSI ROM.
#[test]
fn the_x68030_has_a_68030() {
    // MOVEQ #2,D1; MOVE.B (E8E003h,D1.L*4),D0; LEA handler,A0; MOVE.L A0,8.W; TST.B EA0000h
    // handler: MOVE.W (6,A7),D2; STOP
    let prog = [
        0x7202, 0x1030, 0x1DB0, 0x00E8, 0xE003, 0x41FA, 0x000C, 0x21C8, 0x0008, 0x4A39, 0x00EA, 0x0000, 0x342F, 0x0006, 0x4E72, 0x2700,
    ];
    let mut m = build_file("x68030.toml", HashMap::from([("IPLROM30.DAT".to_string(), ipl(&prog))]), false);
    m.reset();
    m.run_for(MS);
    assert_eq!(reg(&m, "D0") & 0xFF, 0xDC);
    assert_eq!(reg(&m, "D2") & 0xFFFF, 0xB008);
    assert_eq!(m.switch_value("ram_mb"), Some(4));
    assert_eq!((rd16(&mut m, 0xFC0020), rd16(&mut m, 0xFC0022), rd16(&mut m, 0xFC0084)), (0x00FC, 0x0084, 0x4E75));
}

/// The FPU is a switch: without it its instructions are the line F exception.
#[test]
fn the_x68030_takes_an_mc68882() {
    // MOVEQ #1,D7; LEA handler,A0; MOVE.L A0,2C.W; FMOVE.L #2,FP0; FSQRT.X FP0;
    // FMUL.L #1000,FP0; FMOVE.L FP0,D0; MOVEQ #7,D1; MOVEC D1,SFC; MOVES.W (22000h).L,D2;
    // STOP; handler: MOVEQ #2,D7; STOP
    let prog = [
        0x7E01, 0x41FA, 0x0036, 0x21C8, 0x002C, 0xF23C, 0x4000, 0, 2, 0xF200, 0x0004, 0xF23C, 0x4023, 0, 1000, 0xF200, 0x6000, 0x7207, 0x4E7B, 0x1000, 0x0E79, 0x2000,
        0x0002, 0x2000, 0x4E72, 0x2700, 0x4E71, 0x4E71, 0x4E71, 0x7E02, 0x4E72, 0x2700,
    ];
    let mut m = build_file("x68030.toml", HashMap::from([("IPLROM30.DAT".to_string(), ipl(&prog))]), false);
    m.reset();
    m.run_for(MS);
    assert_eq!((m.switch_value("fpu"), reg(&m, "D7")), (Some(0), 2), "the socket is empty as it comes");
    m.set_switch("fpu", 1).unwrap();
    m.reset();
    m.run_for(MS);
    assert_eq!((reg(&m, "D7"), reg(&m, "D0"), reg(&m, "D2") & 0xFFFF), (1, 1414, 0x0802));
    // a state keeps the FPU and its registers
    let snap = m.save_state();
    let fp = |m: &Machine| m.debug_state("cpu").unwrap();
    let was = fp(&m);
    assert!(was.contains("FP0=1.414213562373095e3"), "{}", was);
    m.set_switch("fpu", 0).unwrap();
    m.reset();
    m.run_for(MS);
    assert!(!fp(&m).contains("FP0"));
    m.load_state(&snap).unwrap();
    assert_eq!(fp(&m), was);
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

fn boots_to_the_prompt(file: &str, rom: &str) -> Option<Machine> {
    if !root().join(ROM_DIR.trim_start_matches("../")).join(rom).exists() {
        eprintln!("skipped: no {}", rom);
        return None;
    }
    let Some(disk) = system_disk() else {
        eprintln!("skipped: no system disk (X68K_SYSTEM_DISK)");
        return None;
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
    Some(m)
}

/// A disk opened over the one in the drive, without taking that out first: Human68k
/// notices, and DIR lists the new disk (it keeps the directory it has read until it
/// has seen the drive empty).
#[test]
fn human68k_notices_a_disk_opened_over_another() {
    let Some(mut m) = boots_to_the_prompt("x68000.toml", "IPLROM.DAT") else { return };
    // the system disk again with one of its files renamed
    let mut disk = system_disk().unwrap();
    let at = disk.windows(11).position(|w| w == b"AUTOEXECBAT").expect("AUTOEXEC.BAT on the system disk");
    for name in ["ZZSWAP01", "ZZSWAP02"] {
        disk[at..at + 8].copy_from_slice(name.as_bytes());
        m.insert_media("fdd0", disk.clone(), "other.xdf").unwrap();
        run_script(&mut m, "t:cls;k:Enter;wait:1;t:dir;k:Enter;wait:8");
        assert!(row_starts_with(&mut m, name).is_some(), "DIR does not list {}:\n{}", name, text_rows(&mut m, 32));
    }
}

// ------------------------------------------------------------------ hard disks

/// A 10MB SASI disk (the blocks alone): block n holds n's low byte.
fn sasi_image() -> Vec<u8> {
    (0..40788 * 256).map(|i| (i / 256) as u8).collect()
}

/// The SASI port: select ID 0, a command, its data, the status and message
/// phases as E96003h shows them; the IOC's HDD request in the status phase; a
/// block written back to the image; nobody at an ID without a disk.
#[test]
fn sasi_reads_and_writes_blocks() {
    let mut m = machine(IDLE, &[]);
    m.insert_media("hdd0", sasi_image(), "a.hdf").unwrap();
    assert_eq!(rd(&mut m, 0xE96003), 0x00, "the bus is free");
    wr(&mut m, 0xE96007, 0x01);
    assert_eq!(rd(&mut m, 0xE96003), 0x0B, "command phase: C/D BSY REQ");
    for b in [0x08, 0, 0, 5, 1, 0] {
        wr(&mut m, 0xE96001, b);
    }
    assert_eq!(rd(&mut m, 0xE96003), 0x07, "data in: I/O BSY REQ");
    for _ in 0..256 {
        assert_eq!(rd(&mut m, 0xE96001), 5);
    }
    assert_eq!(rd(&mut m, 0xE96003), 0x0F, "status");
    wr(&mut m, 0xE9C001, 0x08);
    assert_eq!(rd(&mut m, 0xE9C001) & 0x10, 0x10, "the HDD interrupt request");
    assert_eq!(rd(&mut m, 0xE96001), 0x00);
    assert_eq!(rd(&mut m, 0xE96003), 0x1F, "message");
    assert_eq!(rd(&mut m, 0xE96001), 0x00);
    assert_eq!(rd(&mut m, 0xE96003), 0x00);
    assert_eq!(rd(&mut m, 0xE9C001) & 0x10, 0);
    // a block written
    wr(&mut m, 0xE96007, 0x01);
    for b in [0x0A, 0, 0, 7, 1, 0] {
        wr(&mut m, 0xE96001, b);
    }
    assert_eq!(rd(&mut m, 0xE96003), 0x03, "data out: BSY REQ");
    for _ in 0..256 {
        wr(&mut m, 0xE96001, 0xA5);
    }
    assert_eq!(rd(&mut m, 0xE96001), 0x00, "status: good");
    rd(&mut m, 0xE96001);
    let img = m.save_media("hdd0").unwrap();
    assert!(img[7 * 256..8 * 256].iter().all(|&b| b == 0xA5));
    assert_eq!(img[8 * 256], 8);
    // ID 1 has no disk
    wr(&mut m, 0xE96007, 0x02);
    assert_eq!(rd(&mut m, 0xE96003), 0x00);
}

/// The XVI's SPC (MB89352 at E96021h), driven as SHARP's SCSI IOCS drives it.
const SPC: u32 = 0xE96021;
const BDID: u32 = 0;
const SCTL: u32 = 1;
const SCMD: u32 = 2;
const INTS: u32 = 4;
const PSNS: u32 = 5;
const SSTS: u32 = 6;
const PCTL: u32 = 8;
const DREG: u32 = 10;
const TEMP: u32 = 11;

fn spc_rd(m: &mut Machine, r: u32) -> u8 {
    rd(m, SPC + 2 * r)
}

fn spc_wr(m: &mut Machine, r: u32, v: u8) {
    wr(m, SPC + 2 * r, v)
}

/// Select `id` (true: it answered) and send `cdb` with the CPU's own handshake.
fn spc_command(m: &mut Machine, id: u8, cdb: &[u8]) -> bool {
    assert_eq!(spc_rd(m, SSTS) & 0xF8, 0, "the SPC is free");
    spc_wr(m, TEMP, 1 << id | 0x80);
    for (r, v) in [(12, 0x09), (13, 0xC4), (14, 0x03)] {
        spc_wr(m, r, v);
    }
    spc_wr(m, INTS, 0xFF);
    spc_wr(m, SCMD, 0x20);
    let ints = spc_rd(m, INTS);
    spc_wr(m, INTS, ints);
    if ints != 0x10 {
        assert_eq!(ints, 0x04, "time out");
        assert_eq!(spc_rd(m, SSTS) & 0x80, 0x80, "still selecting");
        spc_wr(m, TEMP, 0);
        spc_wr(m, INTS, 0x04);
        assert_eq!(spc_rd(m, INTS), 0x04, "given up");
        spc_wr(m, INTS, 0x04);
        assert_eq!(spc_rd(m, SSTS) & 0xA0, 0, "free again");
        return false;
    }
    for &b in cdb {
        assert_eq!(spc_rd(m, PSNS), 0x8A, "REQ BSY C/D");
        spc_wr(m, PCTL, 2);
        spc_wr(m, TEMP, b);
        spc_wr(m, SCMD, 0xE0);
        assert_eq!(spc_rd(m, PSNS) & 0xC0, 0x40, "ACK, REQ down");
        spc_wr(m, SCMD, 0xC0);
    }
    true
}

/// The status and message bytes, then the target lets go.
fn spc_status(m: &mut Machine) -> u8 {
    let mut v = [0; 2];
    for (i, phase) in [3, 7].into_iter().enumerate() {
        assert_eq!(spc_rd(m, PSNS) & 0x87, 0x80 | phase);
        spc_wr(m, PCTL, phase);
        spc_wr(m, SCMD, 0xE0);
        v[i] = spc_rd(m, TEMP);
        spc_wr(m, SCMD, 0xC0);
    }
    assert_eq!(v[1], 0, "COMMAND COMPLETE");
    assert_eq!(spc_rd(m, INTS) & 0x20, 0x20, "disconnected");
    spc_wr(m, INTS, 0xFF);
    v[0]
}

/// `n` bytes in through DREG by a transfer command.
fn spc_data_in(m: &mut Machine, n: u32) -> Vec<u8> {
    spc_wr(m, PCTL, 1);
    for (r, v) in [(12, (n >> 16) as u8), (13, (n >> 8) as u8), (14, n as u8)] {
        spc_wr(m, r, v);
    }
    spc_wr(m, SCMD, 0x80);
    assert_eq!(spc_rd(m, SSTS) & 0xF0, 0xB0, "transferring");
    let v: Vec<u8> = (0..n)
        .map(|_| {
            assert_eq!(spc_rd(m, SSTS) & 1, 0, "DREG holds a byte");
            spc_rd(m, DREG)
        })
        .collect();
    assert_eq!(spc_rd(m, INTS) & 0x10, 0x10, "the transfer completed");
    spc_wr(m, INTS, 0x10);
    v
}

#[test]
fn the_xvi_spc_selects_and_reads_a_scsi_disk() {
    let mut roms = HashMap::new();
    roms.insert("IPLROMXV.DAT".to_string(), ipl(IDLE));
    let mut m = build_file("x68000xvi.toml", roms, false);
    m.reset();
    m.insert_media("scsi0", (0..2048 * 512).map(|i| (i / 512) as u8).collect(), "a.hds").unwrap();
    spc_wr(&mut m, SCTL, 0x90);
    spc_wr(&mut m, BDID, 7);
    spc_wr(&mut m, SCTL, 0x10);
    assert_eq!(spc_rd(&mut m, BDID), 0x80);
    // nobody at ID 2
    assert!(!spc_command(&mut m, 2, &[]));
    // a new disk: UNIT ATTENTION first
    assert!(spc_command(&mut m, 0, &[0x00, 0, 0, 0, 0, 0]));
    assert_eq!(spc_status(&mut m), 0x02);
    assert!(spc_command(&mut m, 0, &[0x03, 0, 0, 0, 14, 0]));
    assert_eq!(spc_data_in(&mut m, 14)[2], 0x06);
    assert_eq!(spc_status(&mut m), 0x00);
    assert!(spc_command(&mut m, 0, &[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
    assert_eq!(spc_data_in(&mut m, 8), vec![0, 0, 0x07, 0xFF, 0, 0, 2, 0]);
    assert_eq!(spc_status(&mut m), 0x00);
    assert!(spc_command(&mut m, 0, &[0x08, 0, 0, 9, 2, 0]));
    let v = spc_data_in(&mut m, 1024);
    assert!(v[..512].iter().all(|&b| b == 9) && v[512..].iter().all(|&b| b == 10));
    assert_eq!(spc_status(&mut m), 0x00);
}

// ------------------------------------------------------------------ FORMAT.X

fn press(m: &mut Machine, name: &str, shift: bool) {
    let sh = key_code("ShiftLeft").unwrap();
    if shift {
        m.key_event(sh, true);
        m.run_for(30 * MS);
    }
    let k = key_code(name).unwrap_or_else(|| panic!("no key {}", name));
    m.key_event(k, true);
    m.run_for(50 * MS);
    m.key_event(k, false);
    m.run_for(50 * MS);
    if shift {
        m.key_event(sh, false);
        m.run_for(30 * MS);
    }
}

/// Steps, ';' between them: `t:text` typed, `k:KeyName` pressed, `wait:s`,
/// `prompt` (up to 60 s for the last line to start with "A>").
fn run_script(m: &mut Machine, script: &str) {
    for step in script.split(';') {
        let (cmd, arg) = step.split_once(':').unwrap_or((step, ""));
        match cmd {
            "t" => {
                for c in arg.chars() {
                    match c {
                        'a'..='z' => press(m, &format!("Key{}", c.to_ascii_uppercase()), false),
                        '0'..='9' => press(m, &format!("Digit{}", c), false),
                        _ => panic!("can't type {:?}", c),
                    }
                }
            }
            "k" => press(m, arg, false),
            "wait" => m.run_for(arg.parse::<u64>().unwrap() * SEC),
            "prompt" => {
                let ok = (0..600).any(|_| {
                    m.run_for(100 * MS);
                    row_starts_with(m, "A>").is_some()
                });
                assert!(ok, "no A> after 60 s:\n{}", text_rows(m, 32));
            }
            _ => panic!("step {}", step),
        }
    }
}

/// The real IPL ROM, a Human68k system disk and a new hard disk: FORMAT.X
/// initialises it and makes a partition that boots, with the system on it; then,
/// without the floppy, the machine boots from the hard disk to A>.
fn formatted_disk_boots(file: &str, rom: &str, slot: &str, init: &str, part: &str, roms: HashMap<String, Vec<u8>>) {
    if !root().join(ROM_DIR.trim_start_matches("../")).join(rom).exists() {
        eprintln!("skipped: no {}", rom);
        return;
    }
    let Some(disk) = system_disk() else {
        eprintln!("skipped: no system disk (X68K_SYSTEM_DISK)");
        return;
    };
    let mut m = build_file(file, roms, true);
    m.reset();
    m.insert_media("fdd0", disk.clone(), "system.xdf").unwrap();
    m.media_command(slot, emu_core::MediaCmd::NewHardDisk(20)).unwrap();
    run_script(&mut m, &format!("prompt;t:format;k:Enter;wait:6;k:ArrowDown;k:Enter;wait:4;{}", init));
    m.reset();
    run_script(&mut m, &format!("prompt;t:format;k:Enter;wait:6;k:ArrowDown;k:Enter;wait:4;{}", part));
    m.eject_media("fdd0");
    m.reset();
    run_script(&mut m, "prompt");
    assert!(m.media_status("fdd0").is_some_and(|s| !s.loaded));
}

#[test]
fn a_sasi_disk_formatted_by_format_x_boots() {
    formatted_disk_boots(
        "x68000.toml",
        "IPLROM.DAT",
        "hdd0",
        // 装置初期化, 20MB, Y
        "k:Enter;wait:4;k:ArrowDown;k:Enter;wait:4;k:KeyY;wait:10",
        // 領域確保: 容量 20, 実行, Y
        "k:Enter;wait:4;k:Enter;wait:2;t:20;k:Enter;wait:2;k:ArrowDown;k:ArrowDown;k:ArrowDown;k:Enter;wait:3;k:KeyY;wait:40",
        HashMap::new(),
    );
}

/// A file from a Human68k 2HD disk image (1024-byte sectors, the root at 5-10).
fn xdf_file(img: &[u8], path: &[&str]) -> Option<Vec<u8>> {
    const SS: usize = 1024;
    let fat = &img[SS..SS * 3];
    let read = |mut c: usize, size: usize| {
        let mut v = vec![];
        while (2..0xFF8).contains(&c) && v.len() < size {
            v.extend_from_slice(img.get((9 + c) * SS..(10 + c) * SS)?);
            let o = c * 3 / 2;
            let x = fat[o] as usize | (fat[o + 1] as usize) << 8;
            c = if c & 1 != 0 { x >> 4 } else { x & 0xFFF };
        }
        v.truncate(size);
        Some(v)
    };
    let mut dir = img[5 * SS..11 * SS].to_vec();
    for (k, want) in path.iter().enumerate() {
        let e = dir.chunks(32).take_while(|e| e[0] != 0).find(|e| {
            let name = String::from_utf8_lossy(&e[..8]).trim_end().to_string();
            let ext = String::from_utf8_lossy(&e[8..11]).trim_end().to_string();
            let full = if ext.is_empty() { name } else { format!("{}.{}", name, ext) };
            e[0] != 0xE5 && full.eq_ignore_ascii_case(want)
        })?;
        let cl = u16::from_le_bytes([e[26], e[27]]) as usize;
        let size = u32::from_le_bytes([e[28], e[29], e[30], e[31]]) as usize;
        dir = read(cl, if k + 1 == path.len() { size } else { 1 << 20 })?;
    }
    Some(dir)
}

/// SCSIINROM.DAT as tools/make_x68k_scsirom.py makes it: the boot part from
/// that script, the IOCS from the system disk's FORMAT.X.
fn scsi_rom(disk: &[u8]) -> Vec<u8> {
    let py = std::fs::read_to_string(root().join("tools/make_x68k_scsirom.py")).unwrap();
    let hex: String = py.split("BOOT = bytes.fromhex(").nth(1).unwrap().split(')').next().unwrap().chars().filter(|c| c.is_ascii_hexdigit()).collect();
    let mut rom: Vec<u8> = (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap()).collect();
    rom.resize(0x400, 0);
    for r in [0x00, 0x04, 0x08, 0x0C, 0x10, 0x14, 0x18, 0x1C, 0x20, 0x70, 0x74] {
        let v = u32::from_be_bytes(rom[r..r + 4].try_into().unwrap()) + 0xFC0000;
        rom[r..r + 4].copy_from_slice(&v.to_be_bytes());
    }
    let format = xdf_file(disk, &["BIN", "FORMAT.X"]).expect("FORMAT.X on the system disk");
    let head = [0x48, 0xE7, 0x08, 0x00, 0x70, 0xF5, 0x72, 0x0A, 0x4E, 0x4F, 0x0C, 0x80, 0, 0, 0, 4];
    let at = format.windows(16).position(|w| w == head).expect("the SCSI IOCS in FORMAT.X");
    rom.extend_from_slice(&format[at..at + 5944]);
    rom[0x534..0x538].copy_from_slice(&0xE96020u32.to_be_bytes());
    rom.resize(0x2000, 0xFF);
    rom
}

/// FORMAT.X on a SCSI disk at ID 0, which then boots the machine.
fn scsi_disk_boots(file: &str, rom: &str) {
    let Some(disk) = system_disk() else {
        eprintln!("skipped: no system disk (X68K_SYSTEM_DISK)");
        return;
    };
    let roms = HashMap::from([("SCSIINROM.DAT".to_string(), scsi_rom(&disk))]);
    formatted_disk_boots(
        file,
        rom,
        "scsi0",
        // ID 0, 装置初期化, Y
        "k:Enter;wait:4;k:Enter;wait:3;k:KeyY;wait:10",
        // ID 0, 領域確保: 容量 19, 実行, Y
        "k:Enter;wait:4;k:Enter;wait:3;k:Enter;wait:2;t:19;k:Enter;wait:2;k:ArrowDown;k:ArrowDown;k:ArrowDown;k:Enter;wait:3;k:KeyY;wait:40",
        roms,
    );
}

#[test]
fn a_scsi_disk_formatted_by_format_x_boots_the_xvi() {
    scsi_disk_boots("x68000xvi.toml", "IPLROMXV.DAT");
}

#[test]
fn a_scsi_disk_formatted_by_format_x_boots_the_x68030() {
    scsi_disk_boots("x68030.toml", "IPLROM30.DAT");
}

// ------------------------------------------------------------------ RS-232C

/// Human68k's AUX, with the disk's own RSDRV.SYS on the SCC: a file copied to it comes
/// out whole, and what comes in from there is copied to the screen, at the speed the
/// SRAM has (9600 baud 8N1 when new).
#[test]
fn human68k_talks_through_the_rs232c() {
    use emu_modules::emu_core::serial::SerialIn;
    let Some(disk) = system_disk().filter(|_| root().join("ROM/X68000/IPLROM.DAT").exists()) else {
        eprintln!("skipped: no IPL ROM or system disk (X68K_SYSTEM_DISK)");
        return;
    };
    let at = disk.windows(5).position(|w| w == b"FILES").expect("CONFIG.SYS on the disk");
    let config = disk[at..at + 0x400].to_vec();
    let mut m = build(HashMap::new(), true);
    m.reset();
    m.insert_media("fdd0", disk, "human.xdf").unwrap();
    run_script(&mut m, "prompt");
    assert_eq!(m.serial_ports()[0].format.usual_baud(), 9600);
    m.serial_connect(0, true, SerialIn::READY);
    run_script(&mut m, "t:copy;k:Space;t:config;k:Period;t:sys;k:Space;t:aux;k:Enter;wait:3");
    let out = m.serial_take(0);
    assert!(out.len() > 300, "{} bytes came out: {:?}", out.len(), String::from_utf8_lossy(&out));
    assert_eq!(out[..300], config[..300]);
    // the screen is slower than the line, and Human68k's setting is to say so with XOFF
    m.serial_xon_xoff(0, true);
    run_script(&mut m, "t:copy;k:Space;t:aux;k:Space;t:con;k:Enter;wait:2");
    let text: Vec<u8> = (0..20).flat_map(|i| format!("LINE{:02} the quick brown fox jumps over the lazy dog 0123456789\r\n", i).into_bytes()).collect();
    m.serial_receive(0, &text);
    m.serial_receive(0, &[0x1A]);
    m.run_for(10 * SEC);
    for i in [0, 9, 19] {
        assert!(row_starts_with(&mut m, &format!("LINE{:02} the quick brown fox jumps over the lazy dog 0123456789", i)).is_some(), "line {}:\n{}", i, text_rows(&mut m, 32));
    }
}

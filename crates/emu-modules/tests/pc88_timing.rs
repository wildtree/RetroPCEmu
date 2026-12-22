//! CPU speed of the PC-8801FH against counts taken on a real one: crazyunit's
//! test-prog2 (2013-11-17), http://www7b.biglobe.ne.jp/~crazyunit/pc88.html
//!
//! The loops here have the same instructions, so their counts compare directly: how
//! many passes fit in the displayed part of a frame, in the vertical blanking, and in
//! 255 periods of the 600 Hz clock. The text display is off, as it is there, so no
//! text DMA takes part; that has its own test, from the clocks per second on the page.

use emu_modules::emu_core::{self, FileSystem, Machine, StdFs, MS, SEC};
use std::path::PathBuf;

/// The definitions from the source tree, with ROMs that only loop.
struct Fs(StdFs);

impl FileSystem for Fs {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        self.0.read(path)
    }
    fn read_rom(&self, _machine: &str, _dir: &str, _file: &str) -> Result<Vec<u8>, String> {
        Ok([vec![0xF3, 0x18, 0xFE], vec![0; 0x1FFD]].concat()) // DI; JR $
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Setup {
    /// V1S, not V1H
    s: bool,
    mhz: u32,
    wait: bool,
    khz: u32,
}

fn machine(c: Setup, lines20: bool) -> Machine {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../machines");
    let mut m = emu_core::build("pc8801fh.toml", &Fs(StdFs::new(root)), &emu_modules::registry()).unwrap();
    m.set_switch("basic_mode", if c.s { 0 } else { 1 }).unwrap();
    m.set_switch("clock8m", (c.mhz == 8) as u32).unwrap();
    m.set_switch("mem_wait", c.wait as u32).unwrap();
    m.set_switch("monitor24k", (c.khz == 24) as u32).unwrap();
    m.reset();
    m.run_for(MS);
    // the CRTC as BASIC programs it: 80 x 25 or 80 x 20, colour
    out(&mut m, 0x51, 0);
    let p = match (c.khz, lines20) {
        (15, false) => [0xCE, 0x98, 0x67, 0xDE, 0x53],
        (15, true) => [0xCE, 0x93, 0x69, 0xBE, 0x53],
        (_, false) => [0xCE, 0x98, 0x6F, 0x58, 0x53],
        (_, true) => [0xCE, 0x93, 0x73, 0x38, 0x53],
    };
    for v in p {
        out(&mut m, 0x50, v);
    }
    m.run_for(50 * MS);
    m
}

fn out(m: &mut Machine, port: u32, v: u8) {
    m.io_write("main_io", port, v).unwrap();
}

/// What the four accesses of a pass touch.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mem {
    Main,
    HighSpeed,
    /// a GVRAM plane: graphics shown, high-speed drawing (port 40h bit 4), 400 lines
    Gvram { shown: bool, fast: bool, lines400: bool },
}

fn select(m: &mut Machine, mem: Mem) -> u16 {
    let (shown, fast, l400) = match mem {
        Mem::Gvram { shown, fast, lines400 } => (shown, fast, lines400),
        _ => (false, false, false),
    };
    // 64K RAM, 25 lines, colour graphics
    out(m, 0x31, 0x22 | if l400 { 0 } else { 0x11 } | if shown { 8 } else { 0 });
    out(m, 0x32, if mem == Mem::HighSpeed { 0x08 } else { 0x18 });
    out(m, 0x40, if fast { 0x10 } else { 0 });
    out(m, if matches!(mem, Mem::Gvram { .. }) { 0x5C } else { 0x5F }, 0);
    if mem == Mem::HighSpeed { 0xF000 } else { 0xC000 }
}

fn load(m: &mut Machine, code: &[u8]) {
    for (i, b) in code.iter().enumerate() {
        m.mem_write("main", 0xB000 + i as u32, *b).unwrap();
    }
    assert!(m.set_cpu_reg(0, "SP", 0xB800) && m.set_cpu_reg(0, "PC", 0xB000));
}

fn reg(m: &Machine, name: &str) -> u32 {
    let v = m.cpu_view(0).unwrap();
    v.regs.iter().find(|r| r.name == name).unwrap_or_else(|| panic!("no register {}", name)).value
}

/// Passes in the displayed part of a frame or in its vertical blanking.
fn frame_part(m: &mut Machine, mem: Mem, write: bool, blank: bool) -> u32 {
    let at = select(m, mem);
    let op = if write { 0x73 } else { 0x7E }; // LD (HL),E / LD A,(HL)
    let (before, during) = if blank { (0x20, 0x28) } else { (0x28, 0x20) };
    let mut code = vec![
        0xF3, 0x0E, 0x20, 0x21, 0x00, (at >> 8) as u8, 0x11, 0x00, 0x00, // DI; LD C,20h; LD HL,at; LD DE,0
        0xDB, 0x40, 0xA1, before, 0xFB, // the other part
        0xDB, 0x40, 0xA1, during, 0xFB, // and its end
    ];
    let top = code.len();
    for _ in 0..4 {
        code.extend([op, 0x2C]); // INC L
    }
    code.extend([0x13, 0xDB, 0x40, 0xA1, before]); // INC DE; IN A,(40h); AND C; JR
    code.push((top as i32 - code.len() as i32 - 1) as u8);
    code.extend([0x18, 0xFE]); // JR $
    load(m, &code);
    m.run_for(60 * MS);
    reg(m, "DE")
}

/// Passes in 255 periods of the 600 Hz clock.
fn clock_part(m: &mut Machine, mem: Mem, write: bool) -> u32 {
    let at = select(m, mem);
    let op = if write { 0x77 } else { 0x7E };
    // the interrupt: DI; PUSH AF; count up; OUT (E4h),3; POP AF; EI; RETI
    let isr = [0xF3, 0xF5, 0x3A, 0x00, 0xB3, 0x3C, 0x32, 0x00, 0xB3, 0x3E, 0x03, 0xD3, 0xE4, 0xF1, 0xFB, 0xED, 0x4D];
    for (i, b) in isr.iter().enumerate() {
        m.mem_write("main", 0xB210 + i as u32, *b).unwrap();
    }
    for i in 0..8 {
        m.mem_write("main", 0xB200 + i * 2, if i == 2 { 0x10 } else { 0x1F }).unwrap();
        m.mem_write("main", 0xB201 + i * 2, 0xB2).unwrap();
    }
    m.mem_write("main", 0xB300, 0).unwrap();
    out(m, 0xE4, 3);
    out(m, 0xE6, 1);
    let mut code = vec![
        0xF3, 0x3E, 0xB2, 0xED, 0x47, 0xED, 0x5E, // DI; LD A,B2h; LD I,A; IM 2
        0x01, 0x00, 0x00, 0x21, 0x00, (at >> 8) as u8, // LD BC,0; LD HL,at
        0xFB, 0x00, 0xF3, 0xAF, 0x32, 0x00, 0xB3, 0xFB, // EI; NOP (a tick from before); DI; count = 0; EI
        0x3A, 0x00, 0xB3, 0xB7, 0x28, 0xFA, // until the first one
    ];
    let top = code.len();
    for _ in 0..8 {
        code.extend([op, 0x2C]);
    }
    code.extend([0x03, 0x3A, 0x00, 0xB3, 0xB7, 0x20]); // INC BC; LD A,(B300h); OR A; JR NZ
    code.push((top as i32 - code.len() as i32 - 1) as u8);
    code.extend([0xF3, 0x18, 0xFE]);
    load(m, &code);
    m.run_for(500 * MS);
    out(m, 0xE6, 0);
    reg(m, "BC")
}

/// The real counts, for V1 mode with 25 rows: S or H, MHz, memory wait, kHz, then
/// main memory (read, write, and read in the vertical blanking), a GVRAM plane without
/// graphics on the screen (the same three), with them and high-speed drawing (read,
/// write), and without high-speed drawing (read, write, read in the blanking, and
/// reads in 255 periods of the clock).
#[rustfmt::skip]
const REAL: [(bool, u32, bool, u32, [u32; 12]); 16] = [
    (true, 4, true, 15, [526, 550, 148, 526, 550, 148, 503, 504, 101, 101, 148, 3869]),
    (true, 4, true, 24, [678, 708, 82, 678, 707, 82, 649, 649, 100, 100, 81, 2368]),
    (true, 4, false, 15, [562, 562, 158, 562, 562, 158, 514, 514, 106, 106, 157, 4046]),
    (true, 4, false, 24, [724, 723, 87, 723, 723, 87, 662, 662, 101, 101, 87, 2490]),
    (true, 8, true, 15, [885, 885, 248, 855, 855, 240, 798, 797, 164, 164, 239, 6093]),
    (true, 8, true, 24, [1139, 1139, 137, 1100, 1100, 132, 1017, 1016, 146, 146, 132, 3732]),
    (true, 8, false, 15, [1053, 1053, 295, 971, 971, 272, 896, 896, 181, 181, 272, 7007]),
    (true, 8, false, 24, [1355, 1355, 163, 1250, 1250, 150, 1154, 1146, 161, 161, 150, 4279]),
    (false, 4, true, 15, [527, 550, 148, 527, 550, 148, 504, 503, 504, 503, 148, 10287]),
    (false, 4, true, 24, [678, 708, 82, 678, 708, 82, 649, 649, 649, 649, 82, 10242]),
    (false, 4, false, 15, [650, 650, 182, 650, 650, 182, 586, 586, 586, 586, 182, 12294]),
    (false, 4, false, 24, [836, 836, 101, 836, 836, 101, 756, 756, 756, 756, 100, 12175]),
    (false, 8, true, 15, [885, 885, 248, 855, 855, 239, 798, 798, 798, 798, 240, 16112]),
    (false, 8, true, 24, [1139, 1139, 137, 1100, 1100, 132, 1017, 1016, 1017, 1016, 132, 15804]),
    (false, 8, false, 15, [1052, 1053, 295, 971, 971, 272, 896, 896, 896, 897, 272, 18292]),
    (false, 8, false, 24, [1355, 1355, 163, 1250, 1250, 150, 1154, 1146, 1154, 1145, 150, 18118]),
];

/// `got` within one pass or `permille` of `real`.
fn near(got: u32, real: u32, permille: u32) -> bool {
    got.abs_diff(real) <= (real * permille / 1000).max(1)
}

#[test]
fn memory_is_as_fast_as_on_a_real_fh() {
    let mut wrong = vec![];
    for (s, mhz, wait, khz, real) in REAL {
        let mut m = machine(Setup { s, mhz, wait, khz }, false);
        let gvram = |shown, fast| Mem::Gvram { shown, fast, lines400: false };
        let mut got = vec![];
        for mem in [Mem::Main, gvram(false, false)] {
            got.extend([frame_part(&mut m, mem, false, false), frame_part(&mut m, mem, true, false), frame_part(&mut m, mem, false, true)]);
        }
        for mem in [gvram(true, true), gvram(true, false)] {
            got.extend([frame_part(&mut m, mem, false, false), frame_part(&mut m, mem, true, false)]);
        }
        got.extend([frame_part(&mut m, gvram(true, false), false, true), clock_part(&mut m, gvram(true, false), false)]);
        // whole wait states cannot give the GVRAM's counts exactly, and in V1S the
        // passes come in step with the lines
        let slack = [2, 2, 2, 2, 2, 2, 15, 15, if s { 40 } else { 15 }, if s { 40 } else { 15 }, 2, if s { 40 } else { 15 }];
        println!("{} {}MHz wait {} {}kHz: {:?}", if s { "V1S" } else { "V1H" }, mhz, wait, khz, got);
        for i in 0..12 {
            if !near(got[i], real[i], slack[i]) {
                wrong.push(format!("V1{} {}MHz wait {} {}kHz, column {}: {} passes, {} on a real one", if s { "S" } else { "H" }, mhz, wait, khz, i, got[i], real[i]));
            }
        }
    }
    assert!(wrong.is_empty(), "{:#?}", wrong);
}

#[test]
fn high_speed_ram_is_as_fast_as_on_a_real_fh() {
    for (mhz, wait, khz, read, write) in [(4, true, 15, 526, 550), (4, false, 24, 836, 836), (8, true, 15, 885, 917), (8, true, 24, 1139, 1181), (8, false, 15, 1010, 1053), (8, false, 24, 1300, 1355)] {
        let mut m = machine(Setup { s: false, mhz, wait, khz }, false);
        let got = (frame_part(&mut m, Mem::HighSpeed, false, false), frame_part(&mut m, Mem::HighSpeed, true, false));
        assert!(near(got.0, read, 1) && near(got.1, write, 1), "{}MHz wait {} {}kHz: {:?}, {:?} on a real one", mhz, wait, khz, got, (read, write));
    }
}

/// 400-line graphics at 24kHz (SCREEN 2) slow GVRAM down a little more at 8MHz.
#[test]
fn gvram_with_400_lines_is_as_fast_as_on_a_real_fh() {
    for (mhz, wait, read, write) in [(4, true, 647, 647), (4, false, 756, 756), (8, true, 1004, 1002), (8, false, 1147, 1131)] {
        let mut m = machine(Setup { s: false, mhz, wait, khz: 24 }, false);
        let mem = Mem::Gvram { shown: true, fast: false, lines400: true };
        let got = (frame_part(&mut m, mem, false, false), frame_part(&mut m, mem, true, false));
        assert!(near(got.0, read, 25) && near(got.1, write, 25), "{}MHz wait {}: {:?}, {:?} on a real one", mhz, wait, got, (read, write));
    }
}

/// Frames per second, from 60 of them.
fn frame_hz(m: &mut Machine) -> f64 {
    let mut edges = vec![];
    let mut last = 1;
    while edges.len() < 61 {
        m.run_for(MS / 100);
        let v = m.signal_value("vrtc").unwrap();
        if v == 1 && last == 0 {
            edges.push(m.now());
        }
        last = v;
    }
    60.0 * SEC as f64 / (edges[60] - edges[0]) as f64
}

#[test]
fn the_crtc_parameters_set_the_frame_rate() {
    for (khz, lines20, hz) in [(24, false, 55.416), (24, true, 56.424), (15, false, 62.422), (15, true, 61.462)] {
        let mut m = machine(Setup { s: false, mhz: 4, wait: false, khz }, lines20);
        let got = frame_hz(&mut m);
        assert!((got - hz).abs() < 0.003, "{}kHz, {} rows: {:.4} Hz, {} on a real one", khz, if lines20 { 20 } else { 25 }, got, hz);
    }
}

/// Start the text display and its DMA, as BASIC does.
fn show_text(m: &mut Machine, lines20: bool) {
    let count = 120 * if lines20 { 20 } else { 25 } - 1;
    out(m, 0x68, 0xA0);
    for v in [0xF3C8u16, count | 0x8000] {
        let port = if v == 0xF3C8 { 0x64 } else { 0x65 };
        out(m, port, v as u8);
        out(m, port, (v >> 8) as u8);
    }
    out(m, 0x68, 0xE4);
    out(m, 0x51, 0x20);
}

/// Seconds that a loop in main memory takes: `passes` x 65536 times DEC HL; LD A,L;
/// OR H; JR NZ (interrupts off).
fn loop_seconds(m: &mut Machine, passes: u8) -> f64 {
    // DI; LD B,passes; LD HL,0; the loop; DJNZ; JR $
    load(m, &[0xF3, 0x06, passes, 0x21, 0, 0, 0x2B, 0x7D, 0xB4, 0x20, 0xFB, 0x10, 0xF6, 0x18, 0xFE]);
    let t = m.now();
    while reg(m, "PC") != 0xB00D {
        m.run_for(MS / 10);
    }
    (m.now() - t) as f64 / SEC as f64
}

#[test]
fn text_dma_takes_what_it_takes_on_a_real_fh() {
    // clocks per second left to the CPU, 4MHz
    for (khz, lines20, left) in [(24, true, 3181094), (24, false, 2996112), (15, true, 3108547), (15, false, 2870004)] {
        for s in [true, false] {
            let mut m = machine(Setup { s, mhz: 4, wait: false, khz }, lines20);
            select(&mut m, Mem::Main);
            let without = loop_seconds(&mut m, 4);
            show_text(&mut m, lines20);
            let got = without / loop_seconds(&mut m, 4) * 3993600.0;
            let real = if s { left as f64 } else { 3993600.0 };
            assert!((got / real - 1.0).abs() < 0.003, "{} {}kHz, {} rows: {:.0} clocks/s left, {} on a real one", if s { "V1S" } else { "V1H" }, khz, if lines20 { 20 } else { 25 }, got, real);
        }
    }
}

/// Selecting a plane slows down a loop that never touches it: 22 s against 6 s
/// (https://mydocuments.g2.xrea.com/html/p8/vraminfo.html, "VRAM を選択しているだけで").
#[test]
fn a_selected_plane_slows_code_in_main_memory_in_v1s() {
    let seconds = |s: bool, plane: bool| {
        let mut m = machine(Setup { s, mhz: 4, wait: false, khz: 24 }, false);
        show_text(&mut m, false);
        out(&mut m, 0x31, 0x39);
        out(&mut m, if plane { 0x5C } else { 0x5F }, 0);
        loop_seconds(&mut m, 10)
    };
    let t = (seconds(true, true), seconds(true, false), seconds(false, true), seconds(false, false));
    println!("V1S {:.1} s, {:.1} s without; V1H {:.1} s, {:.1} s without", t.0, t.1, t.2, t.3);
    assert!((20.5..24.0).contains(&t.0) && (6.0..7.0).contains(&t.1), "V1S: {:?}", t);
    assert!((t.2 - t.3).abs() < 0.05, "V1H does not slow down: {:?}", t);
}

/// A machine with the user's ROMs, if they are there.
fn real(file: &str, dir: &str) -> Option<Machine> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    if !root.join("ROM").join(dir).exists() {
        eprintln!("{} ROMs not found; skipping", dir);
        return None;
    }
    Some(emu_core::build(file, &StdFs::new(root.join("machines")), &emu_modules::registry()).unwrap())
}

/// The ROMs program the CRTC for the monitor and the number of rows.
#[test]
fn basic_sets_the_frame_rate() {
    if let Some(mut m) = real("pc8801fh.toml", "PC-8801FH") {
        for mode in [2, 0, 3] {
            for (monitor, rows20, hz) in [(1, 0, 55.416), (1, 1, 56.424), (0, 0, 62.422), (0, 1, 61.462)] {
                for (name, v) in [("basic_mode", mode), ("monitor24k", monitor), ("text_lines", rows20)] {
                    m.set_switch(name, v).unwrap();
                }
                m.reset();
                m.run_for(3 * SEC);
                let got = frame_hz(&mut m);
                // (N-BASIC starts with 20 rows whatever the setting)
                let ok = (got - hz).abs() < 0.003 || (mode == 3 && (got - if monitor == 1 { 56.424 } else { 61.462 }).abs() < 0.003);
                assert!(ok, "BASIC mode {}, 24kHz {}, 20 rows {}: {:.4} Hz, {} on a real one", mode, monitor, rows20, got, hz);
            }
        }
    }
    for (file, dir) in [("pc8001.toml", "PC-8001"), ("pc8001mk2.toml", "PC-8001mk2"), ("pc8001mk2sr.toml", "PC-8001mk2SR")] {
        if let Some(mut m) = real(file, dir) {
            m.run_for(3 * SEC);
            let got = frame_hz(&mut m);
            assert!((got - 61.462).abs() < 0.003 || (got - 62.422).abs() < 0.003, "{}: {:.4} Hz", file, got);
        }
    }
}

fn type_text(m: &mut Machine, text: &str) {
    let key = |n: &str| emu_core::key_code(n).unwrap();
    for c in text.chars() {
        let (shift, name) = match c {
            'a'..='z' => (false, format!("Key{}", c.to_ascii_uppercase())),
            '0'..='9' => (false, format!("Digit{}", c)),
            ' ' => (false, "Space".into()),
            '\n' => (false, "Enter".into()),
            ',' => (false, "Comma".into()),
            '-' => (false, "Minus".into()),
            ':' => (false, "Quote".into()),
            '*' => (true, "Quote".into()),
            '=' => (true, "Minus".into()),
            '(' => (true, "Digit8".into()),
            ')' => (true, "Digit9".into()),
            _ => panic!("no key for {:?}", c),
        };
        if shift {
            m.key_event(key("ShiftLeft"), true);
            m.run_for(150 * MS);
        }
        m.key_event(key(&name), true);
        m.run_for(60 * MS);
        m.key_event(key(&name), false);
        m.key_event(key("ShiftLeft"), false);
        m.run_for(if shift { 150 } else { 60 } * MS);
    }
}

/// Seven filled screens in V1S take 34 s, and 17 with high-speed drawing (the second
/// number of SCREEN): https://mydocuments.g2.xrea.com/html/p8/vraminfo.html
#[test]
fn basic_fills_the_screen_as_fast_as_on_a_real_one() {
    for (fast, secs) in [(0, 34.0), (1, 17.0)] {
        let Some(mut m) = real("pc8801fh.toml", "PC-8801FH") else { return };
        m.set_switch("basic_mode", 0).unwrap();
        m.set_switch("text_lines", 0).unwrap();
        m.reset();
        m.run_for(3 * SEC);
        type_text(&mut m, &format!("\n10 screen 0,{},0,0:cls 3:print 111*5\n20 for i=1 to 7:line(0,0)-(639,199),i,bf:next\n30 print 111*7\n", fast));
        m.set_switch("clock8m", 0).unwrap();
        type_text(&mut m, "run\n");
        let text = |m: &Machine| (0xF300..0x10000).map(|a| m.peek("main", a).unwrap() as char).collect::<String>();
        let mut at = vec![];
        for mark in ["555", "777"] {
            let t = m.now();
            while !text(&m).contains(mark) {
                m.run_for(20 * MS);
                assert!(m.now() - t < 120 * SEC, "no {} on the screen: {}", mark, text(&m));
            }
            at.push(m.now());
        }
        let got = (at[1] - at[0]) as f64 / SEC as f64;
        println!("SCREEN 0,{}: {:.1} s, {} on a real one", fast, got, secs);
        assert!(got > secs * 0.9 && got < secs * 1.1, "SCREEN 0,{}: {:.1} s, {} on a real one", fast, got, secs);
    }
}

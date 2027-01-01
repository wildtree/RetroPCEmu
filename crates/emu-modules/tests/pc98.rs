//! PC-9801VM2 through machines/pc9801vm2.toml, with stand-in ROMs: the BIOS is a
//! small V30 program of the test's own (the reset vector at FFFF0h jumps to
//! E800:0000), the font has a few known patterns. Checks the memory map (640KB,
//! VRAM, ROM), the interrupt controllers, timer, keyboard and CRTV interrupts
//! taken by the CPU, the text and graphic screens with the digital and 16-colour
//! palettes, GDC drawing, the CG ports, the PC-9801-26K (and its absence), the I/O
//! bank memory (EMS), a floppy sector read by DMA, and the PC-9801-55 SCSI board: its
//! switches, its ROM's banks, a block written and read back by DMA, its interrupt.

use emu_modules::emu_core::{self, key_code, serial::SerialIn, Machine, MediaCmd, MediaKind, MemFs, MS};
use std::path::{Path, PathBuf};

const DIR: &str = "../ROM/PC-9801VM2";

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

/// ANK 'A' in the 8x16 font: every line F0h.
const ANK_A: u8 = 0xF0;
/// Kanji 3021h: left half lines AAh, right half 55h.
const KANJI: (u8, u8) = (0xAA, 0x55);
/// The half-width 2930h: every line 99h.
const HALF: u8 = 0x99;

fn font() -> Vec<u8> {
    let mut f = vec![0u8; 0x46800];
    f[0x800 + 0x41 * 16..0x800 + 0x42 * 16].fill(ANK_A);
    // ANK C1h (a half-width kana): every line 0Fh
    f[0x800 + 0xC1 * 16..0x800 + 0xC2 * 16].fill(0x0F);
    let k = 0x1800 + ((0x30 - 0x21) * 96 + (0x21 - 0x21)) * 32;
    f[k..k + 16].fill(KANJI.0);
    f[k + 16..k + 32].fill(KANJI.1);
    let h = 0x1800 + ((0x29 - 0x21) * 96 + (0x30 - 0x21)) * 32;
    f[h..h + 16].fill(HALF);
    f
}

/// The machine with `prog` at E8000h (run from reset) and switches `sw`.
fn machine(prog: &[u8], sw: &[(&str, u32)]) -> Machine {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut fs = MemFs::default();
    add_dir(&mut fs, &root.join("machines"), "");
    let mut bios = vec![0xFFu8; 0x18000];
    bios[..prog.len()].copy_from_slice(prog);
    bios[0x17FF0..0x17FF5].copy_from_slice(&[0xEA, 0x00, 0x00, 0x00, 0xE8]); // JMP E800:0000
    fs.files.insert(format!("{}/BIOS.ROM", DIR), bios);
    fs.files.insert(format!("{}/FONT.ROM", DIR), font());
    // the SCSI board's ROM: 11h in the first bank, 22h in the second
    let mut scsi = vec![0x11u8; 0x3000];
    scsi[0x2000..].fill(0x22);
    fs.files.insert(format!("{}/SCSI.ROM", DIR), scsi);
    let mut m = emu_core::build("pc9801vm2.toml", &fs, &emu_modules::registry()).expect("machine builds");
    for &(n, v) in sw {
        m.set_switch(n, v).unwrap();
    }
    m.reset();
    m
}

/// A machine whose CPU stops at once (CLI; HLT): the test drives the ports.
fn idle(sw: &[(&str, u32)]) -> Machine {
    machine(&[0xFA, 0xF4], sw)
}

fn out(m: &mut Machine, port: u32, v: u8) {
    m.io_write("io", port, v).unwrap();
}

fn inp(m: &mut Machine, port: u32) -> u8 {
    m.io_read("io", port).unwrap()
}

fn wr(m: &mut Machine, a: u32, v: u8) {
    m.mem_write("main", a, v).unwrap();
}

fn rd(m: &Machine, a: u32) -> u8 {
    m.peek("main", a).unwrap()
}

fn word(m: &Machine, a: u32) -> u16 {
    rd(m, a) as u16 | (rd(m, a + 1) as u16) << 8
}

/// A GDC command and its parameters (`port` = the command / data port).
fn gdc(m: &mut Machine, port: u32, cmd: u8, params: &[u8]) {
    out(m, port, cmd);
    for &p in params {
        out(m, port - 2, p);
    }
}

fn pixel(m: &Machine, x: usize, y: usize) -> u32 {
    m.screen(0).unwrap().pixels[y * 640 + x] & 0xFF_FFFF
}

// ---------------------------------------------------------------- a tiny assembler

#[derive(Default)]
struct Asm {
    b: Vec<u8>,
}

impl Asm {
    fn at(&mut self, off: usize) -> &mut Self {
        assert!(self.b.len() <= off, "code overlaps {:04X}", off);
        self.b.resize(off, 0x90);
        self
    }
    fn raw(&mut self, b: &[u8]) -> &mut Self {
        self.b.extend_from_slice(b);
        self
    }
    /// MOV AL,v; OUT p,AL (or through DX for ports above FFh)
    fn out(&mut self, p: u16, v: u8) -> &mut Self {
        if p < 0x100 {
            self.raw(&[0xB0, v, 0xE6, p as u8])
        } else {
            self.raw(&[0xBA, p as u8, (p >> 8) as u8, 0xB0, v, 0xEE])
        }
    }
    /// MOV WORD [a],v
    fn movw(&mut self, a: u16, v: u16) -> &mut Self {
        self.raw(&[0xC7, 0x06, a as u8, (a >> 8) as u8, v as u8, (v >> 8) as u8])
    }
    /// INC WORD [a]
    fn inc(&mut self, a: u16) -> &mut Self {
        self.raw(&[0xFF, 0x06, a as u8, (a >> 8) as u8])
    }
    /// interrupt vector `n` to E800:off
    fn vector(&mut self, n: u16, off: u16) -> &mut Self {
        self.movw(n * 4, off).movw(n * 4 + 2, 0xE800)
    }
}

/// CLI; DS = SS = 0; SP = 7C00h
fn start() -> Asm {
    let mut a = Asm::default();
    a.raw(&[0xFA, 0x31, 0xC0, 0x8E, 0xD8, 0x8E, 0xD0, 0xBC, 0x00, 0x7C]);
    a
}

// ---------------------------------------------------------------- memory

#[test]
fn runs_from_the_reset_vector_with_640kb() {
    let mut a = Asm::default();
    a.raw(&[0xB8, 0x00, 0x90, 0x8E, 0xD8]); // DS = 9000h
    a.movw(0xFFFE, 0x1234); // 9FFFEh
    a.movw(0x0000, 0x5678); // 90000h
    a.raw(&[0xFA, 0xF4]);
    let mut m = machine(&a.b, &[]);
    m.run_for(MS);
    assert_eq!(word(&m, 0x9FFFE), 0x1234);
    assert_eq!(word(&m, 0x90000), 0x5678);
    assert!(m.cpu_cycles("cpu").unwrap() > 0);
    assert_eq!(m.cpu_clock_hz("cpu").unwrap() as u32, 9_984_000);

    // all 640KB is RAM, A0000h on is not
    for a in [0x00000, 0x12345, 0x7FFFF, 0x9FFFF] {
        wr(&mut m, a, 0xA5);
        assert_eq!(rd(&m, a), 0xA5, "{:05X}", a);
    }
    assert_eq!(rd(&m, 0xA5000), 0xFF);
    assert_eq!(rd(&m, 0xC0000), 0xFF);
    assert_eq!(rd(&m, 0xCC000), 0xFF, "no SOUND.ROM");
    // the BIOS is ROM
    assert_eq!(rd(&m, 0xE8000), 0xB8);
    wr(&mut m, 0xE8000, 0);
    assert_eq!(rd(&m, 0xE8000), 0xB8);
    assert_eq!(rd(&m, 0xFFFF0), 0xEA);

    let m8 = machine(&a.b, &[("clock10", 0)]);
    assert_eq!(m8.cpu_clock_hz("cpu").unwrap() as u32, 7_987_200);
}

// ---------------------------------------------------------------- interrupts

/// Timer (IR0, INT 08h), keyboard (IR1, 09h), CRTV (IR2, 0Ah) and the 26K's
/// timer A on INT5 (slave IR12, INT 14h) taken by the CPU, each counted in RAM:
/// 600h timer, 602h the last key code, 604h keys, 606h CRTV, 608h OPN.
fn interrupt_program() -> Vec<u8> {
    let mut a = start();
    a.vector(0x08, 0x100).vector(0x09, 0x120).vector(0x0A, 0x140).vector(0x14, 0x160);
    // master: ICW1-4, slave on IR7; slave: ICW1-4, id 7
    a.out(0x00, 0x11).out(0x02, 0x08).out(0x02, 0x80).out(0x02, 0x1D);
    a.out(0x08, 0x11).out(0x0A, 0x10).out(0x0A, 0x07).out(0x0A, 0x09);
    // unmask IR0, 1, 2, 7 and the slave's IR4 (IR12)
    a.out(0x02, 0x78).out(0x0A, 0xEF);
    // timer 0: mode 2, 6000h (10ms at 2.4576MHz)
    a.out(0x77, 0x34).out(0x71, 0x00).out(0x71, 0x60);
    // OPN timer A: 24h = 00h, 25h = 0 (1024 counts), load and enable its flag
    a.out(0x188, 0x24).out(0x18A, 0x00).out(0x188, 0x25).out(0x18A, 0x00);
    a.out(0x188, 0x27).out(0x18A, 0x15);
    // CRTV on, STI, HLT loop
    a.raw(&[0xE6, 0x64, 0xFB, 0xF4, 0xEB, 0xFD]);
    // timer: count, EOI
    a.at(0x100).raw(&[0x50]).inc(0x600).out(0x00, 0x20).raw(&[0x58, 0xCF]);
    // keyboard: read the code, count, EOI
    a.at(0x120).raw(&[0x50, 0xE4, 0x41, 0xA2, 0x02, 0x06]).inc(0x604).out(0x00, 0x20).raw(&[0x58, 0xCF]);
    // CRTV: count, re-arm, EOI
    a.at(0x140).raw(&[0x50]).inc(0x606).raw(&[0xE6, 0x64]).out(0x00, 0x20).raw(&[0x58, 0xCF]);
    // OPN: count, reset the flag, EOI to both
    a.at(0x160).raw(&[0x50, 0x52]).inc(0x608);
    a.out(0x188, 0x27).out(0x18A, 0x15).out(0x08, 0x20).out(0x00, 0x20).raw(&[0x5A, 0x58, 0xCF]);
    a.b
}

#[test]
fn timer_keyboard_crtv_and_26k_interrupts() {
    let mut m = machine(&interrupt_program(), &[]);
    m.run_for(100 * MS);
    let timer = word(&m, 0x600);
    let crtv = word(&m, 0x606);
    let opn = word(&m, 0x608);
    assert!((9..=11).contains(&timer), "timer interrupts in 100ms: {}", timer);
    assert!((5..=6).contains(&crtv), "CRTV interrupts in 100ms: {}", crtv);
    // timer A: 1024 * 72 / 3.9936MHz = 18.46ms
    assert!((5..=6).contains(&opn), "OPN interrupts in 100ms: {}", opn);
    assert_eq!(word(&m, 0x604), 0);

    let a = key_code("KeyA").unwrap();
    m.key_event(a, true);
    m.run_for(5 * MS);
    m.key_event(a, false);
    m.run_for(5 * MS);
    assert_eq!(word(&m, 0x604), 2, "make and break");
    assert_eq!(rd(&m, 0x602), 0x9D, "the break code of A (1Dh | 80h)");
}

/// Character input: a US keyboard's Shift+2 ("@") is the PC-9801's @ key without
/// SHIFT, its = is SHIFT with -. Letters go by position, and SHIFT goes back to how
/// the host holds it. With カナ locked every key goes by position.
#[test]
fn character_input_types_the_key_tops() {
    let mut m = idle(&[]);
    assert!(m.has_char_input());
    fn got(m: &mut Machine) -> Vec<u8> {
        let mut v = vec![];
        for _ in 0..30 {
            m.run_for(MS);
            if inp(m, 0x43) & 2 != 0 {
                v.push(inp(m, 0x41));
            }
        }
        v
    }
    let k = |n| key_code(n).unwrap();
    m.key_event(k("ShiftLeft"), true);
    assert_eq!(got(&mut m), [0x70]);
    m.char_event(k("Digit2"), Some('@'), true);
    m.char_event(k("Digit2"), None, false);
    assert_eq!(got(&mut m), [0xF0, 0x1A, 0x9A, 0x70]);
    m.char_event(k("Quote"), Some('"'), true);
    m.char_event(k("Quote"), None, false);
    m.char_event(k("KeyA"), Some('A'), true);
    m.char_event(k("KeyA"), None, false);
    m.key_event(k("ShiftLeft"), false);
    assert_eq!(got(&mut m), [0x02, 0x82, 0x1D, 0x9D, 0xF0]);
    m.char_event(k("Equal"), Some('='), true);
    m.char_event(k("Equal"), None, false);
    assert_eq!(got(&mut m), [0x70, 0x0B, 0x8B, 0xF0]);
    // SHIFT let go before the key
    m.key_event(k("ShiftRight"), true);
    m.char_event(k("Digit2"), Some('@'), true);
    m.key_event(k("ShiftRight"), false);
    m.char_event(k("Digit2"), None, false);
    assert_eq!(got(&mut m), [0x70, 0xF0, 0x1A, 0x9A]);
    // a script's SHIFT, and CAPS, which turns it around for letters
    assert!(m.char_ahead(Some('A')));
    assert!(!m.char_ahead(Some('!')));
    assert!(m.char_ahead(Some('a')));
    assert_eq!(got(&mut m), [0x70, 0xF0]);
    m.key_event(k("CapsLock"), true);
    assert!(!m.char_ahead(Some('A')));
    assert!(m.char_ahead(Some('a')));
    assert!(m.char_ahead(None));
    assert_eq!(got(&mut m), [0x71, 0x70, 0xF0]);
    m.key_event(k("KanaMode"), true);
    m.char_event(k("BracketLeft"), Some('['), true);
    m.char_event(k("BracketLeft"), None, false);
    assert_eq!(got(&mut m), [0x72, 0x1A, 0x9A]);
}

#[test]
fn the_26k_interrupt_line_is_a_switch_and_the_board_can_be_taken_out() {
    // on INT0 (IR3, masked here) the program sees nothing from the OPN
    let mut m = machine(&interrupt_program(), &[("snd_int", 0)]);
    m.run_for(50 * MS);
    assert_eq!(word(&m, 0x608), 0);
    assert_eq!(m.signal_value("int0"), Some(1));
    assert_eq!(m.signal_value("int5"), Some(0));

    let mut m = machine(&interrupt_program(), &[("board26k", 0)]);
    m.run_for(50 * MS);
    assert_eq!(word(&m, 0x608), 0);
    assert!(word(&m, 0x600) > 0, "the rest still runs");
    assert_eq!(inp(&mut m, 0x188), 0xFF);
    assert_eq!(inp(&mut m, 0x18A), 0xFF);
}

#[test]
fn opn_registers_on_the_26k() {
    let mut m = idle(&[]);
    assert_eq!(inp(&mut m, 0x188), 0x00, "status: not busy, no flags");
    // SSG registers read back through 18Ah
    out(&mut m, 0x188, 0x00);
    out(&mut m, 0x18A, 0x5A);
    out(&mut m, 0x188, 0x00);
    assert_eq!(inp(&mut m, 0x18A), 0x5A);
    // the joystick port (nothing pressed: bits 5-0 high), bits 7-6 the interrupt
    // jumper (INT5: 11)
    out(&mut m, 0x188, 0x07);
    out(&mut m, 0x18A, 0xBF);
    out(&mut m, 0x188, 0x0E);
    assert_eq!(inp(&mut m, 0x18A), 0xFF);
    for (sw, bits) in [(0, 0x00), (1, 0x80), (3, 0x40)] {
        let mut m = idle(&[("snd_int", sw)]);
        out(&mut m, 0x188, 0x07);
        out(&mut m, 0x18A, 0xBF);
        out(&mut m, 0x188, 0x0E);
        assert_eq!(inp(&mut m, 0x18A), 0x3F | bits, "jumper {}", sw);
    }
}

#[test]
fn pic_cascade_and_masks() {
    let mut m = idle(&[]);
    for (p, v) in [(0x00, 0x11), (0x02, 0x08), (0x02, 0x80), (0x02, 0x1D), (0x08, 0x11), (0x0A, 0x10), (0x0A, 0x07), (0x0A, 0x09)] {
        out(&mut m, p, v);
    }
    out(&mut m, 0x02, 0xFF);
    out(&mut m, 0x0A, 0xEF);
    assert_eq!(inp(&mut m, 0x02), 0xFF, "master mask reads back");
    assert_eq!(inp(&mut m, 0x0A), 0xEF, "slave mask reads back");
    // the OPN's timer raises INT5: slave IR4, the master's IR7
    out(&mut m, 0x188, 0x24);
    out(&mut m, 0x18A, 0xFF);
    out(&mut m, 0x188, 0x25);
    out(&mut m, 0x18A, 0x03);
    out(&mut m, 0x188, 0x27);
    out(&mut m, 0x18A, 0x05);
    m.run_for(MS);
    assert_eq!(m.signal_value("int5"), Some(1));
    out(&mut m, 0x0A, 0x0A); // OCW3: read IRR
    assert_eq!(inp(&mut m, 0x08) & 0x10, 0x10, "slave IRR4");
    assert_eq!(m.signal_value("pic2_int"), Some(1));
    out(&mut m, 0x00, 0x0A);
    assert_eq!(inp(&mut m, 0x00) & 0x80, 0x80, "master IRR7");
    assert_eq!(m.signal_value("pic_int"), Some(0), "IR7 is masked");
    out(&mut m, 0x02, 0x7F);
    assert_eq!(m.signal_value("pic_int"), Some(1), "IR7 unmasked");
    // the slave's input masked before the CPU took it: the master's request goes too,
    // and comes back with the input
    out(&mut m, 0x0A, 0xFF);
    assert_eq!(m.signal_value("pic_int"), Some(0), "nothing to serve");
    out(&mut m, 0x0A, 0xEF);
    assert_eq!(m.signal_value("pic_int"), Some(1), "the slave asks again");
}

/// The special fully nested mode, which the BIOS sets in the master (ICW4 = 1Dh): while
/// the mouse's interrupt (slave IR5) is served, the sound's (IR4) comes through. A mouse
/// driver waits for the vertical sync in there; without it the music went slow.
#[test]
fn a_slave_in_service_asks_again_for_a_higher_level() {
    for (icw4, through) in [(0x1D, 1), (0x0D, 0)] {
        let mut m = idle(&[]);
        for (p, v) in [(0x00, 0x11), (0x02, 0x08), (0x02, 0x80), (0x02, icw4), (0x08, 0x11), (0x0A, 0x10), (0x0A, 0x07), (0x0A, 0x09)] {
            out(&mut m, p, v);
        }
        out(&mut m, 0x02, 0x7F);
        out(&mut m, 0x0A, 0xDF);
        out(&mut m, 0x7FDD, 0x00); // the mouse's interrupt on
        m.run_for(10 * MS);
        assert_eq!(m.signal_value("pic_int"), Some(1), "the mouse asks");
        // taken by polling the master, as the CPU's acknowledge does
        out(&mut m, 0x00, 0x0C);
        assert_eq!(inp(&mut m, 0x00), 0x87);
        out(&mut m, 0x08, 0x0B);
        assert_eq!(inp(&mut m, 0x08), 0x20, "the mouse's level in service");
        assert_eq!(m.signal_value("pic_int"), Some(0));
        m.run_for(20 * MS);
        assert_eq!(m.signal_value("pic_int"), Some(0), "the same level again has to wait");
        // the OPN's timer
        for (p, v) in [(0x188, 0x24), (0x18A, 0xFF), (0x188, 0x25), (0x18A, 0x03), (0x188, 0x27), (0x18A, 0x05)] {
            out(&mut m, p, v);
        }
        out(&mut m, 0x0A, 0xCF);
        m.run_for(MS);
        assert_eq!(m.signal_value("pic2_int"), Some(1), "the slave asks for IR4");
        assert_eq!(m.signal_value("pic_int"), Some(through), "ICW4 = {:02X}h", icw4);
        if through == 1 {
            out(&mut m, 0x00, 0x0C);
            assert_eq!(inp(&mut m, 0x00), 0x87);
            assert_eq!(inp(&mut m, 0x08), 0x30, "both in service");
        }
    }
}

#[test]
fn bus_mouse_counters_buttons_and_interrupt() {
    use emu_core::host::{MOUSE_LEFT, MOUSE_RIGHT};
    let mut m = idle(&[]);
    assert!(m.has_mouse());
    // X +10, Y -3, the left button down
    assert!(m.mouse(10, -3, MOUSE_LEFT));
    out(&mut m, 0x7FDD, 0x00);
    out(&mut m, 0x7FDD, 0x80); // HC: latch and clear
    let nibble = |m: &mut Machine, sel: u8| {
        out(m, 0x7FDD, 0x80 | sel << 5);
        inp(m, 0x7FD9)
    };
    assert_eq!(nibble(&mut m, 0) & 0x0F, 0x0A, "X low");
    assert_eq!(nibble(&mut m, 1) & 0x0F, 0x00, "X high");
    assert_eq!(nibble(&mut m, 2) & 0x0F, 0x0D, "Y low (-3 = FDh)");
    assert_eq!(nibble(&mut m, 3) & 0x0F, 0x0F, "Y high");
    let a = inp(&mut m, 0x7FD9);
    assert_eq!(a & 0xA0, 0x20, "left pressed (bit 7 = 0), right not (bit 5 = 1)");
    m.mouse(0, 0, MOUSE_RIGHT);
    assert_eq!(inp(&mut m, 0x7FD9) & 0xA0, 0x80, "right pressed");
    // the counters were cleared by the latch; the bit set / reset form latches too
    m.mouse(-200, 5, 0);
    out(&mut m, 0x7FDF, 0x0E); // port C bit 7 off
    out(&mut m, 0x7FDF, 0x0F); // on: latch
    assert_eq!(nibble(&mut m, 0) & 0x0F, 0x00, "X -200 clamps to -128 (80h)");
    assert_eq!(nibble(&mut m, 1) & 0x0F, 0x08);
    assert_eq!(nibble(&mut m, 2) & 0x0F, 0x05);
    assert_eq!(nibble(&mut m, 3) & 0x0F, 0x00);
    assert_eq!(inp(&mut m, 0x7FD9) & 0xA0, 0xA0, "no button");
    // a driver finds the board by what port C gives back as an output (mode 90h)
    out(&mut m, 0x7FDF, 0x90);
    out(&mut m, 0x7FDD, 0x5A);
    assert_eq!(inp(&mut m, 0x7FDD), 0x5A);
    out(&mut m, 0x7FDF, 0x93); // bits 3-0 as inputs
    assert_eq!(inp(&mut m, 0x7FDD), 0x50);

    // the interrupt: INT6 = slave IR5, 120 times a second while port C bit 4 is 0
    for (p, v) in [(0x00, 0x11), (0x02, 0x08), (0x02, 0x80), (0x02, 0x1D), (0x08, 0x11), (0x0A, 0x10), (0x0A, 0x07), (0x0A, 0x09)] {
        out(&mut m, p, v);
    }
    out(&mut m, 0x7FDF, 0x09); // bit 4 on: interrupts off
    m.run_for(20 * MS);
    out(&mut m, 0x0A, 0x0A); // OCW3: read IRR
    assert_eq!(inp(&mut m, 0x08) & 0x20, 0, "no interrupt while bit 4 is set");
    out(&mut m, 0x7FDF, 0x08);
    m.run_for(10 * MS);
    assert_eq!(inp(&mut m, 0x08) & 0x20, 0x20, "slave IRR5");
}

// ---------------------------------------------------------------- display

/// Text GDC: 80 x 25, 16 lines a row, display on.
fn text_on(m: &mut Machine) {
    gdc(m, 0x62, 0x0E, &[0x10, 0x4E, 0x07, 0x25, 0x07, 0x07, 0x90, 0x65]);
    gdc(m, 0x62, 0x4B, &[0x0F, 0x00, 0x00]);
    gdc(m, 0x62, 0x0D, &[]);
    out(m, 0x68, 0x0F); // flip-flop 7: display
}

/// Graphic GDC: 40 words a line, display on.
fn graphics_on(m: &mut Machine) {
    gdc(m, 0xA2, 0x0E, &[0x16, 0x26, 0x07, 0x25, 0x07, 0x07, 0x90, 0x65]);
    gdc(m, 0xA2, 0x0D, &[]);
}

#[test]
fn text_screen_ank_kanji_and_attributes() {
    let mut m = idle(&[]);
    text_on(&mut m);
    // 'A' in white, kanji 3021h (two cells) in red, a reversed blank in green, ANK C1h
    // in white (all eight bits of an ANK code count)
    let cells: [(u8, u8, u8); 5] = [(0x41, 0x00, 0xE1), (0x10, 0x21, 0x41), (0x90, 0x21, 0x41), (0x20, 0x00, 0x85), (0xC1, 0x00, 0xE1)];
    for (i, &(lo, hi, attr)) in cells.iter().enumerate() {
        let a = 0xA0000 + i as u32 * 2;
        wr(&mut m, a, lo);
        wr(&mut m, a + 1, hi);
        wr(&mut m, 0xA2000 + i as u32 * 2, attr);
    }
    // the next row's 'A' hidden (attribute bit 0 clear)
    wr(&mut m, 0xA0000 + 160, 0x41);
    wr(&mut m, 0xA2000 + 160, 0xE0);
    m.run_for(40 * MS);
    let white = 0xFFFFFF;
    let red = 0xFF0000;
    let green = 0x00FF00;
    for y in [0, 7, 15] {
        assert_eq!(pixel(&m, 0, y), white);
        assert_eq!(pixel(&m, 3, y), white);
        assert_eq!(pixel(&m, 4, y), 0);
        // AAh, then 55h
        assert_eq!(pixel(&m, 8, y), red);
        assert_eq!(pixel(&m, 9, y), 0);
        assert_eq!(pixel(&m, 16, y), 0);
        assert_eq!(pixel(&m, 17, y), red);
        // reversed space
        assert_eq!(pixel(&m, 24, y), green);
        assert_eq!(pixel(&m, 31, y), green);
        // C1h: 0Fh, not 41h's F0h
        assert_eq!(pixel(&m, 32, y), 0);
        assert_eq!(pixel(&m, 36, y), white);
    }
    assert_eq!(pixel(&m, 0, 16), 0, "row 1 is hidden");
    assert_eq!(pixel(&m, 40, 0), 0);

    // the kanji's second cell shows its right half whatever its code: NEC's BASIC
    // puts 0087h there; without a left half before it, 0041h is an 'A' again
    for (lo, hi) in [(0x87, 0x00), (0x41, 0x00)] {
        wr(&mut m, 0xA0000 + 4, lo);
        wr(&mut m, 0xA0000 + 5, hi);
        m.run_for(40 * MS);
        assert_eq!((pixel(&m, 16, 0), pixel(&m, 17, 0)), (0, red), "{:02X}{:02X}h", hi, lo);
    }
    wr(&mut m, 0xA0000 + 2, 0x20);
    wr(&mut m, 0xA0000 + 3, 0x00);
    m.run_for(40 * MS);
    assert_eq!((pixel(&m, 16, 0), pixel(&m, 20, 0)), (red, 0));

    // the right half's code alone is that half; twice, both halves (MS-DOS's boot sector)
    for (first, left) in [(0x20u8, 0), (0x90, red)] {
        for (a, v) in [(2, first), (3, if left == 0 { 0 } else { 0x21 }), (4, 0x90), (5, 0x21)] {
            wr(&mut m, 0xA0000 + a, v);
        }
        m.run_for(40 * MS);
        assert_eq!((pixel(&m, 8, 0), pixel(&m, 9, 0)), (left, 0), "{:02X}h", first);
        assert_eq!((pixel(&m, 16, 0), pixel(&m, 17, 0)), (0, red), "{:02X}h", first);
    }

    // flip-flop 7 off: no text
    out(&mut m, 0x68, 0x0E);
    m.run_for(40 * MS);
    assert_eq!(pixel(&m, 0, 0), 0);
}

#[test]
fn text_attributes_cursor_and_line_counter() {
    let mut m = idle(&[]);
    text_on(&mut m);
    let cell = |m: &mut Machine, w: u32, lo: u8, hi: u8, attr: u8| {
        wr(m, 0xA0000 + w * 2, lo);
        wr(m, 0xA0000 + w * 2 + 1, hi);
        wr(m, 0xA2000 + w * 2, attr);
    };
    let (white, red, green) = (0xFFFFFF, 0xFF0000, 0x00FF00);
    cell(&mut m, 0, 0x41, 0x00, 0xE1);
    // secret + reverse: a solid green block
    cell(&mut m, 1, 0x41, 0x00, 0x84);
    // underlined blanks, the second one secret: the line still shows
    cell(&mut m, 2, 0x00, 0x00, 0x89);
    cell(&mut m, 3, 0x41, 0x00, 0x88);
    // kanji 3021h in red at columns 5-6, the cursor on its left half (steady,
    // lines 0-15)
    cell(&mut m, 5, 0x10, 0x21, 0x41);
    cell(&mut m, 6, 0x90, 0x21, 0x41);
    gdc(&mut m, 0x62, 0x4B, &[0x8F, 0x20, 0x78]);
    gdc(&mut m, 0x62, 0x49, &[0x05, 0x00, 0x00]);
    m.run_for(40 * MS);
    assert_eq!(pixel(&m, 0, 0), white);
    assert_eq!(pixel(&m, 8, 0), green, "reverse covers secret");
    assert_eq!(pixel(&m, 15, 15), green);
    // the underline on line 15, half a cell to the right
    assert_eq!(pixel(&m, 19, 15), 0);
    assert_eq!(pixel(&m, 20, 15), green);
    assert_eq!(pixel(&m, 27, 15), green);
    assert_eq!(pixel(&m, 20, 14), 0);
    assert_eq!(pixel(&m, 24, 0), 0, "secret");
    assert_eq!(pixel(&m, 28, 15), green, "a secret cell's underline");
    // the cursor inverts both halves: AAh -> 55h, 55h -> AAh
    assert_eq!(pixel(&m, 40, 0), 0);
    assert_eq!(pixel(&m, 41, 0), red);
    assert_eq!(pixel(&m, 48, 0), red);
    assert_eq!(pixel(&m, 49, 0), 0);
    gdc(&mut m, 0x62, 0x4B, &[0x0F, 0x00, 0x00]);

    // the line counter: PL 1Eh puts the character face two lines down
    out(&mut m, 0x70, 0x1E);
    out(&mut m, 0x72, 0x11);
    m.run_for(40 * MS);
    assert_eq!(pixel(&m, 0, 0), 0);
    assert_eq!(pixel(&m, 0, 1), 0);
    assert_eq!(pixel(&m, 0, 2), white);
    assert_eq!(pixel(&m, 20, 15), 0, "the underline is at BL");
    // CL 0Ch: a 12-line character face
    out(&mut m, 0x70, 0x00);
    out(&mut m, 0x72, 0x0F);
    out(&mut m, 0x74, 0x0C);
    m.run_for(40 * MS);
    assert_eq!(pixel(&m, 0, 11), white);
    assert_eq!(pixel(&m, 0, 12), 0);
    out(&mut m, 0x74, 0x10);

    // smooth scroll: row 0 is the scroll area (SUR 0, SDR 0) and runs 4 lines
    // ahead, into row 1's 'A'
    cell(&mut m, 90, 0x41, 0x00, 0xE1);
    out(&mut m, 0x76, 0x04);
    m.run_for(40 * MS);
    assert_eq!(pixel(&m, 80, 11), 0);
    assert_eq!(pixel(&m, 80, 12), white);
    assert_eq!(pixel(&m, 80, 16), white, "row 1 itself is outside the area");
    assert_eq!(pixel(&m, 0, 11), white);
    assert_eq!(pixel(&m, 0, 12), 0, "row 0's 'A' scrolled up by 4 lines");
}

#[test]
fn cg_window_odd_bytes_for_user_characters() {
    let mut m = idle(&[]);
    out(&mut m, 0x68, 0x0B); // KAC dot access
    // user character 7621h: only the odd bytes, the half by A5h bit 5
    out(&mut m, 0xA3, 0x56);
    out(&mut m, 0xA1, 0x21);
    out(&mut m, 0xA5, 0x20);
    m.mem_write("main", 0xA4001, 0x3C).unwrap();
    m.mem_write("main", 0xA4000, 0x99).unwrap();
    out(&mut m, 0xA5, 0x00);
    m.mem_write("main", 0xA4001, 0xC3).unwrap();
    out(&mut m, 0xA5, 0x20);
    assert_eq!(m.mem_read("main", 0xA4001), Some(0x3C));
    assert_eq!(m.mem_read("main", 0xA4000), Some(0xFF), "even bytes are not there");
    assert_eq!(inp(&mut m, 0xA9), 0x3C);
    out(&mut m, 0xA5, 0x00);
    assert_eq!(m.mem_read("main", 0xA4001), Some(0xC3));
    // kanji 3021h: left at 2n, right at 2n + 1
    out(&mut m, 0xA3, 0x10);
    assert_eq!(m.mem_read("main", 0xA4000), Some(KANJI.0));
    assert_eq!(m.mem_read("main", 0xA4001), Some(KANJI.1));
}

/// The mark of a user character's right half: bit 7 of either byte.
#[test]
fn user_character_halves() {
    let mut m = idle(&[]);
    text_on(&mut m);
    // 7663h: the left half solid, the right half with the last dot only
    out(&mut m, 0x68, 0x0B);
    out(&mut m, 0xA1, 0x63);
    out(&mut m, 0xA3, 0x56);
    for line in 0..16 {
        out(&mut m, 0xA5, 0x20 | line);
        out(&mut m, 0xA9, 0xFF);
        out(&mut m, 0xA5, line);
        out(&mut m, 0xA9, 0x01);
    }
    for (i, b) in [0x56, 0x63, 0x56, 0xE3, 0x56, 0x63, 0xD6, 0x63].into_iter().enumerate() {
        wr(&mut m, 0xA0000 + i as u32, b);
        wr(&mut m, 0xA2000 + (i as u32 & !1), 0xE1);
    }
    m.run_for(40 * MS);
    for x in [0, 16] {
        assert_eq!((pixel(&m, x, 5), pixel(&m, x + 7, 5)), (0xFFFFFF, 0xFFFFFF), "left at {}", x);
        assert_eq!((pixel(&m, x + 8, 5), pixel(&m, x + 15, 5)), (0, 0xFFFFFF), "right at {}", x + 8);
    }
}

#[test]
fn cg_ports_read_the_font() {
    let mut m = idle(&[]);
    out(&mut m, 0xA3, 0x00);
    out(&mut m, 0xA1, 0x41);
    out(&mut m, 0xA5, 0x03);
    assert_eq!(inp(&mut m, 0xA9), ANK_A);
    // kanji 3021h: A3h = 30h - 20h, A1h = 21h; A5h bit 5 picks the left half
    out(&mut m, 0xA3, 0x10);
    out(&mut m, 0xA1, 0x21);
    out(&mut m, 0xA5, 0x22);
    assert_eq!(inp(&mut m, 0xA9), KANJI.0);
    out(&mut m, 0xA5, 0x02);
    assert_eq!(inp(&mut m, 0xA9), KANJI.1);
    // half-width 2930h: the left half only
    out(&mut m, 0xA3, 0x09);
    out(&mut m, 0xA1, 0x30);
    out(&mut m, 0xA5, 0x22);
    assert_eq!(inp(&mut m, 0xA9), HALF);
    out(&mut m, 0xA5, 0x02);
    assert_eq!(inp(&mut m, 0xA9), 0, "nothing in the right half");
}

#[test]
fn graphics_digital_and_16_colour_palettes() {
    let mut m = idle(&[]);
    graphics_on(&mut m);
    // pixel 0 plane B, 1 plane R, 2 plane G, 3 plane I
    wr(&mut m, 0xA8000, 0x80);
    wr(&mut m, 0xB0000, 0x40);
    wr(&mut m, 0xB8000, 0x20);
    wr(&mut m, 0xE0000, 0x10);
    assert_eq!(rd(&m, 0xE0000), 0x10, "plane I is there");
    m.run_for(40 * MS);
    // the digital palette's reset values: 1 blue, 2 red, 4 green; 8 colours only
    assert_eq!(pixel(&m, 0, 0), 0x0000FF);
    assert_eq!(pixel(&m, 1, 0), 0xFF0000);
    assert_eq!(pixel(&m, 2, 0), 0x00FF00);
    assert_eq!(pixel(&m, 3, 0), 0);
    // digital: AEh low nibble is colour 4 (GRB): make it white
    out(&mut m, 0xAE, 0x07);
    m.run_for(40 * MS);
    assert_eq!(pixel(&m, 2, 0), 0xFFFFFF);

    // 16 colours: 6Ah = 01h, colour 8 = (G 5, R A, B F)
    out(&mut m, 0x6A, 0x01);
    out(&mut m, 0xA8, 0x08);
    out(&mut m, 0xAA, 0x05);
    out(&mut m, 0xAC, 0x0A);
    out(&mut m, 0xAE, 0x0F);
    m.run_for(40 * MS);
    assert_eq!(pixel(&m, 3, 0), 0xAA55FF);
    // colour 1's default in the analogue palette: blue 7
    assert_eq!(pixel(&m, 0, 0), 0x000077);

    // two pages: A6h = 1 writes page 1, A4h = 1 shows it
    out(&mut m, 0xA6, 0x01);
    wr(&mut m, 0xA8000, 0x01);
    assert_eq!(rd(&m, 0xA8000), 0x01);
    out(&mut m, 0xA6, 0x00);
    assert_eq!(rd(&m, 0xA8000), 0x80);
    out(&mut m, 0xA4, 0x01);
    m.run_for(40 * MS);
    assert_eq!(pixel(&m, 0, 0), 0);
    assert_eq!(pixel(&m, 7, 0), 0x000077);
}

#[test]
fn grcg_tdw_tcr_and_rmw() {
    let mut m = idle(&[]);
    let rdx = |m: &mut Machine, a: u32| m.mem_read("main", a).unwrap();
    wr(&mut m, 0xA8000, 0x0F);
    wr(&mut m, 0xB0000, 0xF0);
    // TDW: tiles B FF, R 00, G 55 (I left alone); the data written does not matter
    out(&mut m, 0x7C, 0x88);
    for t in [0xFF, 0x00, 0x55, 0xAA] {
        out(&mut m, 0x7E, t);
    }
    wr(&mut m, 0xA8001, 0x00);
    wr(&mut m, 0xE0001, 0x12);
    // TCR: 1 where B R G all match the tiles
    assert_eq!(rdx(&mut m, 0xB8001), 0xFF, "a byte just filled matches");
    assert_eq!(rdx(&mut m, 0xA8000), 0x0A, "B 0F ~ FF, R F0 ~ 00, G 00 ~ 55: 0F & 0F & AA");
    // RMW: the written byte's 1s take the tiles; reads are the plane's own
    out(&mut m, 0x7C, 0xC8);
    for t in [0x00, 0xFF, 0xFF, 0x00] {
        out(&mut m, 0x7E, t);
    }
    wr(&mut m, 0xA8000, 0x3C);
    assert_eq!(rdx(&mut m, 0xB0000), 0xFC, "R F0 with 3C set");
    assert_eq!(rdx(&mut m, 0xA8000), 0x03, "B 0F with 3C cleared");
    // off: plain planes again
    out(&mut m, 0x7C, 0x00);
    assert_eq!([rd(&m, 0xA8001), rd(&m, 0xB0001), rd(&m, 0xB8001), rd(&m, 0xE0001)], [0xFF, 0x00, 0x55, 0x00]);
    assert_eq!([rd(&m, 0xA8000), rd(&m, 0xB0000), rd(&m, 0xB8000)], [0x03, 0xFC, 0x3C]);
}

#[test]
fn without_the_16_colour_board() {
    let mut m = idle(&[("color16", 0)]);
    graphics_on(&mut m);
    wr(&mut m, 0xE0000, 0x10);
    assert_eq!(rd(&m, 0xE0000), 0xFF, "no plane I");
    wr(&mut m, 0xA8000, 0x80);
    out(&mut m, 0x6A, 0x01);
    m.run_for(40 * MS);
    assert_eq!(pixel(&m, 0, 0), 0x0000FF, "still the digital palette");
}

#[test]
fn gdc_draws_lines_and_rectangles() {
    let mut m = idle(&[]);
    graphics_on(&mut m);
    gdc(&mut m, 0xA2, 0x23, &[]); // WDAT mode: set
    gdc(&mut m, 0xA2, 0x78, &[0xFF, 0xFF]); // PRAM 8-9: solid pattern
    // a 16-dot line along +x from (0, 10) in plane B
    gdc(&mut m, 0xA2, 0x49, &[0x90, 0x41, 0x00]);
    gdc(&mut m, 0xA2, 0x4C, &[0x0A, 0x0F, 0x00, 0xF1, 0x3F, 0xE2, 0x3F, 0x00, 0x00]);
    gdc(&mut m, 0xA2, 0x6C, &[]);
    let row = 0xA8000 + 10 * 80;
    assert_eq!((rd(&m, row), rd(&m, row + 1), rd(&m, row + 2)), (0xFF, 0xFF, 0x00));
    // a 45-degree line: (0, 40) to (7, 47) along dir 1
    gdc(&mut m, 0xA2, 0x49, &[0x40, 0x46, 0x00]);
    gdc(&mut m, 0xA2, 0x4C, &[0x09, 0x07, 0x00, 0x07, 0x00, 0x00, 0x00, 0x0E, 0x00]);
    gdc(&mut m, 0xA2, 0x6C, &[]);
    for i in 0..8 {
        assert_eq!(rd(&m, 0xA8000 + (40 + i) * 80), 0x80 >> i, "diagonal line {}", i);
    }
    // a rectangle in plane G at (0, 20): 8 dots down, 4 right, 8 up, 4 left
    gdc(&mut m, 0xA2, 0x49, &[0x20, 0xC3, 0x00]);
    gdc(&mut m, 0xA2, 0x4C, &[0x40, 0x03, 0x00, 0x08, 0x00, 0x04, 0x00, 0xFF, 0x3F]);
    gdc(&mut m, 0xA2, 0x6C, &[]);
    let g = |y: u32| rd(&m, 0xB8000 + y * 80);
    assert_eq!(g(20), 0xF8);
    assert_eq!(g(24), 0x88);
    assert_eq!(g(28), 0xF8);
    assert_eq!(g(29), 0x00);
    // and the picture shows them
    m.run_for(40 * MS);
    assert_eq!(pixel(&m, 15, 10), 0x0000FF);
    assert_eq!(pixel(&m, 16, 10), 0);
    assert_eq!(pixel(&m, 4, 24), 0x00FF00);
    // CURD reads the cursor back through the FIFO
    gdc(&mut m, 0xA2, 0x49, &[0x34, 0x12, 0x30]);
    gdc(&mut m, 0xA2, 0xE0, &[]);
    assert_eq!(inp(&mut m, 0xA0) & 1, 1, "data ready");
    let curd: Vec<u8> = (0..5).map(|_| inp(&mut m, 0xA2)).collect();
    assert_eq!(curd, vec![0x34, 0x12, 0x00, 0x08, 0x00]);
}

/// The planes in the graphic GDC's addresses: I at 0, B at 4000h, R at 8000h, G at
/// C000h (N88-BASIC(86) outlines with the GDC, then paints a plane with the CPU).
#[test]
fn gdc_addresses_of_the_planes() {
    let mut m = idle(&[]);
    graphics_on(&mut m);
    gdc(&mut m, 0xA2, 0x23, &[]);
    gdc(&mut m, 0xA2, 0x78, &[0xFF, 0xFF]);
    for (hi, seg) in [(0x00, 0xE0000u32), (0x40, 0xA8000), (0x80, 0xB0000), (0xC0, 0xB8000)] {
        // 8 dots from the left of line 0
        gdc(&mut m, 0xA2, 0x49, &[0x00, hi, 0x00]);
        gdc(&mut m, 0xA2, 0x4C, &[0x0A, 0x07, 0x00, 0xF9, 0x3F, 0xF2, 0x3F, 0x00, 0x00]);
        gdc(&mut m, 0xA2, 0x6C, &[]);
        for s in [0xA8000, 0xB0000, 0xB8000, 0xE0000] {
            assert_eq!(rd(&m, s), if s == seg { 0xFF } else { 0 }, "{:02X}00h: {:05X}", hi, s);
        }
        wr(&mut m, seg, 0);
    }
}

/// The graphic GDC at 5MHz, set as NEC's BIOS does: 80 display cycles and PITCH 80
/// for the 40 words of a line, the display area's image bit and FIGS's GD.
#[test]
fn the_graphic_gdc_at_5mhz_has_the_same_screen() {
    let mut m = idle(&[]);
    graphics_on(&mut m);
    out(&mut m, 0x6A, 0x83);
    out(&mut m, 0x6A, 0x85);
    gdc(&mut m, 0xA2, 0x0E, &[0x02, 0x4E, 0x07, 0x25, 0x87, 0x07, 0x90, 0x65]);
    gdc(&mut m, 0xA2, 0x47, &[0x50]);
    gdc(&mut m, 0xA2, 0x4B, &[0x00]);
    gdc(&mut m, 0xA2, 0x70, &[0x00, 0x00, 0x00, 0x59]);
    gdc(&mut m, 0xA2, 0x0D, &[]);
    // the CPU's dots at the left of lines 1 and 399
    wr(&mut m, 0xA8000 + 80, 0x80);
    wr(&mut m, 0xA8000 + 399 * 80, 0x80);
    // a 45-degree line: (0, 40) to (7, 47) along dir 1
    gdc(&mut m, 0xA2, 0x23, &[]);
    gdc(&mut m, 0xA2, 0x78, &[0xFF, 0xFF]);
    gdc(&mut m, 0xA2, 0x49, &[0x40, 0x46, 0x00]);
    gdc(&mut m, 0xA2, 0x4C, &[0x09, 0x07, 0x40, 0x07, 0x00, 0x00, 0x00, 0x0E, 0x00]);
    gdc(&mut m, 0xA2, 0x6C, &[]);
    for i in 0..8 {
        assert_eq!(rd(&m, 0xA8000 + (40 + i) * 80), 0x80 >> i, "diagonal line {}", i);
    }
    m.run_for(40 * MS);
    assert_eq!((pixel(&m, 0, 0), pixel(&m, 0, 1), pixel(&m, 0, 2)), (0, 0x0000FF, 0));
    assert_eq!((pixel(&m, 0, 398), pixel(&m, 0, 399)), (0, 0x0000FF));
    assert_eq!(pixel(&m, 7, 47), 0x0000FF);
    // back to 2.5MHz: the pitch is in words again
    out(&mut m, 0x6A, 0x82);
    out(&mut m, 0x6A, 0x84);
    gdc(&mut m, 0xA2, 0x47, &[0x28]);
    m.run_for(40 * MS);
    assert_eq!((pixel(&m, 0, 1), pixel(&m, 0, 2)), (0x0000FF, 0));
}

/// The display areas' lengths count lines of the screen, also where each line of the
/// VRAM is shown twice (200 lines): Xevious scrolls so, 148 lines from the middle of
/// its 200, then 252 from the top.
#[test]
fn display_areas_count_the_lines_of_the_screen() {
    let mut m = idle(&[]);
    graphics_on(&mut m);
    gdc(&mut m, 0xA2, 0x47, &[0x28]);
    gdc(&mut m, 0xA2, 0x4B, &[0x01]);
    // from line 126 (word 13B0h) for 94h lines, then from line 0 for FCh
    gdc(&mut m, 0xA2, 0x70, &[0xB0, 0x13, 0x40, 0x09, 0x00, 0x00, 0xC0, 0x0F]);
    gdc(&mut m, 0xA2, 0x0D, &[]);
    for line in [0, 125, 199] {
        wr(&mut m, 0xA8000 + line * 80, 0x80);
    }
    m.run_for(40 * MS);
    let lit: Vec<usize> = (0..400).filter(|&y| pixel(&m, 0, y) != 0).collect();
    assert_eq!(lit, [146, 147, 148, 149, 398, 399]);
}

/// The SYNC parameters of 30BIOS for 30 rows: the picture has 480 lines and the frame
/// 522; the graphic screen's place follows from its own parameters (all 480 lines, or
/// 400 in the middle). The usual parameters bring the usual picture back.
#[test]
fn a_text_gdc_told_480_lines_makes_the_picture_higher() {
    let size = |m: &Machine| m.screen(0).map(|f| (f.width, f.height, f.pixels.len())).unwrap();
    let frame = |m: &mut Machine| {
        let mut edge = || {
            for v in [0, 1] {
                while m.signal_value("vsync").unwrap() != v {
                    m.run_for(MS / 100);
                }
            }
            m.now()
        };
        let t = edge();
        (edge() - t) as f64 / MS as f64
    };
    let mut m = idle(&[]);
    text_on(&mut m);
    graphics_on(&mut m);
    // row 29 of the text (word 80 x 29) and the graphic screen's first line
    wr(&mut m, 0xA0000 + 80 * 29 * 2, 0x41);
    wr(&mut m, 0xA2000 + 80 * 29 * 2, 0xE1);
    wr(&mut m, 0xA8000 + 79, 0x01);
    m.run_for(60 * MS);
    assert_eq!(size(&m), (640, 400, 640 * 400));
    assert!((frame(&mut m) - 17.72).abs() < 0.05, "440 lines of 24.83kHz");

    gdc(&mut m, 0x62, 0x0E, &[0x00, 0x4E, 0x47, 0x26, 0x07, 0x0C, 0xE0, 0x31]);
    gdc(&mut m, 0x62, 0x0D, &[]);
    gdc(&mut m, 0xA2, 0x0E, &[0x02, 0x26, 0x43, 0x12, 0x83, 0x0C, 0xE0, 0x31]);
    gdc(&mut m, 0xA2, 0x0D, &[]);
    m.run_for(60 * MS);
    assert_eq!(size(&m), (640, 480, 640 * 480));
    assert_eq!((pixel(&m, 0, 463), pixel(&m, 0, 464), pixel(&m, 0, 479)), (0, 0xFFFFFF, 0xFFFFFF), "the 30th row");
    let lit = |m: &Machine| (0..480).filter(|&y| pixel(m, 639, y) != 0).collect::<Vec<_>>();
    assert_eq!(lit(&m)[0], 0, "the graphic screen from the top");
    let t = frame(&mut m);
    assert!((t - 21.03).abs() < 0.05, "522 lines of 24.83kHz: {t}ms");

    // the graphic GDC with 400 lines, 40 more before and after them
    gdc(&mut m, 0xA2, 0x0E, &[0x02, 0x26, 0x43, 0x12, 0x83, 0x34, 0x90, 0xD1]);
    gdc(&mut m, 0xA2, 0x0D, &[]);
    m.run_for(60 * MS);
    assert_eq!(lit(&m), [40], "the graphic screen in the middle");

    text_on(&mut m);
    m.run_for(60 * MS);
    assert_eq!(size(&m), (640, 400, 640 * 400));
    assert!((frame(&mut m) - 17.72).abs() < 0.05);
}

#[test]
fn system_ports_report_the_monitor_and_colours() {
    // MS-DOS reads 33h bit 3 to pick 16-line text rows (24kHz) over 8-line ones
    let mut m = idle(&[]);
    let v = inp(&mut m, 0x33);
    assert_eq!(v & 0x08, 0x08, "33h = {:02X}: a 24kHz monitor", v);
    assert_eq!(v & 0x06, 0, "no parity errors");
    // 42h: an RGB monitor (DIP SW 1-3), the 16-colour mode allowed (DIP SW 1-8)
    let v = inp(&mut m, 0x42);
    assert_eq!(v & 0xD8, 0x90, "42h = {:02X}", v);
    let mut m = idle(&[("color16", 0)]);
    assert_eq!(inp(&mut m, 0x42) & 0x08, 0x08, "8 colours only");
}

#[test]
fn crtv_status_and_vsync() {
    let mut m = idle(&[]);
    let mut seen = (false, false);
    for _ in 0..200 {
        m.run_for(MS / 5);
        let s = inp(&mut m, 0x60);
        if s & 0x20 != 0 {
            seen.0 = true;
        } else {
            seen.1 = true;
        }
    }
    assert_eq!(seen, (true, true), "the vertical blank bit comes and goes");
    // CRTV: raised at the next vertical blank after a write to 64h, once
    let crtv = |m: &mut Machine| {
        let mut n = 0;
        let mut last = 0;
        for _ in 0..200 {
            m.run_for(MS / 5);
            let v = m.signal_value("crtv").unwrap();
            if v == 1 && last == 0 {
                n += 1;
            }
            last = v;
        }
        n
    };
    assert_eq!(crtv(&mut m), 0, "CRTV needs 64h");
    out(&mut m, 0x64, 0);
    assert_eq!(crtv(&mut m), 1);
}

// ---------------------------------------------------------------- EMS

#[test]
fn io_bank_memory() {
    let mut m = idle(&[("ems_banks", 4)]);
    wr(&mut m, 0x80000, 0x11);
    wr(&mut m, 0x9FFFF, 0x1F);
    assert_eq!(inp(&mut m, 0xEC), 0);
    out(&mut m, 0xEC, 1);
    assert_eq!(inp(&mut m, 0xEC), 1);
    assert_eq!(rd(&m, 0x80000), 0x00, "bank 1 is the board's");
    wr(&mut m, 0x80000, 0x22);
    out(&mut m, 0xEC, 4);
    wr(&mut m, 0x9FFFF, 0x44);
    out(&mut m, 0xEC, 1);
    assert_eq!(rd(&m, 0x80000), 0x22);
    out(&mut m, 0xEC, 4);
    assert_eq!(rd(&m, 0x9FFFF), 0x44);
    // bank 0 and banks past the board: the main RAM
    out(&mut m, 0xEC, 0);
    assert_eq!((rd(&m, 0x80000), rd(&m, 0x9FFFF)), (0x11, 0x1F));
    out(&mut m, 0xEC, 5);
    assert_eq!(rd(&m, 0x80000), 0x11);
    // below 80000h never changes
    wr(&mut m, 0x7FFFF, 0x77);
    out(&mut m, 0xEC, 1);
    assert_eq!(rd(&m, 0x7FFFF), 0x77);

    let mut m = idle(&[]);
    assert_eq!(inp(&mut m, 0xEC), 0xFF, "no board");
    wr(&mut m, 0x80000, 0x11);
    out(&mut m, 0xEC, 1);
    assert_eq!(rd(&m, 0x80000), 0x11);
}

// ---------------------------------------------------------------- floppy

/// A 2HD D88 image: track 0 side 0, sector 1, 1024 bytes of (i * 7) & FFh.
fn d88_2hd() -> Vec<u8> {
    let mut d = vec![0u8; 0x2B0];
    d[0x1B] = 0x20;
    let off = d.len() as u32;
    d[0x20..0x24].copy_from_slice(&off.to_le_bytes());
    let mut h = [0u8; 16];
    h[2] = 1; // R
    h[3] = 3; // N: 1024 bytes
    h[4] = 1; // sectors in the track
    h[0x0E..0x10].copy_from_slice(&1024u16.to_le_bytes());
    d.extend_from_slice(&h);
    d.extend((0..1024u32).map(|i| (i * 7) as u8));
    let size = d.len() as u32;
    d[0x1C..0x20].copy_from_slice(&size.to_le_bytes());
    d
}

/// The FDC's status port: 90h, or C8h with the 640KB interface chosen (BEh).
fn fdc_port(m: &mut Machine) -> u32 {
    if inp(m, 0xBE) & 1 != 0 { 0x90 } else { 0xC8 }
}

fn fdc_cmd(m: &mut Machine, bytes: &[u8]) {
    let p = fdc_port(m);
    for &b in bytes {
        out(m, p + 2, b);
    }
}

fn fdc_result(m: &mut Machine) -> Vec<u8> {
    let (mut r, p) = (vec![], fdc_port(m));
    while inp(m, p) & 0xD0 == 0xD0 {
        r.push(inp(m, p + 2));
    }
    r
}

/// A sector with a bad data CRC, read by DMA whole or in part: TC comes before the
/// CRC, and the command ends abnormally all the same, at that sector.
#[test]
fn fdc_tells_a_crc_error_that_comes_with_tc() {
    for len in [1024u32, 512] {
        let mut m = idle(&[]);
        let mut d = d88_2hd();
        d[0x2B0 + 8] = 0xB0;
        m.insert_media("fdd0", d, "t.d88").unwrap();
        out(&mut m, 0x19, 0x00);
        out(&mut m, 0x17, 0x46);
        out(&mut m, 0x09, 0x00);
        out(&mut m, 0x09, 0x00);
        out(&mut m, 0x23, 0x01);
        out(&mut m, 0x0B, (len - 1) as u8);
        out(&mut m, 0x0B, ((len - 1) >> 8) as u8);
        out(&mut m, 0x15, 0x02);
        fdc_cmd(&mut m, &[0x03, 0xC1, 0x0A]);
        fdc_cmd(&mut m, &[0x46, 0x00, 0x00, 0x00, 0x01, 0x03, 0x01, 0x1B, 0xFF]);
        m.run_for(100 * MS);
        assert_eq!(fdc_result(&mut m), vec![0x40, 0x20, 0x20, 0, 0, 1, 3], "{} bytes", len);
        assert_eq!(rd(&m, 0x10000 + len - 1), ((len - 1) * 7) as u8, "the data comes too");
    }
}

/// READ DIAGNOSTIC with an N longer than the track, on a track whose first sector's ID
/// has a bad CRC: the data comes, and the command ends abnormally with DE without DD.
#[test]
fn fdc_read_diagnostic_tells_an_id_error() {
    for (status, st) in [(0xA0, [0x40, 0x24, 0x00]), (0x00, [0x00, 0x04, 0x00])] {
        let mut m = idle(&[]);
        let mut d = d88_2hd();
        d.truncate(0x2B0);
        // C0 H52h R5Ah N7 with no data, then C0 H52h RFFh N0, FM
        d.extend_from_slice(&[0, 0x52, 0x5A, 7, 2, 0, 0x40, 0, status, 0, 0, 0, 0, 0, 0, 0]);
        d.extend_from_slice(&[0, 0x52, 0xFF, 0, 2, 0, 0x40, 0, 0, 0, 0, 0, 0, 0, 128, 0]);
        d.extend_from_slice(&[0x77; 128]);
        let size = d.len() as u32;
        d[0x1C..0x20].copy_from_slice(&size.to_le_bytes());
        m.insert_media("fdd0", d, "t.d88").unwrap();
        out(&mut m, 0x19, 0x00);
        out(&mut m, 0x17, 0x46);
        for v in [0x00, 0x00] {
            out(&mut m, 0x09, v);
        }
        out(&mut m, 0x23, 0x01);
        for v in [0xFF, 0x00] {
            out(&mut m, 0x0B, v);
        }
        out(&mut m, 0x15, 0x02);
        fdc_cmd(&mut m, &[0x03, 0xC1, 0x0A]);
        fdc_cmd(&mut m, &[0x02, 0x00, 0x00, 0x00, 0x00, 0x10, 0xBA, 0x90, 0xFF]);
        m.run_for(100 * MS);
        assert_eq!(fdc_result(&mut m)[..3], st, "D88 status {status:02X}h");
        assert!((0..256).any(|i| rd(&m, 0x10000 + i) == 0x77), "the data came");
    }
}

/// 94h bit 6 forces READY: RECALIBRATE then finds the empty drives too, and still
/// not those that are not there (NEC's BIOS counts the drives this way).
#[test]
fn fdc_forced_ready_finds_the_empty_drives() {
    let mut m = idle(&[]);
    for (ctl, want) in [(0x18, [0x68, 0x69, 0x72, 0x73]), (0x48, [0x20, 0x21, 0x72, 0x73])] {
        out(&mut m, 0x94, ctl);
        for u in 0..4u8 {
            fdc_cmd(&mut m, &[0x07, u]);
            m.run_for(10 * MS);
            fdc_cmd(&mut m, &[0x08]);
            assert_eq!(fdc_result(&mut m), vec![want[u as usize], 0], "94h = {ctl:02X}h, unit {u}");
        }
    }
}

/// A sector that is on the track three times (one that reads differently each time):
/// every read gets the next.
#[test]
fn fdc_reads_sectors_with_the_same_id_in_turn() {
    let mut m = idle(&[]);
    let mut d = d88_2hd();
    d.truncate(0x2B0);
    for i in 1..=3u8 {
        // C0 H0 R1 N0, 3 sectors, FM, 128 bytes
        d.extend_from_slice(&[0, 0, 1, 0, 3, 0, 0x40, 0, 0, 0, 0, 0, 0, 0, 128, 0]);
        d.extend_from_slice(&[i; 128]);
    }
    let size = d.len() as u32;
    d[0x1C..0x20].copy_from_slice(&size.to_le_bytes());
    m.insert_media("fdd0", d, "t.d88").unwrap();
    let mut got = vec![];
    for _ in 0..4 {
        out(&mut m, 0x19, 0x00);
        out(&mut m, 0x17, 0x46);
        out(&mut m, 0x09, 0x00);
        out(&mut m, 0x09, 0x00);
        out(&mut m, 0x23, 0x01);
        out(&mut m, 0x0B, 0x7F);
        out(&mut m, 0x0B, 0x00);
        out(&mut m, 0x15, 0x02);
        fdc_cmd(&mut m, &[0x03, 0xC1, 0x0A]);
        fdc_cmd(&mut m, &[0x06, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x1B, 0x80]);
        m.run_for(100 * MS);
        assert_eq!(fdc_result(&mut m)[0] & 0xC0, 0);
        got.push(rd(&m, 0x10000));
    }
    assert_eq!(got, vec![1, 2, 3, 1]);
}

#[test]
fn fdc_reads_a_2hd_sector_by_dma() {
    let mut m = idle(&[]);
    m.insert_media("fdd0", d88_2hd(), "t.d88").unwrap();
    // DMA channel 2: to memory, single, 1024 bytes at 1:0000 (10000h)
    out(&mut m, 0x19, 0x00); // clear the byte flip-flop
    out(&mut m, 0x17, 0x46);
    out(&mut m, 0x09, 0x00);
    out(&mut m, 0x09, 0x00);
    out(&mut m, 0x23, 0x01);
    out(&mut m, 0x0B, 0xFF);
    out(&mut m, 0x0B, 0x03);
    out(&mut m, 0x15, 0x02); // unmask channel 2
    // SPECIFY with DMA, then READ DATA C0 H0 R1 N3
    fdc_cmd(&mut m, &[0x03, 0xC1, 0x0A]);
    fdc_cmd(&mut m, &[0x46, 0x00, 0x00, 0x00, 0x01, 0x03, 0x01, 0x1B, 0xFF]);
    m.run_for(100 * MS);
    assert_eq!(m.signal_value("int42"), Some(1), "the 1MB interface's interrupt");
    assert_eq!(m.signal_value("int41"), Some(0));
    let r = fdc_result(&mut m);
    assert_eq!(r.len(), 7);
    assert_eq!(r[0] & 0xC0, 0x00, "normal termination: {:02X?}", r);
    for i in 0..1024u32 {
        assert_eq!(rd(&m, 0x10000 + i), (i * 7) as u8, "byte {}", i);
    }
    assert_eq!(rd(&m, 0x10400), 0x00, "no more than the count");
    // the channel reached terminal count
    assert_eq!(inp(&mut m, 0x11) & 0x04, 0x04, "status TC2");
}

/// A standard 2HD disk's track 0 is FM, 26 sectors of 128 bytes, even when the image
/// says MFM; NEC's BIOS reads it with DTL = FFh.
#[test]
fn fdc_reads_the_fm_track_0() {
    let mut d = emu_chips::d88::Disk::blank(0x20);
    let sec = |r: u8| emu_chips::d88::Sector { c: 0, h: 0, r, n: 0, density: 0, deleted: false, status: 0, rate: 0, data: vec![r; 128] };
    d.tracks[0].sectors = (1..=26).map(sec).collect();
    let mut m = idle(&[]);
    m.insert_media("fdd0", d.to_d88(), "t.d88").unwrap();
    out(&mut m, 0x19, 0x00);
    out(&mut m, 0x17, 0x46);
    out(&mut m, 0x09, 0x00);
    out(&mut m, 0x09, 0x00);
    out(&mut m, 0x23, 0x01);
    out(&mut m, 0x0B, 0xFF);
    out(&mut m, 0x0B, 0x01); // 512 bytes: four sectors
    out(&mut m, 0x15, 0x02);
    fdc_cmd(&mut m, &[0x03, 0xC1, 0x0A]);
    fdc_cmd(&mut m, &[0x4A, 0x00]); // READ ID as MFM: no address mark
    m.run_for(100 * MS);
    assert_eq!(fdc_result(&mut m)[0] & 0xC0, 0x40);
    fdc_cmd(&mut m, &[0x06, 0x00, 0x00, 0x00, 0x01, 0x00, 0x1A, 0x07, 0xFF]);
    m.run_for(100 * MS);
    let r = fdc_result(&mut m);
    assert_eq!(&r[..3], &[0x00, 0x00, 0x00], "{:02X?}", r);
    for i in 0..512u32 {
        assert_eq!(rd(&m, 0x10000 + i), (i / 128 + 1) as u8, "byte {}", i);
    }
}

/// BEh bit 0 chooses the interface (its interrupt and DMA channel), bit 1 the
/// density: NEC's BIOS reads a 2DD disk on the 1MB interface.
#[test]
fn fdc_interface_and_density_are_apart() {
    for (be, lit, dark, reads_2hd) in [(3, "int42", "int41", true), (1, "int42", "int41", false), (2, "int41", "int42", true), (0, "int41", "int42", false)] {
        let mut m = idle(&[]);
        m.insert_media("fdd0", d88_2hd(), "t.d88").unwrap();
        out(&mut m, 0xBE, be);
        fdc_cmd(&mut m, &[0x4A, 0x00]); // READ ID
        m.run_for(100 * MS);
        assert_eq!(m.signal_value(lit), Some(1), "BEh = {}", be);
        assert_eq!(m.signal_value(dark), Some(0), "BEh = {}", be);
        let r = fdc_result(&mut m);
        assert_eq!(r[0] & 0xC0 == 0, reads_2hd, "BEh = {}: {:02X?}", be, r);
    }
}

#[test]
fn system_ports() {
    let mut m = idle(&[]);
    // 80 columns, 25 lines, the memory switches kept
    assert_eq!(inp(&mut m, 0x31), 0xE3, "DIP switch 2");
    assert_eq!(inp(&mut m, 0x42) & 0x20, 0x00, "10MHz");
    assert_eq!(inp(&mut m, 0x42) & 0x02, 0x02, "a V30");
    // the floppy interfaces' IDs and the mode port
    assert_eq!(inp(&mut m, 0x94), 0x44, "the 1MB interface");
    assert_eq!(inp(&mut m, 0xBE), 0x0B, "the 1MB interface, 2HD");
    assert_eq!([0xC8, 0xCA, 0xCC].map(|p| inp(&mut m, p)), [0xFF; 3], "the 640KB interface does not answer");
    out(&mut m, 0xBE, 0x00);
    assert_eq!(inp(&mut m, 0xBE), 0x08, "the 640KB interface, 2DD");
    assert_eq!(inp(&mut m, 0xCC), 0x74, "the 640KB interface");
    assert_eq!([0x90, 0x92, 0x94].map(|p| inp(&mut m, p)), [0xFF; 3], "the 1MB interface does not answer");
    out(&mut m, 0x92, 0x03);
    assert_eq!(inp(&mut m, 0xC8) & 0x10, 0x00, "nor takes a command");
    // CCh (or 94h) bit 7 resets the FDC: a half-written command is dropped
    out(&mut m, 0xCA, 0x03);
    assert_eq!(inp(&mut m, 0xC8) & 0x10, 0x10, "SPECIFY under way");
    out(&mut m, 0x94, 0x80);
    out(&mut m, 0x94, 0x00);
    assert_eq!(inp(&mut m, 0xC8) & 0x10, 0x10, "94h is not there");
    out(&mut m, 0xCC, 0x80);
    out(&mut m, 0xCC, 0x00);
    assert_eq!(inp(&mut m, 0xC8) & 0x10, 0x00, "reset");
    // the beep counter (timer ch 1) again at 3FDBh, its control word at 3FDFh
    out(&mut m, 0x3FDF, 0x76);
    out(&mut m, 0x3FDB, 0x34);
    out(&mut m, 0x3FDB, 0x12);
    out(&mut m, 0x77, 0x40);
    let lo = inp(&mut m, 0x73);
    let hi = inp(&mut m, 0x73);
    let n = u16::from_le_bytes([lo, hi]);
    assert!((0x1000..=0x1234).contains(&n), "ch 1 counts from 1234h: {:04X}", n);
    let mut m = idle(&[("clock10", 0)]);
    assert_eq!(inp(&mut m, 0x42) & 0x20, 0x20, "8MHz");
    // the buzzer is gated by 37h bit 3 (port C bit 3 = 0 sounds): A, B in, C out
    out(&mut m, 0x37, 0x92);
    out(&mut m, 0x37, 0x07);
    assert_eq!(m.signal_value("sys_pc").map(|v| v & 8), Some(8));
    out(&mut m, 0x37, 0x06);
    assert_eq!(m.signal_value("sys_pc").map(|v| v & 8), Some(0));
}

/// The uPD4990A at 20h (data out: 33h bit 0): its serial commands move 48 bits with the
/// year, the uPD1990A's commands on C2-C0 move 40.
#[test]
fn the_calendar_takes_serial_and_parallel_commands() {
    fn bit(m: &mut Machine, c: u8, b: u8) {
        out(m, 0x20, c | b << 5);
        out(m, 0x20, c | b << 5 | 0x10);
        out(m, 0x20, c);
    }
    fn strobe(m: &mut Machine, c: u8) {
        out(m, 0x20, c);
        out(m, 0x20, c | 8);
        out(m, 0x20, c);
    }
    fn serial(m: &mut Machine, cmd: u8) {
        for i in 0..4 {
            bit(m, 7, cmd >> i & 1);
        }
        strobe(m, 7);
    }
    fn read(m: &mut Machine, c: u8, bytes: usize) -> Vec<u8> {
        let mut byte = || (0..8).fold(0, |v, i| {
            let b = inp(m, 0x33) & 1;
            bit(m, c, 0);
            v | b << i
        });
        (0..bytes).map(|_| byte()).collect()
    }
    let mut m = idle(&[]);
    // 1992-11-24 (Tuesday) 12:34:00, set and read back serially
    serial(&mut m, 1);
    for v in [0x00, 0x34, 0x12, 0x24, 0xB2, 0x92u8] {
        for i in 0..8 {
            bit(&mut m, 7, v >> i & 1);
        }
    }
    serial(&mut m, 2);
    serial(&mut m, 3);
    serial(&mut m, 1);
    assert_eq!(read(&mut m, 7, 6)[1..], [0x34, 0x12, 0x24, 0xB2, 0x92]);
    // the same by C2-C0 = 3 and 1; then 08:15 on the 5th of March set by 1 and 2
    strobe(&mut m, 3);
    strobe(&mut m, 1);
    assert_eq!(read(&mut m, 1, 5)[1..], [0x34, 0x12, 0x24, 0xB2]);
    for v in [0x00, 0x15, 0x08, 0x05, 0x34u8] {
        for i in 0..8 {
            bit(&mut m, 1, v >> i & 1);
        }
    }
    strobe(&mut m, 2);
    serial(&mut m, 3);
    serial(&mut m, 1);
    assert_eq!(read(&mut m, 7, 6)[1..], [0x15, 0x08, 0x05, 0x34, 0x92]);
}

// ---------------------------------------------------------------- RS-232C

/// The 8251 at 30h / 32h with `count` in timer 2, ×16, 8N1, both directions on.
fn uart_on(m: &mut Machine, count: u16) {
    out(m, 0x77, 0xB6);
    out(m, 0x75, count as u8);
    out(m, 0x75, (count >> 8) as u8);
    for v in [0, 0, 0, 0x40, 0x4E, 0x37] {
        out(m, 0x32, v);
    }
}

#[test]
fn rs232c_speeds_follow_the_system_clock() {
    // 2.4576MHz (10MHz) divides into 19200; 1.9968MHz (8MHz) only into 9600
    for (clock10, count, baud) in [(1, 8, 19200), (1, 16, 9600), (1, 128, 1200), (0, 13, 9600), (0, 104, 1200), (0, 6, 20800)] {
        let mut m = idle(&[("clock10", clock10)]);
        uart_on(&mut m, count);
        m.run_for(MS);
        assert_eq!(m.serial_ports()[0].format.to_string(), format!("{} 8N1", baud), "clock10 = {}, count {}", clock10, count);
    }
}

#[test]
fn rs232c_sends_and_receives_at_its_speed() {
    let mut m = idle(&[]);
    m.serial_connect(0, true, SerialIn::READY);
    uart_on(&mut m, 128); // 1200 baud: 8.33ms a character
    assert_eq!(inp(&mut m, 0x32) & 0x05, 0x05, "TxRDY and TxEMPTY");
    out(&mut m, 0x30, b'A');
    out(&mut m, 0x30, b'B');
    assert_eq!(inp(&mut m, 0x32) & 0x05, 0, "both places taken");
    m.run_for(10 * MS);
    assert_eq!(m.serial_take(0), b"A");
    m.run_for(8 * MS);
    assert_eq!(m.serial_take(0), b"B");
    assert_eq!(inp(&mut m, 0x32) & 0x05, 0x05);
    m.serial_receive(0, b"xy");
    m.run_for(5 * MS);
    assert_eq!(inp(&mut m, 0x32) & 0x02, 0, "still coming in");
    m.run_for(5 * MS);
    assert_eq!((inp(&mut m, 0x32) & 0x3A, inp(&mut m, 0x30)), (0x02, b'x'));
    m.run_for(10 * MS);
    assert_eq!((inp(&mut m, 0x32) & 0x3A, inp(&mut m, 0x30)), (0x02, b'y'));
}

#[test]
fn rs232c_modem_lines() {
    let mut m = idle(&[]);
    assert_eq!(inp(&mut m, 0x33) & 0xE0, 0xE0, "nothing plugged in: CI, CS, CD off");
    assert_eq!(inp(&mut m, 0x32) & 0x80, 0, "DSR off");
    m.serial_connect(0, true, SerialIn::READY);
    m.run_for(MS);
    assert_eq!(inp(&mut m, 0x33) & 0xE0, 0x80, "0 = on");
    assert_eq!(inp(&mut m, 0x32) & 0x80, 0x80, "1 = on");
    m.serial_connect(0, true, SerialIn { cts: false, dsr: true, cd: false });
    m.run_for(MS);
    assert_eq!(inp(&mut m, 0x33) & 0xE0, 0xE0);
}

/// IR4 (INT 0Ch) with each of 35h's three enables.
#[test]
fn rs232c_interrupts() {
    let mut a = start();
    a.vector(0x0C, 0x100);
    a.out(0x00, 0x11).out(0x02, 0x08).out(0x02, 0x80).out(0x02, 0x1D).out(0x02, 0xEF);
    a.raw(&[0xFB, 0xF4, 0xEB, 0xFD]);
    // count, keep the character, EOI
    a.at(0x100).raw(&[0x50]).inc(0x600).raw(&[0xE4, 0x30, 0xA2, 0x02, 0x06]).out(0x00, 0x20).raw(&[0x58, 0xCF]);
    let mut m = machine(&a.b, &[]);
    m.serial_connect(0, true, SerialIn::READY);
    m.run_for(MS);
    out(&mut m, 0x37, 0x92);
    uart_on(&mut m, 16);
    m.serial_receive(0, b"?");
    m.run_for(3 * MS);
    assert_eq!(word(&m, 0x600), 0, "not allowed");
    inp(&mut m, 0x30);
    out(&mut m, 0x37, 0x01); // RXRE
    m.serial_receive(0, b"UV");
    m.run_for(5 * MS);
    assert_eq!((word(&m, 0x600), rd(&m, 0x602)), (2, b'V'));
    out(&mut m, 0x37, 0x00);
    out(&mut m, 0x37, 0x05); // TXRE: the transmitter is ready at once
    m.run_for(MS);
    assert_eq!(word(&m, 0x600), 3);
    out(&mut m, 0x37, 0x04);
    out(&mut m, 0x30, b'1');
    out(&mut m, 0x37, 0x03); // TXEE: only when the character has gone
    m.run_for(MS / 2);
    assert_eq!(word(&m, 0x600), 3);
    m.run_for(2 * MS);
    assert_eq!(word(&m, 0x600), 4);
}

// ---------------------------------------------------------------- the SCSI board

/// The WD33C93's registers from `a` on.
fn spc(m: &mut Machine, a: u8, v: &[u8]) {
    out(m, 0xCC0, a);
    for &x in v {
        out(m, 0xCC2, x);
    }
}

fn spc_read(m: &mut Machine, a: u8) -> u8 {
    out(m, 0xCC0, a);
    inp(m, 0xCC2)
}

/// Select-and-transfer without ATN at ID 1 with DMA channel 0 at 10000h (`mode`: the
/// 8237's); the chip's status.
fn scsi_command(m: &mut Machine, cdb: &[u8], count: u16, mode: u8) -> u8 {
    out(m, 0x19, 0);
    out(m, 0x17, mode);
    out(m, 0x01, 0);
    out(m, 0x01, 0);
    out(m, 0x27, 1);
    let n = count.wrapping_sub(1);
    out(m, 0x03, n as u8);
    out(m, 0x03, (n >> 8) as u8);
    out(m, 0x15, 0);
    spc(m, 0x01, &[0x88]);
    spc(m, 0x15, &[1]);
    spc(m, 0x03, cdb);
    spc(m, 0x12, &[0, (count >> 8) as u8, count as u8]);
    out(m, 0xCC4, 1);
    spc(m, 0x18, &[0x09]);
    m.run_for(5 * MS);
    out(m, 0xCC4, 2);
    assert_eq!(inp(m, 0xCC0) & 0x80, 0x80, "an interrupt");
    spc_read(m, 0x17)
}

#[test]
fn the_scsi_board_moves_blocks_by_dma() {
    let mut m = idle(&[("scsi_int", 2)]);
    m.media_command("scsi1", MediaCmd::NewHardDisk(40)).unwrap();
    assert_eq!(spc_read(&mut m, 0x33), 2 << 3 | 7, "the switches");
    assert_eq!((rd(&m, 0xDC000), rd(&m, 0xDDFFF), rd(&m, 0xDE000)), (0x11, 0x11, 0xFF));
    spc(&mut m, 0x30, &[0x44]);
    assert_eq!((rd(&m, 0xDC000), rd(&m, 0xDDFFF)), (0x22, 0xFF), "the second bank");
    spc(&mut m, 0x30, &[0x04]);

    // the new disk's unit attention, then a block out and in again
    assert_eq!(scsi_command(&mut m, &[0; 6], 0, 0x48), 0x16);
    assert_eq!(spc_read(&mut m, 0x0F), 2);
    for i in 0..512 {
        wr(&mut m, 0x10000 + i, (i * 7 >> 3) as u8);
    }
    assert_eq!(scsi_command(&mut m, &[0x0A, 0, 0, 5, 1, 0], 512, 0x48), 0x16);
    assert_eq!(spc_read(&mut m, 0x0F), 0);
    for i in 0..512 {
        wr(&mut m, 0x10000 + i, 0);
    }
    assert_eq!(scsi_command(&mut m, &[0x08, 0, 0, 5, 1, 0], 512, 0x44), 0x16);
    assert!((0..512).all(|i| rd(&m, 0x10000 + i) == (i * 7 >> 3) as u8));

    // the only hard disks: NEC's BIOS would not see those of a SASI board without its ROM
    let disks: Vec<String> = m.media_slots().into_iter().filter(|s| s.info.kind == MediaKind::HardDisk).map(|s| s.name).collect();
    assert_eq!(disks, ["scsi0", "scsi1", "scsi2", "scsi3"]);

    // what NEC's BIOS reads the disk's shape from: 512 bytes, 8 heads, 32 sectors
    assert_eq!(scsi_command(&mut m, &[0x1A, 0, 0xFF, 0, 0x40, 0], 0x40, 0x44), 0x16);
    let b: Vec<u8> = (0..0x40).map(|i| rd(&m, 0x10000 + i)).collect();
    assert_eq!((&b[9..12], &b[12..14], &b[20..22]), (&[0u8, 2, 0][..], &[1u8, 6][..], &[3u8, 0x16][..]));
    assert_eq!((b[0x17], b[0x1F], &b[0x2E..0x31]), (8, 32, &[0u8, 1, 0x40][..]));
}

#[test]
fn the_scsi_board_can_be_taken_out() {
    let mut m = idle(&[("scsi_board", 0)]);
    assert_eq!((inp(&mut m, 0xCC0), inp(&mut m, 0xCC4), rd(&m, 0xDC000)), (0xFF, 0xFF, 0xFF));
}

// ---------------------------------------------------------------- the 8087

/// 1 / 0 with the zero divide not masked: IR14, taken as INT 16h, whose handler reads the
/// status and clears the exceptions, until which the WAIT stands still. Then 1.5 * 3 as an
/// integer. (500h: the control word FNINIT leaves, 502h: the status, 504h: the product.)
fn ndp_program() -> Vec<u8> {
    let mut a = start();
    a.vector(0x16, 0x100).movw(0x500, 0x5A5A).movw(0x502, 0x5A5A).movw(0x504, 0x5A5A).movw(0x506, 0x037B).movw(0x508, 3);
    a.out(0x00, 0x11).out(0x02, 0x08).out(0x02, 0x80).out(0x02, 0x1D);
    a.out(0x08, 0x11).out(0x0A, 0x10).out(0x0A, 0x07).out(0x0A, 0x09);
    // unmask the slave and its IR6 (IR14); STI
    a.out(0x02, 0x7F).out(0x0A, 0xBF).raw(&[0xFB]);
    // FNINIT / FNSTCW [500h] / WAIT / FLDCW [506h]
    a.raw(&[0xDB, 0xE3, 0xD9, 0x3E, 0x00, 0x05, 0x9B, 0xD9, 0x2E, 0x06, 0x05]);
    // WAIT / FLD1 / WAIT / FLDZ / WAIT / FDIVP / WAIT
    a.raw(&[0x9B, 0xD9, 0xE8, 0x9B, 0xD9, 0xEE, 0x9B, 0xDE, 0xF9, 0x9B]);
    // FLD1 / FLD1 / FADD ST,ST / FDIVP (0.5) / FLD1 / FADDP (1.5) / FIMUL [508h] / FISTP [504h]
    for i in [[0xD9, 0xE8], [0xD9, 0xE8], [0xD8, 0xC0], [0xDE, 0xF9], [0xD9, 0xE8], [0xDE, 0xC1]] {
        a.raw(&i).raw(&[0x9B]);
    }
    a.raw(&[0xDE, 0x0E, 0x08, 0x05, 0x9B, 0xDF, 0x1E, 0x04, 0x05, 0x9B, 0xFA, 0xF4]);
    // the handler: FNSTSW [502h] / FNCLEX / EOI to both
    a.at(0x100).raw(&[0x50, 0xDD, 0x3E, 0x02, 0x05, 0xDB, 0xE2]).out(0x08, 0x20).out(0x00, 0x20).raw(&[0x58, 0xCF]);
    a.b
}

#[test]
fn the_8087_and_its_interrupt() {
    // none, as it comes: the escapes do nothing
    let mut m = machine(&ndp_program(), &[]);
    m.run_for(10 * MS);
    assert_eq!([0x500, 0x502, 0x504].map(|a| word(&m, a)), [0x5A5A; 3]);
    assert!(m.debug_state("cpu").unwrap().contains("HLT"));

    for clock10 in [0, 1] {
        let mut m = machine(&ndp_program(), &[("fpu", 1), ("clock10", clock10)]);
        m.run_for(10 * MS);
        assert_eq!(word(&m, 0x500), 0x03FF);
        assert_eq!(word(&m, 0x502) & 0x84, 0x84);
        assert_eq!(word(&m, 0x504), 4, "4.5 to the nearest even one");
        assert_eq!(m.signal_value("fpu_int"), Some(0));
        assert!(m.debug_state("cpu").unwrap().contains("HLT"));
    }
}

#[test]
fn the_8087_is_part_of_a_saved_state() {
    // FNINIT / FLDPI / HLT
    let prog = [0xFA, 0xDB, 0xE3, 0x9B, 0xD9, 0xEB, 0xF4];
    let mut m = machine(&prog, &[("fpu", 1)]);
    m.run_for(MS);
    let s = m.save_state();
    let shown = m.debug_state("cpu").unwrap();
    assert!(shown.contains("8087 CW=03FF") && shown.contains("ST0=4000:C90FDAA22168C235"), "{}", shown);
    // also into a machine that has none
    for sw in [1, 0] {
        let mut n = machine(&[0xFA, 0xF4], &[("fpu", sw)]);
        assert!(n.load_state(&s).unwrap().is_empty());
        assert_eq!(n.debug_state("cpu").unwrap(), shown);
    }
}

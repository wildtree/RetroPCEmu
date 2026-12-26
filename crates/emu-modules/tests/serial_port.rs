//! The RS-232C port: the 8251's own timing, and the host's plug behind it.

use emu_modules::emu_core::serial::{Parity, SerialIn};
use emu_modules::emu_core::{self, FileSystem, Machine, MemFs, StdFs, MS, SEC, US};
use std::path::PathBuf;

/// The stock files from the source tree, the ROMs from the built-in set only.
struct BuiltinRoms(StdFs);

impl FileSystem for BuiltinRoms {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        self.0.read(path)
    }
    fn read_rom(&self, _machine: &str, rom_dir: &str, file: &str) -> Result<Vec<u8>, String> {
        emu_modules::builtin_file(&format!("{}/{}", rom_dir, file)).map(|d| d.to_vec()).ok_or_else(|| format!("{}: not built in", file))
    }
}

const READY: SerialIn = SerialIn::READY;

/// A PC-8801FH (no ROMs needed) whose 8251 is on RS-232C at `speed` (port 6Fh), 8N1 / 16.
fn machine(speed: u8) -> Machine {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let fs = BuiltinRoms(StdFs::new(root.join("machines")));
    let mut m = emu_core::build("pc8801fh_ipl.toml", &fs, &emu_modules::registry()).expect("machine builds");
    out(&mut m, 0x6F, speed);
    out(&mut m, 0x30, 0x20);
    setup(&mut m, 0x4E);
    m
}

fn out(m: &mut Machine, port: u32, v: u8) {
    m.io_write("main_io", port, v).unwrap();
}
fn inp(m: &mut Machine, port: u32) -> u8 {
    m.io_read("main_io", port).unwrap()
}
/// 8251: reset, mode, then transmitter, receiver, DTR and RTS on
fn setup(m: &mut Machine, mode: u8) {
    for v in [0, 0, 0, 0x40, mode, 0x37] {
        out(m, 0x21, v);
    }
}
/// The program's way to send: wait for TxRDY.
fn send(m: &mut Machine, text: &[u8]) {
    for &c in text {
        let mut n = 0;
        while inp(m, 0x21) & 1 == 0 {
            m.run_for(10 * US);
            n += 1;
            assert!(n < 100_000, "TxRDY never came");
        }
        out(m, 0x20, c);
    }
}
/// Read what comes in for `ms` milliseconds.
fn listen(m: &mut Machine, ms: u64) -> Vec<u8> {
    let mut got = vec![];
    for _ in 0..ms * 20 {
        m.run_for(50 * US);
        if inp(m, 0x21) & 2 != 0 {
            got.push(inp(m, 0x20));
        }
    }
    got
}

#[test]
fn characters_go_out_at_the_machines_speed() {
    let mut m = machine(7);
    assert_eq!(m.serial_ports().len(), 1);
    m.serial_connect(0, true, READY);
    let t0 = m.now();
    send(&mut m, &[b'U'; 97]);
    // the last two are still in the 8251: one going out, one waiting
    let t = m.now() - t0;
    let want = SEC / 960 * 95;
    assert!(t > want - 2 * MS && t < want + 3 * MS, "95 characters at 9600 baud took {} us, not {}", t / US, want / US);
    assert_eq!(inp(&mut m, 0x21) & 0x05, 0, "neither the buffer nor the transmitter is empty");
    m.run_for(5 * MS);
    assert_eq!(inp(&mut m, 0x21) & 0x05, 0x05);
    assert_eq!(m.serial_take(0), vec![b'U'; 97]);
    assert_eq!(m.serial_take(0), b"");
}

#[test]
fn characters_come_in_at_the_machines_speed_and_none_is_lost() {
    let mut m = machine(8);
    m.serial_connect(0, true, READY);
    let text: Vec<u8> = (0..=255).collect();
    m.serial_receive(0, &text);
    assert_eq!(listen(&mut m, 100).len(), 192, "19200 baud: 1920 a second");
    // the program is busy for a moment: they wait for it
    m.run_for(150 * MS);
    let rest = listen(&mut m, 100);
    assert_eq!(rest, &text[192..]);
    assert_eq!(inp(&mut m, 0x21) & 0x10, 0, "an overrun");
    // one that does not read has them run over each other
    m.serial_receive(0, &text);
    m.run_for(SEC);
    assert_eq!(inp(&mut m, 0x21) & 0x12, 0x12);
    assert_eq!(m.serial_room(0), 1024);
}

#[test]
fn the_mode_and_the_speed_reach_the_host() {
    let mut m = machine(7);
    let f = m.serial_ports()[0].format;
    assert_eq!((f.to_string().as_str(), f.parity), ("9600 8N1", Parity::None));
    setup(&mut m, 0xFB); // 7 bits, even, two stop bits, clock / 64
    assert_eq!(m.serial_ports()[0].format.to_string(), "2400 7E2");
    out(&mut m, 0x6F, 4);
    assert_eq!(m.serial_ports()[0].format.to_string(), "300 7E2");
    // seven bits are seven bits both ways
    m.serial_connect(0, true, READY);
    m.serial_receive(0, &[0xC1]);
    assert_eq!(listen(&mut m, 60), [0x41]);
    send(&mut m, &[0xC2]);
    m.run_for(60 * MS);
    assert_eq!(m.serial_take(0), [0x42]);
}

#[test]
fn the_control_lines_go_both_ways() {
    let mut m = machine(7);
    let o = m.serial_ports()[0].lines_out;
    assert!(o.rts && o.dtr && !o.brk);
    out(&mut m, 0x21, 0x0D);
    let o = m.serial_ports()[0].lines_out;
    assert!(!o.rts && !o.dtr && o.brk);
    // nothing plugged in: ready, but no carrier
    assert_eq!((inp(&mut m, 0x21) & 0x80, inp(&mut m, 0x40) & 4), (0x80, 0));
    m.serial_connect(0, true, READY);
    assert_eq!((inp(&mut m, 0x21) & 0x80, inp(&mut m, 0x40) & 4), (0x80, 4));
    m.serial_connect(0, true, SerialIn::default());
    assert_eq!((inp(&mut m, 0x21) & 0x80, inp(&mut m, 0x40) & 4), (0, 0));
    // the other side's CTS holds the transmitter
    out(&mut m, 0x20, b'A');
    m.run_for(50 * MS);
    assert_eq!(m.serial_take(0), b"");
    m.serial_connect(0, true, READY);
    m.run_for(50 * MS);
    assert_eq!(m.serial_take(0), b"A");
}

#[test]
fn nothing_crosses_while_unplugged_or_on_the_cassette() {
    let mut m = machine(7);
    m.serial_receive(0, b"lost");
    send(&mut m, b"lost");
    assert_eq!((m.serial_room(0), listen(&mut m, 20).len()), (0, 0));
    m.serial_connect(0, true, READY);
    assert_eq!(m.serial_take(0), b"");
    // port 30h bit 5 off: the 8251 is the cassette's, and sends at once as before
    out(&mut m, 0x30, 0x00);
    m.serial_receive(0, b"lost");
    out(&mut m, 0x20, b'x');
    assert_eq!(inp(&mut m, 0x21) & 0x05, 0x05);
    m.run_for(20 * MS);
    out(&mut m, 0x30, 0x20);
    assert_eq!(listen(&mut m, 20), b"");
    assert_eq!(m.serial_take(0), b"");
}

/// For another side that does not know them, XOFF and XON work at the plug itself.
#[test]
fn xoff_stops_what_comes_in() {
    let mut m = machine(8);
    m.serial_connect(0, true, READY);
    send(&mut m, &[0x13]);
    m.run_for(5 * MS);
    assert_eq!(m.serial_take(0), [0x13], "passed on as it is");
    m.serial_xon_xoff(0, true);
    send(&mut m, &[0x13]);
    m.run_for(5 * MS);
    m.serial_receive(0, b"abc");
    assert_eq!(listen(&mut m, 50), b"");
    send(&mut m, &[0x11]);
    assert_eq!(listen(&mut m, 50), b"abc");
    assert_eq!(m.serial_take(0), b"");
    // a new caller starts afresh
    send(&mut m, &[0x13]);
    m.run_for(5 * MS);
    m.serial_connect(0, false, READY);
    m.serial_connect(0, true, READY);
    m.serial_receive(0, b"d");
    assert_eq!(listen(&mut m, 50), b"d");
}

/// A snapshot in the middle of a character each way: both arrive after it is loaded.
#[test]
fn a_snapshot_keeps_the_characters_on_their_way() {
    let mut m = machine(4);
    m.serial_connect(0, true, READY);
    out(&mut m, 0x20, b'S');
    m.serial_receive(0, b"R");
    m.run_for(3 * MS);
    let s = m.save_state();
    m.run_for(3 * MS);
    m.load_state(&s).unwrap();
    assert_eq!(listen(&mut m, 20), b"R");
    assert_eq!(m.serial_take(0), b"S");
}

/// A program of its own chip set: `hold` and `rate` left out, as other machines may.
#[test]
fn a_port_without_the_extra_lines_works() {
    let mut fs = MemFs::default();
    let def = r#"
[machine]
name = "bare"
[[iospace]]
name = "io"
[[device]]
name = "usart"
type = "i8251"
io = { space = "io", base = 0x20 }
inputs = { rxd = "rx" }
outputs = { txd = "tx" }
[[device]]
name = "com"
type = "serial_port"
label = "Modem"
inputs = { txd = "tx" }
outputs = { rxd = "rx" }
"#;
    fs.files.insert("t.toml".into(), def.as_bytes().to_vec());
    let mut m = emu_core::build("t.toml", &fs, &emu_modules::registry()).expect("builds");
    m.reset();
    assert_eq!((m.serial_ports()[0].name.as_str(), m.serial_ports()[0].label_ja.as_str()), ("com", "Modem"));
    m.serial_connect(0, true, READY);
    for v in [0x4E, 0x15] {
        m.io_write("io", 0x21, v).unwrap();
    }
    m.io_write("io", 0x20, 0x5A).unwrap();
    assert_eq!(m.serial_take(0), [0x5A]);
    m.serial_receive(0, &[0xA5]);
    m.run_for(2 * MS);
    assert_eq!(m.io_read("io", 0x20), Some(0xA5));
}

/// Definitions from the source tree; every ROM is `DI; HALT`, so that the tests have the
/// ports to themselves.
struct NoRoms(StdFs);

impl FileSystem for NoRoms {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        self.0.read(path)
    }
    fn read_rom(&self, _machine: &str, _rom_dir: &str, _file: &str) -> Result<Vec<u8>, String> {
        let mut v = vec![0xFF; 0x20000];
        v[..2].copy_from_slice(&[0xF3, 0x76]);
        Ok(v)
    }
}

/// Every definition with the port has it wired up: the speed it is set to, bytes both
/// ways, the carrier on port 40h.
#[test]
fn the_pc88_and_pc80_definitions_have_it() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (file, switch) in [("pc8001", true), ("pc8001mk2", true), ("pc8001mk2sr", true), ("pc8801fh", true), ("pc8801fh_ipl", false)] {
        let fs = NoRoms(StdFs::new(root.join("machines")));
        let mut m = emu_core::build(&format!("{}.toml", file), &fs, &emu_modules::registry()).unwrap_or_else(|e| panic!("{}: {}", file, e));
        m.reset();
        m.run_for(MS);
        out(&mut m, 0x30, 0x21);
        setup(&mut m, 0x4E);
        assert_eq!(m.serial_ports().len(), 1, "{}", file);
        assert_eq!(m.serial_ports()[0].format.to_string(), "9600 8N1", "{}", file);
        if switch {
            m.set_switch("rs_baud", 8).unwrap();
            assert_eq!(m.serial_ports()[0].format.to_string(), "19200 8N1", "{}", file);
        }
        assert_eq!(inp(&mut m, 0x40) & 4, 0, "{}: a carrier with nothing plugged in", file);
        m.serial_connect(0, true, READY);
        assert_eq!(inp(&mut m, 0x40) & 4, 4, "{}: no carrier", file);
        send(&mut m, b"out");
        m.serial_receive(0, b"in");
        assert_eq!(listen(&mut m, 20), b"in", "{}", file);
        assert_eq!(m.serial_take(0), b"out", "{}", file);
    }
}

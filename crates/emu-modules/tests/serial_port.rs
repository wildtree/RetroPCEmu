//! The RS-232C port: the 8251's, the SIO's and the SCC's own timing, the host's plug behind
//! it, and every machine that has one.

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
    fn read_rom(&self, _machine: &str, _rom_dir: &str, file: &str) -> Result<Vec<u8>, String> {
        if file.ends_with(".wav") {
            return Err("no samples".into());
        }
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

/// A machine of the source tree with nothing in its ROMs.
fn no_roms(file: &str) -> Machine {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let fs = NoRoms(StdFs::new(root.join("machines")));
    let mut m = emu_core::build(&format!("{}.toml", file), &fs, &emu_modules::registry()).unwrap_or_else(|e| panic!("{}: {}", file, e));
    m.reset();
    m.run_for(MS);
    assert_eq!(m.serial_ports().len(), 1, "{}", file);
    m
}

fn vector(m: &mut Machine, dev: &str) -> u8 {
    let id = m.device_id(dev).unwrap();
    let devs = &m.devs[..];
    let mut ctx = emu_core::Ctx::new(&mut m.w, devs);
    ctx.int_ack(Some(id))
}

/// A UART as the tests below use it: its space and ports, the status bits "a character
/// waits" and "the buffer is empty".
struct Uart {
    space: &'static str,
    data: u32,
    status: u32,
    rx: u8,
    tx: u8,
}

impl Uart {
    fn write(&self, m: &mut Machine, bytes: &[u8]) {
        for &b in bytes {
            m.io_write(self.space, self.status, b).unwrap();
        }
    }
    fn status(&self, m: &mut Machine) -> u8 {
        m.io_read(self.space, self.status).unwrap()
    }
    fn send(&self, m: &mut Machine, text: &[u8]) {
        for &c in text {
            let mut n = 0;
            while self.status(m) & self.tx == 0 {
                m.run_for(10 * US);
                n += 1;
                assert!(n < 100_000, "the buffer never empties");
            }
            m.io_write(self.space, self.data, c).unwrap();
        }
    }
    fn listen(&self, m: &mut Machine, ms: u64) -> Vec<u8> {
        let mut got = vec![];
        for _ in 0..ms * 20 {
            m.run_for(50 * US);
            while self.status(m) & self.rx != 0 {
                got.push(m.io_read(self.space, self.data).unwrap());
            }
        }
        got
    }
    /// Both ways at once, at `baud` with ten bits a character: whole, and no faster.
    fn check(&self, m: &mut Machine, baud: u64, what: &str) {
        m.serial_connect(0, true, READY);
        let text: Vec<u8> = (0..=255).collect();
        m.serial_receive(0, &text);
        let t0 = m.now();
        let half = self.listen(m, 1_280_000 / baud);
        assert!((120..=129).contains(&half.len()), "{}: {} characters in the time of 128", what, half.len());
        let rest = self.listen(m, 1_400_000 / baud);
        assert_eq!([half, rest].concat(), text, "{}", what);
        assert!(m.now() > t0);
        let t0 = m.now();
        self.send(m, &text[..32]);
        let (t, want) = (m.now() - t0, SEC * 10 / baud * 30);
        assert!(t > want * 97 / 100 && t < want * 103 / 100, "{}: 32 characters took {} us, not {}", what, t / US, want / US);
        m.run_for(SEC * 30 / baud);
        assert_eq!(m.serial_take(0), &text[..32], "{}", what);
    }
}

const X1: Uart = Uart { space: "io", data: 0x1F90, status: 0x1F91, rx: 0x01, tx: 0x04 };

/// The turbo's SIO, channel A, with CTC channel 1 counting 2MHz as its clock.
fn x1turbo(count: u8) -> Machine {
    let mut m = no_roms("x1turbo");
    for v in [0x47, count] {
        m.io_write("io", 0x1FA1, v).unwrap();
    }
    // reset; 1 stop bit, / 16; 8 bits in; 8 bits out, DTR, RTS
    X1.write(&mut m, &[0x18, 0x04, 0x44, 0x03, 0xC1, 0x05, 0xEA]);
    m
}

#[test]
fn the_x1turbo_has_it_on_the_sio() {
    let mut m = x1turbo(13);
    assert_eq!(m.serial_ports()[0].format.to_string(), "9615 8N1");
    assert_eq!(m.serial_ports()[0].format.usual_baud(), 9600);
    let o = m.serial_ports()[0].lines_out;
    assert!(o.rts && o.dtr && !o.brk);
    X1.check(&mut m, 9615, "x1turbo");
    // the CTC as a timer: 4MHz / 16 / 13 / 16
    for v in [0x07, 13] {
        m.io_write("io", 0x1FA1, v).unwrap();
    }
    assert_eq!(m.serial_ports()[0].format.to_string(), "1201 8N1");
    // seven bits, even parity: the parity bit is in the byte the program reads
    for v in [0x47, 13] {
        m.io_write("io", 0x1FA1, v).unwrap();
    }
    X1.write(&mut m, &[0x04, 0x47, 0x03, 0x41, 0x05, 0xAA]);
    assert_eq!(m.serial_ports()[0].format.to_string(), "9615 7E1");
    m.serial_receive(0, b"AC");
    assert_eq!(X1.listen(&mut m, 5), [b'A', b'C' | 0x80]);
    // CTS and DSR (on the DCD pin)
    m.serial_connect(0, true, SerialIn { cts: false, dsr: true, cd: false });
    assert_eq!(X1.status(&mut m) & 0x28, 0x08);
    m.serial_connect(0, true, SerialIn { cts: true, dsr: false, cd: false });
    assert_eq!(X1.status(&mut m) & 0x28, 0x20);
}

#[test]
fn the_sio_interrupts_for_each_character() {
    let mut m = x1turbo(13);
    m.serial_connect(0, true, READY);
    // vector 40h with the status in it; receive (every character) and transmit interrupts
    for v in [0x02, 0x40, 0x01, 0x04] {
        m.io_write("io", 0x1F93, v).unwrap();
    }
    X1.write(&mut m, &[0x01, 0x12]);
    assert_eq!(m.signal_value("sio_int"), Some(0));
    // the first character goes straight on: the buffer is empty again at once
    m.io_write("io", 0x1F90, b'1').unwrap();
    assert_eq!((m.signal_value("sio_int"), vector(&mut m, "sio")), (Some(1), 0x48));
    // the second waits for the first to be out
    m.io_write("io", 0x1F90, b'2').unwrap();
    m.run_for(MS / 2);
    assert_eq!((m.signal_value("sio_int"), X1.status(&mut m) & 4), (Some(0), 0));
    m.run_for(MS);
    assert_eq!((m.signal_value("sio_int"), vector(&mut m, "sio")), (Some(1), 0x48));
    m.run_for(2 * MS);
    assert_eq!(m.serial_take(0), b"12");
    m.serial_receive(0, b"R");
    m.run_for(2 * MS);
    assert_eq!((m.signal_value("sio_int"), vector(&mut m, "sio")), (Some(1), 0x4C));
    assert_eq!((m.io_read("io", 0x1F90), m.signal_value("sio_int")), (Some(b'R'), Some(0)));
    // four characters nobody reads: an overrun, with a vector of its own
    m.serial_receive(0, b"abcd");
    m.run_for(SEC);
    assert_eq!(vector(&mut m, "sio"), 0x4E);
    X1.write(&mut m, &[0x01]);
    assert_eq!(X1.status(&mut m), 0x21);
    X1.write(&mut m, &[0x30, 0x01]);
    assert_eq!(X1.status(&mut m), 0x01);
}

/// The SCC's ports are bytes of the I/O space at odd addresses.
const X68K: Uart = Uart { space: "io", data: 0x18007, status: 0x18005, rx: 0x01, tx: 0x04 };

#[test]
fn the_x68000s_have_it_on_the_scc() {
    for file in ["x68000", "x68000xvi", "x68030"] {
        let mut m = no_roms(file);
        // as the IOCS sets it: 1 stop bit / 16, the generator as the clock, 9600 baud (14)
        X68K.write(&mut m, &[0x09, 0x80, 0x04, 0x44, 0x03, 0xC1, 0x05, 0xEA, 0x0B, 0x56, 0x0C, 14, 0x0D, 0, 0x0E, 0x03]);
        assert_eq!(m.serial_ports()[0].format.to_string(), "9765 8N1", "{}", file);
        X68K.check(&mut m, 9765, file);
        // receive interrupts: level 5, vector 50h with the status in it
        X68K.write(&mut m, &[0x02, 0x50, 0x01, 0x10, 0x09, 0x09]);
        assert_eq!(m.signal_value("scc_int"), Some(0));
        m.serial_receive(0, b"R");
        m.run_for(3 * MS);
        assert_eq!((m.signal_value("scc_int"), vector(&mut m, "scc")), (Some(1), 0x5C), "{}", file);
        assert_eq!((X68K.listen(&mut m, 1), m.signal_value("scc_int")), (b"R".to_vec(), Some(0)), "{}", file);
        // a change of CTS, when WR15 asks for it
        X68K.write(&mut m, &[0x0F, 0x20, 0x01, 0x11]);
        m.serial_connect(0, true, SerialIn { cts: false, dsr: true, cd: true });
        assert_eq!((m.signal_value("scc_int"), vector(&mut m, "scc")), (Some(1), 0x5A), "{}", file);
        X68K.write(&mut m, &[0x10]);
        assert_eq!((m.signal_value("scc_int"), X68K.status(&mut m) & 0x28), (Some(0), 0x08), "{}", file);
    }
}

#[test]
fn the_fm7s_have_it_on_a_card() {
    const U: Uart = Uart { space: "main_io", data: 0xFD06, status: 0xFD07, rx: 0x02, tx: 0x01 };
    for file in ["fm7", "fm7_compat"] {
        let mut m = no_roms(file);
        U.write(&mut m, &[0, 0, 0, 0x40, 0x4E, 0x37]);
        assert_eq!(m.serial_ports()[0].format.to_string(), "9600 8N1", "{}", file);
        U.check(&mut m, 9600, file);
        // FD02h bit 6: an interrupt for each character, seen in FD03h bit 3
        m.serial_receive(0, b"R");
        m.run_for(3 * MS);
        assert_eq!(inp_at(&mut m, 0xFD03) & 8, 8, "{}", file);
        m.io_write("main_io", 0xFD02, 0x40).unwrap();
        m.run_for(MS);
        assert_eq!((inp_at(&mut m, 0xFD03) & 8, m.signal_value("main_irq")), (0, Some(1)), "{}", file);
        assert_eq!(U.listen(&mut m, 1), b"R", "{}", file);
        assert_eq!(inp_at(&mut m, 0xFD03) & 8, 8, "{}", file);
        // bit 5: the transmitter's
        m.io_write("main_io", 0xFD02, 0x20).unwrap();
        m.io_write("main_io", 0xFD06, b'1').unwrap();
        assert_eq!(inp_at(&mut m, 0xFD03) & 8, 0, "{}", file);
        m.io_write("main_io", 0xFD06, b'2').unwrap();
        assert_eq!(inp_at(&mut m, 0xFD03) & 8, 8, "{}", file);
        // the DIP switches, and / 64
        m.set_switch("rs232c_rate", 1200).unwrap();
        assert_eq!(m.serial_ports()[0].format.to_string(), "1200 8N1", "{}", file);
        U.write(&mut m, &[0x40, 0x4F, 0x37]);
        assert_eq!(m.serial_ports()[0].format.to_string(), "300 8N1", "{}", file);
        m.set_switch("rs232c_rate", 0).unwrap();
        assert_eq!((inp_at(&mut m, 0xFD06), inp_at(&mut m, 0xFD07)), (0xFF, 0xFF), "{}", file);
    }
}

fn inp_at(m: &mut Machine, port: u32) -> u8 {
    m.io_read("main_io", port).unwrap()
}

#[test]
fn the_pc6001_family_has_it() {
    const U: Uart = Uart { space: "io", data: 0x80, status: 0x81, rx: 0x02, tx: 0x01 };
    for file in ["pc6001", "pc6001mk2", "pc6601", "pc6001mk2sr", "pc6601sr"] {
        let mut m = no_roms(file);
        U.write(&mut m, &[0x92, 0x52, 0x4F, 0x37]); // as BASIC starts it
        assert_eq!(m.serial_ports()[0].format.to_string(), "4800 8N1", "{}", file);
        assert_eq!(m.io_read("io", 0xC0), Some(0xFF), "{}", file);
        m.io_write("io", 0xB0, 1).unwrap(); // no timer interrupts
        m.io_write("io", 0xC8, if file.ends_with("sr") { 0x01 } else { 0 }); // not the SR mode
        while m.signal_value("sub_int") == Some(1) {
            vector(&mut m, "sub");
        }
        U.check(&mut m, 4800, file);
        assert_eq!(m.io_read("io", 0xC0), Some(0xFE), "{}: no carrier", file);
        assert_eq!(m.io_read("io", 0x8F).unwrap() & 0x85, 0x85, "{}", file);
        assert_eq!(m.signal_value("sub_int"), Some(0), "{}: not asked for", file);
        // command 0Ch: one interrupt, for the next character
        m.io_write("io", 0x90, 0x0C).unwrap();
        m.serial_receive(0, b"AB");
        m.run_for(3 * MS);
        assert_eq!((m.signal_value("sub_int"), vector(&mut m, "sub")), (Some(1), 0x04), "{}", file);
        assert_eq!(m.io_read("io", 0x80), Some(b'A'), "{}", file);
        m.run_for(3 * MS);
        assert_eq!((m.signal_value("sub_int"), U.status(&mut m) & 2), (Some(0), 2), "{}", file);
        m.io_write("io", 0x90, 0x0C).unwrap();
        assert_eq!((m.signal_value("sub_int"), vector(&mut m, "sub")), (Some(1), 0x04), "{}", file);
        m.set_switch("rs232c_rate", 0).unwrap();
        assert_eq!((m.io_read("io", 0x80), m.io_read("io", 0x81)), (Some(0xFF), Some(0xFF)), "{}", file);
    }
}

/// In SR mode the request has a mask bit and a vector register of its own.
#[test]
fn the_sr_mode_has_its_own_interrupt_for_it() {
    for file in ["pc6001mk2sr", "pc6601sr"] {
        let mut m = no_roms(file);
        for v in [0x92, 0x52, 0x4F, 0x37] {
            m.io_write("io", 0x81, v).unwrap();
        }
        m.serial_connect(0, true, READY);
        m.io_write("io", 0xC8, 0).unwrap();
        m.io_write("io", 0xB0, 1).unwrap();
        m.io_write("io", 0xFA, 0xDF).unwrap();
        m.io_write("io", 0xFB, 0x20).unwrap();
        m.io_write("io", 0xBD, 0x5A).unwrap();
        for c in [b'A', b'B'] {
            m.serial_receive(0, &[c]);
            m.run_for(3 * MS);
            assert_eq!((m.signal_value("sub_int"), vector(&mut m, "sub")), (Some(1), 0x5A), "{}", file);
            assert_eq!(m.io_read("io", 0x80), Some(c), "{}", file);
        }
    }
}

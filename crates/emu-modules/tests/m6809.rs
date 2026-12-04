//! The m6809 device in a machine of its own: the reset vector comes through the
//! memory map, NMI edges from a timer reach the handler, and stores land in a
//! memory-mapped I/O latch.

use emu_modules::emu_core::{self, MemFs, SEC};

const DEF: &str = r#"
[machine]
name = "6809 test"

[clock.cpu]
hz = 1000000

[[region]]
name = "ram"
size = 0x10000

[[region]]
name = "rom"
size = 0x1000
file = "test.rom"

[[space]]
name = "main"

[[iospace]]
name = "mmio"

[[map]]
space = "main"
range = [0x0000, 0xFFFF]
rw = "ram"

[[map]]
space = "main"
range = [0xF000, 0xFFFF]
read = "rom"

[[map]]
space = "main"
range = [0xE000, 0xE0FF]
rw = "io:mmio"

[[latch]]
name = "out"

[[io]]
space = "mmio"
port = 0x00
write = "out"
read = "out ^ 0xFF"

[[device]]
name = "cpu"
type = "m6809"
clock = "cpu"
space = "main"
inputs = { nmi = "tick" }

[[device]]
name = "timer"
type = "periodic"
hz = 200
mode = "toggle"
outputs = { out = "tick" }
"#;

#[rustfmt::skip]
const PROG: &[u8] = &[
    // F000
    0x10, 0xCE, 0x01, 0x00, // LDS #$0100 (arms NMI)
    0x4F,                   // CLRA
    0xB7, 0x02, 0x00,       // STA $0200
    0xB6, 0xE0, 0x00,       // LDA $E000 (reads the latch inverted)
    0xB7, 0x02, 0x01,       // STA $0201
    0x20, 0xF8,             // BRA F008
    // F010: NMI
    0x7C, 0x02, 0x00,       // INC $0200
    0xB6, 0x02, 0x00,       // LDA $0200
    0xB7, 0xE0, 0x00,       // STA $E000
    0x3B,                   // RTI
];

#[test]
fn m6809_machine_runs() {
    let mut rom = vec![0xFFu8; 0x1000];
    rom[..PROG.len()].copy_from_slice(PROG);
    rom[0xFFC..].copy_from_slice(&[0xF0, 0x10, 0xF0, 0x00]); // NMI, RESET
    let mut fs = MemFs::default();
    fs.files.insert("m.toml".into(), DEF.as_bytes().to_vec());
    fs.files.insert("test.rom".into(), rom);
    let mut m = emu_core::build("m.toml", &fs, &emu_modules::registry()).expect("machine builds");
    m.reset();
    m.run_for(SEC);
    // 200 toggles a second: 100 rising edges
    let n = m.peek("main", 0x200).unwrap();
    assert!((99..=100).contains(&n), "{} NMIs", n);
    assert_eq!(m.signal_value("out"), Some(n as u32));
    assert_eq!(m.peek("main", 0x201).unwrap(), n ^ 0xFF);
    let v = m.cpu_view(0).unwrap();
    assert_eq!(v.arch, "6809");
    assert!((0xF008..0xF010).contains(&v.pc));
}

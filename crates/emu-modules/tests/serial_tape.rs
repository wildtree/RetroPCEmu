//! The data recorder read through the 8251 (serial_tape), on its own: no ROMs needed.

use emu_modules::emu_core::{self, Machine, MemFs, MS, US};

const DEF: &str = r#"
[machine]
name = "serial tape"

[[iospace]]
name = "io"

[[latch]]
name = "port30"

[[io]]
space = "io"
port = 0x30
latch = "port30"

[[device]]
name = "usart"
type = "i8251"
io = { space = "io", base = 0x20 }
inputs = { rxd = "tape_rxd" }
outputs = { rxrdy = "usart_rxrdy", rxen = "usart_rxen" }

[[device]]
name = "cmt"
type = "serial_tape"
inputs = { motor = "port30[3]", baud = "600", hold = "usart_rxrdy || !usart_rxen", fast = "1" }
outputs = { rxd = "tape_rxd" }
"#;

fn machine() -> Machine {
    let mut fs = MemFs::default();
    fs.files.insert("t.toml".into(), DEF.as_bytes().to_vec());
    let mut m = emu_core::build("t.toml", &fs, &emu_modules::registry()).expect("builds");
    m.reset();
    m
}

/// Waits for the 8251 to hold a byte; returns it and how many 10 us steps it took.
fn next_byte(m: &mut Machine) -> (u8, u32) {
    let mut steps = 0;
    while m.io_read("io", 0x21).unwrap() & 0x02 == 0 {
        m.run_for(10 * US);
        steps += 1;
        assert!(steps < 10_000, "no byte from the tape");
    }
    (m.io_read("io", 0x20).unwrap(), steps)
}

/// Fast loading still leaves the program time to finish with one byte before the next
/// arrives. N88-BASIC V1 reads the tape in the 8251's receive interrupt, and its
/// handler runs about 270 us at 4MHz after taking the byte; a byte due sooner fires the
/// interrupt again before the handler has unwound its stack, and the stack runs away
/// (LOAD "CAS:" in V1S mode ended in a reset).
#[test]
fn fast_tape_leaves_a_gap_after_each_byte() {
    let mut m = machine();
    m.insert_media("tape", vec![0x11, 0x22, 0x33], "t.cmt").unwrap();
    m.io_write("io", 0x21, 0x4E); // mode: async x16, 8 bits, 1 stop bit
    m.io_write("io", 0x21, 0x14); // command: receive enable, error reset
    m.io_write("io", 0x30, 0x08); // motor on
    m.run_for(MS);
    assert_eq!(next_byte(&mut m).0, 0x11);
    for want in [0x22, 0x33] {
        let (b, steps) = next_byte(&mut m);
        assert_eq!(b, want);
        assert!(steps >= 50, "next byte {} us after the last one was read", steps * 10);
        assert!(steps <= 300, "fast loading is slow: {} us a byte", steps * 10);
    }
}

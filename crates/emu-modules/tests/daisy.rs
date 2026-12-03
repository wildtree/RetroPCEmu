//! The Z80 interrupt daisy chain: a device whose interrupt is being served
//! holds off the devices after it in the chain until the CPU's RETI, even when
//! the handler enables interrupts again.

use emu_modules::emu_core::{self, Machine, MemFs, MS};

const DEF: &str = r#"
[machine]
name = "daisy"

[clock.cpu]
hz = 4000000

[[region]]
name = "ram"
size = 0x10000

[[space]]
name = "main"

[[iospace]]
name = "io"
mask = 0xFF

[[map]]
space = "main"
range = [0x0000, 0xFFFF]
rw = "ram"

[[device]]
name = "maincpu"
type = "z80"
clock = "cpu"
space = "main"
iospace = "io"
int_ack = "daisy"
inputs = { int = "irq" }

[[device]]
name = "daisy"
type = "z80_daisy"
devices = ["hi", "lo"]
inputs = { int0 = "hi_int", int1 = "lo_int" }
outputs = { int = "irq" }

[[device]]
name = "hi"
type = "z80ctc"
clock = "cpu"
io = { space = "io", base = 0x10, count = 4 }
outputs = { int = "hi_int" }

[[device]]
name = "lo"
type = "z80ctc"
clock = "cpu"
io = { space = "io", base = 0x20, count = 4 }
outputs = { int = "lo_int" }
"#;

#[rustfmt::skip]
const MAIN: &[u8] = &[
    0x31, 0x00, 0xF0,       // LD SP,F000h
    0xED, 0x5E,             // IM 2
    0x3E, 0x01, 0xED, 0x47, // LD I,01h
    0x3E, 0x00, 0xD3, 0x10, // hi: vector 00h
    0x3E, 0x85, 0xD3, 0x10, //     timer, interrupt, constant follows
    0x3E, 0x7D, 0xD3, 0x10, //     125 x 16 cycles: 0.5ms
    0x3E, 0x10, 0xD3, 0x20, // lo: vector 10h
    0x3E, 0x85, 0xD3, 0x20,
    0x3E, 0xFA, 0xD3, 0x20, //     250 x 16 cycles: 1ms
    0xFB,                   // EI
    0x18, 0xFE,             // JR $
];

/// hi's handler: stops its timer, notes lo's count, enables interrupts, spends
/// about 6ms (lo's timer runs out meanwhile), notes the count again, RETI.
#[rustfmt::skip]
const HI: &[u8] = &[
    0xF5, 0xC5,             // PUSH AF / PUSH BC
    0x3E, 0x03, 0xD3, 0x10, // hi channel 0: reset
    0x3A, 0x00, 0x80,       // LD A,(8000h)
    0x32, 0x01, 0x80,       // LD (8001h),A
    0xFB,                   // EI
    0x01, 0x00, 0x04,       // LD BC,0400h
    0x0B, 0x78, 0xB1,       // DEC BC / LD A,B / OR C
    0x20, 0xFB,             // JR NZ,-5
    0x3A, 0x00, 0x80,       // LD A,(8000h)
    0x32, 0x02, 0x80,       // LD (8002h),A
    0x3E, 0x01,
    0x32, 0x03, 0x80,       // LD (8003h),1: done
    0xC1, 0xF1,             // POP BC / POP AF
    0xED, 0x4D,             // RETI
];

/// lo's handler: counts at 8000h.
#[rustfmt::skip]
const LO: &[u8] = &[
    0xF5,                   // PUSH AF
    0x3A, 0x00, 0x80, 0x3C, // LD A,(8000h) / INC A
    0x32, 0x00, 0x80,       // LD (8000h),A
    0xF1, 0xFB,             // POP AF / EI
    0xED, 0x4D,             // RETI
];

fn machine() -> Machine {
    let mut fs = MemFs::default();
    fs.files.insert("t.toml".into(), DEF.as_bytes().to_vec());
    let mut m = emu_core::build("t.toml", &fs, &emu_modules::registry()).expect("builds");
    m.reset();
    let put = |m: &mut Machine, at: u32, b: &[u8]| {
        for (i, &v) in b.iter().enumerate() {
            m.mem_write("main", at + i as u32, v).unwrap();
        }
    };
    put(&mut m, 0x0000, MAIN);
    put(&mut m, 0x0100, &[0x00, 0x02]); // hi's vector -> 0200h
    put(&mut m, 0x0110, &[0x00, 0x03]); // lo's vector -> 0300h
    put(&mut m, 0x0200, HI);
    put(&mut m, 0x0300, LO);
    m
}

#[test]
fn a_lower_priority_interrupt_waits_for_the_reti() {
    let mut m = machine();
    m.run_for(30 * MS);
    let mut rd = |a: u32| m.mem_read("main", a).unwrap();
    assert_eq!(rd(0x8003), 1, "hi's handler ran to its end");
    assert_eq!(rd(0x8001), rd(0x8002), "lo did not interrupt hi's handler, though it enabled interrupts");
    assert!(rd(0x8000) > rd(0x8002), "lo was served after the RETI");
}

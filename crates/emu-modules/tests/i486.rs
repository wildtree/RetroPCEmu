//! The i486sx device in a machine of its own: it starts at the top of the 4GB in the
//! ROM below 1MB, goes into protected mode and reaches memory above 1MB through the
//! A20 gate, is reset alone by a port, takes the timer's interrupts, and goes on
//! from a saved state.

use emu_modules::emu_core::{self, Machine, MemFs, MS};

const DEF: &str = r#"
[machine]
name = "486 test"

[clock.cpu]
hz = 10000000

[[region]]
name = "ram"
size = 0x200000

[[region]]
name = "rom"
size = 0x1000
file = "test.rom"

[[space]]
name = "main"
addr_bits = 24
page_bits = 12

[[iospace]]
name = "io"
mask = 0xFFFF

[[map]]
space = "main"
range = [0x000000, 0x1FFFFF]
rw = "ram"

[[map]]
space = "main"
range = [0xFF000, 0xFFFFF]
read = "rom"

[[latch]]
name = "a20"

[[io]]
space = "io"
port = 0xF2
write = "a20"

[[device]]
name = "cpu"
type = "i486sx"
clock = "cpu"
space = "main"
iospace = "io"
int_vector = 0x20
reset_port = 0xF0
inputs = { intr = "irq", a20 = "a20" }

[[latch]]
name = "irq"

[[io]]
space = "io"
port = 0x10
write = "irq"
"#;

/// At FF00:0000 (the ROM's start).
fn rom() -> Vec<u8> {
    let mut r = vec![0x90u8; 0x1000];
    let code: &[u8] = &[
        0x31, 0xC0, 0x8E, 0xD8, 0x8E, 0xD0, 0xBC, 0x00, 0x70, // XOR AX,AX; MOV DS,AX; MOV SS,AX; MOV SP,7000h
        0xFE, 0x06, 0x00, 0x05, // INC BYTE [500h]: how often it started
        0x80, 0x3E, 0x00, 0x05, 0x02, 0x73, 0x41, // CMP BYTE [500h],2; JAE 55h
        0xB0, 0x01, 0xE6, 0xF2, // MOV AL,1; OUT F2h,AL: A20
        0x2E, 0x0F, 0x01, 0x16, 0x80, 0x00, // LGDT CS:[80h]
        0x0F, 0x20, 0xC0, 0x0C, 0x01, 0x0F, 0x22, 0xC0, // MOV EAX,CR0; OR AL,1; MOV CR0,EAX
        0x66, 0xEA, 0x30, 0xF0, 0x0F, 0x00, 0x08, 0x00, // JMP 8:000FF030h
    ];
    r[..code.len()].copy_from_slice(code);
    let pm: &[u8] = &[
        0x66, 0xB8, 0x10, 0x00, 0x8E, 0xD8, // MOV AX,10h; MOV DS,AX
        0xC7, 0x05, 0x04, 0x05, 0x10, 0x00, 0x78, 0x56, 0x34, 0x12, // MOV DWORD [100504h],12345678h
        0xE6, 0xF0, 0xF4, // OUT F0h,AL; HLT: back to real mode through RESET
    ];
    r[0x30..0x30 + pm.len()].copy_from_slice(pm);
    // the second time: STI and count interrupts at [510h]
    let real: &[u8] = &[
        0xC7, 0x06, 0x80, 0x00, 0x70, 0x00, 0xC7, 0x06, 0x82, 0x00, 0x00, 0xFF, // vector 20h: FF00:0070
        0xFB, 0xF4, 0xEB, 0xFD, // STI; HLT; JMP the HLT
    ];
    r[0x55..0x55 + real.len()].copy_from_slice(real);
    // INC WORD [510h]; XOR AL,AL; OUT 10h,AL; IRET
    r[0x70..0x79].copy_from_slice(&[0xFF, 0x06, 0x10, 0x05, 0x30, 0xC0, 0xE6, 0x10, 0xCF]);
    r[0x80..0x86].copy_from_slice(&[0x17, 0x00, 0x90, 0xF0, 0x0F, 0x00]);
    r[0x98..0xA8].copy_from_slice(&[0xFF, 0xFF, 0, 0, 0, 0x9A, 0xCF, 0, 0xFF, 0xFF, 0, 0, 0, 0x92, 0xCF, 0]);
    r[0xFF0..0xFF5].copy_from_slice(&[0xEA, 0x00, 0x00, 0x00, 0xFF]); // JMP FF00:0000
    r
}

fn machine() -> Machine {
    let mut fs = MemFs::default();
    fs.files.insert("t.toml".into(), DEF.as_bytes().to_vec());
    fs.files.insert("test.rom".into(), rom());
    let mut m = emu_core::build("t.toml", &fs, &emu_modules::registry()).expect("machine builds");
    m.reset();
    m
}

fn rd32(m: &Machine, a: u32) -> u32 {
    (0..4).map(|i| (m.peek("main", a + i).unwrap() as u32) << (8 * i)).sum()
}

fn interrupt(m: &mut Machine) {
    m.io_write("io", 0x10, 1).unwrap();
    m.run_for(MS);
}

#[test]
fn starts_protects_resets_and_interrupts() {
    let mut m = machine();
    m.run_for(MS);
    assert_eq!(rd32(&m, 0x10_0504), 0x1234_5678, "through A20 in protected mode");
    assert_eq!(rd32(&m, 0x504), 0);
    assert_eq!(m.peek("main", 0x500), Some(2), "the port has reset the CPU once");
    let cpu = m.cpu_view(0).unwrap();
    assert!(cpu.halted);
    assert_eq!(cpu.regs.iter().find(|r| r.name == "CR0").unwrap().value & 1, 0);
    interrupt(&mut m);
    interrupt(&mut m);
    assert_eq!(m.peek("main", 0x510), Some(2));

    // another machine goes on from its state
    let saved = m.save_state();
    let mut n = machine();
    assert!(n.load_state(&saved).unwrap().is_empty());
    interrupt(&mut n);
    assert_eq!(n.peek("main", 0x510), Some(3));
}

#[test]
fn the_debugger_reads_the_reset_code() {
    let m = machine();
    let v = m.cpu_view(0).unwrap();
    assert_eq!((v.arch, v.pc), ("486", 0xFFFF_FFF0));
    let i = &m.disasm(0, v.pc, 1)[0];
    assert_eq!((i.text.as_str(), i.target), ("JMP FF00h:0000h", Some(0xF_F000)));
}

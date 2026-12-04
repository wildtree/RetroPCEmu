use super::*;

struct TestBus {
    mem: Vec<u8>,
    irq: bool,
    firq: bool,
    nmi: bool,
    halt: bool,
    limit: u64,
}

impl M6809Bus for TestBus {
    fn read(&mut self, a: u16) -> u8 {
        self.mem[a as usize]
    }
    fn write(&mut self, a: u16, v: u8) {
        self.mem[a as usize] = v
    }
    fn irq_line(&self) -> bool {
        self.irq
    }
    fn firq_line(&self) -> bool {
        self.firq
    }
    fn nmi_line(&self) -> bool {
        self.nmi
    }
    fn halt_line(&self) -> bool {
        self.halt
    }
    fn limit(&self) -> u64 {
        self.limit
    }
}

const ORG: u16 = 0x1000;

/// A processor with `prog` at 1000h, S at 8000h, U at 7000h, everything else
/// clear, and the vectors pointing at 3000h (IRQ), 3100h (FIRQ), 3200h (NMI),
/// 3300h (SWI), 3400h (SWI2), 3500h (SWI3).
fn setup(prog: &[u8]) -> (M6809, TestBus) {
    let mut bus = TestBus { mem: vec![0; 0x10000], irq: false, firq: false, nmi: false, halt: false, limit: 0 };
    bus.mem[ORG as usize..ORG as usize + prog.len()].copy_from_slice(prog);
    for (v, t) in [(VEC_IRQ, 0x3000u16), (VEC_FIRQ, 0x3100), (VEC_NMI, 0x3200), (VEC_SWI, 0x3300), (VEC_SWI2, 0x3400), (VEC_SWI3, 0x3500), (VEC_RESET, ORG)] {
        bus.mem[v as usize..v as usize + 2].copy_from_slice(&t.to_be_bytes());
    }
    let mut c = M6809::new();
    c.reset_pending = false;
    c.pc = ORG;
    c.s = 0x8000;
    c.u = 0x7000;
    c.cc = 0;
    (c, bus)
}

/// Execute `n` instructions (no interrupt checks).
fn steps(c: &mut M6809, bus: &mut TestBus, n: usize) {
    for _ in 0..n {
        c.step(bus);
    }
}

/// Run `prog` for `n` instructions.
fn exec(prog: &[u8], n: usize) -> (M6809, TestBus) {
    let (mut c, mut bus) = setup(prog);
    steps(&mut c, &mut bus, n);
    (c, bus)
}

/// The cycles one instruction takes.
fn cycles_of(prog: &[u8]) -> u64 {
    let (mut c, mut bus) = setup(prog);
    c.x = 0x2000;
    c.y = 0x2100;
    c.step(&mut bus);
    c.cycles
}

fn flags(c: &M6809) -> u8 {
    c.cc & (CC_H | CC_N | CC_Z | CC_V | CC_C)
}

// ------------------------------------------------------------------ loads / stores

#[test]
fn reset_fetches_vector() {
    let (_, mut bus) = setup(&[]);
    bus.mem[0xFFFE] = 0x12;
    bus.mem[0xFFFF] = 0x34;
    let mut c = M6809::new();
    c.cc = 0;
    c.dp = 0x55;
    c.reset();
    assert_eq!(c.dp, 0);
    assert_eq!(c.cc & (CC_I | CC_F), CC_I | CC_F);
    bus.limit = 1;
    c.run(&mut bus);
    assert_eq!(c.pc, 0x1234);
    assert!(!c.nmi_armed);
}

#[test]
fn load_store_modes() {
    // LDA #$80 ; LDB #$00 ; STA <$10 ; STB $2000 ; LDX #$2000 ; LDA 1,X ; LDY #$1234 ; STY ,X
    let p = [0x86, 0x80, 0xC6, 0x00, 0x97, 0x10, 0xF7, 0x20, 0x00, 0x8E, 0x20, 0x00, 0xA6, 0x01, 0x10, 0x8E, 0x12, 0x34, 0x10, 0xAF, 0x84];
    let (mut c, mut bus) = setup(&p);
    bus.mem[0x2001] = 0x7F;
    c.dp = 0x40;
    steps(&mut c, &mut bus, 1);
    assert_eq!((c.a, flags(&c)), (0x80, CC_N));
    steps(&mut c, &mut bus, 1);
    assert_eq!((c.b, flags(&c)), (0x00, CC_Z));
    steps(&mut c, &mut bus, 2);
    assert_eq!(bus.mem[0x4010], 0x80);
    assert_eq!(bus.mem[0x2000], 0x00);
    steps(&mut c, &mut bus, 2);
    assert_eq!((c.x, c.a, flags(&c)), (0x2000, 0x7F, 0));
    steps(&mut c, &mut bus, 2);
    assert_eq!(c.y, 0x1234);
    assert_eq!(&bus.mem[0x2000..0x2002], &[0x12, 0x34]);
    // LDD/STD/LDU/STU/LDS/STS
    let p = [0xCC, 0xAB, 0xCD, 0xFD, 0x30, 0x00, 0xCE, 0x80, 0x00, 0xFF, 0x30, 0x02, 0x10, 0xCE, 0x60, 0x00, 0x10, 0xFF, 0x30, 0x04];
    let (c, bus) = exec(&p, 6);
    assert_eq!(c.d(), 0xABCD);
    assert_eq!((c.u, c.s), (0x8000, 0x6000));
    assert_eq!(&bus.mem[0x3000..0x3006], &[0xAB, 0xCD, 0x80, 0x00, 0x60, 0x00]);
    assert_eq!(flags(&c), 0);
    assert!(c.nmi_armed);
}

// ------------------------------------------------------------------ 8-bit arithmetic

#[test]
fn add_sub_flags() {
    // LDA #$7F ; ADDA #1 -> 80, V N H
    let (c, _) = exec(&[0x86, 0x7F, 0x8B, 0x01], 2);
    assert_eq!((c.a, flags(&c)), (0x80, CC_N | CC_V | CC_H));
    // LDA #$FF ; ADDA #1 -> 00, Z C H
    let (c, _) = exec(&[0x86, 0xFF, 0x8B, 0x01], 2);
    assert_eq!((c.a, flags(&c)), (0x00, CC_Z | CC_C | CC_H));
    // ORCC #1 ; LDB #$10 ; ADCB #$0F -> 20, H
    let (c, _) = exec(&[0x1A, 0x01, 0xC6, 0x10, 0xC9, 0x0F], 3);
    assert_eq!((c.b, flags(&c)), (0x20, CC_H));
    // LDA #0 ; SUBA #1 -> FF, N C
    let (c, _) = exec(&[0x86, 0x00, 0x80, 0x01], 2);
    assert_eq!((c.a, flags(&c)), (0xFF, CC_N | CC_C));
    // LDA #$80 ; SUBA #1 -> 7F, V
    let (c, _) = exec(&[0x86, 0x80, 0x80, 0x01], 2);
    assert_eq!((c.a, flags(&c)), (0x7F, CC_V));
    // ORCC #1 ; LDA #$10 ; SBCA #$10 -> FF, N C
    let (c, _) = exec(&[0x1A, 0x01, 0x86, 0x10, 0x82, 0x10], 3);
    assert_eq!((c.a, flags(&c)), (0xFF, CC_N | CC_C));
    // CMPA leaves A alone
    let (c, _) = exec(&[0x86, 0x05, 0x81, 0x05], 2);
    assert_eq!((c.a, flags(&c)), (0x05, CC_Z));
    let (c, _) = exec(&[0x86, 0x05, 0x81, 0x06], 2);
    assert_eq!(flags(&c), CC_N | CC_C);
}

#[test]
fn logic_ops() {
    // LDA #$F0 ; ANDA #$3C -> 30 ; ORA #$01 -> 31 ; EORA #$FF -> CE ; BITA #$01 -> Z
    let (c, _) = exec(&[0x1A, 0x02, 0x86, 0xF0, 0x84, 0x3C], 3);
    assert_eq!((c.a, flags(&c)), (0x30, 0)); // V cleared
    let (c, _) = exec(&[0x86, 0xF0, 0x84, 0x3C, 0x8A, 0x01, 0x88, 0xFF], 4);
    assert_eq!((c.a, flags(&c)), (0xCE, CC_N));
    let (c, _) = exec(&[0x86, 0xCE, 0x85, 0x01], 2);
    assert_eq!((c.a, flags(&c)), (0xCE, CC_Z));
    // ANDCC / ORCC
    let (c, _) = exec(&[0x1A, 0xFF, 0x1C, 0xAF], 2);
    assert_eq!(c.cc, 0xAF);
}

#[test]
fn read_modify_write() {
    // NEGA: 01 -> FF (N C); 80 -> 80 (N V C); 00 -> 00 (Z)
    let (c, _) = exec(&[0x86, 0x01, 0x40], 2);
    assert_eq!((c.a, flags(&c)), (0xFF, CC_N | CC_C));
    let (c, _) = exec(&[0x86, 0x80, 0x40], 2);
    assert_eq!((c.a, flags(&c)), (0x80, CC_N | CC_V | CC_C));
    let (c, _) = exec(&[0x86, 0x00, 0x40], 2);
    assert_eq!((c.a, flags(&c)), (0x00, CC_Z));
    // COMB: 0F -> F0 (N C)
    let (c, _) = exec(&[0xC6, 0x0F, 0x53], 2);
    assert_eq!((c.b, flags(&c)), (0xF0, CC_N | CC_C));
    // LSRA: 81 -> 40 C
    let (c, _) = exec(&[0x86, 0x81, 0x44], 2);
    assert_eq!((c.a, flags(&c)), (0x40, CC_C));
    // RORA with C: 02 -> 81 N
    let (c, _) = exec(&[0x1A, 0x01, 0x86, 0x02, 0x46], 3);
    assert_eq!((c.a, flags(&c)), (0x81, CC_N));
    // ASRA: 81 -> C0 N C
    let (c, _) = exec(&[0x86, 0x81, 0x47], 2);
    assert_eq!((c.a, flags(&c)), (0xC0, CC_N | CC_C));
    // ASLA: 40 -> 80 N V ; C0 -> 80 N C
    let (c, _) = exec(&[0x86, 0x40, 0x48], 2);
    assert_eq!((c.a, flags(&c)), (0x80, CC_N | CC_V));
    let (c, _) = exec(&[0x86, 0xC0, 0x48], 2);
    assert_eq!((c.a, flags(&c)), (0x80, CC_N | CC_C));
    // ROLA with C: 80 -> 01 V C
    let (c, _) = exec(&[0x1A, 0x01, 0x86, 0x80, 0x49], 3);
    assert_eq!((c.a, flags(&c)), (0x01, CC_V | CC_C));
    // DECA: 80 -> 7F V ; INCA: 7F -> 80 N V ; carry untouched
    let (c, _) = exec(&[0x1A, 0x01, 0x86, 0x80, 0x4A], 3);
    assert_eq!((c.a, flags(&c)), (0x7F, CC_V | CC_C));
    let (c, _) = exec(&[0x86, 0x7F, 0x4C], 2);
    assert_eq!((c.a, flags(&c)), (0x80, CC_N | CC_V));
    // TSTA, CLRB
    let (c, _) = exec(&[0x1A, 0x03, 0x86, 0x80, 0x4D], 3);
    assert_eq!(flags(&c), CC_N | CC_C);
    let (c, _) = exec(&[0x1A, 0x0B, 0xC6, 0x55, 0x5F], 3);
    assert_eq!((c.b, flags(&c)), (0, CC_Z));
    // memory forms: INC <$20 ; DEC $2000 ; NEG ,X ; CLR 1,X ; TST <$21 ; COM $2002
    let (mut c, mut bus) = setup(&[0x0C, 0x20, 0x7A, 0x20, 0x00, 0x60, 0x84, 0x6F, 0x01, 0x0D, 0x21, 0x73, 0x20, 0x02]);
    bus.mem[0x20] = 0x41;
    bus.mem[0x21] = 0x00;
    bus.mem[0x2000] = 0x10;
    bus.mem[0x2001] = 0x99;
    bus.mem[0x2002] = 0x55;
    c.x = 0x2000;
    steps(&mut c, &mut bus, 6);
    assert_eq!(bus.mem[0x20], 0x42);
    assert_eq!(bus.mem[0x2000], 0xF1); // DEC then NEG: -(0x0F)
    assert_eq!(bus.mem[0x2001], 0x00);
    assert_eq!(bus.mem[0x2002], 0xAA);
    assert_eq!(flags(&c), CC_N | CC_C);
    // undocumented aliases: 0x41 = NEGA, 0x45 = LSRA, 0x4B = DECA, 0x4E = CLRA
    let (c, _) = exec(&[0x86, 0x02, 0x41], 2);
    assert_eq!(c.a, 0xFE);
    let (c, _) = exec(&[0x86, 0x02, 0x45], 2);
    assert_eq!(c.a, 0x01);
    let (c, _) = exec(&[0x86, 0x02, 0x4B], 2);
    assert_eq!(c.a, 0x01);
    let (c, _) = exec(&[0x86, 0x02, 0x4E], 2);
    assert_eq!(c.a, 0x00);
}

#[test]
fn daa_mul_sex_abx() {
    // LDA #$15 ; ADDA #$27 ; DAA -> 42
    let (c, _) = exec(&[0x86, 0x15, 0x8B, 0x27, 0x19], 3);
    assert_eq!((c.a, c.cc & CC_C), (0x42, 0));
    // LDA #$99 ; ADDA #$01 ; DAA -> 00 C
    let (c, _) = exec(&[0x86, 0x99, 0x8B, 0x01, 0x19], 3);
    assert_eq!((c.a, c.cc & (CC_C | CC_Z)), (0x00, CC_C | CC_Z));
    // LDA #$58 ; ADDA #$46 ; DAA -> 04 C (58+46=104)
    let (c, _) = exec(&[0x86, 0x58, 0x8B, 0x46, 0x19], 3);
    assert_eq!((c.a, c.cc & CC_C), (0x04, CC_C));
    // MUL: 0C * 0D = 009C (C from bit 7)
    let (c, _) = exec(&[0x86, 0x0C, 0xC6, 0x0D, 0x3D], 3);
    assert_eq!((c.d(), flags(&c) & (CC_Z | CC_C)), (0x009C, CC_C));
    let (c, _) = exec(&[0x86, 0xFF, 0xC6, 0xFF, 0x3D], 3);
    assert_eq!(c.d(), 0xFE01);
    let (c, _) = exec(&[0x86, 0x00, 0xC6, 0xFF, 0x3D], 3);
    assert_eq!((c.d(), flags(&c) & (CC_Z | CC_C)), (0, CC_Z));
    // SEX
    let (c, _) = exec(&[0xC6, 0x80, 0x1D], 2);
    assert_eq!((c.d(), flags(&c) & (CC_N | CC_Z)), (0xFF80, CC_N));
    let (c, _) = exec(&[0x86, 0x55, 0xC6, 0x00, 0x1D], 3);
    assert_eq!((c.d(), flags(&c) & (CC_N | CC_Z)), (0x0000, CC_Z));
    // ABX is unsigned and leaves the flags alone
    let (c, _) = exec(&[0x8E, 0x10, 0xF0, 0xC6, 0xFF, 0x3A], 3);
    assert_eq!((c.x, flags(&c)), (0x11EF, CC_N));
}

// ------------------------------------------------------------------ 16-bit

#[test]
fn sixteen_bit_arithmetic() {
    // LDD #$7FFF ; ADDD #1 -> 8000 N V
    let (c, _) = exec(&[0xCC, 0x7F, 0xFF, 0xC3, 0x00, 0x01], 2);
    assert_eq!((c.d(), flags(&c)), (0x8000, CC_N | CC_V));
    // LDD #$FFFF ; ADDD #1 -> 0 Z C
    let (c, _) = exec(&[0xCC, 0xFF, 0xFF, 0xC3, 0x00, 0x01], 2);
    assert_eq!((c.d(), flags(&c)), (0, CC_Z | CC_C));
    // LDD #0 ; SUBD #1 -> FFFF N C
    let (c, _) = exec(&[0xCC, 0x00, 0x00, 0x83, 0x00, 0x01], 2);
    assert_eq!((c.d(), flags(&c)), (0xFFFF, CC_N | CC_C));
    // CMPX / CMPY / CMPD / CMPU / CMPS
    let (c, _) = exec(&[0x8E, 0x12, 0x34, 0x8C, 0x12, 0x34], 2);
    assert_eq!(flags(&c), CC_Z);
    let (c, _) = exec(&[0x10, 0x8E, 0x00, 0x01, 0x10, 0x8C, 0x00, 0x02], 2);
    assert_eq!(flags(&c), CC_N | CC_C);
    let (c, _) = exec(&[0xCC, 0x80, 0x00, 0x10, 0x83, 0x00, 0x01], 2);
    assert_eq!(flags(&c), CC_V);
    let (c, _) = exec(&[0xCE, 0x00, 0x05, 0x11, 0x83, 0x00, 0x05], 2);
    assert_eq!(flags(&c), CC_Z);
    let (c, _) = exec(&[0x11, 0x8C, 0x80, 0x00], 1);
    assert_eq!(flags(&c), CC_Z);
    // memory operand: SUBD $2000
    let (mut c, mut bus) = setup(&[0xCC, 0x10, 0x00, 0xB3, 0x20, 0x00]);
    bus.mem[0x2000] = 0x01;
    bus.mem[0x2001] = 0x01;
    steps(&mut c, &mut bus, 2);
    assert_eq!(c.d(), 0x0EFF);
}

#[test]
fn transfers() {
    // LDD #$1234 ; TFR D,X ; EXG A,B ; TFR A,DP ; TFR X,Y
    let (c, _) = exec(&[0xCC, 0x12, 0x34, 0x1F, 0x01, 0x1E, 0x89, 0x1F, 0x8B, 0x1F, 0x12], 5);
    assert_eq!((c.x, c.y, c.a, c.b, c.dp), (0x1234, 0x1234, 0x34, 0x12, 0x34));
    // 8 -> 16 bits: FF above the byte; 16 -> 8: the low byte
    let (c, _) = exec(&[0x86, 0x42, 0x1F, 0x81, 0x8E, 0xAB, 0xCD, 0x1F, 0x19], 4);
    assert_eq!((c.x, c.b), (0xABCD, 0xCD));
    let (c, _) = exec(&[0x86, 0x42, 0x1F, 0x81], 2);
    assert_eq!(c.x, 0xFF42);
    // EXG X,Y ; TFR S,U
    let (mut c, mut bus) = setup(&[0x1E, 0x12, 0x1F, 0x43]);
    c.x = 1;
    c.y = 2;
    steps(&mut c, &mut bus, 2);
    assert_eq!((c.x, c.y, c.u), (2, 1, 0x8000));
    // TFR to CC
    let (c, _) = exec(&[0x86, 0x05, 0x1F, 0x8A], 2);
    assert_eq!(c.cc, 0x05);
}

// ------------------------------------------------------------------ indexed modes

#[test]
fn indexed_modes() {
    let (mut c, mut bus) = setup(&[]);
    for i in 0..0x100 {
        bus.mem[0x2000 + i] = i as u8;
    }
    let run = |c: &mut M6809, bus: &mut TestBus, code: &[u8]| -> u8 {
        bus.mem[ORG as usize..ORG as usize + code.len()].copy_from_slice(code);
        c.pc = ORG;
        c.step(bus);
        c.a
    };
    c.x = 0x2010;
    c.y = 0x2020;
    c.u = 0x2030;
    c.s = 0x2040;
    // 5-bit offsets, positive and negative, on every register
    assert_eq!(run(&mut c, &mut bus, &[0xA6, 0x0F]), 0x1F); // 15,X
    assert_eq!(run(&mut c, &mut bus, &[0xA6, 0x30]), 0x10); // -16,Y
    assert_eq!(run(&mut c, &mut bus, &[0xA6, 0x41]), 0x31); // 1,U
    assert_eq!(run(&mut c, &mut bus, &[0xA6, 0x7F]), 0x3F); // -1,S
    // ,X+ ,X++ ,-X ,--X
    assert_eq!(run(&mut c, &mut bus, &[0xA6, 0x80]), 0x10);
    assert_eq!(c.x, 0x2011);
    assert_eq!(run(&mut c, &mut bus, &[0xA6, 0x81]), 0x11);
    assert_eq!(c.x, 0x2013);
    assert_eq!(run(&mut c, &mut bus, &[0xA6, 0x82]), 0x12);
    assert_eq!(c.x, 0x2012);
    assert_eq!(run(&mut c, &mut bus, &[0xA6, 0x83]), 0x10);
    assert_eq!(c.x, 0x2010);
    // ,Y  B,Y  A,Y (signed)  n8,Y  n16,Y  D,Y
    assert_eq!(run(&mut c, &mut bus, &[0xA6, 0xA4]), 0x20);
    c.b = 0xFE;
    assert_eq!(run(&mut c, &mut bus, &[0xA6, 0xA5]), 0x1E);
    c.a = 0x05;
    assert_eq!(run(&mut c, &mut bus, &[0xA6, 0xA6]), 0x25);
    assert_eq!(run(&mut c, &mut bus, &[0xA6, 0xA8, 0xF0]), 0x10);
    assert_eq!(run(&mut c, &mut bus, &[0xA6, 0xA9, 0x00, 0x40]), 0x60);
    c.set_d(0x0011);
    assert_eq!(run(&mut c, &mut bus, &[0xA6, 0xAB]), 0x31);
    // n8,PCR and n16,PCR (relative to the end of the instruction)
    bus.mem[0x1013] = 0x77;
    assert_eq!(run(&mut c, &mut bus, &[0xA6, 0x8C, 0x10]), 0x77);
    bus.mem[0x1104] = 0x66;
    assert_eq!(run(&mut c, &mut bus, &[0xA6, 0x8D, 0x01, 0x00]), 0x66);
    // indirect: [,X] [n16,X] [$addr] [,X++]
    bus.mem[0x2010] = 0x20;
    bus.mem[0x2011] = 0x55;
    assert_eq!(run(&mut c, &mut bus, &[0xA6, 0x94]), 0x55);
    assert_eq!(run(&mut c, &mut bus, &[0xA6, 0x99, 0x00, 0x00]), 0x55);
    bus.mem[0x0300] = 0x20;
    bus.mem[0x0301] = 0x42;
    assert_eq!(run(&mut c, &mut bus, &[0xA6, 0x9F, 0x03, 0x00]), 0x42);
    assert_eq!(run(&mut c, &mut bus, &[0xA6, 0x91]), 0x55);
    assert_eq!(c.x, 0x2012);
    // LEA: LEAX doesn't touch N; LEAX sets Z; LEAU sets nothing
    c.cc = 0;
    c.x = 1;
    run(&mut c, &mut bus, &[0x30, 0x1F]); // LEAX -1,X
    assert_eq!((c.x, c.cc), (0, CC_Z));
    run(&mut c, &mut bus, &[0x33, 0x5F]); // LEAU -1,U
    assert_eq!((c.u, c.cc), (0x202F, CC_Z));
    run(&mut c, &mut bus, &[0x32, 0xE8, 0x10]); // LEAS 16,S
    assert_eq!(c.s, 0x2050);
}

// ------------------------------------------------------------------ branches

#[test]
fn branch_conditions() {
    // (cc, opcode, taken)
    let cases: &[(u8, u8, bool)] = &[
        (0, 0x20, true),
        (0, 0x21, false),
        (0, 0x22, true),
        (CC_Z, 0x22, false),
        (CC_C, 0x23, true),
        (0, 0x23, false),
        (0, 0x24, true),
        (CC_C, 0x25, true),
        (0, 0x26, true),
        (CC_Z, 0x27, true),
        (0, 0x28, true),
        (CC_V, 0x29, true),
        (0, 0x2A, true),
        (CC_N, 0x2B, true),
        (CC_N | CC_V, 0x2C, true),
        (CC_N, 0x2C, false),
        (CC_V, 0x2D, true),
        (0, 0x2D, false),
        (0, 0x2E, true),
        (CC_Z, 0x2E, false),
        (CC_N, 0x2E, false),
        (CC_Z, 0x2F, true),
        (CC_N, 0x2F, true),
        (CC_N | CC_V, 0x2F, false),
    ];
    for &(cc, op, taken) in cases {
        let (mut c, mut bus) = setup(&[op, 0x10]);
        c.cc = cc;
        c.step(&mut bus);
        assert_eq!(c.pc, if taken { 0x1012 } else { 0x1002 }, "op {:02X} cc {:02X}", op, cc);
        assert_eq!(c.cycles, 3);
        // the long form: 5 cycles, 6 when a conditional one is taken
        let (mut c, mut bus) = setup(&[0x10, op, 0xFF, 0xFC]);
        c.cc = cc;
        c.step(&mut bus);
        assert_eq!(c.pc, if taken { 0x1000 } else { 0x1004 }, "long op {:02X} cc {:02X}", op, cc);
        assert_eq!(c.cycles, if taken && op != 0x20 { 6 } else { 5 });
    }
    // backward short branch
    let (c, _) = exec(&[0x20, 0xFE], 1);
    assert_eq!(c.pc, 0x1000);
    // LBRA
    let (c, _) = exec(&[0x16, 0x10, 0x00], 1);
    assert_eq!(c.pc, 0x2003);
}

#[test]
fn signed_compare_loop() {
    // count B from -3 up to 2 with a signed compare:
    // LDB #-3 ; loop: INCB ; CMPB #2 ; BLT loop ; SWI(never)
    let (mut c, mut bus) = setup(&[0xC6, 0xFD, 0x5C, 0xC1, 0x02, 0x2D, 0xFB]);
    steps(&mut c, &mut bus, 1 + 5 * 3);
    assert_eq!(c.b, 2);
    assert_eq!(c.pc, 0x1007);
}

// ------------------------------------------------------------------ stack

#[test]
fn push_pull_order() {
    let (mut c, mut bus) = setup(&[0x34, 0xFF, 0x35, 0xFF]);
    c.a = 0x11;
    c.b = 0x22;
    c.dp = 0x33;
    c.x = 0x4455;
    c.y = 0x6677;
    c.u = 0x8899;
    c.cc = 0x0A;
    c.step(&mut bus);
    assert_eq!(c.s, 0x8000 - 12);
    assert_eq!(&bus.mem[0x7FF4..0x8000], &[0x0A, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0x10, 0x02]);
    assert_eq!(c.cycles, 5 + 12);
    // pull everything back (PC too: it returns to 1002)
    c.a = 0;
    c.b = 0;
    c.dp = 0;
    c.x = 0;
    c.y = 0;
    c.u = 0;
    c.cc = 0;
    c.step(&mut bus);
    assert_eq!((c.a, c.b, c.dp, c.x, c.y, c.u, c.cc, c.pc, c.s), (0x11, 0x22, 0x33, 0x4455, 0x6677, 0x8899, 0x0A, 0x1002, 0x8000));
    // PSHU S / PULU: the user stack holds S
    let (mut c, mut bus) = setup(&[0x36, 0x46, 0x37, 0x06]);
    c.a = 1;
    c.b = 2;
    c.step(&mut bus);
    assert_eq!(c.u, 0x7000 - 4);
    assert_eq!(&bus.mem[0x6FFC..0x7000], &[0x01, 0x02, 0x80, 0x00]);
    c.a = 0;
    c.b = 0;
    c.step(&mut bus);
    assert_eq!((c.a, c.b, c.u), (1, 2, 0x6FFE));
}

#[test]
fn calls_and_returns() {
    // JSR $1010 ; NOP ... 1010: BSR 1020 ; RTS ... 1020: LBSR 1030 ; RTS ... 1030: RTS
    let mut p = vec![0xBD, 0x10, 0x10, 0x12];
    p.resize(0x10, 0x12);
    p.extend_from_slice(&[0x8D, 0x0E, 0x39]);
    p.resize(0x20, 0x12);
    p.extend_from_slice(&[0x17, 0x00, 0x0D, 0x39]);
    p.resize(0x30, 0x12);
    p.push(0x39);
    let (mut c, mut bus) = setup(&p);
    steps(&mut c, &mut bus, 3);
    assert_eq!(c.pc, 0x1030);
    assert_eq!(c.s, 0x8000 - 6);
    assert_eq!(&bus.mem[0x7FFA..0x8000], &[0x10, 0x23, 0x10, 0x12, 0x10, 0x03]);
    steps(&mut c, &mut bus, 3);
    assert_eq!((c.pc, c.s), (0x1003, 0x8000));
    // JSR [,X] and JMP indexed
    let (mut c, mut bus) = setup(&[0xAD, 0x94]);
    c.x = 0x2000;
    bus.mem[0x2000] = 0x12;
    bus.mem[0x2001] = 0x34;
    c.step(&mut bus);
    assert_eq!((c.pc, c.cycles), (0x1234, 7 + 3));
    let (mut c, mut bus) = setup(&[0x6E, 0x84]);
    c.x = 0x2000;
    c.step(&mut bus);
    assert_eq!(c.pc, 0x2000);
    // JMP direct
    let (mut c, mut bus) = setup(&[0x0E, 0x80]);
    c.dp = 0x20;
    c.step(&mut bus);
    assert_eq!(c.pc, 0x2080);
}

// ------------------------------------------------------------------ interrupts

#[test]
fn irq_stacks_everything() {
    let (mut c, mut bus) = setup(&[0x12, 0x12]);
    bus.mem[0x3000] = 0x3B; // RTI
    c.a = 0x11;
    c.b = 0x22;
    c.x = 0x3344;
    c.cc = 0;
    bus.irq = true;
    assert_eq!(c.check_interrupts(&mut bus), Pre::Interrupted);
    assert_eq!(c.pc, 0x3000);
    assert_eq!(c.s, 0x8000 - 12);
    assert_eq!(c.cc & (CC_E | CC_I | CC_F), CC_E | CC_I);
    assert_eq!(bus.mem[0x7FF4], CC_E); // stacked CC has E
    assert_eq!(c.cycles, 19);
    // masked now: no second entry
    assert_eq!(c.check_interrupts(&mut bus), Pre::Execute);
    assert_eq!(c.pc, 0x3000);
    bus.irq = false;
    c.a = 0;
    c.x = 0;
    c.step(&mut bus); // RTI
    assert_eq!((c.pc, c.a, c.x, c.s, c.cc), (0x1000, 0x11, 0x3344, 0x8000, CC_E));
    assert_eq!(c.cycles, 19 + 15);
}

#[test]
fn firq_stacks_pc_and_cc() {
    let (mut c, mut bus) = setup(&[0x12]);
    bus.mem[0x3100] = 0x3B; // RTI
    c.cc = CC_I; // IRQ masked, FIRQ open
    bus.firq = true;
    bus.irq = true;
    assert_eq!(c.check_interrupts(&mut bus), Pre::Interrupted);
    assert_eq!(c.pc, 0x3100);
    assert_eq!(c.s, 0x8000 - 3);
    assert_eq!(c.cc & (CC_E | CC_I | CC_F), CC_I | CC_F);
    assert_eq!(c.cycles, 10);
    bus.firq = false;
    bus.irq = false;
    c.step(&mut bus);
    assert_eq!((c.pc, c.s, c.cc), (0x1000, 0x8000, CC_I));
    assert_eq!(c.cycles, 10 + 6);
    // FIRQ has priority over IRQ
    let (mut c, mut bus) = setup(&[0x12]);
    bus.firq = true;
    bus.irq = true;
    c.check_interrupts(&mut bus);
    assert_eq!(c.pc, 0x3100);
}

#[test]
fn nmi_edge_and_arming() {
    let (mut c, mut bus) = setup(&[0x12, 0x12, 0x12]);
    c.nmi_armed = false;
    bus.nmi = true;
    assert_eq!(c.check_interrupts(&mut bus), Pre::Execute);
    assert_eq!(c.pc, 0x1000, "NMI before S is loaded is ignored");
    // LDS arms it; the line is still low, so it takes a new edge
    bus.nmi = false;
    c.check_interrupts(&mut bus);
    c.nmi_armed = true;
    bus.nmi = true;
    c.cc = CC_I | CC_F; // NMI is not maskable
    c.check_interrupts(&mut bus);
    assert_eq!(c.pc, 0x3200);
    assert_eq!(c.cc & (CC_E | CC_I | CC_F), CC_E | CC_I | CC_F);
    // held low: no retrigger
    c.pc = 0x1000;
    c.check_interrupts(&mut bus);
    assert_eq!(c.pc, 0x1000);
    // LDS #nn arms NMI
    let (mut c, mut bus) = setup(&[0x10, 0xCE, 0x80, 0x00]);
    c.nmi_armed = false;
    c.step(&mut bus);
    assert!(c.nmi_armed);
}

#[test]
fn software_interrupts() {
    let (mut c, mut bus) = setup(&[0x3F]);
    c.cc = 0;
    c.step(&mut bus);
    assert_eq!((c.pc, c.cc & (CC_E | CC_I | CC_F), c.s, c.cycles), (0x3300, CC_E | CC_I | CC_F, 0x8000 - 12, 19));
    assert_eq!(&bus.mem[0x7FFE..0x8000], &[0x10, 0x01]);
    let (mut c, mut bus) = setup(&[0x10, 0x3F]);
    c.cc = 0;
    c.step(&mut bus);
    assert_eq!((c.pc, c.cc & (CC_I | CC_F), c.cycles), (0x3400, 0, 20));
    assert_eq!(&bus.mem[0x7FFE..0x8000], &[0x10, 0x02]);
    let (mut c, mut bus) = setup(&[0x11, 0x3F]);
    c.cc = 0;
    c.step(&mut bus);
    assert_eq!((c.pc, c.cc & (CC_I | CC_F), c.cycles), (0x3500, 0, 20));
}

#[test]
fn cwai_waits_with_state_stacked() {
    // CWAI #$EF (clear I) ; NOP
    let (mut c, mut bus) = setup(&[0x3C, 0xEF, 0x12]);
    c.cc = CC_I | CC_F;
    c.step(&mut bus);
    assert!(c.cwai);
    assert_eq!(c.s, 0x8000 - 12);
    assert_eq!(c.cycles, 20);
    // nothing to do until IRQ
    bus.limit = 100;
    c.run(&mut bus);
    assert_eq!((c.pc, c.cycles), (0x1002, 100));
    bus.irq = true;
    bus.limit = 101;
    c.run(&mut bus);
    assert!(!c.cwai);
    assert_eq!(c.pc, 0x3000);
    assert_eq!(c.s, 0x8000 - 12, "no second stacking");
    assert_eq!(c.cc & (CC_E | CC_I | CC_F), CC_E | CC_I | CC_F);
    // FIRQ out of CWAI also returns through the entire frame
    let (mut c, mut bus) = setup(&[0x3C, 0xBF]);
    c.cc = CC_I | CC_F;
    c.step(&mut bus);
    bus.firq = true;
    assert_eq!(c.check_interrupts(&mut bus), Pre::Interrupted);
    assert_eq!((c.pc, c.s), (0x3100, 0x8000 - 12));
    assert_eq!(bus.mem[0x7FF4] & CC_E, CC_E);
}

#[test]
fn sync_resumes_on_masked_interrupt() {
    let (mut c, mut bus) = setup(&[0x13, 0x12, 0x12]);
    c.cc = CC_I | CC_F;
    c.step(&mut bus);
    assert!(c.sync);
    bus.limit = 50;
    c.run(&mut bus);
    assert_eq!(c.pc, 0x1001);
    // masked IRQ: SYNC ends and execution goes on
    bus.irq = true;
    bus.limit = 52;
    c.run(&mut bus);
    assert!(!c.sync);
    assert_eq!(c.pc, 0x1002);
    // unmasked: taken
    let (mut c, mut bus) = setup(&[0x13, 0x12]);
    c.step(&mut bus);
    bus.irq = true;
    c.check_interrupts(&mut bus);
    assert_eq!((c.pc, c.sync), (0x3000, false));
}

#[test]
fn halt_pin_stops_execution() {
    let (mut c, mut bus) = setup(&[0x4C, 0x4C, 0x4C, 0x4C]);
    bus.halt = true;
    bus.limit = 100;
    c.run(&mut bus);
    assert_eq!((c.a, c.cycles), (0, 100));
    bus.halt = false;
    bus.limit = 104;
    c.run(&mut bus);
    assert_eq!(c.a, 2);
    // interrupts wait for the halt to end
    let (mut c, mut bus) = setup(&[0x12]);
    bus.halt = true;
    bus.irq = true;
    assert_eq!(c.check_interrupts(&mut bus), Pre::Wait);
    assert_eq!(c.pc, 0x1000);
}

// ------------------------------------------------------------------ cycles

#[test]
fn cycle_counts() {
    let cases: &[(&[u8], u64)] = &[
        (&[0x12], 2),                   // NOP
        (&[0x86, 0], 2),                // LDA #
        (&[0x96, 0], 4),                // LDA <
        (&[0xB6, 0, 0], 5),             // LDA >
        (&[0xA6, 0x84], 4),             // LDA ,X
        (&[0xA6, 0x01], 5),             // LDA 1,X
        (&[0xA6, 0x80], 6),             // LDA ,X+
        (&[0xA6, 0x81], 7),             // LDA ,X++
        (&[0xA6, 0x88, 0], 5),          // LDA n8,X
        (&[0xA6, 0x89, 0, 0], 8),       // LDA n16,X
        (&[0xA6, 0x8B], 8),             // LDA D,X
        (&[0xA6, 0x8D, 0, 0], 9),       // LDA n16,PCR
        (&[0xA6, 0x94], 7),             // LDA [,X]
        (&[0xA6, 0x9F, 0, 0], 9),       // LDA [n16]
        (&[0xA6, 0x93], 10),            // LDA [,--X]
        (&[0xCC, 0, 0], 3),             // LDD #
        (&[0xDC, 0], 5),                // LDD <
        (&[0xFC, 0, 0], 6),             // LDD >
        (&[0x10, 0x8E, 0, 0], 4),       // LDY #
        (&[0x10, 0xBE, 0, 0], 7),       // LDY >
        (&[0x10, 0xAE, 0x84], 6),       // LDY ,X
        (&[0x10, 0x83, 0, 0], 5),       // CMPD #
        (&[0x11, 0xB3, 0, 0], 8),       // CMPU >
        (&[0x10, 0xDF, 0], 6),          // STS <
        (&[0x83, 0, 0], 4),             // SUBD #
        (&[0xF3, 0, 0], 7),             // ADDD >
        (&[0x8C, 0, 0], 4),             // CMPX #
        (&[0x0C, 0], 6),                // INC <
        (&[0x7C, 0, 0], 7),             // INC >
        (&[0x6C, 0x84], 6),             // INC ,X
        (&[0x0E, 0], 3),                // JMP <
        (&[0x7E, 0, 0], 4),             // JMP >
        (&[0x6E, 0x84], 3),             // JMP ,X
        (&[0x9D, 0], 7),                // JSR <
        (&[0xBD, 0, 0], 8),             // JSR >
        (&[0xAD, 0x84], 7),             // JSR ,X
        (&[0x8D, 0], 7),                // BSR
        (&[0x17, 0, 0], 9),             // LBSR
        (&[0x16, 0, 0], 5),             // LBRA
        (&[0x39], 5),                   // RTS
        (&[0x3A], 3),                   // ABX
        (&[0x3D], 11),                  // MUL
        (&[0x1F, 0x12], 6),             // TFR
        (&[0x1E, 0x12], 8),             // EXG
        (&[0x30, 0x84], 4),             // LEAX ,X
        (&[0x30, 0x01], 5),             // LEAX 1,X
        (&[0x34, 0x06], 7),             // PSHS A,B
        (&[0x35, 0x10], 7),             // PULS X
        (&[0x1A, 0], 3),                // ORCC
        (&[0x19], 2),                   // DAA
        (&[0x1D], 2),                   // SEX
        (&[0x10, 0x10, 0x8E, 0, 0], 5), // a doubled prefix costs a cycle
        (&[0x10, 0x12], 3),             // unknown page-2 opcode: runs as NOP
    ];
    for (p, n) in cases {
        assert_eq!(cycles_of(p), *n, "{:02X?}", p);
    }
}

#[test]
fn run_respects_limit_and_waits() {
    // NOP forever (BRA *)
    let (mut c, mut bus) = setup(&[0x20, 0xFE]);
    bus.limit = 30;
    c.run(&mut bus);
    assert_eq!(c.cycles, 30);
    bus.limit = 31;
    c.run(&mut bus);
    assert_eq!(c.cycles, 33);
}

// ------------------------------------------------------------------ programs

/// A real routine: 16x16 -> 32-bit unsigned multiply out of MULs, run until it
/// returns, checked against Rust for a spread of operands.
#[test]
fn multiply_routine() {
    // in: X, Y ; out: 2000-2003 (big-endian)
    #[rustfmt::skip]
    let routine: &[u8] = &[
        0x9F, 0x10,             // STX <$10      a
        0x10, 0x9F, 0x12,       // STY <$12      b
        0x4F, 0x5F,             // CLRA ; CLRB
        0xFD, 0x20, 0x00,       // STD $2000
        0xFD, 0x20, 0x02,       // STD $2002
        0x96, 0x11, 0xD6, 0x13, // LDA <a.lo ; LDB <b.lo
        0x3D,                   // MUL
        0xFD, 0x20, 0x02,       // STD $2002
        0x96, 0x10, 0xD6, 0x13, // LDA <a.hi ; LDB <b.lo
        0x3D,                   // MUL
        0xF3, 0x20, 0x01,       // ADDD $2001
        0xFD, 0x20, 0x01,       // STD $2001
        0x24, 0x03,             // BCC +3
        0x7C, 0x20, 0x00,       // INC $2000
        0x96, 0x11, 0xD6, 0x12, // LDA <a.lo ; LDB <b.hi
        0x3D,                   // MUL
        0xF3, 0x20, 0x01,       // ADDD $2001
        0xFD, 0x20, 0x01,       // STD $2001
        0x24, 0x03,             // BCC +3
        0x7C, 0x20, 0x00,       // INC $2000
        0x96, 0x10, 0xD6, 0x12, // LDA <a.hi ; LDB <b.hi
        0x3D,                   // MUL
        0xF3, 0x20, 0x00,       // ADDD $2000
        0xFD, 0x20, 0x00,       // STD $2000
        0x3F,                   // SWI (end)
    ];
    for &(a, b) in &[(0u16, 0u16), (1, 1), (0xFFFF, 0xFFFF), (0x1234, 0x5678), (0x00FF, 0xFF00), (40000, 3), (0x8001, 0x7FFF)] {
        let (mut c, mut bus) = setup(routine);
        c.x = a;
        c.y = b;
        bus.limit = 10_000;
        c.run_until_pc(&mut bus, 0x3300);
        let got = u32::from_be_bytes(bus.mem[0x2000..0x2004].try_into().unwrap());
        assert_eq!(got, a as u32 * b as u32, "{:04X} * {:04X}", a, b);
    }
}

impl M6809 {
    fn run_until_pc(&mut self, bus: &mut TestBus, pc: u16) {
        let mut n = 0;
        while self.pc != pc {
            self.step(bus);
            n += 1;
            assert!(n < 100_000, "runaway");
        }
    }
}

#[test]
fn state_round_trip() {
    let (mut c, _) = exec(&[0xCC, 0x12, 0x34, 0x8E, 0x56, 0x78], 2);
    c.cwai = true;
    let mut w = emu_core::StateIo::writer();
    c.state(&mut w);
    let bytes = w.into_bytes();
    let mut d = M6809::new();
    let mut r = emu_core::StateIo::reader(&bytes);
    d.state(&mut r);
    assert_eq!((d.d(), d.x, d.pc, d.cycles, d.cwai, d.s), (c.d(), c.x, c.pc, c.cycles, c.cwai, c.s));
}

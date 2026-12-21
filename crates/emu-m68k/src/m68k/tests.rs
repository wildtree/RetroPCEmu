use super::*;

/// 64KB of RAM at 0, a bus error from 0x800000 up, an interrupt level the test sets.
struct Ram {
    mem: Vec<u8>,
    berr: bool,
    ipl: u8,
    vector: Option<u8>,
    acks: Vec<u8>,
}

impl Ram {
    fn new(prog: &[u16]) -> Ram {
        let mut mem = vec![0u8; 0x10000];
        // SSP 8000h, PC 1000h
        mem[0..8].copy_from_slice(&[0, 0, 0x80, 0, 0, 0, 0x10, 0]);
        for (i, w) in prog.iter().enumerate() {
            mem[0x1000 + i * 2..0x1002 + i * 2].copy_from_slice(&w.to_be_bytes());
        }
        Ram { mem, berr: false, ipl: 0, vector: None, acks: vec![] }
    }
    fn w32(&mut self, a: usize, v: u32) {
        self.mem[a..a + 4].copy_from_slice(&v.to_be_bytes());
    }
    fn r16(&self, a: usize) -> u16 {
        u16::from_be_bytes([self.mem[a], self.mem[a + 1]])
    }
    fn r32(&self, a: usize) -> u32 {
        u32::from_be_bytes(self.mem[a..a + 4].try_into().unwrap())
    }
}

impl M68kBus for Ram {
    fn read8(&mut self, addr: u32) -> u8 {
        if addr >= 0x80_0000 {
            self.berr = true;
            return 0xFF;
        }
        self.mem[(addr & 0xFFFF) as usize]
    }
    fn write8(&mut self, addr: u32, v: u8) {
        if addr >= 0x80_0000 {
            self.berr = true;
            return;
        }
        self.mem[(addr & 0xFFFF) as usize] = v;
    }
    fn take_bus_error(&mut self) -> bool {
        std::mem::take(&mut self.berr)
    }
    fn ipl(&self) -> u8 {
        self.ipl
    }
    fn int_ack(&mut self, level: u8, _c: u64) -> Option<u8> {
        self.acks.push(level);
        self.vector
    }
    fn limit(&self) -> u64 {
        u64::MAX
    }
}

fn cpu(prog: &[u16]) -> (M68k, Ram) {
    let mut b = Ram::new(prog);
    let mut c = M68k::new();
    c.reset(&mut b);
    (c, b)
}

fn steps(c: &mut M68k, b: &mut Ram, n: usize) {
    for _ in 0..n {
        c.step(b);
    }
}

#[test]
fn reset_reads_ssp_and_pc() {
    let (c, _) = cpu(&[]);
    assert_eq!(c.a[7], 0x8000);
    assert_eq!(c.pc, 0x1000);
    assert_eq!(c.sr, 0x2700);
}

#[test]
fn moveq_add_sub_flags() {
    // MOVEQ #-1,D0; MOVEQ #1,D1; ADD.L D1,D0; SUB.B D1,D0
    let (mut c, mut b) = cpu(&[0x70FF, 0x7201, 0xD081, 0x9001]);
    steps(&mut c, &mut b, 3);
    assert_eq!(c.d[0], 0);
    assert_eq!(c.sr & 0x1F, SR_X | SR_Z | SR_C);
    steps(&mut c, &mut b, 1);
    assert_eq!(c.d[0], 0xFF);
    assert_eq!(c.sr & 0x1F, SR_X | SR_N | SR_C);
}

#[test]
fn overflow_on_signed_add() {
    // MOVE.W #7FFFh,D0; ADDQ.W #1,D0
    let (mut c, mut b) = cpu(&[0x303C, 0x7FFF, 0x5240]);
    steps(&mut c, &mut b, 2);
    assert_eq!(c.d[0] & 0xFFFF, 0x8000);
    assert_eq!(c.sr & 0x1F, SR_N | SR_V);
}

#[test]
fn addressing_modes() {
    // LEA 2000h,A0; MOVE.L #12345678h,(A0)+; MOVE.W -(A0),D1; MOVE.B 1(A0),D2;
    // MOVEQ #2,D3; MOVE.W -2(A0,D3.W),D4
    let (mut c, mut b) = cpu(&[0x41F8, 0x2000, 0x20FC, 0x1234, 0x5678, 0x3220, 0x1428, 0x0001, 0x7602, 0x3830, 0x30FE]);
    steps(&mut c, &mut b, 6);
    assert_eq!(b.r32(0x2000), 0x1234_5678);
    assert_eq!(c.a[0], 0x2002);
    assert_eq!(c.d[1] & 0xFFFF, 0x5678);
    assert_eq!(c.d[2] & 0xFF, 0x78);
    assert_eq!(c.d[4] & 0xFFFF, 0x1234 + 0x4444);
}

#[test]
fn subroutines_and_dbra() {
    // MOVEQ #4,D0; MOVEQ #0,D1; loop: ADDQ.L #1,D1 (via BSR); DBRA D0,loop; STOP
    //   1000 7004        MOVEQ #4,D0
    //   1002 7200        MOVEQ #0,D1
    //   1004 6100 0008   BSR 100E
    //   1008 51C8 FFFA   DBRA D0,1004
    //   100C 4E71        NOP
    //   100E 5281        ADDQ.L #1,D1
    //   1010 4E75        RTS
    let (mut c, mut b) = cpu(&[0x7004, 0x7200, 0x6100, 0x0008, 0x51C8, 0xFFFA, 0x4E71, 0x5281, 0x4E75]);
    while c.pc != 0x100C {
        c.step(&mut b);
    }
    assert_eq!(c.d[1], 5);
    assert_eq!(c.d[0] & 0xFFFF, 0xFFFF);
    assert_eq!(c.a[7], 0x8000);
}

#[test]
fn movem_round_trip() {
    // MOVEQ #1..#3 into D0-D2, LEA 7000h,A0... MOVEM.L D0-D2/A0,-(SP); clear; MOVEM.L (SP)+,D0-D2/A0
    let (mut c, mut b) = cpu(&[0x7001, 0x7202, 0x7403, 0x41F8, 0x7000, 0x48E7, 0xE080, 0x7000, 0x7200, 0x7400, 0x91C8, 0x4CDF, 0x0107]);
    steps(&mut c, &mut b, 6);
    assert_eq!(c.a[7], 0x8000 - 16);
    assert_eq!(b.r32(0x8000 - 16), 1);
    assert_eq!(b.r32(0x8000 - 4), 0x7000);
    steps(&mut c, &mut b, 4);
    assert_eq!((c.d[0], c.d[1], c.d[2], c.a[0], c.a[7]), (1, 2, 3, 0x7000, 0x8000));
}

#[test]
fn mul_div() {
    // MOVE.W #300,D0; MULU #200,D0; DIVU #7,D0; MOVEQ #-6,D1; DIVS #4,D1
    let (mut c, mut b) = cpu(&[0x303C, 300, 0xC0FC, 200, 0x80FC, 7, 0x72FA, 0x83FC, 4]);
    steps(&mut c, &mut b, 2);
    assert_eq!(c.d[0], 60000);
    steps(&mut c, &mut b, 1);
    assert_eq!(c.d[0], (60000 % 7) << 16 | (60000 / 7));
    steps(&mut c, &mut b, 2);
    assert_eq!(c.d[1], 0xFFFE_FFFF, "-6 / 4 = -1 remainder -2");
}

#[test]
fn shifts() {
    // MOVE.W #8001h,D0; ROL.W #1,D0; ASR.W #1,D0; LSR.W #4,D0; MOVEQ #40h,D1; ASL.B #1,D1
    let (mut c, mut b) = cpu(&[0x303C, 0x8001, 0xE358, 0xE240, 0xE848, 0x7240, 0xE301]);
    steps(&mut c, &mut b, 2);
    assert_eq!(c.d[0] & 0xFFFF, 0x0003);
    assert!(c.sr & SR_C != 0);
    steps(&mut c, &mut b, 1);
    assert_eq!(c.d[0] & 0xFFFF, 0x0001);
    steps(&mut c, &mut b, 3);
    assert_eq!(c.d[1] & 0xFF, 0x80);
    assert!(c.sr & SR_V != 0, "ASL changed the sign");
}

#[test]
fn bcd() {
    // MOVEQ #19h,D0; MOVEQ #28h,D1; ABCD D0,D1 (X clear) -> 47; SBCD D0,D1 -> 28
    let (mut c, mut b) = cpu(&[0x7019, 0x7228, 0x44FC, 0x0004, 0xC300, 0x8300]);
    steps(&mut c, &mut b, 4);
    assert_eq!(c.d[1] & 0xFF, 0x47);
    steps(&mut c, &mut b, 1);
    assert_eq!(c.d[1] & 0xFF, 0x28);
}

#[test]
fn trap_and_rte() {
    // TRAP #15 -> handler at 1100h: MOVEQ #7,D7; RTE
    let (mut c, mut b) = cpu(&[0x4E4F, 0x4E71]);
    b.w32((32 + 15) * 4, 0x1100);
    b.mem[0x1100..0x1104].copy_from_slice(&[0x7E, 0x07, 0x4E, 0x73]);
    steps(&mut c, &mut b, 1);
    assert_eq!(c.pc, 0x1100);
    assert_eq!(b.r32(0x8000 - 4), 0x1002, "the stacked PC is the next instruction");
    steps(&mut c, &mut b, 2);
    assert_eq!((c.pc, c.d[7], c.a[7]), (0x1002, 7, 0x8000));
}

#[test]
fn line_f_stacks_its_own_address() {
    let (mut c, mut b) = cpu(&[0xFF00]);
    b.w32(11 * 4, 0x1200);
    steps(&mut c, &mut b, 1);
    assert_eq!(c.pc, 0x1200);
    assert_eq!(b.r32(0x8000 - 4), 0x1000);
}

#[test]
fn user_mode_and_privilege() {
    // MOVE #0,SR (to user mode, USP is 0); MOVE #2700h,SR -> privilege violation
    let (mut c, mut b) = cpu(&[0x46FC, 0x0000, 0x46FC, 0x2700]);
    b.w32(8 * 4, 0x1300);
    steps(&mut c, &mut b, 1);
    assert!(!c.supervisor());
    assert_eq!(c.other_sp, 0x8000, "the SSP is kept");
    steps(&mut c, &mut b, 1);
    assert!(c.supervisor());
    assert_eq!(c.pc, 0x1300);
    assert_eq!(b.r32(0x8000 - 4), 0x1004, "the stacked PC is the offending instruction");
}

#[test]
fn bus_error_frame() {
    // TST.B 900000h -> bus error, handler at 1400h
    let (mut c, mut b) = cpu(&[0x4A39, 0x0090, 0x0000, 0x4E71]);
    b.w32(2 * 4, 0x1400);
    steps(&mut c, &mut b, 1);
    assert_eq!(c.pc, 0x1400);
    assert_eq!(c.a[7], 0x8000 - 14);
    assert_eq!(b.r32(0x8000 - 12), 0x90_0000, "the access address");
    assert_eq!(b.r16(0x8000 - 14) & 0x1F, 0x10 | 0x08 | 5, "a data read in supervisor mode");
}

#[test]
fn address_error_on_odd_word() {
    // MOVE.W 2001h,D0
    let (mut c, mut b) = cpu(&[0x3038, 0x2001]);
    b.w32(3 * 4, 0x1500);
    steps(&mut c, &mut b, 1);
    assert_eq!(c.pc, 0x1500);
    assert_eq!(b.r32(0x8000 - 12), 0x2001);
}

#[test]
fn interrupts_vectored_and_autovectored() {
    // MOVE #2000h,SR; STOP #2000h
    let (mut c, mut b) = cpu(&[0x46FC, 0x2000, 0x4E72, 0x2000]);
    b.w32(0x40 * 4, 0x1600);
    b.w32(26 * 4, 0x1700);
    steps(&mut c, &mut b, 2);
    assert!(c.stopped);
    b.ipl = 6;
    b.vector = Some(0x40);
    steps(&mut c, &mut b, 1);
    assert_eq!(c.pc, 0x1600);
    assert_eq!((c.sr >> 8) & 7, 6);
    // level 2 is masked while the mask is 6
    b.ipl = 2;
    b.vector = None;
    b.mem[0x1600..0x1602].copy_from_slice(&[0x4E, 0x71]);
    steps(&mut c, &mut b, 1);
    assert_eq!(c.pc, 0x1602);
    c.set_sr(0x2000);
    steps(&mut c, &mut b, 1);
    assert_eq!(c.pc, 0x1700, "autovector 26 for level 2");
    assert_eq!(b.acks, vec![6, 2]);
}

#[test]
fn nmi_is_edge_triggered() {
    let (mut c, mut b) = cpu(&[0x4E71, 0x4E71, 0x4E71, 0x4E71]);
    b.w32(31 * 4, 0x1800);
    b.mem[0x1800..0x1804].copy_from_slice(&[0x4E, 0x71, 0x4E, 0x71]);
    b.ipl = 7;
    steps(&mut c, &mut b, 1);
    assert_eq!(c.pc, 0x1800, "taken although the mask is 7");
    steps(&mut c, &mut b, 2);
    assert_eq!(c.pc, 0x1804, "not taken again while the level stays at 7");
}

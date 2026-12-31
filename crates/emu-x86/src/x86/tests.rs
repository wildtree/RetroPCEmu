use super::*;

struct TestBus {
    mem: Vec<u8>,
    io: Vec<(u16, u8)>,
    io_in: u8,
    intr: bool,
    vector: u8,
    acks: u32,
    limit: u64,
    /// the 8087's INT
    ndp: bool,
}

impl X86Bus for TestBus {
    fn read(&mut self, a: u32) -> u8 {
        self.mem[a as usize]
    }
    fn write(&mut self, a: u32, v: u8) {
        self.mem[a as usize] = v
    }
    fn io_read(&mut self, _p: u16, _c: u64) -> u8 {
        self.io_in
    }
    fn io_write(&mut self, p: u16, v: u8, _c: u64) {
        self.io.push((p, v))
    }
    fn int_ack(&mut self, _c: u64) -> u8 {
        self.acks += 1;
        self.intr = false;
        self.vector
    }
    fn intr_line(&self) -> bool {
        self.intr
    }
    fn nmi_line(&self) -> bool {
        false
    }
    fn limit(&self) -> u64 {
        self.limit
    }
    fn fpu_int(&mut self, on: bool) {
        self.ndp = on;
    }
}

/// `prog` at 0100:0000 (CS = 100h), DS = ES = 200h, SS = 300h, SP = 1000h.
fn setup(prog: &[u8]) -> (X86, TestBus) {
    let mut bus = TestBus { mem: vec![0; 0x10_0000], io: vec![], io_in: 0, intr: false, vector: 0, acks: 0, limit: u64::MAX, ndp: false };
    bus.mem[0x1000..0x1000 + prog.len()].copy_from_slice(prog);
    let mut c = X86::new(Model::V30);
    c.s = [0x200, 0x100, 0x300, 0x200];
    c.ip = 0;
    c.r[SP] = 0x1000;
    (c, bus)
}

fn steps(c: &mut X86, b: &mut TestBus, n: usize) {
    for _ in 0..n {
        c.step(b);
    }
}

/// Run until IP reaches `ip` (at most 10000 steps).
fn run_to(c: &mut X86, b: &mut TestBus, ip: u16) {
    for _ in 0..10000 {
        if c.ip == ip && c.s[CS] == 0x100 {
            return;
        }
        c.step(b);
    }
    panic!("did not reach {:04X}: IP={:04X}", ip, c.ip);
}

#[test]
fn reset_vector() {
    let c = X86::new(Model::V30);
    assert_eq!(c.pc(), 0xFFFF0);
    assert_eq!(c.flags_word() & 0x0FFF, 0x0002);
}

#[test]
fn mov_add_and_flags() {
    // MOV AX,7FFFh; ADD AX,1; MOV BL,0FFh; ADD BL,1
    let (mut c, mut b) = setup(&[0xB8, 0xFF, 0x7F, 0x05, 0x01, 0x00, 0xB3, 0xFF, 0x80, 0xC3, 0x01]);
    steps(&mut c, &mut b, 2);
    assert_eq!(c.r[AX], 0x8000);
    assert!(c.flags & OF != 0 && c.flags & SF != 0 && c.flags & CF == 0 && c.flags & AF != 0);
    steps(&mut c, &mut b, 2);
    assert_eq!(c.get8(3), 0);
    assert!(c.flags & CF != 0 && c.flags & ZF != 0 && c.flags & OF == 0 && c.flags & PF != 0);
}

#[test]
fn adc_sbb_and_compare() {
    // STC; MOV AL,10h; ADC AL,20h (31h); STC; SBB AL,1 (2Fh); CMP AL,30h
    let (mut c, mut b) = setup(&[0xF9, 0xB0, 0x10, 0x14, 0x20, 0xF9, 0x1C, 0x01, 0x3C, 0x30]);
    steps(&mut c, &mut b, 3);
    assert_eq!(c.get8(0), 0x31);
    steps(&mut c, &mut b, 2);
    assert_eq!(c.get8(0), 0x2F);
    steps(&mut c, &mut b, 1);
    assert!(c.flags & CF != 0 && c.flags & SF != 0, "2Fh < 30h");
    assert_eq!(c.get8(0), 0x2F, "CMP does not store");
}

#[test]
fn memory_operands_and_segments() {
    // MOV WORD PTR [BX+SI+2],1234h; MOV AX,ES:[0006]; INC BYTE PTR [0006]
    let (mut c, mut b) = setup(&[0xC7, 0x40, 0x02, 0x34, 0x12, 0x26, 0xA1, 0x06, 0x00, 0xFE, 0x06, 0x06, 0x00]);
    c.r[BX] = 1;
    c.r[SI] = 3;
    c.s[ES] = 0x200;
    steps(&mut c, &mut b, 1);
    assert_eq!(&b.mem[0x2006..0x2008], &[0x34, 0x12]);
    steps(&mut c, &mut b, 1);
    assert_eq!(c.r[AX], 0x1234);
    steps(&mut c, &mut b, 1);
    assert_eq!(b.mem[0x2006], 0x35);
}

#[test]
fn bp_addressing_uses_ss() {
    // MOV AL,[BP+2]
    let (mut c, mut b) = setup(&[0x8A, 0x46, 0x02]);
    c.r[BP] = 0x10;
    b.mem[0x3012] = 0x5A;
    steps(&mut c, &mut b, 1);
    assert_eq!(c.get8(0), 0x5A);
}

#[test]
fn call_ret_push_pop() {
    // 0: CALL 0008; 3: MOV CX,AX; 5: JMP $; 8: PUSH BX; 9: POP AX; A: RET
    let (mut c, mut b) = setup(&[0xE8, 0x05, 0x00, 0x8B, 0xC8, 0xEB, 0xFE, 0x90, 0x53, 0x58, 0xC3]);
    c.r[BX] = 0xBEEF;
    run_to(&mut c, &mut b, 5);
    assert_eq!(c.r[CX], 0xBEEF);
    assert_eq!(c.r[SP], 0x1000);
}

#[test]
fn far_call_and_iret_frame() {
    // CALL FAR 0120:0000 ; there: INT 21h ; RETF.  INT 21h -> 0130:0000: IRET
    let (mut c, mut b) = setup(&[0x9A, 0x00, 0x00, 0x20, 0x01, 0xF4]);
    b.mem[0x1200..0x1203].copy_from_slice(&[0xCD, 0x21, 0xCB]);
    b.mem[0x1300] = 0xCF;
    b.mem[0x84..0x88].copy_from_slice(&[0x00, 0x00, 0x30, 0x01]);
    steps(&mut c, &mut b, 1);
    assert_eq!((c.s[CS], c.ip), (0x120, 0));
    steps(&mut c, &mut b, 1);
    assert_eq!((c.s[CS], c.ip), (0x130, 0));
    // the flags were pushed with bits 12-15 set
    assert_eq!(u16::from_le_bytes([b.mem[0x3FFA], b.mem[0x3FFB]]) & 0xF000, 0xF000);
    steps(&mut c, &mut b, 2);
    assert_eq!((c.s[CS], c.ip), (0x100, 5));
}

#[test]
fn rep_movsb_is_interruptible() {
    // REP MOVSB (10 bytes from DS:0 to ES:100h), then HLT
    let (mut c, mut b) = setup(&[0xF3, 0xA4, 0xF4]);
    for i in 0..10 {
        b.mem[0x2000 + i] = i as u8 + 1;
    }
    c.r[CX] = 10;
    c.r[DI] = 0x100;
    steps(&mut c, &mut b, 3);
    assert_eq!(c.r[CX], 7);
    assert_eq!(c.ip, 0, "back at the prefix");
    // an interrupt between elements returns to the prefix
    b.mem[0x20..0x24].copy_from_slice(&[0x00, 0x00, 0x30, 0x01]);
    b.mem[0x1300] = 0xCF;
    b.intr = true;
    b.vector = 8;
    c.flags |= IF;
    steps(&mut c, &mut b, 2);
    assert_eq!(b.acks, 1);
    assert_eq!((c.s[CS], c.ip), (0x100, 0));
    run_to(&mut c, &mut b, 2);
    assert_eq!(&b.mem[0x2100..0x210A], &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
    assert_eq!(c.r[CX], 0);
}

#[test]
fn repe_cmpsb_stops_at_difference() {
    let (mut c, mut b) = setup(&[0xF3, 0xA6, 0xF4]);
    b.mem[0x2000..0x2005].copy_from_slice(b"ABCDE");
    b.mem[0x2100..0x2105].copy_from_slice(b"ABXDE");
    c.r[CX] = 5;
    c.r[DI] = 0x100;
    run_to(&mut c, &mut b, 2);
    assert_eq!(c.r[CX], 2);
    assert_eq!(c.r[SI], 3);
    assert!(c.flags & ZF == 0);
}

#[test]
fn rep_with_cx_zero_does_nothing() {
    let (mut c, mut b) = setup(&[0xF3, 0xAA, 0xF4]);
    c.r[CX] = 0;
    steps(&mut c, &mut b, 1);
    assert_eq!(c.ip, 2);
    assert_eq!(b.mem[0x2000], 0);
}

#[test]
fn mul_div_and_divide_error() {
    // MOV AX,1234h; MOV BX,100h; MUL BX; DIV BX; DIV CL (CL=0 -> INT 0)
    let (mut c, mut b) = setup(&[0xB8, 0x34, 0x12, 0xBB, 0x00, 0x01, 0xF7, 0xE3, 0xF7, 0xF3, 0xF6, 0xF1]);
    b.mem[0..4].copy_from_slice(&[0x00, 0x00, 0x30, 0x01]);
    steps(&mut c, &mut b, 3);
    assert_eq!((c.r[DX], c.r[AX]), (0x0012, 0x3400));
    assert!(c.flags & CF != 0);
    steps(&mut c, &mut b, 1);
    assert_eq!((c.r[AX], c.r[DX]), (0x1234, 0));
    c.r[CX] = 0;
    steps(&mut c, &mut b, 1);
    assert_eq!((c.s[CS], c.ip), (0x130, 0));
}

#[test]
fn idiv_signed() {
    // MOV AX,-7; MOV BL,2; IDIV BL -> AL=-3, AH=-1
    let (mut c, mut b) = setup(&[0xB8, 0xF9, 0xFF, 0xB3, 0x02, 0xF6, 0xFB]);
    steps(&mut c, &mut b, 3);
    assert_eq!(c.get8(0) as i8, -3);
    assert_eq!(c.get8(4) as i8, -1);
}

#[test]
fn bcd_adjust() {
    // MOV AL,38h; ADD AL,45h; DAA -> 83h ; MOV AX,0009h; ADD AL,8; AAA -> 0107h
    let (mut c, mut b) = setup(&[0xB0, 0x38, 0x04, 0x45, 0x27, 0xB8, 0x09, 0x00, 0x04, 0x08, 0x37]);
    steps(&mut c, &mut b, 3);
    assert_eq!(c.get8(0), 0x83);
    steps(&mut c, &mut b, 3);
    assert_eq!(c.r[AX], 0x0107);
}

#[test]
fn v30_aam_ignores_operand() {
    // MOV AL,47; AAM 16 (the V30 still divides by 10)
    let (mut c, mut b) = setup(&[0xB0, 47, 0xD4, 0x10]);
    steps(&mut c, &mut b, 2);
    assert_eq!(c.r[AX], 0x0407);
    let (mut c, mut b) = setup(&[0xB0, 47, 0xD4, 0x10]);
    c.model = Model::I8086;
    steps(&mut c, &mut b, 2);
    assert_eq!(c.r[AX], 0x020F);
}

#[test]
fn shifts_and_rotates() {
    // MOV AX,8001h; ROL AX,1 -> 0003h CF=1; SHR AX,1 -> 1 CF=1; MOV CL,4; SHL AX,CL -> 10h;
    // SAR with 83h: MOV BL,80h; SAR BL,1 -> C0h; RCR BL,1 (CF=0) -> 60h
    let (mut c, mut b) = setup(&[0xB8, 0x01, 0x80, 0xD1, 0xC0, 0xD1, 0xE8, 0xB1, 0x04, 0xD3, 0xE0, 0xB3, 0x80, 0xD0, 0xFB, 0xD0, 0xDB]);
    steps(&mut c, &mut b, 2);
    assert_eq!(c.r[AX], 0x0003);
    assert!(c.flags & CF != 0);
    steps(&mut c, &mut b, 1);
    assert_eq!(c.r[AX], 0x0001);
    assert!(c.flags & CF != 0);
    steps(&mut c, &mut b, 2);
    assert_eq!(c.r[AX], 0x0010);
    steps(&mut c, &mut b, 2);
    assert_eq!(c.get8(3), 0xC0);
    assert!(c.flags & CF == 0);
    steps(&mut c, &mut b, 1);
    assert_eq!(c.get8(3), 0x60);
}

#[test]
fn shift_count_not_masked() {
    // MOV AX,1; MOV CL,33; SHL AX,CL -> 0 (an 80186 would shift by 1)
    let (mut c, mut b) = setup(&[0xB8, 0x01, 0x00, 0xB1, 33, 0xD3, 0xE0]);
    steps(&mut c, &mut b, 3);
    assert_eq!(c.r[AX], 0);
}

#[test]
fn loop_and_jcxz() {
    // MOV CX,5; XOR AX,AX; L: ADD AX,CX; LOOP L; JCXZ +1; HLT; NOP
    let (mut c, mut b) = setup(&[0xB9, 0x05, 0x00, 0x31, 0xC0, 0x01, 0xC8, 0xE2, 0xFC, 0xE3, 0x01, 0xF4, 0x90, 0xF4]);
    run_to(&mut c, &mut b, 12);
    assert_eq!(c.r[AX], 15);
}

#[test]
fn hardware_interrupt_and_halt() {
    // STI; HLT; MOV AL,1 ; handler at 0130:0000: MOV BL,7; IRET
    let (mut c, mut b) = setup(&[0xFB, 0xF4, 0xB0, 0x01]);
    b.mem[0x1300..0x1303].copy_from_slice(&[0xB3, 0x07, 0xCF]);
    b.mem[0x28..0x2C].copy_from_slice(&[0x00, 0x00, 0x30, 0x01]);
    steps(&mut c, &mut b, 2);
    assert!(c.halted);
    b.limit = c.cycles + 100;
    c.step(&mut b);
    assert!(c.halted, "still halted with no request");
    b.intr = true;
    b.vector = 0x0A;
    steps(&mut c, &mut b, 3);
    assert_eq!(c.get8(3), 7);
    assert_eq!(c.ip, 2, "returns after the HLT");
    assert!(c.flags & IF != 0);
}

#[test]
fn sti_holds_off_one_instruction() {
    // STI; NOP; NOP with INTR already up
    let (mut c, mut b) = setup(&[0xFB, 0x90, 0x90]);
    b.mem[0x20..0x24].copy_from_slice(&[0x00, 0x00, 0x30, 0x01]);
    b.intr = true;
    b.vector = 8;
    steps(&mut c, &mut b, 2);
    assert_eq!(b.acks, 0);
    assert_eq!(c.ip, 2);
    steps(&mut c, &mut b, 1);
    assert_eq!(b.acks, 1);
}

#[test]
fn in_out() {
    // MOV AL,5Ah; OUT 64h,AL; MOV DX,188h; IN AL,DX
    let (mut c, mut b) = setup(&[0xB0, 0x5A, 0xE6, 0x64, 0xBA, 0x88, 0x01, 0xEC]);
    b.io_in = 0x33;
    steps(&mut c, &mut b, 4);
    assert_eq!(b.io, vec![(0x64, 0x5A)]);
    assert_eq!(c.get8(0), 0x33);
}

#[test]
fn v30_186_instructions() {
    // PUSHA; MOV AX,0; POPA; PUSH 1234h; POP CX; IMUL DX,CX,3; ENTER 4,0; LEAVE
    let (mut c, mut b) = setup(&[0x60, 0xB8, 0x00, 0x00, 0x61, 0x68, 0x34, 0x12, 0x59, 0x6B, 0xD1, 0x03, 0xC8, 0x04, 0x00, 0x00, 0xC9]);
    c.r[AX] = 0x1111;
    c.r[BP] = 0x2222;
    steps(&mut c, &mut b, 3);
    assert_eq!(c.r[AX], 0x1111);
    assert_eq!(c.r[SP], 0x1000);
    steps(&mut c, &mut b, 3);
    assert_eq!(c.r[CX], 0x1234);
    assert_eq!(c.r[DX], 0x369C);
    steps(&mut c, &mut b, 1);
    assert_eq!(c.r[BP], 0x0FFE);
    assert_eq!(c.r[SP], 0x0FFA);
    steps(&mut c, &mut b, 1);
    assert_eq!((c.r[SP], c.r[BP]), (0x1000, 0x2222));
}

#[test]
fn v30_bit_and_nibble_instructions() {
    // SET1 BYTE PTR [0],3; TEST1 BYTE PTR [0],3; CLR1 AL,CL (CL=0); MOV AL,0Ah; ROL4 [1]
    let (mut c, mut b) = setup(&[0x0F, 0x1C, 0x06, 0x00, 0x00, 0x03, 0x0F, 0x18, 0x06, 0x00, 0x00, 0x03, 0xB0, 0x0A, 0x0F, 0x28, 0x06, 0x01, 0x00]);
    b.mem[0x2001] = 0x5C;
    steps(&mut c, &mut b, 1);
    assert_eq!(b.mem[0x2000], 0x08);
    steps(&mut c, &mut b, 1);
    assert!(c.flags & ZF == 0);
    steps(&mut c, &mut b, 2);
    assert_eq!(b.mem[0x2001], 0xCA);
    assert_eq!(c.get8(0), 0x05);
}

#[test]
fn v30_add4s() {
    // 4 digits: 1234 + 0987 = 2221 (little-endian packed BCD)
    let (mut c, mut b) = setup(&[0x0F, 0x20]);
    b.mem[0x2000..0x2002].copy_from_slice(&[0x87, 0x09]);
    b.mem[0x2100..0x2102].copy_from_slice(&[0x34, 0x12]);
    c.r[DI] = 0x100;
    c.set8(1, 4);
    steps(&mut c, &mut b, 1);
    assert_eq!(&b.mem[0x2100..0x2102], &[0x21, 0x22]);
    assert!(c.flags & CF == 0);
}

#[test]
fn i8086_mirrors() {
    // 8086: 70h-7Fh mirrored at 60h-6Fh (66h = JNZ +2 here... 66h mirrors 76h = JBE)
    let (mut c, mut b) = setup(&[0x64, 0x02, 0x90, 0x90, 0xF4]);
    c.model = Model::I8086;
    c.flags |= ZF;
    steps(&mut c, &mut b, 1);
    assert_eq!(c.ip, 4, "64h = JZ on the 8086");
}

#[test]
fn disassembles() {
    let code = [0x26u8, 0x8B, 0x47, 0x02, 0xE8, 0x10, 0x00, 0xF3, 0xA5, 0xEA, 0x00, 0x00, 0x00, 0xFD];
    let mut rd = |a: u32| code.get((a - 0x1000) as usize).copied().unwrap_or(0);
    let i = crate::dis::disasm(0x1000, &mut rd);
    assert_eq!(i.text, "MOV AX,WORD PTR ES:[BX+02h]");
    assert_eq!(i.len, 4);
    let i = crate::dis::disasm(0x1004, &mut rd);
    assert_eq!(i.text, "CALL 01017h");
    let i = crate::dis::disasm(0x1007, &mut rd);
    assert_eq!(i.text, "REP MOVSW");
    let i = crate::dis::disasm(0x1009, &mut rd);
    assert_eq!(i.text, "JMP FD00:0000");
    assert_eq!(i.target, Some(0xFD000));
}

// ------------------------------------------------------------------ the 8087

/// As [`setup`], with an 8087.
fn setup87(prog: &[u8]) -> (X86, TestBus) {
    let (mut c, b) = setup(prog);
    c.ndp = Some(Box::default());
    (c, b)
}
fn word(b: &TestBus, at: usize) -> u16 {
    u16::from_le_bytes([b.mem[at], b.mem[at + 1]])
}
/// The operands: 0200:0000.
const D: usize = 0x2000;

#[test]
fn ndp_is_told_from_none_and_from_later_ones() {
    // FNINIT / FNSTCW [0] / FNSTSW [2]
    let prog = [0xDB, 0xE3, 0xD9, 0x3E, 0, 0, 0xDD, 0x3E, 2, 0];
    let (mut c, mut b) = setup(&prog);
    b.mem[D..D + 4].fill(0x5A);
    run_to(&mut c, &mut b, 10);
    assert_eq!((word(&b, D), word(&b, D + 2)), (0x5A5A, 0x5A5A));
    let (mut c, mut b) = setup87(&prog);
    b.mem[D..D + 4].fill(0x5A);
    run_to(&mut c, &mut b, 10);
    assert_eq!((word(&b, D), word(&b, D + 2) & 0xFF & !0x80), (0x03FF, 0));
    // FNENI / FNSTCW / FNDISI / FNSTCW: the interrupt enable mask is there
    let (mut c, mut b) = setup87(&[0xDB, 0xE0, 0xD9, 0x3E, 0, 0, 0xDB, 0xE1, 0xD9, 0x3E, 2, 0]);
    run_to(&mut c, &mut b, 12);
    assert_eq!((word(&b, D), word(&b, D + 2)), (0x037F, 0x03FF));
    // 1/0 and -1/0 are the same infinity: FLD1 FLDZ FDIV / FLD ST / FCHS / FCOMPP / FSTSW
    let prog = [0xD9, 0xE8, 0xD9, 0xEE, 0xDE, 0xF9, 0xD9, 0xC0, 0xD9, 0xE0, 0xDE, 0xD9, 0x9B, 0xDD, 0x3E, 0, 0];
    let (mut c, mut b) = setup87(&prog);
    run_to(&mut c, &mut b, 17);
    assert_eq!(word(&b, D) & 0x4500, 0x4000);
    // what only the 387 has does nothing: FSIN, FNSTSW AX
    let (mut c, mut b) = setup87(&[0xD9, 0xE8, 0xD9, 0xFE, 0xDF, 0xE0]);
    run_to(&mut c, &mut b, 6);
    assert_eq!((c.ndp.as_ref().unwrap().fpu.st(0), c.r[AX]), (crate::fpu::float::F80::ONE, 0));
}

#[test]
fn ndp_calculates_beside_the_cpu() {
    // FLD QWORD [0] / WAIT / FMUL QWORD [8] / WAIT / FSTP QWORD [10h] / WAIT
    let (mut c, mut b) = setup87(&[0xDD, 0x06, 0, 0, 0x9B, 0xDC, 0x0E, 8, 0, 0x9B, 0xDD, 0x1E, 0x10, 0, 0x9B]);
    b.mem[D..D + 8].copy_from_slice(&1.1f64.to_le_bytes());
    b.mem[D + 8..D + 16].copy_from_slice(&(-2.3f64).to_le_bytes());
    run_to(&mut c, &mut b, 15);
    assert_eq!(b.mem[D + 16..D + 24], (1.1 * -2.3f64).to_le_bytes());
    // 46 + 161 + 100 clocks, and little more
    assert!((300..340).contains(&c.cycles), "{}", c.cycles);
    // FSQRT, and the CPU goes on: the WAIT after it takes what is left of its 183 clocks
    let (mut c, mut b) = setup87(&[0xD9, 0xE8, 0x9B, 0xD9, 0xFA, 0x90, 0x90, 0x9B]);
    run_to(&mut c, &mut b, 5);
    let t = c.cycles;
    run_to(&mut c, &mut b, 7);
    assert!(c.cycles - t < 10);
    run_to(&mut c, &mut b, 8);
    assert!((180..200).contains(&(c.cycles - t)), "{}", c.cycles - t);
}

#[test]
fn ndp_wait_can_be_interrupted() {
    // STI / FLDPI / FYL2X (950 clocks) / WAIT
    let (mut c, mut b) = setup87(&[0xFB, 0xD9, 0xEB, 0xD9, 0xEB, 0xD9, 0xF1, 0x9B]);
    run_to(&mut c, &mut b, 7);
    b.limit = c.cycles + 100;
    c.run(&mut b);
    assert_eq!(c.ip, 7);
    b.intr = true;
    b.vector = 8;
    b.limit = u64::MAX;
    b.mem[0x20..0x24].copy_from_slice(&[0x80, 0, 0, 1]);
    c.step(&mut b);
    // it returns to the WAIT
    assert_eq!((c.ip, word(&b, 0x3000 + 0xFFA)), (0x80, 7));
}

#[test]
fn ndp_exceptions() {
    // FNINIT / FLDCW [0] / FLD1 / FLDZ / ES: FDIVP / WAIT
    let prog = [0xDB, 0xE3, 0xD9, 0x2E, 0, 0, 0xD9, 0xE8, 0xD9, 0xEE, 0x26, 0xDE, 0xF9, 0x9B];
    let (mut c, mut b) = setup87(&prog);
    // zero divide not masked, interrupts let through
    b.mem[D..D + 2].copy_from_slice(&0x037Bu16.to_le_bytes());
    run_to(&mut c, &mut b, 13);
    assert!(b.ndp);
    // BUSY stays: WAIT does not end
    steps(&mut c, &mut b, 100);
    assert_eq!(c.ip, 13);
    // the handler: FNSTENV [10h] / FNCLEX / WAIT
    b.mem[0x1080..0x1087].copy_from_slice(&[0xD9, 0x36, 0x10, 0, 0xDB, 0xE2, 0x9B]);
    c.ip = 0x80;
    run_to(&mut c, &mut b, 0x87);
    assert!(!b.ndp);
    // the image: two numbers in the registers still, the address of the escape (behind
    // its prefix) and its code
    assert_eq!((word(&b, D + 0x10), word(&b, D + 0x12) & 0x3884), (0x037B, 6 << 11 | 0x84));
    assert_eq!((word(&b, D + 0x16), word(&b, D + 0x18)), (0x100B, 0x06F9));
    // with the interrupt enable mask set there is no interrupt
    let (mut c, mut b) = setup87(&prog);
    b.mem[D..D + 2].copy_from_slice(&0x03FBu16.to_le_bytes());
    run_to(&mut c, &mut b, 13);
    assert!(!b.ndp && c.ndp.as_ref().unwrap().fpu.pending());
}

#[test]
fn ndp_saves_and_restores() {
    // FLDPI / FLD QWORD [0] / FNSAVE [100h] / WAIT / FRSTOR [100h] / WAIT / FSTP QWORD [8]
    let prog = [0xD9, 0xEB, 0xDD, 0x06, 0, 0, 0xDD, 0x36, 0, 1, 0x9B, 0xDD, 0x26, 0, 1, 0x9B, 0xDD, 0x1E, 8, 0];
    let (mut c, mut b) = setup87(&prog);
    // (addresses of 20 bits)
    c.s[DS] = 0x8000;
    let d = 0x80000;
    b.mem[d..d + 8].copy_from_slice(&1.5f64.to_le_bytes());
    run_to(&mut c, &mut b, 11);
    let f = &c.ndp.as_ref().unwrap().fpu;
    assert!(f.is_empty(0) && f.cw == 0x3FF);
    assert_eq!((word(&b, d + 0x100), word(&b, d + 0x102), word(&b, d + 0x104)), (0x3FF, 6 << 11, 0x0FFF));
    assert_eq!([0x106, 0x108, 0x10A, 0x10C].map(|o| word(&b, d + o)), [0x1002, 0x0506, 0, 0x8000]);
    run_to(&mut c, &mut b, 20);
    assert_eq!(b.mem[d + 8..d + 16], 1.5f64.to_le_bytes());
    assert_eq!(c.ndp.as_ref().unwrap().fpu.st(0).to_f64_lossy(), std::f64::consts::PI);
}

#[test]
fn ndp_any_nan_is_invalid() {
    // FLD QWORD [0] / FADD QWORD [0] / FNSTSW [8]
    let prog = [0xDD, 0x06, 0, 0, 0xDD, 0x3E, 8, 0, 0xDC, 0x06, 0, 0, 0xDD, 0x3E, 10, 0];
    let (mut c, mut b) = setup87(&prog);
    b.mem[D..D + 8].copy_from_slice(&f64::NAN.to_le_bytes());
    run_to(&mut c, &mut b, 16);
    // (not when it is loaded; and no stack fault bit)
    assert_eq!((word(&b, D + 8) & 0x7F, word(&b, D + 10) & 0x7F), (0, 1));
    // an empty stack: FNINIT / FADD
    let (mut c, mut b) = setup87(&[0xDB, 0xE3, 0xD8, 0xC1, 0xDD, 0x3E, 8, 0]);
    run_to(&mut c, &mut b, 8);
    assert_eq!(word(&b, D + 8) & 0x7F, 1);
}

#[test]
fn ndp_disassembles() {
    let rd = |bytes: Vec<u8>| crate::dis::disasm(0, &mut |a| *bytes.get(a as usize).unwrap_or(&0));
    for (code, text) in [
        (vec![0x26, 0xDD, 0x06, 0x34, 0x12], "FLD QWORD PTR ES:[1234h]"),
        (vec![0xDE, 0xC1], "FADDP ST(1),ST"),
        (vec![0xDB, 0xE3], "FNINIT"),
    ] {
        let i = rd(code.clone());
        assert_eq!((i.text.as_str(), i.bytes.len()), (text, code.len()));
    }
}

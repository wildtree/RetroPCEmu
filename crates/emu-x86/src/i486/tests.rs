//! The integer instructions were compared with a real x86 CPU, more than five million
//! random ones with 16 and 32 bit operands and addresses; what is here is what that
//! cannot reach (modes, protection, paging, tasks) and one check of each group.

use super::*;
use crate::dis486;

struct TestBus {
    mem: Vec<u8>,
    io: Vec<(u16, u8)>,
    intr: Option<u8>,
    nmi: bool,
    a20: bool,
    reset: bool,
    limit: u64,
    /// instructions fetched with `code`
    ahead: u64,
    touched: bool,
}

impl Bus486 for TestBus {
    fn read(&mut self, a: u32, n: u32) -> u32 {
        // the last 64KB of the 4GB are those of the first megabyte
        let a = if a >= 0xFFFF_0000 { a & 0xF_FFFF } else { a } as usize;
        (0..n as usize).map(|i| (*self.mem.get(a + i).unwrap_or(&0xFF) as u32) << (8 * i)).sum()
    }
    fn code(&mut self, a: u32) -> Option<u64> {
        self.ahead += 1;
        let v = self.mem.get(a as usize..a as usize + 8)?;
        Some(u64::from_le_bytes(v.try_into().unwrap()))
    }
    fn touched(&mut self) -> bool {
        std::mem::take(&mut self.touched)
    }
    fn write(&mut self, a: u32, v: u32, n: u32) {
        self.touched = true;
        for i in 0..n {
            if let Some(m) = self.mem.get_mut((a + i) as usize) {
                *m = (v >> (8 * i)) as u8;
            }
        }
    }
    fn io_read(&mut self, p: u16, _c: u64) -> u8 {
        self.touched = true;
        p as u8
    }
    fn io_write(&mut self, p: u16, v: u8, _c: u64) {
        self.touched = true;
        self.io.push((p, v));
    }
    fn int_ack(&mut self, _c: u64) -> u8 {
        self.intr.take().unwrap()
    }
    fn intr_line(&self) -> bool {
        self.intr.is_some()
    }
    fn nmi_line(&self) -> bool {
        self.nmi
    }
    fn a20_line(&self) -> bool {
        self.a20
    }
    fn take_reset(&mut self) -> bool {
        std::mem::take(&mut self.reset)
    }
    fn limit(&self) -> u64 {
        self.limit
    }
}

struct M {
    c: I486,
    b: TestBus,
}

const GDT: u32 = 0x1000;
const IDT: u32 = 0x2000;
const TSS: u32 = 0x3000;
const TSS2: u32 = 0x3100;
const TSS16: u32 = 0x3200;
/// Where the handler of vector v is.
const HAND: u32 = 0x4000;
/// Where the tests' code goes.
const CODE: u32 = 0x8000;

// selectors
const C0: u16 = 0x08;
const D0: u16 = 0x10;
const C0_16: u16 = 0x18;
const D3: u16 = 0x23;
const C3: u16 = 0x2B;
const TASK: u16 = 0x30;
const TASK2: u16 = 0x38;
const TASK16: u16 = 0x40;
const GATE: u16 = 0x48;
const DOWN: u16 = 0x50;
const ABSENT: u16 = 0x58;
const LDT: u16 = 0x60;
const TASKGATE: u16 = 0x68;
const D16: u16 = 0x70;

impl M {
    fn new() -> M {
        let mut m = M { c: I486::new(), b: TestBus { mem: vec![0; 0x40_0000], io: vec![], intr: None, nmi: false, a20: true, reset: false, limit: 1 << 40, ahead: 0, touched: false } };
        // every segment at 0, so that the tests can use addresses as they are
        m.c.seg = [Seg::real(0); 6];
        m.c.r[ESP] = 0x7000;
        m.c.eip = CODE;
        m
    }
    fn put(&mut self, at: u32, bytes: &[u8]) {
        self.b.mem[at as usize..at as usize + bytes.len()].copy_from_slice(bytes);
    }
    fn p32(&mut self, at: u32, v: u32) {
        self.put(at, &v.to_le_bytes());
    }
    fn g32(&mut self, at: u32) -> u32 {
        self.b.read(at, 4)
    }
    fn g16(&mut self, at: u32) -> u16 {
        self.b.read(at, 2) as u16
    }
    fn desc(&mut self, sel: u16, base: u32, limit: u32, access: u8, flags: u8) {
        let at = GDT + (sel & !7) as u32;
        self.p32(at, limit & 0xFFFF | base << 16);
        self.p32(at + 4, base >> 16 & 0xFF | (access as u32) << 8 | limit & 0xF_0000 | (flags as u32) << 20 | base & 0xFF00_0000);
    }
    fn gate(&mut self, at: u32, sel: u16, off: u32, access: u8, count: u8) {
        self.p32(at, off & 0xFFFF | (sel as u32) << 16);
        self.p32(at + 4, off & 0xFFFF_0000 | (access as u32) << 8 | count as u32);
    }
    /// Run `code` from CODE, `n` instructions.
    fn run(&mut self, code: &[u8], n: usize) {
        self.put(CODE, code);
        self.c.eip = CODE;
        self.c.flush_tlb();
        self.steps(n);
    }
    fn steps(&mut self, n: usize) {
        for _ in 0..n {
            self.c.step(&mut self.b);
        }
    }

    /// Protected mode at level 0, entered as programs do.
    fn prot() -> M {
        let mut m = M::new();
        m.desc(C0, 0, 0xFFFFF, 0x9A, 0xC);
        m.desc(D0, 0, 0xFFFFF, 0x92, 0xC);
        m.desc(C0_16, 0, 0xFFFF, 0x9A, 0);
        m.desc(D3, 0, 0xFFFFF, 0xF2, 0xC);
        m.desc(C3, 0, 0xFFFFF, 0xFA, 0xC);
        m.desc(TASK, TSS, 0x7F, 0x89, 0);
        m.desc(TASK2, TSS2, 0x67, 0x89, 0);
        m.desc(TASK16, TSS16, 0x2B, 0x81, 0);
        m.gate(GDT + GATE as u32, C0, 0x9000, 0xEC, 2);
        m.desc(DOWN, 0, 0xFFF, 0x96, 4);
        m.desc(ABSENT, 0, 0xFFFF, 0x12, 0);
        m.desc(LDT, 0x3400, 0xF, 0x82, 0);
        m.gate(GDT + TASKGATE as u32, TASK2, 0, 0xE5, 0);
        m.desc(D16, 0, 0xFFFF, 0x92, 0);
        for v in 0..0x40 {
            m.gate(IDT + v * 8, C0, HAND + v * 16, if v >= 0x30 { 0xEE } else { 0x8E }, 0);
        }
        // the stack of level 0
        m.p32(TSS + 4, 0x6000);
        m.p32(TSS + 8, D0 as u32);
        m.p32(TSS + 0x64, 0x68 << 16);
        m.b.mem[TSS as usize + 0x68..TSS as usize + 0x80].fill(0xFF);
        m.put(0x500, &[0xFF, 0x07, 0, 0x10, 0, 0]);
        m.put(0x508, &[0xFF, 0x07, 0, 0x20, 0, 0]);
        // LGDT [500h]; LIDT [508h]; MOV EAX,CR0; OR AL,1; MOV CR0,EAX; JMP 8:9000h
        m.put(0x9000, &[0x66, 0xB8, 0x10, 0, 0x8E, 0xD8, 0x8E, 0xC0, 0x8E, 0xD0, 0xBC, 0, 0x70, 0, 0, 0x66, 0xB8, 0x30, 0, 0x0F, 0, 0xD8]);
        m.run(&[0x0F, 0x01, 0x16, 0, 5, 0x0F, 0x01, 0x1E, 8, 5, 0x0F, 0x20, 0xC0, 0x0C, 1, 0x0F, 0x22, 0xC0, 0xEA, 0, 0x90, 8, 0], 6);
        assert_eq!((m.c.seg[CS].sel, m.c.eip, m.c.seg[CS].big), (C0, 0x9000, true));
        // MOV AX,10h; MOV DS,AX; MOV ES,AX; MOV SS,AX; MOV ESP,7000h; MOV AX,30h; LTR AX
        m.steps(7);
        assert_eq!((m.c.r[ESP], m.c.tr.sel, m.c.cpl), (0x7000, TASK, 0));
        assert_eq!(m.b.mem[(GDT + TASK as u32 + 5) as usize], 0x8B, "the TSS is busy");
        m
    }

    /// Level 3 with IOPL `iopl`: EIP = CODE, ESP = 5000h.
    fn user(iopl: u32) -> M {
        let mut m = M::prot();
        m.frame(&[CODE, C3 as u32, 0x202 | iopl << 12, 0x5000, D3 as u32]);
        m.run(&[0xCF], 1);
        assert_eq!((m.c.cpl, m.c.eip, m.c.r[ESP], m.c.seg[SS].sel), (3, CODE, 0x5000, D3));
        // the level 0 data segments are gone
        assert_eq!((m.c.seg[DS].sel, m.c.seg[DS].r), (0, false));
        // MOV AX,23h; MOV DS,AX; MOV ES,AX
        m.run(&[0x66, 0xB8, 0x23, 0, 0x8E, 0xD8, 0x8E, 0xC0], 3);
        assert_eq!(m.c.seg[ES].sel, D3);
        m
    }
    /// Put `v` on the stack, the first at the top.
    fn frame(&mut self, v: &[u32]) {
        let sp = self.c.r[ESP] - 4 * v.len() as u32;
        for (i, v) in v.iter().enumerate() {
            self.p32(sp + 4 * i as u32, *v);
        }
        self.c.r[ESP] = sp;
    }
    /// The `i`th dword on the stack.
    fn st(&mut self, i: u32) -> u32 {
        let sp = self.c.sp();
        self.g32(sp + 4 * i)
    }
    #[track_caller]
    fn at_handler(&self, v: u32) {
        assert_eq!((self.c.seg[CS].sel, self.c.eip), (C0, HAND + v * 16), "handler {}", (self.c.eip - HAND) / 16);
    }
}

// --------------------------------------------------------------- real mode

#[test]
fn reset_starts_at_the_top() {
    let mut m = M::new();
    m.c.reset();
    assert_eq!(m.c.pc(), 0xFFFF_FFF0);
    assert_eq!((m.c.r[EDX], m.c.flags_word(), m.c.cr0), (0x0423, 2, 0x6000_0010));
    // JMP F000:1234h: from then on the ROM below 1MB
    m.put(0xFFFF0, &[0xEA, 0x34, 0x12, 0, 0xF0]);
    m.steps(1);
    assert_eq!((m.c.pc(), m.c.seg[CS].base), (0xF1234, 0xF0000));
    m.b.reset = true;
    m.steps(1);
    assert_eq!((m.c.seg[CS].sel, m.c.pc()), (0xF000, 0xF1234), "reset, then the jump again");
}

#[test]
fn groups_of_instructions() {
    let mut m = M::new();
    m.c.r = [0x1234_5678, 4, 0x9ABC_DEF0, 0, 0x7000, 0, 0, 0];
    // SHLD EAX,EDX,8; BSWAP EAX; BSF ECX,EDX; BSR EBX,EDX
    m.run(&[0x66, 0x0F, 0xA4, 0xD0, 8, 0x66, 0x0F, 0xC8, 0x66, 0x0F, 0xBC, 0xCA, 0x66, 0x0F, 0xBD, 0xDA], 4);
    assert_eq!((m.c.r[EAX], m.c.r[ECX], m.c.r[EBX]), (0x9A78_5634, 4, 31));
    // XADD [600h],AX; CMPXCHG [600h],CX (equal), CMPXCHG [600h],DX (not)
    m.p32(0x600, 0x10);
    m.c.r = [0x20, 0x77, 0x88, 0, 0x7000, 0, 0, 0];
    m.run(&[0x0F, 0xC1, 0x06, 0, 6, 0xB8, 0x30, 0, 0x0F, 0xB1, 0x0E, 0, 6, 0x0F, 0xB1, 0x16, 0, 6], 4);
    assert_eq!((m.g16(0x600), m.c.r[EAX], m.c.f(ZF)), (0x77, 0x77, false));
    // BTS [600h],EAX with a bit far away: bit 100 is in the dword at 60Ch
    m.c.r[EAX] = 100;
    m.run(&[0x66, 0x0F, 0xAB, 0x06, 0, 6], 1);
    assert_eq!((m.g32(0x60C), m.c.f(CF)), (0x10, false));
    // IMUL EAX,EAX,-3; MOVSX ECX,AL; SETS DL; IMUL EAX,ECX
    m.run(&[0x66, 0x6B, 0xC0, 0xFD, 0x66, 0x0F, 0xBE, 0xC8, 0x0F, 0x98, 0xC2, 0x66, 0x0F, 0xAF, 0xC1], 4);
    assert_eq!((m.c.r[ECX], m.c.r[EDX] & 1, m.c.r[EAX]), (0xFFFF_FFD4, 1, (-300i32 * -44) as u32));
    // MOV EAX,[EBX+ESI*4+10h] with 67h
    m.c.r[EBX] = 0x500;
    m.c.r[ESI] = 0x3C;
    m.run(&[0x66, 0x67, 0x8B, 0x44, 0xB3, 0x10], 1);
    assert_eq!(m.c.r[EAX], 0x77);
}

#[test]
fn divide_errors_and_overlong_offsets_in_real_mode() {
    let mut m = M::new();
    m.p32(0, 0x0040_1234);
    m.p32(13 * 4, 0x0050_0042);
    // DIV BL with BL = 0: the return address is the instruction itself
    m.run(&[0xF6, 0xF3], 1);
    assert_eq!((m.c.seg[CS].sel, m.c.eip), (0x40, 0x1234));
    assert_eq!((m.g16(0x6FFA), m.g16(0x6FFC)), (CODE as u16, 0));
    // MOV AX,[FFFFh] is past the segment's end
    m.c.seg[CS] = Seg::real(0);
    m.run(&[0xA1, 0xFF, 0xFF], 1);
    assert_eq!((m.c.seg[CS].sel, m.c.eip), (0x50, 0x42));
}

#[test]
fn a_20_gate() {
    let mut m = M::new();
    m.p32(0x500, 0x1111);
    m.p32(0x10_0500, 0x2222);
    m.c.seg[DS] = Seg::real(0xFFFF);
    // MOV AX,[510h], with DS = FFFFh
    m.run(&[0xA1, 0x10, 5], 1);
    assert_eq!(m.c.r[EAX], 0x2222);
    m.b.a20 = false;
    m.run(&[0xA1, 0x10, 5], 1);
    assert_eq!(m.c.r[EAX], 0x1111);
}

#[test]
fn a_repeat_stops_for_the_limit_and_for_interrupts() {
    let mut m = M::new();
    m.p32(0x20 * 4, 0x0040_0000);
    m.c.r[ECX] = 0x100;
    m.c.r[EDI] = 0x9000;
    m.c.r[EAX] = 0xAB;
    m.b.limit = m.c.cycles + 100;
    // REP STOSB
    m.run(&[0xF3, 0xAA], 1);
    let left = m.c.r[ECX];
    assert!(left > 0 && left < 0x100, "{}", left);
    assert_eq!((m.c.eip, m.c.r[EDI]), (CODE, 0x9000 + 0x100 - left));
    m.b.limit = u64::MAX;
    m.c.eflags |= IF;
    m.b.intr = Some(0x20);
    m.steps(1);
    assert_eq!((m.c.seg[CS].sel, m.g16(0x6FFA)), (0x40, CODE as u16), "back to the prefix");
    // IRET, and the rest
    m.put(0x400, &[0xCF]);
    m.steps(2);
    assert_eq!((m.c.r[ECX], m.c.eip, m.b.mem[0x90FF], m.b.mem[0x9100]), (0, CODE + 2, 0xAB, 0));
}

#[test]
fn interrupts_wait_after_sti_and_mov_ss() {
    let mut m = M::new();
    m.p32(0x20 * 4, 0x0040_0000);
    m.b.intr = Some(0x20);
    // STI; NOP; NOP
    m.run(&[0xFB, 0x90, 0x90], 2);
    assert_eq!(m.c.eip, CODE + 2);
    m.steps(1);
    assert_eq!(m.c.seg[CS].sel, 0x40);
    // HLT ends with an NMI, which another NMI does not interrupt
    m.p32(8, 0x0050_0000);
    m.put(0x500, &[0x90, 0xCF]);
    m.c.seg[CS] = Seg::real(0);
    m.run(&[0xF4], 2);
    assert!(m.c.halted);
    m.b.nmi = true;
    m.steps(1);
    assert_eq!((m.c.seg[CS].sel, m.c.eip, m.c.halted), (0x50, 0, false));
    m.b.nmi = false;
    m.steps(1);
    m.b.nmi = true;
    m.steps(1);
    assert_eq!((m.c.seg[CS].sel, m.c.eip), (0, CODE + 1), "IRET first");
    m.steps(1);
    assert_eq!(m.c.seg[CS].sel, 0x50);
}

#[test]
fn single_step() {
    let mut m = M::new();
    m.p32(4, 0x0040_0000);
    m.c.eflags |= TF;
    m.run(&[0x40, 0x40], 1);
    assert_eq!((m.c.seg[CS].sel, m.c.eip, m.g16(0x6FFA)), (0x40, 0, CODE as u16 + 1));
    assert!(!m.c.f(TF));
}

#[test]
fn four_gigabyte_segments_stay_in_real_mode() {
    let mut m = M::prot();
    m.p32(0x20_0000, 0xCAFE_F00D);
    // JMP 18h:9100h (16 bit code); there MOV EAX,CR0; AND AL,FEh; MOV CR0,EAX; JMP 0:9200h
    m.put(0x9100, &[0x0F, 0x20, 0xC0, 0x24, 0xFE, 0x0F, 0x22, 0xC0, 0xEA, 0, 0x92, 0, 0]);
    // MOV AX,1; MOV DS,AX; MOV EBX,1FFFF0h; MOV EAX,[EBX]
    m.put(0x9200, &[0xB8, 1, 0, 0x8E, 0xD8, 0x66, 0xBB, 0xF0, 0xFF, 0x1F, 0, 0x67, 0x66, 0x8B, 0x03, 0x2E, 0xA3, 0, 6]);
    m.run(&[0xEA, 0, 0x91, 0, 0, 0x18, 0], 9);
    assert_eq!((m.c.r[EAX], m.c.seg[DS].base, m.c.prot()), (0xCAFE_F00D, 0x10, false));
    // CS can be written to again
    m.steps(1);
    assert_eq!(m.g16(0x600), 0xF00D);
}

// --------------------------------------------------------------- protection

#[test]
fn faults_of_segment_loads() {
    let load = [0x66, 0x8E, 0xD8]; // MOV DS,AX
    for (sel, vec, err) in [
        (0x7F8u16, 13, 0x7F8), // (an empty descriptor)
        (0x800, 13, 0x800),    // past the end of the table
        (0x0C, 13, 0x0C),      // no LDT
        (TASK, 13, TASK),      // a system segment
        (ABSENT, 11, ABSENT),
    ] {
        let mut m = M::prot();
        m.c.r[EAX] = sel as u32;
        m.run(&load, 1);
        m.at_handler(vec);
        assert_eq!((m.st(0), m.st(1), m.st(2)), (err as u32, CODE, C0 as u32));
        assert_eq!(m.c.seg[DS].sel, D0);
    }
    let mut m = M::prot();
    // a null selector loads, but cannot be used: MOV AX,0; MOV DS,AX; MOV EAX,[0]
    m.run(&[0x66, 0xB8, 0, 0, 0x8E, 0xD8, 0xA1, 0, 0, 0, 0], 3);
    m.at_handler(13);
    assert_eq!((m.st(0), m.st(1)), (0, CODE + 6));
    // SS: absent is a stack fault, null a protection fault
    for (sel, vec, err) in [(ABSENT, 12, ABSENT), (0, 13, 0), (C0, 13, C0)] {
        let mut m = M::prot();
        m.c.r[EAX] = sel as u32;
        m.run(&[0x8E, 0xD0], 1);
        m.at_handler(vec);
        assert_eq!(m.st(0), err as u32);
    }
}

#[test]
fn limits_and_rights() {
    let mut m = M::prot();
    // MOV AX,50h; MOV ES,AX; MOV EAX,ES:[1000h] (above the limit: good); ES:[FFFh] (not)
    m.p32(0x1000, 0x55);
    m.run(&[0x66, 0xB8, 0x50, 0, 0x8E, 0xC0, 0x26, 0xA1, 0, 0x10, 0, 0, 0x26, 0xA1, 0xFF, 0x0F, 0, 0], 3);
    assert_eq!(m.c.r[EAX], 0x55);
    m.steps(1);
    m.at_handler(13);
    // MOV CS:[600h],EAX: code cannot be written
    let mut m = M::prot();
    m.run(&[0x2E, 0xA3, 0, 6, 0, 0], 1);
    m.at_handler(13);
    // the accessed bit is set by loading
    assert_eq!(m.b.mem[(GDT + D0 as u32 + 5) as usize], 0x93);
    // LAR EAX,ECX; LSL EDX,ECX; VERR CX; VERW CX
    m.c.r[ECX] = C0 as u32;
    m.run(&[0x0F, 0x02, 0xC1, 0x0F, 0x03, 0xD1, 0x0F, 0, 0xE1, 0x0F, 0, 0xE9], 3);
    assert_eq!((m.c.r[EAX], m.c.r[EDX], m.c.f(ZF)), (0x00C0_9B00, 0xFFFF_FFFF, true));
    m.steps(1);
    assert!(!m.c.f(ZF));
}

#[test]
fn system_calls_from_level_3() {
    let mut m = M::user(0);
    // INT 30h; its gate lets level 3 in
    m.run(&[0xCD, 0x30, 0xCD, 0x20], 1);
    m.at_handler(0x30);
    assert_eq!((m.c.cpl, m.c.r[ESP], m.c.seg[SS].sel), (0, 0x6000 - 20, D0));
    assert_eq!([m.st(0), m.st(1), m.st(2) & 0x3202, m.st(3), m.st(4)], [CODE + 2, C3 as u32, 0x202, 0x5000, D3 as u32]);
    assert!(!m.c.f(IF), "an interrupt gate");
    // IRET back
    m.put(HAND + 0x300, &[0xCF]);
    m.steps(1);
    assert_eq!((m.c.cpl, m.c.eip, m.c.r[ESP], m.c.f(IF)), (3, CODE + 2, 0x5000, true));
    // INT 20h: a gate of level 0
    m.steps(1);
    m.at_handler(13);
    assert_eq!((m.st(0), m.st(1)), (0x20 * 8 + 2, CODE + 2));
}

#[test]
fn a_call_gate_copies_the_arguments() {
    let mut m = M::user(0);
    // PUSH 11h; PUSH 22h; CALL 48h:0; there RETF 8
    m.put(0x9000, &[0xCA, 8, 0]);
    m.run(&[0x6A, 0x11, 0x6A, 0x22, 0x9A, 0, 0, 0, 0, 0x4B, 0], 3);
    assert_eq!((m.c.cpl, m.c.eip, m.c.seg[CS].sel, m.c.r[ESP]), (0, 0x9000, C0, 0x6000 - 24));
    assert_eq!([m.st(0), m.st(1), m.st(2), m.st(3), m.st(4), m.st(5)], [CODE + 11, C3 as u32, 0x22, 0x11, 0x5000 - 8, D3 as u32]);
    m.steps(1);
    assert_eq!((m.c.cpl, m.c.eip, m.c.r[ESP], m.c.seg[SS].sel), (3, CODE + 11, 0x5000, D3));
}

#[test]
fn what_level_3_may_not_do() {
    for (code, vec) in [
        (&[0xF4][..], 13),               // HLT
        (&[0xFA], 13),                   // CLI
        (&[0xE4, 0x40], 13),             // IN AL,40h
        (&[0x0F, 0x20, 0xC0], 13),       // MOV EAX,CR0
        (&[0x0F, 0x01, 0x15, 0, 5, 0, 0], 13), // LGDT [500h]
        (&[0x0F, 0x0B], 6),
    ] {
        let mut m = M::user(0);
        m.run(code, 1);
        m.at_handler(vec);
    }
    // the bitmap opens a port (bytes 68h.. of the TSS, port 40h is bit 0 of the ninth)
    let mut m = M::user(0);
    m.b.mem[TSS as usize + 0x68 + 8] = 0xFE;
    m.run(&[0xE4, 0x40, 0xE5, 0x40], 1);
    assert_eq!(m.c.r[EAX] & 0xFF, 0x40);
    m.steps(1);
    m.at_handler(13);
    // POPF leaves IF and IOPL alone; with IOPL 3 it changes IF
    for (iopl, want) in [(0, 0x202), (3, 0x3002)] {
        let mut m = M::user(iopl);
        m.frame(&[0]);
        m.run(&[0x9D], 1);
        assert_eq!(m.c.flags_word(), want);
    }
    // SMSW is free: that is how programs find out
    let mut m = M::user(0);
    m.run(&[0x0F, 0x01, 0xE0], 1);
    assert_eq!(m.c.r[EAX] & 1, 1);
}

#[test]
fn local_descriptors_and_arpl() {
    let mut m = M::prot();
    m.put(0x3408, &[0xFF, 0xFF, 0, 0, 5, 0x92, 0, 0]); // LDT entry 1: 50000h, 64KB
    m.p32(0x5_0000, 0x99);
    // MOV AX,60h; LLDT AX; MOV AX,0Ch; MOV FS,AX; MOV EAX,FS:[0]
    m.run(&[0x66, 0xB8, 0x60, 0, 0x0F, 0, 0xD0, 0x66, 0xB8, 0x0C, 0, 0x8E, 0xE0, 0x64, 0xA1, 0, 0, 0, 0], 5);
    assert_eq!((m.c.r[EAX], m.c.seg[FS].base), (0x99, 0x5_0000));
    // ARPL AX,CX: 8 with CX's level 3
    m.c.r[EAX] = 8;
    m.c.r[ECX] = 0x1B;
    m.run(&[0x63, 0xC8], 1);
    assert_eq!((m.c.r[EAX], m.c.f(ZF)), (0x0B, true));
}

#[test]
fn double_and_triple_faults() {
    let mut m = M::prot();
    // the gate of #GP is empty
    m.gate(IDT + 13 * 8, 0, 0, 0, 0);
    let bad = [0xEA, 0, 0, 0, 0, 0, 0]; // JMP 0:0
    m.run(&bad, 1);
    m.at_handler(8);
    assert_eq!((m.st(0), m.st(1)), (0, CODE));
    // and so is that of the double fault
    m.gate(IDT + 8 * 8, 0, 0, 0, 0);
    m.run(&bad, 1);
    assert!(m.c.shutdown && m.c.halted);
    m.b.intr = Some(0x20);
    m.c.eflags |= IF;
    m.steps(2);
    assert!(m.c.halted, "interrupts do not end it");
    m.b.reset = true;
    m.steps(1);
    assert!(!m.c.halted && !m.c.prot());
}

#[test]
fn a_fault_on_the_new_stack_is_an_invalid_tss() {
    let mut m = M::user(0);
    m.p32(TSS + 8, D3 as u32);
    m.gate(IDT + 10 * 8, TASK2, 0, 0x85, 0);
    m.task2();
    m.run(&[0xCD, 0x30], 1);
    // delivered through a task gate, as no other could be: the code is on its stack
    assert_eq!((m.c.tr.sel, m.c.eip, m.st(0)), (TASK2, 0x9800, D3 as u32 & !3));
}

// --------------------------------------------------------------- tasks

impl M {
    /// A 32 bit task at 9800h with registers 1 to 8.
    fn task2(&mut self) {
        for (at, v) in [(0x20, 0x9800), (0x24, 2), (0x48, D0 as u32), (0x4C, C0 as u32), (0x50, D0 as u32), (0x54, D0 as u32)] {
            self.p32(TSS2 + at, v);
        }
        for i in 0..8 {
            self.p32(TSS2 + 0x28 + 4 * i, i + 1);
        }
        self.p32(TSS2 + 0x38, 0x5800);
    }
}

#[test]
fn a_nested_task_returns() {
    for (code, len) in [(vec![0x9A, 0, 0, 0, 0, TASK2 as u8, 0], 7), (vec![0x9A, 0, 0, 0, 0, TASKGATE as u8, 0], 7), (vec![0xCD, 0x31], 2)] {
        let mut m = M::prot();
        m.gate(IDT + 0x31 * 8, TASK2, 0, 0xE5, 0);
        m.task2();
        m.c.r[ECX] = 0x1234_5678;
        m.run(&code, 1);
        assert_eq!((m.c.tr.sel, m.c.eip, m.c.r[ECX], m.c.r[ESP], m.c.seg[DS].sel), (TASK2, 0x9800, 2, 0x5800, D0));
        assert!(m.c.f(NT) && m.c.cr0 & CR0_TS != 0);
        assert_eq!((m.g16(TSS2), m.g32(TSS + 0x20)), (TASK, CODE + len));
        // MOV ECX,99h; IRET
        m.put(0x9800, &[0xB9, 0x99, 0, 0, 0, 0xCF]);
        m.steps(2);
        assert_eq!((m.c.tr.sel, m.c.eip, m.c.r[ECX], m.c.f(NT)), (TASK, CODE + len, 0x1234_5678, false));
        assert_eq!(m.g32(TSS2 + 0x2C), 0x99);
        assert_eq!((m.b.mem[(GDT + TASK as u32) as usize + 5], m.b.mem[(GDT + TASK2 as u32) as usize + 5]), (0x8B, 0x89));
    }
}

#[test]
fn jumping_to_a_16_bit_task() {
    let mut m = M::prot();
    for (at, v) in [(0x0E, 0x9900u16), (0x10, 2), (0x12, 0xA1), (0x1A, 0x5900), (0x22, D16), (0x24, C0_16), (0x26, D16), (0x28, D16)] {
        m.put(TSS16 + at, &v.to_le_bytes());
    }
    m.run(&[0xEA, 0, 0, 0, 0, TASK16 as u8, 0], 1);
    assert_eq!((m.c.tr.sel, m.c.eip, m.c.r[EAX] as u16, m.c.seg[CS].big), (TASK16, 0x9900, 0xA1, false));
    assert!(!m.c.f(NT));
    assert_eq!(m.b.mem[(GDT + TASK as u32) as usize + 5], 0x89, "the old task is free");
    // and back: JMP 30h:0
    m.put(0x9900, &[0xEA, 0, 0, TASK as u8, 0]);
    m.steps(1);
    assert_eq!((m.c.tr.sel, m.c.eip), (TASK, CODE + 7));
    assert_eq!(m.g16(TSS16 + 0x0E), 0x9905);
}

// --------------------------------------------------------------- paging

const DIR: u32 = 0x1_0000;
const TAB: u32 = 0x1_1000;

impl M {
    /// The first 4MB one to one, for everybody.
    fn paging(&mut self) {
        self.p32(DIR, TAB | 7);
        for i in 0..1024 {
            self.p32(TAB + 4 * i, i << 12 | 7);
        }
        self.c.cr3 = DIR;
        self.c.set_cr0(self.c.cr0 | CR0_PG).unwrap();
    }
    fn page(&mut self, lin: u32, v: u32) {
        self.p32(TAB + (lin >> 12) * 4, v);
        self.c.flush_tlb();
    }
}

#[test]
fn pages_are_mapped_and_marked() {
    let mut m = M::prot();
    m.paging();
    m.page(0x20_0000, 0x12_3000 | 7);
    m.p32(0x12_3456, 0x1122_3344);
    // MOV EAX,[200456h]; MOV [200456h],AL
    m.run(&[0xA1, 0x56, 4, 0x20, 0], 1);
    assert_eq!((m.c.r[EAX], m.g32(TAB + 0x800) & 0x60, m.g32(DIR) & 0x20), (0x1122_3344, 0x20, 0x20));
    m.c.r[EAX] = 0xEE;
    m.run(&[0xA2, 0x56, 4, 0x20, 0], 1);
    assert_eq!((m.b.mem[0x12_3456], m.g32(TAB + 0x800) & 0x60), (0xEE, 0x60));
    // an access across two pages that are not neighbours
    m.page(0x20_1000, 0x15_0000 | 7);
    m.p32(0x12_3FFC, 0xAABB_0000);
    m.p32(0x15_0000, 0xCCDD);
    m.run(&[0xA1, 0xFE, 0x0F, 0x20, 0], 1);
    assert_eq!(m.c.r[EAX], 0xCCDD_AABB);
}

#[test]
fn page_faults_can_be_started_again() {
    let mut m = M::prot();
    m.paging();
    m.page(0x20_1000, 0);
    // PUSH and a REP MOVSD into an absent page
    m.c.r[ESI] = 0x9000;
    m.c.r[EDI] = 0x20_0FF8;
    m.c.r[ECX] = 4;
    m.run(&[0xF3, 0xA5], 1);
    m.at_handler(14);
    assert_eq!((m.c.cr2, m.st(0), m.st(1)), (0x20_1000, 2, CODE));
    assert_eq!((m.c.r[ECX], m.c.r[EDI]), (2, 0x20_1000));
    // the handler maps it, drops the code and goes back: ADD ESP,4; IRET
    m.page(0x20_1000, 0x20_1000 | 7);
    m.put(HAND + 14 * 16, &[0x83, 0xC4, 4, 0xCF]);
    m.steps(3);
    assert_eq!((m.c.r[ECX], m.c.eip, m.c.r[ESP]), (0, CODE + 2, 0x7000));

    // CALL whose push faults leaves EIP and ESP
    m.page(0x20_0000, 0);
    m.c.r[ESP] = 0x20_1000;
    m.gate(IDT + 14 * 8, TASK2, 0, 0x85, 0);
    m.task2();
    m.p32(TSS2 + 0x1C, DIR);
    m.run(&[0xE8, 0, 1, 0, 0], 1);
    assert_eq!((m.c.tr.sel, m.g32(TSS + 0x20), m.g32(TSS + 0x38)), (TASK2, CODE, 0x20_1000));
}

#[test]
fn page_protection() {
    // (flags of the page, error code or None) of a level 3 read and write
    for (flags, read, write) in [(7, None, None), (5, None, Some(7)), (3, Some(5), Some(7)), (0, Some(4), Some(6))] {
        for (code, want) in [([0xA1, 0, 0, 0x20, 0], read), ([0xA3, 0, 0, 0x20, 0], write)] {
            let mut m = M::user(0);
            m.paging();
            m.page(0x20_0000, 0x20_0000 | flags);
            m.run(&code, 1);
            match want {
                None => assert_eq!(m.c.eip, CODE + 5),
                Some(e) => {
                    m.at_handler(14);
                    assert_eq!((m.st(0), m.c.cr2), (e, 0x20_0000));
                }
            }
        }
    }
    // level 0 writes to a read only page, unless WP is set
    let mut m = M::prot();
    m.paging();
    m.page(0x20_0000, 0x20_0000 | 5);
    let code = [0xA3, 0, 0, 0x20, 0];
    m.run(&code, 1);
    assert_eq!(m.c.eip, CODE + 5);
    m.c.set_cr0(m.c.cr0 | CR0_WP).unwrap();
    m.run(&code, 1);
    m.at_handler(14);
    assert_eq!(m.st(0), 3);
}

#[test]
fn the_tlb_is_flushed_by_cr3() {
    let mut m = M::prot();
    m.paging();
    m.page(0x20_0000, 0x12_0000 | 7);
    m.p32(0x12_0000, 1);
    m.p32(0x13_0000, 2);
    // MOV EAX,[200000h] twice, MOV EBX,CR3; MOV CR3,EBX, once more
    m.run(&[0xA1, 0, 0, 0x20, 0, 0xA1, 0, 0, 0x20, 0, 0x0F, 0x20, 0xDB, 0x0F, 0x22, 0xDB, 0xA1, 0, 0, 0x20, 0], 1);
    m.p32(TAB + 0x800, 0x13_0000 | 7);
    m.steps(1);
    assert_eq!(m.c.r[EAX], 1, "still the old page");
    m.steps(3);
    assert_eq!(m.c.r[EAX], 2);
}

// --------------------------------------------------------------- virtual 8086 mode

impl M {
    /// Code at 800h:0 in virtual 8086 mode, stack 700h:100h.
    fn v86(iopl: u32) -> M {
        let mut m = M::prot();
        m.frame(&[0, 0x800, 0x2_0202 | iopl << 12, 0x100, 0x700, 0x900, 0xA00, 0xB00, 0xC00]);
        m.run(&[0xCF], 1);
        assert!(m.c.v86() && m.c.cpl == 3);
        assert_eq!(m.c.seg.map(|s| s.base), [0x9000, 0x8000, 0x7000, 0xA000, 0xB000, 0xC000]);
        m.c.eip = 0;
        m
    }
}

#[test]
fn virtual_8086_mode() {
    let mut m = M::v86(0);
    m.p32(0xA010, 0xBEEF);
    // MOV AX,[10h]; MOV BX,1234h; MOV DS,BX; INT 21h
    m.put(CODE, &[0xA1, 0x10, 0, 0xBB, 0x34, 0x12, 0x8E, 0xDB, 0xCD, 0x21]);
    m.steps(3);
    assert_eq!((m.c.r[EAX] as u16, m.c.seg[DS].base), (0xBEEF, 0x12340));
    // INT n with IOPL 0 goes to the monitor as #GP(0)
    m.steps(1);
    m.at_handler(13);
    assert_eq!((m.c.v86(), m.c.cpl, m.c.r[ESP]), (false, 0, 0x6000 - 40));
    let frame: Vec<u32> = (0..10).map(|i| m.st(i)).collect();
    assert_eq!(frame[..3], [0, 8, 0x800]);
    assert_eq!(frame[3] & 0x2_3202, 0x2_0202);
    assert_eq!(frame[4..], [0x100, 0x700, 0x900, 0x1234, 0xB00, 0xC00]);
    assert_eq!((m.c.seg[DS].sel, m.c.seg[DS].r), (0, false));
    // and back: ADD ESP,4; IRETD
    m.put(HAND + 13 * 16, &[0x83, 0xC4, 4, 0xCF]);
    m.steps(2);
    assert_eq!((m.c.v86(), m.c.eip, m.c.seg[DS].sel, m.c.r[ESP]), (true, 8, 0x1234, 0x100));

    // the IOPL sensitive instructions
    for code in [&[0xFAu8][..], &[0xFB], &[0x9C], &[0x9D], &[0xCF]] {
        let mut m = M::v86(0);
        m.put(CODE, code);
        m.steps(1);
        m.at_handler(13);
        let mut m = M::v86(3);
        m.put(CODE, code);
        m.steps(1);
        assert!(m.c.v86(), "{:02X}", code[0]);
    }
    // with IOPL 3 INT n uses the IDT's gate
    let mut m = M::v86(3);
    m.put(CODE, &[0xCD, 0x30]);
    m.steps(1);
    m.at_handler(0x30);
    // ports always ask the bitmap
    let mut m = M::v86(3);
    m.put(CODE, &[0xE6, 0x40]);
    m.steps(1);
    m.at_handler(13);
    assert!(m.b.io.is_empty());
}

// --------------------------------------------------------------- disassembler

#[test]
fn disassembly() {
    for (big, bytes, text) in [
        (false, &[0x66, 0xB8, 0x78, 0x56, 0x34, 0x12][..], "MOV EAX,12345678h"),
        (true, &[0x66, 0xB8, 0x34, 0x12], "MOV AX,1234h"),
        (false, &[0x67, 0x66, 0x8B, 0x44, 0xB3, 0xF0], "MOV EAX,DWORD PTR [EBX+ESI*4-10h]"),
        (true, &[0x64, 0xA1, 0x10, 0, 0, 0], "MOV EAX,FS:[00000010h]"),
        (true, &[0x8B, 0x04, 0x24], "MOV EAX,DWORD PTR [ESP]"),
        (false, &[0x8B, 0x46, 0xFE], "MOV AX,WORD PTR [BP-02h]"),
        (true, &[0x0F, 0xB7, 0x08], "MOVZX ECX,WORD PTR [EAX]"),
        (true, &[0x0F, 0x84, 0xFA, 0xFF, 0xFF, 0xFF], "JZ 01000h"),
        (false, &[0x0F, 0x01, 0x16, 0x34, 0x12], "LGDT [1234h]"),
        (false, &[0x0F, 0x22, 0xC0], "MOV CR0,EAX"),
        (false, &[0xF3, 0x66, 0x67, 0xAB], "REP STOSD (ESI,EDI)"),
        (true, &[0xEA, 0, 0x90, 0, 0, 8, 0], "JMP 0008h:00009000h"),
        (false, &[0xDF, 0xE0], "FNSTSW AX"),
        (false, &[0xDC, 0x06, 0, 5], "FADD QWORD PTR [0500h]"),
        (true, &[0xDE, 0xE9], "FSUBP ST(1),ST"),
        (true, &[0xDB, 0x2C, 0x24], "FLD TBYTE PTR [ESP]"),
        (true, &[0xDE, 0x31], "FIDIV WORD PTR [ECX]"),
        (true, &[0x0F, 0xBA, 0x2D, 0, 1, 0, 0, 5], "BTS DWORD PTR [00000100h],05h"),
    ] {
        let i = dis486::disasm(0x1000, big, !big, &mut |a| *bytes.get(a as usize - 0x1000).unwrap_or(&0x90));
        assert_eq!((i.text.as_str(), i.len as usize), (text, bytes.len()));
    }
}

/// A program that waits in a loop is not executed lap by lap, and nobody can tell.
#[test]
fn a_waiting_loop_ends_as_if_it_had_been_executed() {
    // a handler counts at 9000h, as a timer's does; the loop waits until it is 30h
    let handler = [0xFF, 0x06, 0x00, 0x90, 0xCF]; // INC WORD [9000h] / IRET
    let loops: [(&str, &[u8], bool); 6] = [
        ("reads", &[0xB8, 0, 0, 0x8E, 0xD8, 0xA1, 0x00, 0x90, 0x8B, 0xD0, 0x83, 0xEA, 0x30, 0x7C, 0xF1, 0xF4], true), // as SlimeDungeon's
        ("two in one", &[0x90, 0x90, 0x83, 0x3E, 0x00, 0x90, 0x30, 0x7C, 0xF9, 0xEB, 0x00, 0xEB, 0xF3], true),
        ("closed to interrupts for a while", &[0xFA, 0xA1, 0x00, 0x90, 0xFB, 0x90, 0x3D, 0x30, 0x00, 0x7C, 0xF5, 0xF4], true),
        ("counts", &[0x41, 0x83, 0x3E, 0x00, 0x90, 0x30, 0x7C, 0xF8, 0xF4], false),
        ("writes", &[0xFF, 0x06, 0x02, 0x90, 0x83, 0x3E, 0x00, 0x90, 0x30, 0x7C, 0xF5, 0xF4], false),
        ("reads a port", &[0xE4, 0x10, 0x83, 0x3E, 0x00, 0x90, 0x30, 0x7C, 0xF7, 0xF4], false),
    ];
    for (name, code, skips) in loops {
        let run = |whole: bool| {
            let mut m = M::new();
            m.put(0x20 * 4, &[0x00, 0xA0, 0x00, 0x00]);
            m.put(0xA000, &handler);
            m.put(CODE, code);
            m.c.eflags |= IF;
            let mut at = vec![];
            for i in 0..100u64 {
                // time passes in pieces of many lengths, with an interrupt after some
                m.b.limit = m.c.cycles + 200 + i * 37 % 1000;
                if i % 2 == 1 {
                    m.b.intr = Some(0x20);
                }
                if whole {
                    m.c.run(&mut m.b);
                } else {
                    while m.c.cycles < m.b.limit {
                        m.c.step(&mut m.b);
                    }
                }
                at.push((m.c.cycles, m.c.eip, m.c.r, m.c.eflags, m.g32(0x9000)));
            }
            (at, m.b.ahead)
        };
        let ((a, n), (b, all)) = (run(true), run(false));
        for (i, (x, y)) in a.iter().zip(&b).enumerate() {
            assert_eq!(x, y, "{}: piece {}", name, i);
        }
        assert_eq!(n * 2 < all, skips, "{}: {} instructions for {}", name, n, all);
    }
}

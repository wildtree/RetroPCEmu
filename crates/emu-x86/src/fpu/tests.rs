//! (The arithmetic was compared with a real x87, see [`super::float`]: here is one
//! check of each group, and what lies between the FPU and the CPU.)

use super::*;

struct B {
    m: Vec<u8>,
    intr: bool,
    ignne: bool,
    ferr: bool,
}

impl Bus486 for B {
    fn read(&mut self, a: u32, n: u32) -> u32 {
        let a = a as usize & 0xFFFF;
        (0..n as usize).map(|i| (self.m[a + i] as u32) << (8 * i)).sum()
    }
    fn write(&mut self, a: u32, v: u32, n: u32) {
        let a = a as usize & 0xFFFF;
        self.m[a..a + n as usize].copy_from_slice(&v.to_le_bytes()[..n as usize]);
    }
    fn io_read(&mut self, _: u16, _: u64) -> u8 {
        0xFF
    }
    fn io_write(&mut self, p: u16, _: u8, _: u64) {
        self.ignne = p == 0xF8;
    }
    fn take_ignne(&mut self) -> bool {
        std::mem::take(&mut self.ignne)
    }
    fn ferr(&mut self, on: bool) {
        self.ferr = on;
    }
    fn int_ack(&mut self, _: u64) -> u8 {
        self.intr = false;
        0x10
    }
    fn intr_line(&self) -> bool {
        self.intr
    }
    fn nmi_line(&self) -> bool {
        false
    }
    fn limit(&self) -> u64 {
        1 << 40
    }
}

const CODE: usize = 0x8000;
/// Where the tests' operands are.
const D: usize = 0x500;

struct M {
    c: I486,
    b: B,
}

impl M {
    fn new() -> M {
        let mut c = I486::new();
        c.has_fpu = true;
        c.reset();
        c.seg = [Seg::real(0); 6];
        c.r[ESP] = 0x7000;
        let mut m = M { c, b: B { m: vec![0; 0x1_0008], intr: false, ignne: false, ferr: false } };
        // the vectors: 7 at 0700h, 10h at 1000h, 16 is the same
        for v in 0..32u16 {
            m.put(v as usize * 4, &(v << 8).to_le_bytes());
        }
        m
    }
    fn put(&mut self, at: usize, v: &[u8]) {
        self.b.m[at..at + v.len()].copy_from_slice(v);
    }
    fn f64(&mut self, at: usize, v: f64) {
        self.put(at, &v.to_le_bytes());
    }
    fn get(&self, at: usize) -> f64 {
        f64::from_le_bytes(self.b.m[at..at + 8].try_into().unwrap())
    }
    fn w(&self, at: usize) -> u16 {
        u16::from_le_bytes(self.b.m[at..at + 2].try_into().unwrap())
    }
    /// Runs `code` to its end.
    fn run(&mut self, code: &[u8]) {
        self.put(CODE, code);
        self.c.eip = CODE as u32;
        for _ in 0..100 {
            if self.c.eip as usize == CODE + code.len() {
                return;
            }
            self.c.step(&mut self.b);
        }
        panic!("still at {:04X}", self.c.eip);
    }
    fn st(&self, i: u8) -> f64 {
        assert!(!self.c.fpu.is_empty(i), "ST({}) is empty", i);
        self.c.fpu.st(i).to_f64_lossy()
    }
}

#[test]
fn arithmetic() {
    let mut m = M::new();
    m.f64(D, 10.0);
    m.f64(D + 8, 4.0);
    // FLD [500h] / FLD [508h], and the operation with a pop
    for (code, v) in [([0xDE, 0xC1], 14.0), ([0xDE, 0xE9], 6.0), ([0xDE, 0xE1], -6.0), ([0xDE, 0xC9], 40.0), ([0xDE, 0xF9], 2.5), ([0xDE, 0xF1], 0.4)] {
        m.run(&[0xDB, 0xE3, 0xDD, 0x06, 0, 5, 0xDD, 0x06, 8, 5, code[0], code[1]]);
        assert!((m.st(0) - v).abs() < 1e-15, "{:02X?}: {}", code, m.st(0));
        assert!(m.c.fpu.is_empty(1));
    }
    // FLDPI, FSTP [510h]; FLD1, FADD ST,ST, FSQRT
    m.run(&[0xDB, 0xE3, 0xD9, 0xEB, 0xDD, 0x1E, 0x10, 5, 0xD9, 0xE8, 0xD8, 0xC0, 0xD9, 0xFA]);
    assert_eq!(m.get(D + 16), std::f64::consts::PI);
    assert_eq!(m.c.fpu.st(0), F80 { se: 0x3FFF, m: 0xB504_F333_F9DE_6484 });
    assert_ne!(m.c.fpu.status() & PE as u16, 0);
}

#[test]
fn rounding_and_precision() {
    let mut m = M::new();
    // 1/3 in 24 bits down and up, and in 64 bits
    for (cw, v) in [(0x47Fu16, 0xAAAA_AA00_0000_0000u64), (0x87F, 0xAAAA_AB00_0000_0000), (0x37F, 0xAAAA_AAAA_AAAA_AAAB)] {
        m.put(D, &cw.to_le_bytes());
        m.put(D + 4, &3u16.to_le_bytes());
        // FNINIT / FLDCW / FLD1 / FIDIV WORD
        m.run(&[0xDB, 0xE3, 0xD9, 0x2E, 0, 5, 0xD9, 0xE8, 0xDE, 0x36, 4, 5]);
        assert_eq!(m.c.fpu.st(0), F80 { se: 0x3FFD, m: v });
    }
    // 2.5 to an integer each way
    m.f64(D + 8, 2.5);
    for (cw, v) in [(0x37Fu16, 2), (0x77F, 2), (0xB7F, 3), (0xF7F, 2)] {
        m.put(D, &cw.to_le_bytes());
        m.run(&[0xDB, 0xE3, 0xD9, 0x2E, 0, 5, 0xDD, 0x06, 8, 5, 0xDF, 0x1E, 4, 5]);
        assert_eq!(m.w(D + 4), v);
        assert!(m.c.fpu.is_empty(0));
    }
}

#[test]
fn decimal() {
    let mut m = M::new();
    m.put(D, &(-1234567i32).to_le_bytes());
    // FILD DWORD / FBSTP / FBLD
    m.run(&[0xDB, 0xE3, 0xDB, 0x06, 0, 5, 0xDF, 0x36, 8, 5, 0xDF, 0x26, 8, 5]);
    assert_eq!(m.b.m[D + 8..D + 18], [0x67, 0x45, 0x23, 0x01, 0, 0, 0, 0, 0, 0x80]);
    assert_eq!(m.st(0), -1234567.0);
}

#[test]
fn transcendental() {
    let near = |a: f64, b: f64| assert!((a - b).abs() <= b.abs() * 1e-15, "{} {}", a, b);
    let mut m = M::new();
    for x in [0.3, -0.7, 1.0, 5.5, -100.25, 1e-9, 12345.678] {
        m.f64(D, x);
        m.run(&[0xDB, 0xE3, 0xDD, 0x06, 0, 5, 0xD9, 0xFE]);
        assert!((m.st(0) - f64::sin(x)).abs() < 1e-15);
        m.run(&[0xDB, 0xE3, 0xDD, 0x06, 0, 5, 0xD9, 0xFB]);
        assert!((m.st(0) - f64::cos(x)).abs() < 1e-15 && (m.st(1) - f64::sin(x)).abs() < 1e-15);
        m.run(&[0xDB, 0xE3, 0xDD, 0x06, 0, 5, 0xD9, 0xF2]);
        assert_eq!(m.st(0), 1.0);
        assert!((m.st(1) - f64::tan(x)).abs() < 1e-13);
        // FLD x / FLD1 / FPATAN
        m.run(&[0xDB, 0xE3, 0xDD, 0x06, 0, 5, 0xD9, 0xE8, 0xD9, 0xF3]);
        near(m.st(0), f64::atan(x));
        // FLD1 / FLD |x| / FYL2X
        m.run(&[0xDB, 0xE3, 0xD9, 0xE8, 0xDD, 0x06, 0, 5, 0xD9, 0xE1, 0xD9, 0xF1]);
        assert!((m.st(0) - x.abs().log2()).abs() <= x.abs().log2().abs() * 1e-15);
        if x.abs() <= 1.0 {
            m.run(&[0xDB, 0xE3, 0xDD, 0x06, 0, 5, 0xD9, 0xF0]);
            near(m.st(0), f64::exp_m1(x * std::f64::consts::LN_2));
        }
    }
    // 2^70: too large, C2, and nothing done
    m.f64(D, 2f64.powi(70));
    m.run(&[0xDB, 0xE3, 0xDD, 0x06, 0, 5, 0xD9, 0xFE]);
    assert_eq!((m.st(0), m.c.fpu.status() & C2), (2f64.powi(70), C2));
}

#[test]
fn compare_and_examine() {
    let mut m = M::new();
    for (a, b, cc) in [(1.0, 2.0, C0), (2.0, 1.0, 0), (1.0, 1.0, C3), (1.0, f64::NAN, C0 | C2 | C3)] {
        m.f64(D, a);
        m.f64(D + 8, b);
        m.run(&[0xDB, 0xE3, 0xDD, 0x06, 0, 5, 0xDC, 0x1E, 8, 5]);
        assert_eq!(m.c.fpu.status() & (C0 | C1 | C2 | C3), cc);
        assert!(m.c.fpu.is_empty(0));
    }
    // FLDZ, FCHS, FXAM; FNSTSW AX
    m.run(&[0xDB, 0xE3, 0xD9, 0xEE, 0xD9, 0xE0, 0xD9, 0xE5, 0xDF, 0xE0]);
    assert_eq!(m.c.r[EAX] as u16 & (C0 | C1 | C2 | C3), C3 | C1);
}

#[test]
fn the_stack() {
    let mut m = M::new();
    // nine numbers: the last finds no room
    m.run(&[0xDB, 0xE3, 0xD9, 0xE8, 0xD9, 0xE8, 0xD9, 0xE8, 0xD9, 0xE8, 0xD9, 0xE8, 0xD9, 0xE8, 0xD9, 0xE8, 0xD9, 0xE8]);
    assert_eq!(m.c.fpu.status() & 0x7F, 0);
    m.run(&[0xD9, 0xE8]);
    assert_eq!((m.c.fpu.status() & (0x7F | C1), m.c.fpu.st(0)), (0x41 | C1, F80::DEFAULT_NAN));
    // and one from an empty stack
    m.run(&[0xDB, 0xE3, 0xDD, 0x1E, 0, 5]);
    assert_eq!(m.c.fpu.status() & (0x7F | C1), 0x41);
    assert_eq!(m.w(D + 6), 0xFFF8);
}

#[test]
fn save_and_restore() {
    let mut m = M::new();
    m.f64(D, 1.5);
    // FLDPI / FLD [500h] / FNSAVE [600h]
    m.run(&[0xDB, 0xE3, 0xD9, 0xEB, 0xDD, 0x06, 0, 5, 0xDD, 0x36, 0, 6]);
    assert_eq!((m.w(0x600), m.w(0x602), m.w(0x604)), (0x37F, 6 << 11, 0x0FFF));
    // the FLD's address and code, and its operand's
    assert_eq!((m.w(0x606), m.w(0x608), m.w(0x60A)), (CODE as u16 + 4, 0x506, D as u16));
    assert!(m.c.fpu.is_empty(0) && m.c.fpu.top == 0);
    m.run(&[0xDD, 0x26, 0, 6]);
    assert_eq!((m.st(0), m.st(1)), (1.5, std::f64::consts::PI));
    // the 32 bit form
    m.run(&[0x66, 0xDD, 0x36, 0, 6]);
    assert_eq!((m.w(0x600), m.w(0x604), m.w(0x608)), (0x37F, 6 << 11, 0x0FFF));
    m.run(&[0x66, 0xDD, 0x26, 0, 6]);
    assert_eq!((m.st(0), m.st(1)), (1.5, std::f64::consts::PI));
}

#[test]
fn errors_wait_for_the_next_instruction() {
    let mut m = M::new();
    // zero divide not masked: FLD1 / FLDZ / FDIVP go on
    m.put(D, &0x37Bu16.to_le_bytes());
    let code = [0xDB, 0xE3, 0xD9, 0x2E, 0, 5, 0xD9, 0xE8, 0xD9, 0xEE, 0xDE, 0xF9];
    m.run(&code);
    assert!(m.b.ferr && m.c.fpu.pending());
    assert_eq!(m.st(1), 1.0);
    // FNSTSW does not wait; FWAIT stands until the interrupt comes
    m.run(&[0xDF, 0xE0]);
    assert_eq!(m.c.r[EAX] & 0x84, 0x84);
    m.put(CODE, &[0x9B]);
    m.c.eip = CODE as u32;
    m.c.eflags |= IF;
    let t = m.c.cycles;
    for _ in 0..10 {
        m.c.step(&mut m.b);
        assert_eq!(m.c.eip, CODE as u32);
    }
    assert!(m.c.cycles > t);
    m.b.intr = true;
    m.c.step(&mut m.b);
    assert_eq!(m.c.eip, 0x1000);
    // the handler takes the line back with the port; after that FWAIT goes on ...
    m.run(&[0xE6, 0xF8, 0x9B, 0xD9, 0xE8]);
    assert!(!m.b.ferr && m.c.fpu.pending());
    // ... until the error is cleared and another comes
    m.run(&[0xDB, 0xE2]);
    m.run(&code);
    assert!(m.b.ferr);
    m.run(&[0xDB, 0xE2]);
    assert!(!m.b.ferr);
    // with NE it is exception 16, at the instruction that waits
    m.c.cr0 |= CR0_NE;
    m.run(&code);
    assert!(!m.c.ferr());
    m.put(CODE, &[0xD9, 0xE8]);
    m.c.eip = CODE as u32;
    m.c.step(&mut m.b);
    assert_eq!((m.c.eip, m.c.fpu.top), (0x1000, 6));
}

#[test]
fn not_available() {
    let mut m = M::new();
    // EM and TS stop the escapes, FWAIT only TS with MP
    for (cr0, wait, esc) in [(0, false, false), (CR0_EM, false, true), (CR0_TS, false, true), (CR0_TS | CR0_MP, true, true)] {
        for (code, trap) in [([0x9B, 0x90], wait), ([0xD9, 0xE8], esc)] {
            m.c.reset();
            m.c.seg = [Seg::real(0); 6];
            m.c.r[ESP] = 0x7000;
            m.c.cr0 |= cr0;
            m.put(CODE, &code);
            m.c.eip = CODE as u32;
            m.c.step(&mut m.b);
            assert_eq!(m.c.eip == 0x700, trap, "{:X} {:02X?}", cr0, code);
        }
    }
    // without the FPU nothing answers
    m.c.has_fpu = false;
    m.c.reset();
    m.c.seg = [Seg::real(0); 6];
    m.c.r[EAX] = 0x5A5A;
    m.run(&[0xDB, 0xE3, 0xDF, 0xE0]);
    assert_eq!((m.c.r[EAX], m.c.r[EDX]), (0x5A5A, 0x423));
}

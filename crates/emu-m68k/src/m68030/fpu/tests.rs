use super::super::tests::{cpu, Ram};
use super::*;

fn env() -> Env {
    Env { mode: Round::Nearest, prec: EXTENDED, exc: 0 }
}

/// Values worked out to 400 digits and rounded: the functions give the same bits.
#[test]
fn the_functions_are_rounded_from_the_true_value() {
    for &(f, se, m, rse, rm) in include!("values.in") {
        let mut e = env();
        let r = e.fun(f, Fp { se, m });
        assert_eq!(r, Fp { se: rse, m: rm }, "{:?} of {:04X}_{:016X}", f, se, m);
        assert_eq!(e.exc, INEX2);
    }
}

/// The basic operations and a real x87, on random numbers in every rounding mode.
#[cfg(target_arch = "x86_64")]
mod host {
    use super::*;
    use std::arch::asm;

    fn mem(a: Fp) -> [u8; 16] {
        let mut v = [0; 16];
        // the x87 has the 1 of infinity written out
        let m = if a.kind() == Kind::Inf { 1 << 63 } else { a.m };
        v[..8].copy_from_slice(&m.to_le_bytes());
        v[8..10].copy_from_slice(&a.se.to_le_bytes());
        v
    }
    fn back(v: [u8; 16]) -> Fp {
        Fp { se: u16::from_le_bytes([v[8], v[9]]), m: u64::from_le_bytes(v[..8].try_into().unwrap()) }
    }

    macro_rules! x87 {
        ($cw:expr, $a:expr, $b:expr, $($op:literal),*) => {{
            let (a, b, mut r, cw, old) = (mem($a), mem($b), [0u8; 16], $cw as u16, 0u16);
            let mut sw = 0u16;
            unsafe {
                asm!("fnstcw word ptr [{o}]", "fninit", "fldcw word ptr [{c}]",
                    "fld tbyte ptr [{b}]", "fld tbyte ptr [{a}]", $($op,)* "fnstsw word ptr [{s}]", "fstp tbyte ptr [{r}]",
                    "fninit", "fldcw word ptr [{o}]",
                    o = in(reg) &old, c = in(reg) &cw, a = in(reg) &a, b = in(reg) &b, r = in(reg) &mut r, s = in(reg) &mut sw,
                    out("st(0)") _, out("st(1)") _, out("st(2)") _, out("st(3)") _, out("st(4)") _, out("st(5)") _, out("st(6)") _, out("st(7)") _);
            }
            (back(r), sw)
        }};
    }

    #[test]
    fn the_basic_operations_agree_with_an_x87() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed.wrapping_mul(0x2545_F491_4F6C_DD1D)
        };
        for i in 0..200_000u32 {
            let near = rnd() % 3 != 0;
            let mut num = || {
                let r = rnd();
                let m = match r % 4 {
                    0 => rnd(),
                    1 => rnd() << 40,
                    2 => u64::MAX << (rnd() % 64),
                    _ => rnd() & (u64::MAX << 11),
                } | 1 << 63;
                let e = if near { 16383 - 40 + (rnd() % 80) as u16 } else { 8192 + 200 + (rnd() % 15900) as u16 };
                match r >> 32 & 63 {
                    0 => Fp::zero(r >> 63 != 0),
                    1 => Fp::inf(r >> 63 != 0),
                    _ => Fp { se: (r >> 63) as u16 * 0x8000 | e, m },
                }
            };
            let (a, b) = (num(), num());
            // the rounding modes are numbered 0 nearest, 1 down, 2 up, 3 zero there
            let (mode, rc) = [(Round::Nearest, 0), (Round::Minus, 1), (Round::Plus, 2), (Round::Zero, 3)][i as usize % 4];
            let cw = 0x33F | rc << 10;
            let new = || Env { mode, ..env() };
            let check = |name: &str, got: Fp, e: Env, (want, sw): (Fp, u16)| {
                let what = format!("{} {:?} {:?} {:?}", name, a, b, mode);
                if want.kind() == Kind::Nan {
                    assert!(got.is_nan() && e.exc & OPERR != 0, "{}", what);
                    return;
                }
                if want.kind() == Kind::Inf {
                    assert!(got.kind() == Kind::Inf && got.sign() == want.sign(), "{}", what);
                } else {
                    assert_eq!(got, want, "{}", what);
                }
                assert_eq!(e.exc & OVFL != 0, sw & 8 != 0, "{} overflow", what);
                assert_eq!(e.exc & DZ != 0, sw & 4 != 0, "{} by zero", what);
                assert_eq!(e.exc & INEX2 != 0, sw & 0x28 == 0x20, "{} inexact", what);
            };
            // what comes near the smallest numbers is left out: the x87's are scaled
            // by one there
            let ea = (a.se & 0x7FFF) as i32 - 16383;
            let eb = (b.se & 0x7FFF) as i32 - 16383;
            let mut e = new();
            check("add", e.add(a, b), e, x87!(cw, a, b, "faddp st(1), st"));
            if ea + eb > -16300 {
                let mut e = new();
                check("mul", e.mul(a, b, EXTENDED), e, x87!(cw, a, b, "fmulp st(1), st"));
            }
            if ea - eb > -16300 {
                let mut e = new();
                check("div", e.div(a, b, EXTENDED), e, x87!(cw, a, b, "fxch", "fdivp st(1), st"));
            }
            let mut e = new();
            check("sqrt", e.sqrt(a), e, x87!(cw, a, b, "fsqrt"));
            let mut e = new();
            check("int", e.int(a, mode), e, x87!(cw, a, b, "frndint"));
            if ea - eb < 64 || a.kind() == Kind::Inf {
                let quotient = |sw: u16| (sw >> 8 & 1) << 2 | (sw >> 14 & 1) << 1 | (sw >> 9 & 1);
                let mut e = new();
                let (r, q) = e.rem(a, b, false);
                let w = x87!(cw, a, b, "fprem");
                check("mod", r, e, w);
                let mut e = new();
                let (r1, q1) = e.rem(a, b, true);
                let w1 = x87!(cw, a, b, "fprem1");
                check("rem", r1, e, w1);
                if matches!((a.kind(), b.kind()), (Kind::Num(_), Kind::Num(_))) {
                    assert_eq!((q & 7) as u16, quotient(w.1), "{:?} {:?}", a, b);
                    assert_eq!((q1 & 7) as u16, quotient(w1.1), "{:?} {:?}", a, b);
                }
            }
        }
    }

    /// Doubles and singles: the host's own arithmetic.
    #[test]
    fn numbers_go_to_and_from_the_hosts_formats() {
        let mut x = 0x1234_5678_9ABC_DEF1u64;
        for _ in 0..200_000 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let v = f64::from_bits(x.rotate_left(7));
            if v.is_nan() {
                continue;
            }
            let a = Fp::from_f64(v.to_bits());
            assert_eq!(env().to_f64(a), v.to_bits());
            assert_eq!(env().to_f32(a), (v as f32).to_bits(), "{:e}", v);
            let s = f32::from_bits(x as u32);
            if !s.is_nan() {
                assert_eq!(env().to_f64(Fp::from_f32(s.to_bits())), (s as f64).to_bits());
            }
            assert_eq!(env().to_int(a, 32), v.round_ties_even() as i32);
        }
        // a denormal of the double format from an operation in double precision
        let mut e = Env { prec: DOUBLE, ..env() };
        let r = e.mul(Fp::from_f64(3e-200f64.to_bits()), Fp::from_f64(1e-120f64.to_bits()), DOUBLE);
        assert_eq!((env().to_f64(r), e.exc), ((3e-200f64 * 1e-120).to_bits(), UNFL | INEX2));
    }
}
/// Decimal numbers worked out with fractions, both ways.
#[test]
fn packed_decimal_is_exact_to_the_last_digit() {
    let words = |v: u128| [(v >> 64) as u32, (v >> 32) as u32, v as u32];
    for (p, se, m) in [
        (0x44760006_38000000_00000000, 0x39D4, 0xAD2378AF592BEC0E),
        (0x05900007_71032970_36684799, 0x47A9, 0xEC484D406E1707F6),
        (0x00030003_26046615_61322043, 0x400A, 0xCBC7756021EA5B6D),
        (0x44950008_90000000_00000000, 0x3995, 0xDEC49D5AACCC7F2A),
        (0x40070004_59323431_08489029, 0x3FE9, 0xF698EE8227246737),
        (0x08770003_62398676_72078365, 0x4B62, 0x91DE23492C4351C4),
        (0x06330007_81000000_00000000, 0x4838, 0xD6A509CFC4B788D4),
        (0x40880009_89842861_43736092, 0x3EDD, 0xFC0B0E7F42143D2B),
        (0x45710001_07657062_17218474, 0x3896, 0x9C02BA7B35F07BBE),
        (0x40020008_94000000_00000000, 0x3FFB, 0xB71758E219652BD4),
        (0x01050003_86629751_85513458, 0x415D, 0xD7C71DCE8FB75793),
        (0x00030005_30600166_10733911, 0x400B, 0xA5D00366E17F20D5),
    ] {
        assert_eq!(decimal::unpack(&mut env(), words(p)), Fp { se, m }, "{:024X}", p);
    }
    for (se, m, k, p) in [
        (0x4026, 0xB9B4000000000000, 2, 0x00110008_00000000_00000000),
        (0x38CA, 0xCDEFCD5898044AE7, 1, 0x45560006_00000000_00000000),
        (0x3ED2, 0xCA4FD2B3D810B49F, -6, 0x40910004_00000000_00000000),
        (0x4AEE, 0xAEB517825C068CEA, 8, 0x08420005_22467370_00000000),
        (0x419E, 0xBC98000000000000, 3, 0x01250001_25000000_00000000),
        (0x4030, 0xFED13A1DB1C8AD74, -10, 0x00150001_12069830_65782107),
        (0x3FD1, 0x8248304C5260065E, -13, 0x40140001_00000000_00000000),
        (0x4418, 0x8FB6C7252521C8FE, 16, 0x03150006_77258535_69043540),
        (0x403D, 0xB778000000000000, 9, 0x00180006_61015835_00000000),
        (0x402F, 0xFF6C5716ABD5BFC7, -15, 0x00140005_61681565_30884350),
        (0x3FEF, 0xA1265F41356E9981, -7, 0x40050001_92000000_00000000),
        (0x35A1, 0xE28C79BE366EA98D, 8, 0x47990002_06225880_00000000),
        (0x460B, 0xE30C000000000000, -20, 0x04660001_75121249_37794762),
        (0x4AFA, 0x9A64904C8477017C, 8, 0x08460001_89118910_00000000),
    ] {
        assert_eq!(decimal::pack(&mut env(), Fp { se, m }, k), words(p), "{:04X}_{:016X} {}", se, m, k);
    }
}

/// Run `n` instructions with an MC68882.
fn run(prog: &[u16], n: usize, init: impl FnOnce(&mut M68030, &mut Ram)) -> (M68030, Ram) {
    let (mut c, mut b) = cpu(prog);
    c.fpu = Some(Fpu::default());
    init(&mut c, &mut b);
    for _ in 0..n {
        c.step(&mut b);
    }
    (c, b)
}
fn reg(c: &M68030, n: usize) -> f64 {
    f64::from_bits(env().to_f64(c.fpu.as_ref().unwrap().fp[n]))
}
fn fpsr(c: &M68030) -> u32 {
    c.fpu.as_ref().unwrap().fpsr
}

#[test]
fn numbers_of_every_format_are_read_and_written() {
    let prog = [
        0xF23C, 0x4000, 0xFFFF, 0xFFF9, // FMOVE.L #-7,FP0
        0xF200, 0x5080, // FMOVE.W D0,FP1
        0xF201, 0x5900, // FMOVE.B D1,FP2
        0xF23C, 0x4580, 0x3FC0, 0x0000, // FMOVE.S #1.5,FP3
        0xF210, 0x5600, // FMOVE.D (A0),FP4
        0xF210, 0x7680, // FMOVE.D FP5,(A0): a NaN, as after the reset
        0xF221, 0x6980, // FMOVE.X FP3,-(A1)
        0xF219, 0x4B00, // FMOVE.X (A1)+,FP6
        0xF202, 0x7000, // FMOVE.W FP0,D2
        0xF229, 0x6E05, 0x0020, // FMOVE.P FP4,($20,A1){#5}
        0xF229, 0x4F80, 0x0020, // FMOVE.P ($20,A1),FP7
    ];
    let (c, b) = run(&prog, 11, |c, b| {
        c.d[0] = 0x1234_8000;
        c.d[1] = 0x0000_00FF;
        c.d[2] = 0x5555_5555;
        c.a[0] = 0x4000;
        c.a[1] = 0x4100;
        b.w32(0x4000, (1234.5678f64.to_bits() >> 32) as u32);
        b.w32(0x4004, 1234.5678f64.to_bits() as u32);
    });
    assert_eq!([0, 1, 2, 3, 4, 6].map(|i| reg(&c, i)), [-7.0, -32768.0, -1.0, 1.5, 1234.5678, 1.5]);
    assert_eq!((b.r32(0x4000), b.r32(0x4004)), (0x7FFF_FFFF, 0xFFFF_FFFF));
    assert_eq!([0x40F4, 0x40F8, 0x40FC].map(|a| b.r32(a)), [0x3FFF_0000, 0xC000_0000, 0]);
    assert_eq!((c.a[1], c.d[2]), (0x4100, 0x5555_FFF9));
    assert_eq!([0x4120, 0x4124, 0x4128].map(|a| b.r32(a)), [0x0003_0001, 0x2346_0000, 0]);
    assert_eq!(reg(&c, 7), 1234.6);
    assert_eq!(c.pc, 0x1000 + 2 * prog.len() as u32);
}

#[test]
fn operations_set_the_condition_codes_and_the_quotient() {
    // FMOVECR #$32,FP0 (1); FSUB.X FP0,FP0; FBEQ +4
    let (c, _) = run(&[0xF200, 0x5C32, 0xF200, 0x0028, 0xF281, 0x0006], 3, |_, _| {});
    assert_eq!((fpsr(&c) >> 24, c.pc), (4, 0x1010));
    // FMOVE.L D0,FP0; FMOD.L D1,FP0; FMOVE.L FPSR,D2; FSCALE.L #3,FP0
    let (c, _) = run(&[0xF200, 0x4000, 0xF201, 0x4021, 0xF202, 0xA800, 0xF23C, 0x4026, 0, 3], 4, |c, _| {
        c.d[0] = -47i32 as u32;
        c.d[1] = 10;
    });
    assert_eq!((c.d[2], reg(&c, 0)), (0x0884_0000, -56.0));
    // FMOVE.L #100,FPCR... : one third in single precision, towards plus
    let (c, _) = run(&[0xF23C, 0x9000, 0, 0x0070, 0xF200, 0x5C32, 0xF23C, 0x5020, 0x0003, 0xF200, 0xA800], 4, |_, _| {});
    assert_eq!((reg(&c, 0), c.d[0]), (0.333_333_343_267_440_8, 0x0000_0208));
    // FTST.X FP0 (a NaN); FBGT (aware of none): BSUN; FBOGT not
    let (c, _) = run(&[0xF200, 0x003A, 0xF282, 0x0010, 0xF292, 0x0010, 0xF200, 0xA800], 4, |_, _| {});
    assert_eq!((c.d[0], c.pc), (0x0100_8080, 0x1010));
    // FCMP.X FP1,FP0; FSLT D3; FDBF D4,*-2...; FTRAPEQ
    let (c, b) = run(&[0xF200, 0x5C32, 0xF200, 0x5C80, 0xF200, 0x0438, 0xF243, 0x0014, 0xF24C, 0x0000, 0xFFFC, 0xF24C, 0x000F, 0x0010, 0xF27C, 0x0014], 7, |c, _| {
        c.d[3] = 0x1234_5678;
        c.d[4] = 2;
    });
    // (the first FDBcc branches to itself until D4 runs out)
    assert_eq!((c.d[3], c.d[4]), (0x1234_56FF, 0xFFFF));
    let _ = b;
}

#[test]
fn fmovem_keeps_the_registers_in_order() {
    // FMOVEM.X FP1/FP3/FP7,-(A7); FMOVEM.X (A7)+,FP4-FP6; FMOVEM.L FPCR/FPIAR,-(A7)
    let (c, b) = run(&[0xF227, 0xE08A, 0xF21F, 0xD00E, 0xF227, 0xB400], 3, |c, _| {
        let f = c.fpu.as_mut().unwrap();
        for i in 0..8 {
            f.fp[i] = Fp { se: i as u16, m: i as u64 };
        }
        (f.fpcr, f.fpiar) = (0x10, 0x1234);
    });
    let f = c.fpu.as_ref().unwrap();
    assert_eq!([4, 5, 6].map(|i| f.fp[i].m), [1, 3, 7]);
    assert_eq!((c.a[7], b.r32(0x7FF8), b.r32(0x7FFC)), (0x7FF8, 0x10, 0x1234));
    // the list in D1
    let (c, _) = run(&[0xF210, 0xF810], 1, |c, _| {
        c.d[1] = 0x81;
        c.a[0] = 0x4000;
    });
    assert_eq!((c.pc, c.a[0]), (0x1004, 0x4000));
}

#[test]
fn an_enabled_exception_comes_before_the_next_instruction() {
    // FMOVE.L #DZ,FPCR; FMOVECR 1,FP0; FDIV.W #0,FP0; NOP; FNOP
    let prog = [0xF23C, 0x9000, 0, 0x0400, 0xF200, 0x5C32, 0xF23C, 0x5020, 0, 0x4E71, 0xF280, 0];
    let (c, b) = run(&prog, 5, |_, _| {});
    assert_eq!(c.pc, 0x2000 + 0x10 * 50);
    // format 0 with the address of the FNOP; FP0 as it was
    assert_eq!((b.r32(0x7FFA), b.r16(0x7FFE)), (0x1014, 50 * 4));
    assert_eq!((reg(&c, 0), c.fpu.as_ref().unwrap().fpiar), (1.0, 0x100C));
    // not enabled: infinity, and it goes on
    let (c, _) = run(&[&[0x4E71; 4], &prog[4..]].concat(), 8, |_, _| {});
    assert_eq!((c.pc, reg(&c, 0), fpsr(&c)), (0x1018, f64::INFINITY, 0x0200_0410));
    // to memory: after the instruction, in a frame of format 9
    let (c, b) = run(&[0xF23C, 0x9000, 0, 0x2000, 0xF200, 0x5C3F, 0xF210, 0x6000], 3, |c, _| c.a[0] = 0x4000);
    assert_eq!((c.pc, c.a[7]), (0x2000 + 0x10 * 52, 0x8000 - 20));
    assert_eq!((b.r32(0x4000), b.r32(0x7FEE), b.r16(0x7FF2), b.r32(0x7FF4)), (0x7FFF_FFFF, 0x1010, 0x9000 | 52 * 4, 0x100C));
}

#[test]
fn the_state_is_saved_and_restored() {
    // after a reset: a null frame
    let (c, b) = run(&[0xF327], 1, |_, b| b.w32(0x7FFC, 1));
    assert_eq!((c.a[7], b.r32(0x7FFC)), (0x7FFC, 0));
    // an exception that waits goes with the frame: FMOVE.W #0 / FDIV / FSAVE / FNOP
    let prog = [0xF23C, 0x9000, 0, 0x0400, 0xF200, 0x5C32, 0xF23C, 0x5020, 0, 0xF327, 0xF280, 0, 0xF35F, 0xF280, 0];
    let (c, b) = run(&prog, 5, |_, _| {});
    assert_eq!((c.pc, c.a[7], b.r32(0x7FC4), b.r32(0x7FFC)), (0x1018, 0x7FC4, 0x1F38_0000, 0x7000_0000));
    let (c, _) = run(&prog, 7, |_, _| {});
    assert_eq!((c.pc, c.a[7]), (0x2000 + 0x10 * 50, 0x7FF8));
    // the handler's way: FSAVE, set the bit, FRESTORE
    let (c, _) = run(&[&prog[..10], &[0x08EF, 3, 0x38, 0xF35F, 0xF280, 0]].concat(), 7, |_, _| {});
    assert_eq!((c.pc, c.a[7]), (0x1020, 0x8000));
    // a null frame: as after a reset; an unknown one: the format error
    let (c, _) = run(&[0xF200, 0x5C32, 0x42A7, 0xF35F], 3, |_, _| {});
    assert!(c.fpu.as_ref().unwrap().fp[0].is_nan());
    let (c, _) = run(&[0xF35F], 1, |c, b| {
        c.a[7] = 0x4000;
        b.w32(0x4000, 0x4041_0000);
    });
    assert_eq!(c.pc, 0x2000 + 0x10 * 14);
    // not for user programs
    let (c, _) = run(&[0xF310], 1, |c, _| c.set_sr(0));
    assert_eq!(c.pc, 0x2000 + 0x10 * 8);
}

#[test]
fn a_bus_error_undoes_the_instruction() {
    let (c, _) = run(&[0xF200, 0x5C32, 0xF218, 0xD0C0], 2, |c, _| c.a[0] = 0x80_0000 - 12);
    let f = c.fpu.as_ref().unwrap();
    assert_eq!((c.pc, c.a[0], f.fp[0]), (0x2020, 0x7F_FFF4, Fp::ONE));
    assert_eq!(f.fp[1], Fp::NAN);
}

#[test]
fn without_an_fpu_it_is_line_f() {
    for op in [0xF200, 0xF280, 0xF310, 0xF240] {
        let (mut c, mut b) = cpu(&[op, 0]);
        c.step(&mut b);
        assert_eq!((c.pc, b.r32(0x7FFA)), (0x2000 + 0x10 * 11, 0x1000), "{:04X}", op);
    }
}

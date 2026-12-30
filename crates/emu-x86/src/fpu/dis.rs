//! The x87 instructions' names.

/// Without a memory operand; `m` is the ModR/M byte. None: no instruction.
pub fn register(op: u8, m: u8) -> Option<String> {
    let i = m & 7;
    let k = (m >> 3) & 7;
    const D9: [&str; 32] = [
        "FCHS", "FABS", "", "", "FTST", "FXAM", "", "", "FLD1", "FLDL2T", "FLDL2E", "FLDPI", "FLDLG2", "FLDLN2", "FLDZ", "", //
        "F2XM1", "FYL2X", "FPTAN", "FPATAN", "FXTRACT", "FPREM1", "FDECSTP", "FINCSTP", "FPREM", "FYL2XP1", "FSQRT", "FSINCOS", "FRNDINT", "FSCALE", "FSIN", "FCOS",
    ];
    let one = |n: &str| Some(format!("{} ST({})", n, i));
    match (op, k) {
        (0xD8, _) => Some(format!("{} ST,ST({})", ARITH[k as usize], i)),
        (0xDC | 0xDE, 0 | 1 | 4..=7) => {
            // (the reversed ones are the other way round here)
            let n = ARITH[(if k >= 4 { k ^ 1 } else { k }) as usize];
            Some(format!("{}{} ST({}),ST", n, if op == 0xDE { "P" } else { "" }, i))
        }
        (0xDE, 3) if i == 1 => Some("FCOMPP".into()),
        (0xDA, 5) if i == 1 => Some("FUCOMPP".into()),
        (0xD9, 0) => one("FLD"),
        (0xD9, 1) => one("FXCH"),
        (0xD9, 2) if i == 0 => Some("FNOP".into()),
        (0xD9, 4..=7) => Some(D9[(m - 0xE0) as usize].to_string()).filter(|s| !s.is_empty()),
        (0xDB, 4) => ["FNENI", "FNDISI", "FNCLEX", "FNINIT", "FNSETPM"].get(i as usize).map(|s| s.to_string()),
        (0xDD, 0) => one("FFREE"),
        (0xDD, 2) => one("FST"),
        (0xDD, 3) => one("FSTP"),
        (0xDD, 4) => one("FUCOM"),
        (0xDD, 5) => one("FUCOMP"),
        (0xDF, 4) if i == 0 => Some("FNSTSW AX".into()),
        _ => None,
    }
}

const ARITH: [&str; 8] = ["FADD", "FMUL", "FCOM", "FCOMP", "FSUB", "FSUBR", "FDIV", "FDIVR"];

/// With one: the name and the operand's size.
pub fn memory(op: u8, k: u8) -> Option<(String, &'static str)> {
    const SIZE: [&str; 4] = ["DWORD PTR ", "DWORD PTR ", "QWORD PTR ", "WORD PTR "];
    let kind = (op >> 1) & 3;
    let int = kind & 1 != 0;
    let size = SIZE[kind as usize];
    let fi = |n: &str| if int { format!("FI{}", &n[1..]) } else { n.to_string() };
    if op & 1 == 0 {
        return Some((fi(ARITH[k as usize]), size));
    }
    Some(match (op, k) {
        (_, 0) => (fi("FLD"), size),
        (_, 2) => (fi("FST"), size),
        (_, 3) => (fi("FSTP"), size),
        (0xD9, 4) => ("FLDENV".into(), ""),
        (0xD9, 5) => ("FLDCW".into(), "WORD PTR "),
        (0xD9, 6) => ("FNSTENV".into(), ""),
        (0xD9, 7) => ("FNSTCW".into(), "WORD PTR "),
        (0xDB, 5) => ("FLD".into(), "TBYTE PTR "),
        (0xDB, 7) => ("FSTP".into(), "TBYTE PTR "),
        (0xDD, 4) => ("FRSTOR".into(), ""),
        (0xDD, 6) => ("FNSAVE".into(), ""),
        (0xDD, 7) => ("FNSTSW".into(), "WORD PTR "),
        (0xDF, 4) => ("FBLD".into(), "TBYTE PTR "),
        (0xDF, 5) => ("FILD".into(), "QWORD PTR "),
        (0xDF, 6) => ("FBSTP".into(), "TBYTE PTR "),
        (0xDF, 7) => ("FISTP".into(), "QWORD PTR "),
        _ => return None,
    })
}

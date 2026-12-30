//! MC68000 and MC68030 disassembler (Motorola syntax) for the debugger.

use emu_core::debug::{Insn, InsnKind};

struct R<'a> {
    rd: &'a mut dyn FnMut(u32) -> u8,
    pc: u32,
    bytes: Vec<u8>,
    /// The 68020's and 68030's instructions too.
    adv: bool,
}

impl R<'_> {
    fn w(&mut self) -> u32 {
        let hi = (self.rd)(self.pc & 0xFF_FFFF);
        let lo = (self.rd)((self.pc + 1) & 0xFF_FFFF);
        self.bytes.extend_from_slice(&[hi, lo]);
        self.pc = self.pc.wrapping_add(2);
        u16::from_be_bytes([hi, lo]) as u32
    }
    fn l(&mut self) -> u32 {
        let hi = self.w();
        (hi << 16) | self.w()
    }
}

const CC: [&str; 16] = ["T", "F", "HI", "LS", "CC", "CS", "NE", "EQ", "VC", "VS", "PL", "MI", "GE", "LT", "GT", "LE"];

fn sz_suffix(s: u32) -> &'static str {
    match s {
        0 => ".B",
        1 => ".W",
        _ => ".L",
    }
}

fn hex(v: u32) -> String {
    if v < 10 { format!("{}", v) } else { format!("${:X}", v) }
}

fn shex(v: i32) -> String {
    if v < 0 { format!("-{}", hex(v.unsigned_abs())) } else { hex(v as u32) }
}

/// An operand: mode, register, size (0 b 1 w 2 l) for the immediate.
fn ea(r: &mut R, mode: u32, reg: u32, sz: u32, target: &mut Option<u32>) -> String {
    match mode {
        0 => format!("D{}", reg),
        1 => format!("A{}", reg),
        2 => format!("(A{})", reg),
        3 => format!("(A{})+", reg),
        4 => format!("-(A{})", reg),
        5 => {
            let d = r.w() as u16 as i16 as i32;
            format!("{}(A{})", shex(d), reg)
        }
        6 => {
            let e = r.w();
            if r.adv && e & 0x100 != 0 {
                return full(r, e, &format!("A{}", reg), None);
            }
            format!("{}(A{},{})", shex(e as u8 as i8 as i32), reg, idx(r, e))
        }
        _ => match reg {
            0 => {
                let a = r.w() as u16 as i16 as i32 as u32 & 0xFF_FFFF;
                *target = Some(a);
                format!("(${:X}).W", a)
            }
            1 => {
                let a = r.l();
                *target = Some(a & 0xFF_FFFF);
                format!("(${:X}).L", a)
            }
            2 => {
                let base = r.pc;
                let d = r.w() as u16 as i16 as i32;
                let a = base.wrapping_add(d as u32) & 0xFF_FFFF;
                *target = Some(a);
                format!("${:X}(PC)", a)
            }
            3 => {
                let base = r.pc;
                let e = r.w();
                if r.adv && e & 0x100 != 0 {
                    return full(r, e, "PC", Some(base));
                }
                let a = base.wrapping_add(e as u8 as i8 as i32 as u32) & 0xFF_FFFF;
                format!("${:X}(PC,{})", a, idx(r, e))
            }
            4 => {
                let v = match sz {
                    0 => r.w() & 0xFF,
                    1 => r.w(),
                    _ => r.l(),
                };
                format!("#{}", hex(v))
            }
            _ => "?".into(),
        },
    }
}

fn idx(r: &R, e: u32) -> String {
    let scale = if r.adv { ["", "*2", "*4", "*8"][((e >> 9) & 3) as usize] } else { "" };
    format!("{}{}{}", reg_name(e >> 12), if e & 0x800 != 0 { ".L" } else { ".W" }, scale)
}

/// D0-D7, A0-A7 from four bits.
fn reg_name(n: u32) -> String {
    format!("{}{}", if n & 8 != 0 { "A" } else { "D" }, n & 7)
}

/// A full extension word: (bd,An,Xn), ([bd,An],Xn,od), ([bd,An,Xn],od).
fn full(r: &mut R, e: u32, base: &str, pc: Option<u32>) -> String {
    let disp = |r: &mut R, size: u32| match size {
        2 => Some(r.w() as u16 as i16 as i32),
        3 => Some(r.l() as i32),
        _ => None,
    };
    let bd = disp(r, (e >> 4) & 3);
    let od = disp(r, e & 3);
    let mut inner = vec![];
    match (pc, bd) {
        (Some(pc), _) if e & 0x80 == 0 => inner.push(format!("${:X}", pc.wrapping_add(bd.unwrap_or(0) as u32) & 0xFF_FFFF)),
        (_, Some(d)) => inner.push(shex(d)),
        _ => {}
    }
    if e & 0x80 == 0 {
        inner.push(base.to_string());
    }
    let x = if e & 0x40 == 0 { Some(idx(r, e)) } else { None };
    let mut outer = vec![];
    if e & 3 == 0 {
        outer = inner;
        outer.extend(x);
    } else {
        if e & 4 == 0 {
            inner.extend(x);
            outer.push(format!("[{}]", inner.join(",")));
        } else {
            outer.push(format!("[{}]", inner.join(",")));
            outer.extend(x);
        }
        outer.extend(od.map(shex));
    }
    format!("({})", outer.join(","))
}

/// The instructions the 68020 and 68030 add; None: as on the 68000.
fn advanced(r: &mut R, op: u32, kind: &mut InsnKind, target: &mut Option<u32>) -> Option<String> {
    let (mode, reg, rx, size) = ((op >> 3) & 7, op & 7, (op >> 9) & 7, (op >> 6) & 3);
    let t = &mut None;
    let pair = |a: u32, b: u32, join: bool| if join { format!("D{}:D{}", a, b) } else { format!("D{}", b) };
    Some(match op >> 12 {
        0x0 if op & 0x100 == 0 && size == 3 && rx < 3 => {
            let e = r.w();
            let n = if e & 0x800 != 0 { "CHK2" } else { "CMP2" };
            format!("{}{} {},{}", n, sz_suffix(rx), ea(r, mode, reg, rx, t), reg_name(e >> 12))
        }
        0x0 if op == 0x0CFC || op == 0x0EFC => {
            let (a, b) = (r.w(), r.w());
            let s = if op == 0x0CFC { ".W" } else { ".L" };
            format!("CAS2{} D{}:D{},D{}:D{},({}):({})", s, a & 7, b & 7, (a >> 6) & 7, (b >> 6) & 7, reg_name(a >> 12), reg_name(b >> 12))
        }
        0x0 if op & 0x100 == 0 && size == 3 && rx > 4 => {
            let e = r.w();
            format!("CAS{} D{},D{},{}", sz_suffix(rx - 5), e & 7, (e >> 6) & 7, ea(r, mode, reg, rx - 5, t))
        }
        0x0 if op & 0xF00 == 0xE00 => {
            let e = r.w();
            let m = ea(r, mode, reg, size, t);
            let g = reg_name(e >> 12);
            if e & 0x800 != 0 { format!("MOVES{} {},{}", sz_suffix(size), g, m) } else { format!("MOVES{} {},{}", sz_suffix(size), m, g) }
        }
        0x4 if op & 0xFF8 == 0x9C0 => format!("EXTB.L D{}", reg),
        0x4 if op & 0x1C0 == 0x100 => format!("CHK.L {},D{}", ea(r, mode, reg, 2, t), rx),
        0x4 if op & 0xFC0 == 0x2C0 => format!("MOVE CCR,{}", ea(r, mode, reg, 1, t)),
        0x4 if op & 0xFF8 == 0x808 => format!("LINK.L A{},#{}", reg, shex(r.l() as i32)),
        0x4 if op & 0xFF8 == 0x848 => format!("BKPT #{}", reg),
        0x4 if op & 0xF80 == 0xC00 => {
            let e = r.w();
            let m = ea(r, mode, reg, 2, t);
            let (lo, hi, wide) = ((e >> 12) & 7, e & 7, e & 0x400 != 0);
            let s = if e & 0x800 != 0 { "S" } else { "U" };
            if size == 0 {
                format!("MUL{}.L {},{}", s, m, pair(hi, lo, wide))
            } else {
                format!("DIV{}{}.L {},{}", s, if !wide && lo != hi { "L" } else { "" }, m, pair(hi, lo, wide || lo != hi))
            }
        }
        0x4 if op == 0x4E74 => {
            *kind = InsnKind::Ret;
            format!("RTD #{}", shex(r.w() as u16 as i16 as i32))
        }
        0x4 if op & 0xFFFE == 0x4E7A => {
            let e = r.w();
            let c = match e & 0xFFF {
                0 => "SFC".into(),
                1 => "DFC".into(),
                2 => "CACR".into(),
                0x800 => "USP".into(),
                0x801 => "VBR".into(),
                0x802 => "CAAR".into(),
                0x803 => "MSP".into(),
                0x804 => "ISP".into(),
                n => format!("${:X}", n),
            };
            let g = reg_name(e >> 12);
            if op & 1 != 0 { format!("MOVEC {},{}", g, c) } else { format!("MOVEC {},{}", c, g) }
        }
        0x5 if size == 3 && mode == 7 && (2..=4).contains(&reg) => {
            let cc = CC[((op >> 8) & 15) as usize];
            match reg {
                2 => format!("TRAP{}.W #{}", cc, hex(r.w())),
                3 => format!("TRAP{}.L #{}", cc, hex(r.l())),
                _ => format!("TRAP{}", cc),
            }
        }
        0x6 if op & 0xFF == 0xFF => {
            let base = r.pc;
            let a = base.wrapping_add(r.l()) & 0xFF_FFFF;
            *target = Some(a);
            let (k, n) = match (op >> 8) & 15 {
                0 => (InsnKind::Jump, "RA"),
                1 => (InsnKind::Call, "SR"),
                c => (InsnKind::CondJump, CC[c as usize]),
            };
            *kind = k;
            format!("B{}.L ${:X}", n, a)
        }
        0x8 if op & 0x1F0 == 0x140 || op & 0x1F0 == 0x180 => {
            let adj = hex(r.w());
            let n = if op & 0x40 != 0 { "PACK" } else { "UNPK" };
            if mode == 0 { format!("{} D{},D{},#{}", n, reg, rx, adj) } else { format!("{} -(A{}),-(A{}),#{}", n, reg, rx, adj) }
        }
        0xE if op & 0x8C0 == 0x8C0 => {
            let e = r.w();
            let n = ["BFTST", "BFEXTU", "BFCHG", "BFEXTS", "BFCLR", "BFFFO", "BFSET", "BFINS"][((op >> 8) & 7) as usize];
            let m = ea(r, mode, reg, 2, t);
            let o = if e & 0x800 != 0 { format!("D{}", (e >> 6) & 7) } else { format!("{}", (e >> 6) & 31) };
            let w = if e & 0x20 != 0 { format!("D{}", e & 7) } else { format!("{}", ((e + 31) & 31) + 1) };
            let f = format!("{}{{{}:{}}}", m, o, w);
            let d = (e >> 12) & 7;
            match n {
                "BFINS" => format!("{} D{},{}", n, d, f),
                "BFEXTU" | "BFEXTS" | "BFFFO" => format!("{} {},D{}", n, f, d),
                _ => format!("{} {}", n, f),
            }
        }
        0xF if op & 0xFC0 == 0 => {
            let e = r.w();
            let name = match (e >> 13, (e >> 10) & 7) {
                (0, 2) => "TT0",
                (0, 3) => "TT1",
                (2, 0) => "TC",
                (2, 2) => "SRP",
                (2, 3) => "CRP",
                (3, 0) => "MMUSR",
                (1, 1) => return Some("PFLUSHA".into()),
                (1, 0) => return Some(format!("PLOAD {}", ea(r, mode, reg, 2, t))),
                (1, _) => return Some(if (e >> 10) & 7 == 6 { format!("PFLUSH {}", ea(r, mode, reg, 2, t)) } else { "PFLUSH".into() }),
                (4, _) => return Some(format!("PTEST {}", ea(r, mode, reg, 2, t))),
                _ => "?",
            };
            let m = ea(r, mode, reg, 2, t);
            if e & 0x200 != 0 { format!("PMOVE {},{}", name, m) } else { format!("PMOVE {},{}", m, name) }
        }
        0xF if op & 0xE00 == 0x200 => return fpu(r, op, kind, t),
        _ => return None,
    })
}

const FCOND: [&str; 32] = [
    "F", "EQ", "OGT", "OGE", "OLT", "OLE", "OGL", "OR", "UN", "UEQ", "UGT", "UGE", "ULT", "ULE", "NE", "T", //
    "SF", "SEQ", "GT", "GE", "LT", "LE", "GL", "GLE", "NGLE", "NGL", "NLE", "NLT", "NGE", "NGT", "SNE", "ST",
];

/// The names of the MC68882's operations; None: no instruction.
fn fpu_name(n: u32) -> Option<&'static str> {
    const NAMES: [&str; 0x3B] = [
        "FMOVE", "FINT", "FSINH", "FINTRZ", "FSQRT", "", "FLOGNP1", "", "FETOXM1", "FTANH", "FATAN", "", "FASIN", "FATANH", "FSIN", "FTAN", //
        "FETOX", "FTWOTOX", "FTENTOX", "", "FLOGN", "FLOG10", "FLOG2", "", "FABS", "FCOSH", "FNEG", "", "FACOS", "FCOS", "FGETEXP", "FGETMAN", //
        "FDIV", "FMOD", "FADD", "FMUL", "FSGLDIV", "FREM", "FSCALE", "FSGLMUL", "FSUB", "", "", "", "", "", "", "", //
        "FSINCOS", "FSINCOS", "FSINCOS", "FSINCOS", "FSINCOS", "FSINCOS", "FSINCOS", "FSINCOS", "FCMP", "", "FTST",
    ];
    NAMES.get(n as usize).copied().filter(|s| !s.is_empty())
}

/// Coprocessor 1: the MC68882.
fn fpu(r: &mut R, op: u32, kind: &mut InsnKind, t: &mut Option<u32>) -> Option<String> {
    let (mode, reg) = ((op >> 3) & 7, op & 7);
    // an operand of long words (`n` of them when it is in the instruction)
    let long = |r: &mut R, n: u32, t: &mut Option<u32>| {
        if (mode, reg) == (7, 4) { format!("#${}", (0..n).map(|_| format!("{:08X}", r.l())).collect::<String>()) } else { ea(r, mode, reg, 2, t) }
    };
    // the list from FP0 at bit 7
    let regs = |m: u32| (0..8).filter(|i| m & (0x80 >> i) != 0).map(|i| format!("FP{}", i)).collect::<Vec<_>>().join("/");
    let base = r.pc;
    Some(match (op >> 6) & 7 {
        0 => {
            let e = r.w();
            let (x, y) = ((e >> 10) & 7, (e >> 7) & 7);
            let size = ["L", "S", "X", "P", "W", "D", "B", "P"][x as usize];
            match e >> 13 {
                0 | 2 => {
                    if e >> 13 == 2 && x == 7 {
                        return Some(format!("FMOVECR #{},FP{}", hex(e & 0x7F), y));
                    }
                    let name = fpu_name(e & 0x7F)?;
                    let src = match (e >> 13, x) {
                        (0, _) => format!("FP{}", x),
                        (_, 0 | 1) => long(r, 1, t),
                        (_, 2 | 3) => long(r, 3, t),
                        (_, 5) => long(r, 2, t),
                        _ => ea(r, mode, reg, (x == 4) as u32, t),
                    };
                    let size = if e >> 13 == 0 { "X" } else { size };
                    match e & 0x7F {
                        0x30..=0x37 => format!("{}.{} {},FP{}:FP{}", name, size, src, e & 7, y),
                        0x3A => format!("{}.{} {}", name, size, src),
                        _ => format!("{}.{} {},FP{}", name, size, src, y),
                    }
                }
                3 => {
                    let k = match x {
                        3 => format!("{{#{}}}", ((e << 25) as i32) >> 25),
                        7 => format!("{{D{}}}", (e >> 4) & 7),
                        _ => String::new(),
                    };
                    format!("FMOVE.{} FP{},{}{}", size, y, ea(r, mode, reg, 2, t), k)
                }
                4 | 5 => {
                    let list = [(4, "FPCR"), (2, "FPSR"), (1, "FPIAR")].iter().filter(|c| x & c.0 != 0).map(|c| c.1).collect::<Vec<_>>().join("/");
                    let name = if x.count_ones() > 1 { "FMOVEM.L" } else { "FMOVE.L" };
                    let m = long(r, x.count_ones(), t);
                    if e & 0x2000 != 0 { format!("{} {},{}", name, list, m) } else { format!("{} {},{}", name, m, list) }
                }
                6 | 7 => {
                    let list = match e & 0x1800 {
                        0x0800 | 0x1800 => format!("D{}", (e >> 4) & 7),
                        0 => regs((e as u8).reverse_bits() as u32),
                        _ => regs(e & 0xFF),
                    };
                    let m = ea(r, mode, reg, 2, t);
                    if e & 0x2000 != 0 { format!("FMOVEM.X {},{}", list, m) } else { format!("FMOVEM.X {},{}", m, list) }
                }
                _ => return None,
            }
        }
        1 => {
            let c = *FCOND.get(r.w() as usize & 0x3F)?;
            let base = r.pc;
            match (mode, reg) {
                (1, _) => {
                    let a = base.wrapping_add(r.w() as u16 as i16 as u32) & 0xFF_FFFF;
                    *kind = InsnKind::CondJump;
                    *t = Some(a);
                    format!("FDB{} D{},${:X}", c, reg, a)
                }
                (7, 2) => format!("FTRAP{}.W #{}", c, hex(r.w())),
                (7, 3) => format!("FTRAP{}.L #{}", c, hex(r.l())),
                (7, 4) => format!("FTRAP{}", c),
                _ => format!("FS{} {}", c, ea(r, mode, reg, 0, t)),
            }
        }
        n @ (2 | 3) => {
            let c = *FCOND.get(op as usize & 0x3F)?;
            let d = if n == 3 { r.l() } else { r.w() as u16 as i16 as u32 };
            if op == 0xF280 && d == 0 {
                return Some("FNOP".into());
            }
            let a = base.wrapping_add(d) & 0xFF_FFFF;
            *kind = InsnKind::CondJump;
            *t = Some(a);
            format!("FB{}.{} ${:X}", c, if n == 3 { "L" } else { "W" }, a)
        }
        4 => format!("FSAVE {}", ea(r, mode, reg, 2, t)),
        5 => format!("FRESTORE {}", ea(r, mode, reg, 2, t)),
        _ => return None,
    })
}

fn reglist(mask: u32, predec: bool) -> String {
    let m = if predec { (0..16).fold(0, |acc, i| acc | (((mask >> i) & 1) << (15 - i))) } else { mask };
    let mut out = vec![];
    let mut i = 0;
    while i < 16 {
        if m & (1 << i) != 0 {
            let s = i;
            while i + 1 < 16 && m & (1 << (i + 1)) != 0 && (i + 1) / 8 == s / 8 {
                i += 1;
            }
            let name = |k: u32| format!("{}{}", if k < 8 { "D" } else { "A" }, k & 7);
            out.push(if i > s { format!("{}-{}", name(s), name(i)) } else { name(s) });
        }
        i += 1;
    }
    out.join("/")
}

pub fn disasm(addr: u32, rd: &mut dyn FnMut(u32) -> u8) -> Insn {
    disasm_for(false, addr, rd)
}

pub fn disasm_030(addr: u32, rd: &mut dyn FnMut(u32) -> u8) -> Insn {
    disasm_for(true, addr, rd)
}

fn disasm_for(adv: bool, addr: u32, rd: &mut dyn FnMut(u32) -> u8) -> Insn {
    let mut r = R { rd, pc: addr, bytes: vec![], adv };
    let mut kind = InsnKind::Normal;
    let mut target = None;
    let op = r.w();
    if adv {
        if let Some(text) = advanced(&mut r, op, &mut kind, &mut target) {
            return Insn { addr, len: r.bytes.len() as u32, text, bytes: r.bytes, kind, target };
        }
    }
    let mode = (op >> 3) & 7;
    let reg = op & 7;
    let rx = (op >> 9) & 7;
    let size = (op >> 6) & 3;
    let mut t = None;
    let text: String = match op >> 12 {
        0x0 => {
            if op & 0x100 != 0 {
                if mode == 1 {
                    let d = r.w() as u16 as i16 as i32;
                    let s = if op & 0x40 != 0 { ".L" } else { ".W" };
                    if op & 0x80 != 0 {
                        format!("MOVEP{} D{},{}(A{})", s, rx, shex(d), reg)
                    } else {
                        format!("MOVEP{} {}(A{}),D{}", s, shex(d), reg, rx)
                    }
                } else {
                    let n = ["BTST", "BCHG", "BCLR", "BSET"][size as usize];
                    format!("{} D{},{}", n, rx, ea(&mut r, mode, reg, 0, &mut t))
                }
            } else if rx == 4 {
                let n = ["BTST", "BCHG", "BCLR", "BSET"][size as usize];
                let b = r.w() & 0xFF;
                format!("{} #{},{}", n, b, ea(&mut r, mode, reg, 0, &mut t))
            } else {
                let n = ["ORI", "ANDI", "SUBI", "ADDI", "?", "EORI", "CMPI", "?"][rx as usize];
                if size == 3 || n == "?" {
                    "DC.W".to_string() + &format!(" ${:04X}", op)
                } else if mode == 7 && reg == 4 {
                    let v = r.w();
                    format!("{} #{},{}", n, hex(if size == 0 { v & 0xFF } else { v }), if size == 0 { "CCR" } else { "SR" })
                } else {
                    let imm = match size {
                        0 => r.w() & 0xFF,
                        1 => r.w(),
                        _ => r.l(),
                    };
                    format!("{}{} #{},{}", n, sz_suffix(size), hex(imm), ea(&mut r, mode, reg, size, &mut t))
                }
            }
        }
        0x1..=0x3 => {
            let sz = match op >> 12 {
                1 => 0,
                3 => 1,
                _ => 2,
            };
            let src = ea(&mut r, mode, reg, sz, &mut t);
            let dmode = (op >> 6) & 7;
            let dst = ea(&mut r, dmode, rx, sz, &mut t);
            format!("{}{} {},{}", if dmode == 1 { "MOVEA" } else { "MOVE" }, sz_suffix(sz), src, dst)
        }
        0x4 => dis4(&mut r, op, &mut kind, &mut target, &mut t),
        0x5 => {
            if size == 3 {
                let cc = CC[((op >> 8) & 15) as usize];
                if mode == 1 {
                    let base = r.pc;
                    let d = r.w() as u16 as i16 as i32;
                    let a = base.wrapping_add(d as u32) & 0xFF_FFFF;
                    target = Some(a);
                    kind = InsnKind::CondJump;
                    format!("DB{} D{},${:X}", if cc == "F" { "RA" } else { cc }, reg, a)
                } else {
                    format!("S{} {}", cc, ea(&mut r, mode, reg, 0, &mut t))
                }
            } else {
                let q = if rx == 0 { 8 } else { rx };
                format!("{}{} #{},{}", if op & 0x100 != 0 { "SUBQ" } else { "ADDQ" }, sz_suffix(size), q, ea(&mut r, mode, reg, size, &mut t))
            }
        }
        0x6 => {
            let cc = (op >> 8) & 15;
            let base = r.pc;
            let mut d = op as u8 as i8 as i32;
            let mut s = ".S";
            if d == 0 {
                d = r.w() as u16 as i16 as i32;
                s = ".W";
            }
            let a = base.wrapping_add(d as u32) & 0xFF_FFFF;
            target = Some(a);
            let n = match cc {
                0 => {
                    kind = InsnKind::Jump;
                    "BRA".to_string()
                }
                1 => {
                    kind = InsnKind::Call;
                    "BSR".to_string()
                }
                c => {
                    kind = InsnKind::CondJump;
                    format!("B{}", CC[c as usize])
                }
            };
            format!("{}{} ${:X}", n, s, a)
        }
        0x7 => format!("MOVEQ #{},D{}", shex(op as u8 as i8 as i32), rx),
        0x8 | 0xC => {
            let opm = (op >> 6) & 7;
            let line_c = op >> 12 == 0xC;
            if opm == 3 || opm == 7 {
                let n = match (line_c, opm == 7) {
                    (false, false) => "DIVU",
                    (false, true) => "DIVS",
                    (true, false) => "MULU",
                    (true, true) => "MULS",
                };
                format!("{}.W {},D{}", n, ea(&mut r, mode, reg, 1, &mut t), rx)
            } else if opm == 4 && mode < 2 {
                let n = if line_c { "ABCD" } else { "SBCD" };
                if mode == 0 { format!("{} D{},D{}", n, reg, rx) } else { format!("{} -(A{}),-(A{})", n, reg, rx) }
            } else if line_c && opm == 5 && mode < 2 {
                if mode == 0 { format!("EXG D{},D{}", rx, reg) } else { format!("EXG A{},A{}", rx, reg) }
            } else if line_c && opm == 6 && mode == 1 {
                format!("EXG D{},A{}", rx, reg)
            } else {
                let n = if line_c { "AND" } else { "OR" };
                let e = ea(&mut r, mode, reg, opm & 3, &mut t);
                if opm & 4 != 0 { format!("{}{} D{},{}", n, sz_suffix(opm & 3), rx, e) } else { format!("{}{} {},D{}", n, sz_suffix(opm & 3), e, rx) }
            }
        }
        0x9 | 0xD => {
            let opm = (op >> 6) & 7;
            let n = if op >> 12 == 0xD { "ADD" } else { "SUB" };
            if opm == 3 || opm == 7 {
                let s = if opm == 7 { 2 } else { 1 };
                format!("{}A{} {},A{}", n, sz_suffix(s), ea(&mut r, mode, reg, s, &mut t), rx)
            } else if opm >= 4 && mode < 2 {
                if mode == 0 { format!("{}X{} D{},D{}", n, sz_suffix(opm & 3), reg, rx) } else { format!("{}X{} -(A{}),-(A{})", n, sz_suffix(opm & 3), reg, rx) }
            } else {
                let e = ea(&mut r, mode, reg, opm & 3, &mut t);
                if opm & 4 != 0 { format!("{}{} D{},{}", n, sz_suffix(opm & 3), rx, e) } else { format!("{}{} {},D{}", n, sz_suffix(opm & 3), e, rx) }
            }
        }
        0xA => {
            kind = InsnKind::Call;
            format!("LINEA ${:04X}", op)
        }
        0xB => {
            let opm = (op >> 6) & 7;
            if opm == 3 || opm == 7 {
                let s = if opm == 7 { 2 } else { 1 };
                format!("CMPA{} {},A{}", sz_suffix(s), ea(&mut r, mode, reg, s, &mut t), rx)
            } else if opm < 4 {
                format!("CMP{} {},D{}", sz_suffix(opm), ea(&mut r, mode, reg, opm, &mut t), rx)
            } else if mode == 1 {
                format!("CMPM{} (A{})+,(A{})+", sz_suffix(opm & 3), reg, rx)
            } else {
                format!("EOR{} D{},{}", sz_suffix(opm & 3), rx, ea(&mut r, mode, reg, opm & 3, &mut t))
            }
        }
        0xE => {
            let names = ["AS", "LS", "ROX", "RO"];
            let dir = if op & 0x100 != 0 { "L" } else { "R" };
            if size == 3 {
                format!("{}{}.W {}", names[((op >> 9) & 3) as usize], dir, ea(&mut r, mode, reg, 1, &mut t))
            } else {
                let n = names[((op >> 3) & 3) as usize];
                let cnt = if op & 0x20 != 0 { format!("D{}", rx) } else { format!("#{}", if rx == 0 { 8 } else { rx }) };
                format!("{}{}{} {},D{}", n, dir, sz_suffix(size), cnt, reg)
            }
        }
        _ => {
            // Human68k's DOS calls are line F words
            kind = InsnKind::Call;
            format!("LINEF ${:04X}", op)
        }
    };
    if target.is_none() && matches!(kind, InsnKind::Jump | InsnKind::Call) {
        target = t;
    }
    let len = r.bytes.len() as u32;
    Insn { addr, len, text, bytes: r.bytes, kind, target }
}

fn dis4(r: &mut R, op: u32, kind: &mut InsnKind, target: &mut Option<u32>, t: &mut Option<u32>) -> String {
    let mode = (op >> 3) & 7;
    let reg = op & 7;
    let rx = (op >> 9) & 7;
    let size = (op >> 6) & 3;
    if op & 0x100 != 0 {
        return if op & 0x40 != 0 {
            format!("LEA {},A{}", ea(r, mode, reg, 2, t), rx)
        } else {
            format!("CHK.W {},D{}", ea(r, mode, reg, 1, t), rx)
        };
    }
    match (op >> 8) & 0xF {
        0x0 if size == 3 => format!("MOVE SR,{}", ea(r, mode, reg, 1, t)),
        0x0 => format!("NEGX{} {}", sz_suffix(size), ea(r, mode, reg, size, t)),
        0x2 => format!("CLR{} {}", sz_suffix(size), ea(r, mode, reg, size, t)),
        0x4 if size == 3 => format!("MOVE {},CCR", ea(r, mode, reg, 1, t)),
        0x4 => format!("NEG{} {}", sz_suffix(size), ea(r, mode, reg, size, t)),
        0x6 if size == 3 => format!("MOVE {},SR", ea(r, mode, reg, 1, t)),
        0x6 => format!("NOT{} {}", sz_suffix(size), ea(r, mode, reg, size, t)),
        0x8 => match size {
            0 => format!("NBCD {}", ea(r, mode, reg, 0, t)),
            1 if mode == 0 => format!("SWAP D{}", reg),
            1 => format!("PEA {}", ea(r, mode, reg, 2, t)),
            _ if mode == 0 => format!("EXT{} D{}", if size == 2 { ".W" } else { ".L" }, reg),
            _ => {
                let mask = r.w();
                format!("MOVEM{} {},{}", if size == 3 { ".L" } else { ".W" }, reglist(mask, mode == 4), ea(r, mode, reg, 1, t))
            }
        },
        0xA if op == 0x4AFC => "ILLEGAL".into(),
        0xA if size == 3 => format!("TAS {}", ea(r, mode, reg, 0, t)),
        0xA => format!("TST{} {}", sz_suffix(size), ea(r, mode, reg, size, t)),
        0xC if size >= 2 => {
            let mask = r.w();
            let e = ea(r, mode, reg, 1, t);
            format!("MOVEM{} {},{}", if size == 3 { ".L" } else { ".W" }, e, reglist(mask, false))
        }
        0xE => match op & 0xFFF0 {
            0x4E40 => {
                *kind = InsnKind::Call;
                format!("TRAP #{}", op & 15)
            }
            0x4E50 if op & 8 == 0 => {
                let d = r.w() as u16 as i16 as i32;
                format!("LINK A{},#{}", reg, shex(d))
            }
            0x4E50 => format!("UNLK A{}", reg),
            0x4E60 if op & 8 == 0 => format!("MOVE A{},USP", reg),
            0x4E60 => format!("MOVE USP,A{}", reg),
            0x4E70 => match op & 0xF {
                0 => "RESET".into(),
                1 => "NOP".into(),
                2 => {
                    *kind = InsnKind::Halt;
                    format!("STOP #${:04X}", r.w())
                }
                3 => {
                    *kind = InsnKind::Ret;
                    "RTE".into()
                }
                5 => {
                    *kind = InsnKind::Ret;
                    "RTS".into()
                }
                6 => "TRAPV".into(),
                7 => {
                    *kind = InsnKind::Ret;
                    "RTR".into()
                }
                _ => format!("DC.W ${:04X}", op),
            },
            _ if size == 2 => {
                *kind = InsnKind::Call;
                let e = ea(r, mode, reg, 2, t);
                *target = *t;
                format!("JSR {}", e)
            }
            _ if size == 3 => {
                *kind = InsnKind::Jump;
                let e = ea(r, mode, reg, 2, t);
                *target = *t;
                format!("JMP {}", e)
            }
            _ => format!("DC.W ${:04X}", op),
        },
        _ => format!("DC.W ${:04X}", op),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dis(words: &[u16]) -> String {
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_be_bytes()).collect();
        disasm(0x1000, &mut |a| bytes.get((a - 0x1000) as usize).copied().unwrap_or(0)).text
    }

    #[test]
    fn a_few_instructions() {
        assert_eq!(dis(&[0x41F8, 0x2000]), "LEA ($2000).W,A0");
        assert_eq!(dis(&[0x20FC, 0x1234, 0x5678]), "MOVE.L #$12345678,(A0)+");
        assert_eq!(dis(&[0x48E7, 0xE080]), "MOVEM.L D0-D2/A0,-(A7)");
        assert_eq!(dis(&[0x4CDF, 0x0107]), "MOVEM.L (A7)+,D0-D2/A0");
        assert_eq!(dis(&[0x51C8, 0xFFFA]), "DBRA D0,$FFC");
        assert_eq!(dis(&[0x4E4F]), "TRAP #15");
        assert_eq!(dis(&[0x6100, 0x0008]), "BSR.W $100A");
        assert_eq!(dis(&[0xE358]), "ROL.W #1,D0");
        assert_eq!(dis(&[0x4E75]), "RTS");
    }

    #[test]
    fn the_68030s_own() {
        let dis = |words: &[u16]| {
            let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_be_bytes()).collect();
            let i = disasm_030(0x1000, &mut |a| bytes.get((a - 0x1000) as usize).copied().unwrap_or(0));
            assert_eq!(i.len as usize, bytes.len(), "{}", i.text);
            i.text
        };
        assert_eq!(dis(&[0x2030, 0x1C04]), "MOVE.L 4(A0,D1.L*4),D0");
        assert_eq!(dis(&[0x2030, 0x1526, 0x0100, 0x0004]), "MOVE.L ([$100,A0],D1.W*4,4),D0");
        assert_eq!(dis(&[0x2030, 0x1522, 0x0100, 0x0004]), "MOVE.L ([$100,A0,D1.W*4],4),D0");
        assert_eq!(dis(&[0x203B, 0x0171, 0x0000, 0x0100]), "MOVE.L ([$1102,PC]),D0");
        assert_eq!(dis(&[0xE9C0, 0x1108]), "BFEXTU D0{4:8},D1");
        assert_eq!(dis(&[0xEFD0, 0x19C0]), "BFINS D1,(A0){D7:32}");
        assert_eq!(dis(&[0x4C01, 0x0C02]), "MULS.L D1,D2:D0");
        assert_eq!(dis(&[0x4C41, 0x0002]), "DIVUL.L D1,D2:D0");
        assert_eq!(dis(&[0x4C41, 0x0000]), "DIVU.L D1,D0");
        assert_eq!(dis(&[0x4E7B, 0x0801]), "MOVEC D0,VBR");
        assert_eq!(dis(&[0x61FF, 0x0000, 0x0100]), "BSR.L $1102");
        assert_eq!(dis(&[0x8340, 0x0000]), "PACK D0,D1,#0");
        assert_eq!(dis(&[0x0ED0, 0x0040]), "CAS.L D0,D1,(A0)");
        assert_eq!(dis(&[0xF010, 0x0800]), "PMOVE (A0),TT0");
        assert_eq!(dis(&[0xFF09]), "LINEF $FF09");
        assert_eq!(dis(&[0xF200, 0x0422]), "FADD.X FP1,FP0");
        assert_eq!(dis(&[0xF23C, 0x5420, 0x3FF0, 0, 0, 0]), "FDIV.D #$3FF0000000000000,FP0");
        assert_eq!(dis(&[0xF210, 0x4131]), "FSINCOS.L (A0),FP1:FP2");
        assert_eq!(dis(&[0xF229, 0x6E05, 0x0020]), "FMOVE.P FP4,$20(A1){#5}");
        assert_eq!(dis(&[0xF227, 0xE08A]), "FMOVEM.X FP1/FP3/FP7,-(A7)");
        assert_eq!(dis(&[0xF200, 0x5C32]), "FMOVECR #$32,FP0");
        assert_eq!(dis(&[0xF23C, 0x9000, 0, 0x10]), "FMOVE.L #$00000010,FPCR");
        assert_eq!(dis(&[0xF292, 0x0010]), "FBGT.W $1012");
        assert_eq!(dis(&[0xF24C, 0x000E, 0xFFFC]), "FDBNE D4,$1000");
        assert_eq!(dis(&[0xF327]), "FSAVE -(A7)");
        assert_eq!(dis(&[0xF280, 0]), "FNOP");
        assert_eq!(dis(&[0x4E75]), "RTS");
    }
}

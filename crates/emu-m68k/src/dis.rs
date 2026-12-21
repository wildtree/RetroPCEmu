//! MC68000 disassembler (Motorola syntax) for the debugger.

use emu_core::debug::{Insn, InsnKind};

struct R<'a> {
    rd: &'a mut dyn FnMut(u32) -> u8,
    pc: u32,
    bytes: Vec<u8>,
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
            format!("{}(A{},{})", shex(e as u8 as i8 as i32), reg, idx(e))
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
                let a = base.wrapping_add(e as u8 as i8 as i32 as u32) & 0xFF_FFFF;
                format!("${:X}(PC,{})", a, idx(e))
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

fn idx(e: u32) -> String {
    format!("{}{}{}", if e & 0x8000 != 0 { "A" } else { "D" }, (e >> 12) & 7, if e & 0x800 != 0 { ".L" } else { ".W" })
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
    let mut r = R { rd, pc: addr, bytes: vec![] };
    let mut kind = InsnKind::Normal;
    let mut target = None;
    let op = r.w();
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
}

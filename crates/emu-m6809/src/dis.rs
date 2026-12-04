//! MC6809 disassembler, in Motorola syntax (`LDA #$12`, `STX <$34`,
//! `JSR [$FFFE]`, `LEAX 5,Y`).

use emu_core::debug::{Insn, InsnKind};

const RMW: [&str; 16] = ["NEG", "NEG*", "NGC*", "COM", "LSR", "LSR*", "ROR", "ASR", "ASL", "ROL", "DEC", "DEC*", "INC", "TST", "JMP", "CLR"];
const ACC: [&str; 16] = ["SUB", "CMP", "SBC", "", "AND", "BIT", "LD", "ST", "EOR", "ADC", "OR", "ADD", "", "", "", ""];
const BR: [&str; 16] = ["BRA", "BRN", "BHI", "BLS", "BCC", "BCS", "BNE", "BEQ", "BVC", "BVS", "BPL", "BMI", "BGE", "BLT", "BGT", "BLE"];
const IDXREG: [&str; 4] = ["X", "Y", "U", "S"];
const TFRREG: [&str; 16] = ["D", "X", "Y", "U", "S", "PC", "?", "?", "A", "B", "CC", "DP", "?", "?", "?", "?"];

struct Dis<'a> {
    rd: &'a mut dyn FnMut(u32) -> u8,
    pc: u16,
    bytes: Vec<u8>,
}

impl Dis<'_> {
    fn byte(&mut self) -> u8 {
        let v = (self.rd)(self.pc as u32);
        self.bytes.push(v);
        self.pc = self.pc.wrapping_add(1);
        v
    }
    fn word(&mut self) -> u16 {
        let hi = self.byte();
        u16::from_be_bytes([hi, self.byte()])
    }

    /// The operand of an indexed instruction, from its postbyte on.
    fn indexed(&mut self) -> String {
        let pb = self.byte();
        let r = IDXREG[((pb >> 5) & 3) as usize];
        if pb & 0x80 == 0 {
            let off = (pb << 3) as i8 >> 3;
            return format!("{},{}", off, r);
        }
        let s = match pb & 0x0F {
            0x0 => format!(",{}+", r),
            0x1 => format!(",{}++", r),
            0x2 => format!(",-{}", r),
            0x3 => format!(",--{}", r),
            0x4 => format!(",{}", r),
            0x5 => format!("B,{}", r),
            0x6 | 0x7 => format!("A,{}", r),
            0x8 => format!("{},{}", self.byte() as i8, r),
            0x9 => format!("${:04X},{}", self.word(), r),
            0xA | 0xB => format!("D,{}", r),
            0xC => {
                let o = self.byte() as i8 as i16 as u16;
                format!("${:04X},PCR", self.pc.wrapping_add(o))
            }
            0xD => {
                let o = self.word();
                format!("${:04X},PCR", self.pc.wrapping_add(o))
            }
            0xE => "?".to_string(),
            _ => format!("${:04X}", self.word()),
        };
        if pb & 0x10 != 0 { format!("[{}]", s) } else { s }
    }

    /// Operand in mode 0 (immediate, 8 or 16 bits) .. 3 (extended).
    fn operand(&mut self, mode: u8, wide: bool) -> String {
        match mode {
            0 if wide => format!("#${:04X}", self.word()),
            0 => format!("#${:02X}", self.byte()),
            1 => format!("<${:02X}", self.byte()),
            2 => self.indexed(),
            _ => format!("${:04X}", self.word()),
        }
    }

    /// The effective address of an extended operand (for jump targets).
    fn target(mode: u8, text: &str) -> Option<u32> {
        if mode == 3 { u32::from_str_radix(text.trim_start_matches('$'), 16).ok() } else { None }
    }
}

fn reglist(pb: u8, user: bool) -> String {
    let names = ["CC", "A", "B", "DP", "X", "Y", if user { "S" } else { "U" }, "PC"];
    let v: Vec<&str> = (0..8).filter(|i| pb & (1 << i) != 0).map(|i| names[i]).collect();
    v.join(",")
}

/// Disassemble the instruction at `addr`, reading its bytes through `rd`.
pub fn disasm(addr: u32, rd: &mut dyn FnMut(u32) -> u8) -> Insn {
    let mut d = Dis { rd, pc: addr as u16, bytes: vec![] };
    let mut kind = InsnKind::Normal;
    let mut target = None;
    let mut op = d.byte();
    let mut page = 0;
    while op == 0x10 || op == 0x11 {
        if page == 0 {
            page = op;
        }
        op = d.byte();
    }
    let lo = op & 0x0F;
    let mode = (op >> 4) & 3;
    let text: String = match (page, op) {
        // ---------------------------------------------- page 2/3
        (0x10, 0x20..=0x2F) => {
            let o = d.word();
            let t = d.pc.wrapping_add(o);
            target = Some(t as u32);
            kind = match lo {
                0 => InsnKind::Jump,
                1 => InsnKind::Normal,
                _ => InsnKind::CondJump,
            };
            format!("L{} ${:04X}", BR[lo as usize], t)
        }
        (0x10, 0x3F) => {
            kind = InsnKind::Call;
            "SWI2".into()
        }
        (0x11, 0x3F) => {
            kind = InsnKind::Call;
            "SWI3".into()
        }
        (0x10 | 0x11, 0x83 | 0x93 | 0xA3 | 0xB3) => format!("{} {}", if page == 0x11 { "CMPU" } else { "CMPD" }, d.operand(mode, true)),
        (0x10 | 0x11, 0x8C | 0x9C | 0xAC | 0xBC) => format!("{} {}", if page == 0x11 { "CMPS" } else { "CMPY" }, d.operand(mode, true)),
        (0x10, 0x8E | 0x9E | 0xAE | 0xBE) => format!("LDY {}", d.operand(mode, true)),
        (0x10, 0x9F | 0xAF | 0xBF) => format!("STY {}", d.operand(mode, true)),
        (0x10, 0xCE | 0xDE | 0xEE | 0xFE) => format!("LDS {}", d.operand(mode, true)),
        (0x10, 0xDF | 0xEF | 0xFF) => format!("STS {}", d.operand(mode, true)),

        // ---------------------------------------------- page 0
        (_, 0x00..=0x0F | 0x60..=0x7F) => {
            let m = match op >> 4 {
                0 => 1,
                6 => 2,
                _ => 3,
            };
            let o = d.operand(m, false);
            if lo == 0xE {
                kind = InsnKind::Jump;
                target = Dis::target(m, &o);
            }
            format!("{} {}", RMW[lo as usize], o)
        }
        (_, 0x40..=0x5F) => {
            let r = if op < 0x50 { "A" } else { "B" };
            match lo {
                0xD => format!("TST{}", r),
                0xE => format!("CLR{}*", r),
                _ => {
                    let m = RMW[lo as usize];
                    match m.strip_suffix('*') {
                        Some(base) => format!("{}{}*", base, r),
                        None => format!("{}{}", m, r),
                    }
                }
            }
        }
        (_, 0x12) => "NOP".into(),
        (_, 0x13) => "SYNC".into(),
        (_, 0x16) => {
            let o = d.word();
            let t = d.pc.wrapping_add(o);
            target = Some(t as u32);
            kind = InsnKind::Jump;
            format!("LBRA ${:04X}", t)
        }
        (_, 0x17) => {
            let o = d.word();
            let t = d.pc.wrapping_add(o);
            target = Some(t as u32);
            kind = InsnKind::Call;
            format!("LBSR ${:04X}", t)
        }
        (_, 0x19) => "DAA".into(),
        (_, 0x1A) => format!("ORCC #${:02X}", d.byte()),
        (_, 0x1C) => format!("ANDCC #${:02X}", d.byte()),
        (_, 0x1D) => "SEX".into(),
        (_, 0x1E | 0x1F) => {
            let pb = d.byte();
            format!("{} {},{}", if op == 0x1E { "EXG" } else { "TFR" }, TFRREG[(pb >> 4) as usize], TFRREG[(pb & 15) as usize])
        }
        (_, 0x20..=0x2F) => {
            let o = d.byte() as i8 as i16 as u16;
            let t = d.pc.wrapping_add(o);
            target = Some(t as u32);
            kind = match lo {
                0 => InsnKind::Jump,
                1 => InsnKind::Normal,
                _ => InsnKind::CondJump,
            };
            format!("{} ${:04X}", BR[lo as usize], t)
        }
        (_, 0x30..=0x33) => format!("LEA{} {}", ["X", "Y", "S", "U"][(op & 3) as usize], d.indexed()),
        (_, 0x34..=0x37) => {
            let pb = d.byte();
            let user = op & 2 != 0;
            if op & 1 != 0 && pb & 0x80 != 0 {
                kind = InsnKind::Ret;
            }
            format!("{}{} {}", if op & 1 != 0 { "PUL" } else { "PSH" }, if user { "U" } else { "S" }, reglist(pb, user))
        }
        (_, 0x39) => {
            kind = InsnKind::Ret;
            "RTS".into()
        }
        (_, 0x3A) => "ABX".into(),
        (_, 0x3B) => {
            kind = InsnKind::Ret;
            "RTI".into()
        }
        (_, 0x3C) => {
            kind = InsnKind::Halt;
            format!("CWAI #${:02X}", d.byte())
        }
        (_, 0x3D) => "MUL".into(),
        (_, 0x3F) => {
            kind = InsnKind::Call;
            "SWI".into()
        }
        (_, 0x80..=0xFF) => {
            let r = if op >= 0xC0 { "B" } else { "A" };
            match (op >= 0xC0, lo) {
                (_, 0x3) => format!("{} {}", if op >= 0xC0 { "ADDD" } else { "SUBD" }, d.operand(mode, true)),
                (false, 0xC) => format!("CMPX {}", d.operand(mode, true)),
                (true, 0xC) => format!("LDD {}", d.operand(mode, true)),
                (false, 0xD) if mode == 0 => {
                    let o = d.byte() as i8 as i16 as u16;
                    let t = d.pc.wrapping_add(o);
                    target = Some(t as u32);
                    kind = InsnKind::Call;
                    format!("BSR ${:04X}", t)
                }
                (false, 0xD) => {
                    let o = d.operand(mode, false);
                    kind = InsnKind::Call;
                    target = Dis::target(mode, &o);
                    format!("JSR {}", o)
                }
                (true, 0xD) => format!("STD {}", d.operand(mode, true)),
                (false, 0xE) => format!("LDX {}", d.operand(mode, true)),
                (true, 0xE) => format!("LDU {}", d.operand(mode, true)),
                (false, 0xF) => format!("STX {}", d.operand(mode, true)),
                (true, 0xF) => format!("STU {}", d.operand(mode, true)),
                _ => format!("{}{} {}", ACC[lo as usize], r, d.operand(mode, false)),
            }
        }
        _ => {
            kind = InsnKind::Illegal;
            format!("FCB ${:02X}", op)
        }
    };
    Insn { addr, len: d.bytes.len() as u32, text, bytes: d.bytes, kind, target }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dis(bytes: &[u8]) -> (String, u32) {
        let mut m = vec![0u8; 0x10000];
        m[0x1000..0x1000 + bytes.len()].copy_from_slice(bytes);
        let i = disasm(0x1000, &mut |a| m[a as usize]);
        (i.text, i.len)
    }

    #[test]
    fn mnemonics() {
        assert_eq!(dis(&[0x86, 0x12]), ("LDA #$12".into(), 2));
        assert_eq!(dis(&[0xCC, 0x12, 0x34]), ("LDD #$1234".into(), 3));
        assert_eq!(dis(&[0x97, 0x34]), ("STA <$34".into(), 2));
        assert_eq!(dis(&[0xBD, 0xFE, 0x00]), ("JSR $FE00".into(), 3));
        assert_eq!(dis(&[0x30, 0x05]), ("LEAX 5,X".into(), 2));
        assert_eq!(dis(&[0x30, 0x3F]), ("LEAX -1,Y".into(), 2));
        assert_eq!(dis(&[0xA6, 0x80]), ("LDA ,X+".into(), 2));
        assert_eq!(dis(&[0xAD, 0x9F, 0xFF, 0xFE]), ("JSR [$FFFE]".into(), 4));
        assert_eq!(dis(&[0x10, 0x8E, 0x12, 0x34]), ("LDY #$1234".into(), 4));
        assert_eq!(dis(&[0x10, 0x27, 0x00, 0x10]), ("LBEQ $1014".into(), 4));
        assert_eq!(dis(&[0x11, 0x83, 0x00, 0x01]), ("CMPU #$0001".into(), 4));
        assert_eq!(dis(&[0x34, 0x36]), ("PSHS A,B,X,Y".into(), 2));
        assert_eq!(dis(&[0x35, 0xC0]), ("PULS U,PC".into(), 2));
        assert_eq!(dis(&[0x1F, 0x89]), ("TFR A,B".into(), 2));
        assert_eq!(dis(&[0x20, 0xFE]), ("BRA $1000".into(), 2));
        assert_eq!(dis(&[0x8D, 0x02]), ("BSR $1004".into(), 2));
        assert_eq!(dis(&[0xA6, 0x8C, 0x10]), ("LDA $1013,PCR".into(), 3));
        assert_eq!(dis(&[0x4F]), ("CLRA".into(), 1));
    }
}

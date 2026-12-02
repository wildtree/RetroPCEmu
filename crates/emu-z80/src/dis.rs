//! Z80 disassembler.
//!
//! Decoding follows the regular structure of the Z80 opcode map: an opcode byte
//! splits into `x` (bits 7-6), `y` (5-3) and `z` (2-0), with `p`/`q` the halves of
//! `y`. That covers the whole documented set plus the undocumented IXH/IXL forms,
//! SLL and the DD CB register copies, which is exactly what the core executes.
//!
//! Mnemonics come out in the style the emulator's own assembler reads
//! (`LD A,(0FA3h)`), so a line can be pasted back into a `.asm` source.

use emu_core::debug::{Insn, InsnKind};

const R: [&str; 8] = ["B", "C", "D", "E", "H", "L", "(HL)", "A"];
const RP: [&str; 4] = ["BC", "DE", "HL", "SP"];
const RP2: [&str; 4] = ["BC", "DE", "HL", "AF"];
const CC: [&str; 8] = ["NZ", "Z", "NC", "C", "PO", "PE", "P", "M"];
const ALU: [&str; 8] = ["ADD A,", "ADC A,", "SUB ", "SBC A,", "AND ", "XOR ", "OR ", "CP "];
const ROT: [&str; 8] = ["RLC", "RRC", "RL", "RR", "SLA", "SRA", "SLL", "SRL"];
const ACC: [&str; 8] = ["RLCA", "RRCA", "RLA", "RRA", "DAA", "CPL", "SCF", "CCF"];
const BLI: [[&str; 4]; 4] =
    [["LDI", "CPI", "INI", "OUTI"], ["LDD", "CPD", "IND", "OUTD"], ["LDIR", "CPIR", "INIR", "OTIR"], ["LDDR", "CPDR", "INDR", "OTDR"]];
const IM: [&str; 8] = ["0", "0", "1", "2", "0", "0", "1", "2"];

/// A byte as the assembler writes it: `3Ah`, `0FAh`.
pub fn hex8(v: u8) -> String {
    if v >= 0xA0 { format!("0{:02X}h", v) } else { format!("{:02X}h", v) }
}

/// A word as the assembler writes it: `5000h`, `0FA3h`.
pub fn hex16(v: u16) -> String {
    if v >= 0xA000 { format!("0{:04X}h", v) } else { format!("{:04X}h", v) }
}

/// The index register a DD/FD prefix selects.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Idx {
    Hl,
    Ix,
    Iy,
}

impl Idx {
    fn name(self) -> &'static str {
        match self {
            Idx::Hl => "HL",
            Idx::Ix => "IX",
            Idx::Iy => "IY",
        }
    }
    fn indexed(self) -> bool {
        self != Idx::Hl
    }
}

struct Dis<'a> {
    rd: &'a mut dyn FnMut(u32) -> u8,
    pc: u16,
    bytes: Vec<u8>,
    idx: Idx,
    /// The displacement of a `(IX+d)` operand, read at most once per instruction.
    disp: Option<i8>,
}

impl Dis<'_> {
    fn byte(&mut self) -> u8 {
        let v = (self.rd)(self.pc as u32);
        self.bytes.push(v);
        self.pc = self.pc.wrapping_add(1);
        v
    }
    fn word(&mut self) -> u16 {
        let lo = self.byte();
        lo as u16 | ((self.byte() as u16) << 8)
    }
    /// The displacement byte of an indexed operand (only ever one per instruction).
    fn displacement(&mut self) -> i8 {
        match self.disp {
            Some(d) => d,
            None => {
                let d = self.byte() as i8;
                self.disp = Some(d);
                d
            }
        }
    }
    /// `(IX+5)`, `(IY-3)`.
    fn mem_idx(&mut self) -> String {
        let d = self.displacement();
        let name = self.idx.name();
        if d < 0 { format!("({}-{})", name, hex8(d.unsigned_abs())) } else { format!("({}+{})", name, hex8(d as u8)) }
    }
    /// Register `i`, with the index register in place of H, L and (HL).
    fn reg(&mut self, i: u8) -> String {
        match (self.idx, i) {
            (Idx::Hl, _) => R[i as usize].to_string(),
            (_, 6) => self.mem_idx(),
            (_, 4) => format!("{}H", self.idx.name()),
            (_, 5) => format!("{}L", self.idx.name()),
            _ => R[i as usize].to_string(),
        }
    }
    /// Register `i` without index substitution: the other half of
    /// `LD r,(IX+d)`, where H and L stay themselves.
    fn reg_plain(&self, i: u8) -> String {
        R[i as usize].to_string()
    }
    /// A 16-bit register pair, with the index register in place of HL.
    fn pair(&self, i: u8) -> String {
        if i == 2 { self.idx.name().to_string() } else { RP[i as usize].to_string() }
    }
    fn pair2(&self, i: u8) -> String {
        if i == 2 { self.idx.name().to_string() } else { RP2[i as usize].to_string() }
    }
}

/// Decode the instruction at `addr`, reading its bytes through `rd`.
pub fn disasm(addr: u32, rd: &mut dyn FnMut(u32) -> u8) -> Insn {
    let mut d = Dis { rd, pc: addr as u16, bytes: vec![], idx: Idx::Hl, disp: None };
    let mut op = d.byte();
    // repeated DD/FD prefixes: the last one wins, as the core does
    while op == 0xDD || op == 0xFD {
        d.idx = if op == 0xDD { Idx::Ix } else { Idx::Iy };
        op = d.byte();
    }
    let (text, kind, target) = match op {
        0xCB => cb(&mut d),
        0xED => ed(&mut d),
        _ => main(&mut d, op),
    };
    Insn { addr, len: d.bytes.len() as u32, text, bytes: d.bytes, kind, target }
}

/// The unprefixed table (and, through it, DD/FD).
fn main(d: &mut Dis, op: u8) -> (String, InsnKind, Option<u32>) {
    let (x, y, z) = (op >> 6, (op >> 3) & 7, op & 7);
    let (p, q) = (y >> 1, y & 1);
    let stray = (format!("DB {}", hex8(op)), InsnKind::Illegal, None);
    match x {
        0 => match z {
            0 => match y {
                0 => ("NOP".into(), InsnKind::Normal, None),
                1 => ("EX AF,AF'".into(), InsnKind::Normal, None),
                2 => {
                    let t = rel(d);
                    (format!("DJNZ {}", hex16(t)), InsnKind::CondJump, Some(t as u32))
                }
                3 => {
                    let t = rel(d);
                    (format!("JR {}", hex16(t)), InsnKind::Jump, Some(t as u32))
                }
                _ => {
                    let t = rel(d);
                    (format!("JR {},{}", CC[(y - 4) as usize], hex16(t)), InsnKind::CondJump, Some(t as u32))
                }
            },
            1 => {
                if q == 0 {
                    let rp = d.pair(p);
                    let n = d.word();
                    (format!("LD {},{}", rp, hex16(n)), InsnKind::Normal, None)
                } else {
                    (format!("ADD {},{}", d.idx.name(), d.pair(p)), InsnKind::Normal, None)
                }
            }
            2 => {
                let hl = d.idx.name().to_string();
                let s = match (q, p) {
                    (0, 0) => "LD (BC),A".into(),
                    (0, 1) => "LD (DE),A".into(),
                    (0, 2) => format!("LD ({}),{}", hex16(d.word()), hl),
                    (0, _) => format!("LD ({}),A", hex16(d.word())),
                    (_, 0) => "LD A,(BC)".into(),
                    (_, 1) => "LD A,(DE)".into(),
                    (_, 2) => format!("LD {},({})", hl, hex16(d.word())),
                    (_, _) => format!("LD A,({})", hex16(d.word())),
                };
                (s, InsnKind::Normal, None)
            }
            3 => (format!("{} {}", if q == 0 { "INC" } else { "DEC" }, d.pair(p)), InsnKind::Normal, None),
            4 => (format!("INC {}", d.reg(y)), InsnKind::Normal, None),
            5 => (format!("DEC {}", d.reg(y)), InsnKind::Normal, None),
            6 => {
                let r = d.reg(y);
                let n = d.byte();
                (format!("LD {},{}", r, hex8(n)), InsnKind::Normal, None)
            }
            _ => (ACC[y as usize].into(), InsnKind::Normal, None),
        },
        1 => {
            if y == 6 && z == 6 {
                return ("HALT".into(), InsnKind::Halt, None);
            }
            // only one side of a LD may be the indexed memory operand; the other
            // keeps plain H and L
            let s = match (y, z) {
                (6, _) => {
                    let m = d.reg(6);
                    format!("LD {},{}", m, d.reg_plain(z))
                }
                (_, 6) => {
                    let m = d.reg(6);
                    format!("LD {},{}", d.reg_plain(y), m)
                }
                _ => format!("LD {},{}", d.reg(y), d.reg(z)),
            };
            (s, InsnKind::Normal, None)
        }
        2 => (format!("{}{}", ALU[y as usize], d.reg(z)), InsnKind::Normal, None),
        _ => match z {
            0 => (format!("RET {}", CC[y as usize]), InsnKind::Ret, None),
            1 => {
                if q == 0 {
                    (format!("POP {}", d.pair2(p)), InsnKind::Normal, None)
                } else {
                    match p {
                        0 => ("RET".into(), InsnKind::Ret, None),
                        1 => ("EXX".into(), InsnKind::Normal, None),
                        2 => (format!("JP ({})", d.idx.name()), InsnKind::Jump, None),
                        _ => (format!("LD SP,{}", d.idx.name()), InsnKind::Normal, None),
                    }
                }
            }
            2 => {
                let t = d.word();
                (format!("JP {},{}", CC[y as usize], hex16(t)), InsnKind::CondJump, Some(t as u32))
            }
            3 => match y {
                0 => {
                    let t = d.word();
                    (format!("JP {}", hex16(t)), InsnKind::Jump, Some(t as u32))
                }
                1 => cb(d),
                2 => (format!("OUT ({}),A", hex8(d.byte())), InsnKind::Normal, None),
                3 => (format!("IN A,({})", hex8(d.byte())), InsnKind::Normal, None),
                4 => (format!("EX (SP),{}", d.idx.name()), InsnKind::Normal, None),
                5 => ("EX DE,HL".into(), InsnKind::Normal, None),
                6 => ("DI".into(), InsnKind::Normal, None),
                _ => ("EI".into(), InsnKind::Normal, None),
            },
            4 => {
                let t = d.word();
                (format!("CALL {},{}", CC[y as usize], hex16(t)), InsnKind::Call, Some(t as u32))
            }
            5 => {
                if q == 0 {
                    (format!("PUSH {}", d.pair2(p)), InsnKind::Normal, None)
                } else if p == 0 {
                    let t = d.word();
                    (format!("CALL {}", hex16(t)), InsnKind::Call, Some(t as u32))
                } else {
                    // DD/FD/ED here were already taken off by the caller's prefix
                    // loop; reaching this means a stray prefix at the end
                    stray
                }
            }
            6 => (format!("{}{}", ALU[y as usize], hex8(d.byte())), InsnKind::Normal, None),
            _ => (format!("RST {}", hex8(y * 8)), InsnKind::Call, Some((y as u32) * 8)),
        },
    }
}

/// `JR`/`DJNZ` target: the displacement counts from the byte after it.
fn rel(d: &mut Dis) -> u16 {
    let e = d.byte() as i8;
    d.pc.wrapping_add(e as u16)
}

/// The CB table (bit operations), including the DD CB / FD CB forms.
fn cb(d: &mut Dis) -> (String, InsnKind, Option<u32>) {
    // DD CB d op: the displacement comes before the opcode
    let indexed = d.idx.indexed();
    if indexed {
        d.displacement();
    }
    let op = d.byte();
    let (x, y, z) = (op >> 6, (op >> 3) & 7, op & 7);
    let target = if indexed { d.mem_idx() } else { R[z as usize].to_string() };
    let s = match x {
        0 => {
            // DD CB with z != 6 also copies the result into that register
            // (undocumented, and the core does it)
            if indexed && z != 6 { format!("{} {},{}", ROT[y as usize], target, R[z as usize]) } else { format!("{} {}", ROT[y as usize], target) }
        }
        1 => format!("BIT {},{}", y, target),
        2 => {
            if indexed && z != 6 { format!("RES {},{},{}", y, target, R[z as usize]) } else { format!("RES {},{}", y, target) }
        }
        _ => {
            if indexed && z != 6 { format!("SET {},{},{}", y, target, R[z as usize]) } else { format!("SET {},{}", y, target) }
        }
    };
    (s, InsnKind::Normal, None)
}

/// The ED table.
fn ed(d: &mut Dis) -> (String, InsnKind, Option<u32>) {
    let op = d.byte();
    let (x, y, z) = (op >> 6, (op >> 3) & 7, op & 7);
    let (p, q) = (y >> 1, y & 1);
    match x {
        1 => match z {
            0 => (if y == 6 { "IN (C)".into() } else { format!("IN {},(C)", R[y as usize]) }, InsnKind::Normal, None),
            1 => (if y == 6 { "OUT (C),0".into() } else { format!("OUT (C),{}", R[y as usize]) }, InsnKind::Normal, None),
            2 => (format!("{} HL,{}", if q == 0 { "SBC" } else { "ADC" }, RP[p as usize]), InsnKind::Normal, None),
            3 => {
                let n = d.word();
                (if q == 0 { format!("LD ({}),{}", hex16(n), RP[p as usize]) } else { format!("LD {},({})", RP[p as usize], hex16(n)) }, InsnKind::Normal, None)
            }
            4 => ("NEG".into(), InsnKind::Normal, None),
            5 => (if y == 1 { "RETI".into() } else { "RETN".to_string() }, InsnKind::Ret, None),
            6 => (format!("IM {}", IM[y as usize]), InsnKind::Normal, None),
            _ => (["LD I,A", "LD R,A", "LD A,I", "LD A,R", "RRD", "RLD", "NOP", "NOP"][y as usize].into(), InsnKind::Normal, None),
        },
        2 if z <= 3 && y >= 4 => (BLI[(y - 4) as usize][z as usize].into(), InsnKind::Normal, None),
        // not an instruction: the Z80 treats it as two NOPs
        _ => (format!("DB 0EDh,{}", hex8(op)), InsnKind::Illegal, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dis(bytes: &[u8]) -> Insn {
        let b = bytes.to_vec();
        disasm(0x1000, &mut |a| b.get((a as usize).wrapping_sub(0x1000)).copied().unwrap_or(0))
    }
    fn text(bytes: &[u8]) -> String {
        dis(bytes).text
    }

    #[test]
    fn the_documented_set() {
        assert_eq!(text(&[0x00]), "NOP");
        assert_eq!(text(&[0x3E, 0x12]), "LD A,12h");
        assert_eq!(text(&[0x3E, 0xF0]), "LD A,0F0h");
        assert_eq!(text(&[0x21, 0x34, 0x12]), "LD HL,1234h");
        assert_eq!(text(&[0x7E]), "LD A,(HL)");
        assert_eq!(text(&[0x36, 0x55]), "LD (HL),55h");
        assert_eq!(text(&[0x76]), "HALT");
        assert_eq!(text(&[0x80]), "ADD A,B");
        assert_eq!(text(&[0xC6, 0x01]), "ADD A,01h");
        assert_eq!(text(&[0xFE, 0x20]), "CP 20h");
        assert_eq!(text(&[0x2A, 0x00, 0x80]), "LD HL,(8000h)");
        assert_eq!(text(&[0x22, 0x00, 0x80]), "LD (8000h),HL");
        assert_eq!(text(&[0x32, 0x00, 0x80]), "LD (8000h),A");
        assert_eq!(text(&[0xEB]), "EX DE,HL");
        assert_eq!(text(&[0xE3]), "EX (SP),HL");
        assert_eq!(text(&[0x08]), "EX AF,AF'");
        assert_eq!(text(&[0xD9]), "EXX");
        assert_eq!(text(&[0xDB, 0x30]), "IN A,(30h)");
        assert_eq!(text(&[0xD3, 0x30]), "OUT (30h),A");
        assert_eq!(text(&[0xF3]), "DI");
        assert_eq!(text(&[0xFB]), "EI");
        assert_eq!(text(&[0xC5]), "PUSH BC");
        assert_eq!(text(&[0xF1]), "POP AF");
        assert_eq!(text(&[0xE9]), "JP (HL)");
        assert_eq!(text(&[0xF9]), "LD SP,HL");
        assert_eq!(text(&[0x07]), "RLCA");
        assert_eq!(text(&[0x27]), "DAA");
    }

    #[test]
    fn branches_carry_their_target() {
        let i = dis(&[0xC3, 0x34, 0x12]);
        assert_eq!((i.text.as_str(), i.kind, i.target), ("JP 1234h", InsnKind::Jump, Some(0x1234)));
        let i = dis(&[0xCA, 0x34, 0x12]);
        assert_eq!((i.text.as_str(), i.kind, i.target), ("JP Z,1234h", InsnKind::CondJump, Some(0x1234)));
        let i = dis(&[0xCD, 0x00, 0x20]);
        assert_eq!((i.text.as_str(), i.kind, i.target), ("CALL 2000h", InsnKind::Call, Some(0x2000)));
        let i = dis(&[0xC4, 0x00, 0x20]);
        assert_eq!((i.text.as_str(), i.kind, i.target), ("CALL NZ,2000h", InsnKind::Call, Some(0x2000)));
        let i = dis(&[0xC9]);
        assert_eq!((i.text.as_str(), i.kind), ("RET", InsnKind::Ret));
        let i = dis(&[0xC0]);
        assert_eq!((i.text.as_str(), i.kind), ("RET NZ", InsnKind::Ret));
        let i = dis(&[0xDF]);
        assert_eq!((i.text.as_str(), i.kind, i.target), ("RST 18h", InsnKind::Call, Some(0x18)));
        // relative jumps count from the byte after the displacement
        let i = dis(&[0x18, 0xFE]);
        assert_eq!((i.text.as_str(), i.target), ("JR 1000h", Some(0x1000)));
        let i = dis(&[0x20, 0x05]);
        assert_eq!((i.text.as_str(), i.target), ("JR NZ,1007h", Some(0x1007)));
        let i = dis(&[0x10, 0x7F]);
        assert_eq!((i.text.as_str(), i.kind, i.target), ("DJNZ 1081h", InsnKind::CondJump, Some(0x1081)));
    }

    #[test]
    fn bit_operations() {
        assert_eq!(text(&[0xCB, 0x00]), "RLC B");
        assert_eq!(text(&[0xCB, 0x3F]), "SRL A");
        assert_eq!(text(&[0xCB, 0x30]), "SLL B");
        assert_eq!(text(&[0xCB, 0x7E]), "BIT 7,(HL)");
        assert_eq!(text(&[0xCB, 0x86]), "RES 0,(HL)");
        assert_eq!(text(&[0xCB, 0xFF]), "SET 7,A");
    }

    #[test]
    fn the_ed_table() {
        assert_eq!(text(&[0xED, 0xB0]), "LDIR");
        assert_eq!(text(&[0xED, 0xA0]), "LDI");
        assert_eq!(text(&[0xED, 0xB8]), "LDDR");
        assert_eq!(text(&[0xED, 0xB3]), "OTIR");
        assert_eq!(text(&[0xED, 0x44]), "NEG");
        assert_eq!(text(&[0xED, 0x5E]), "IM 2");
        assert_eq!(text(&[0xED, 0x47]), "LD I,A");
        assert_eq!(text(&[0xED, 0x4D]), "RETI");
        assert_eq!(text(&[0xED, 0x45]), "RETN");
        assert_eq!(text(&[0xED, 0x52]), "SBC HL,DE");
        assert_eq!(text(&[0xED, 0x5A]), "ADC HL,DE");
        assert_eq!(text(&[0xED, 0x4B, 0x00, 0x90]), "LD BC,(9000h)");
        assert_eq!(text(&[0xED, 0x43, 0x00, 0x90]), "LD (9000h),BC");
        assert_eq!(text(&[0xED, 0x40]), "IN B,(C)");
        assert_eq!(text(&[0xED, 0x41]), "OUT (C),B");
        assert_eq!(text(&[0xED, 0x71]), "OUT (C),0");
        // ED 77 really is a no-op on a Z80; ED 00 is not an instruction at all
        assert_eq!(text(&[0xED, 0x77]), "NOP");
        let i = dis(&[0xED, 0x00]);
        assert_eq!((i.text.as_str(), i.kind), ("DB 0EDh,00h", InsnKind::Illegal));
    }

    #[test]
    fn index_registers() {
        assert_eq!(text(&[0xDD, 0x21, 0x34, 0x12]), "LD IX,1234h");
        assert_eq!(text(&[0xFD, 0x21, 0x34, 0x12]), "LD IY,1234h");
        assert_eq!(text(&[0xDD, 0x7E, 0x05]), "LD A,(IX+05h)");
        assert_eq!(text(&[0xDD, 0x7E, 0xFB]), "LD A,(IX-05h)");
        assert_eq!(text(&[0xDD, 0x70, 0x02]), "LD (IX+02h),B");
        assert_eq!(text(&[0xDD, 0x36, 0x02, 0x7F]), "LD (IX+02h),7Fh");
        assert_eq!(text(&[0xDD, 0x34, 0x01]), "INC (IX+01h)");
        assert_eq!(text(&[0xDD, 0x86, 0x01]), "ADD A,(IX+01h)");
        assert_eq!(text(&[0xDD, 0xE9]), "JP (IX)");
        assert_eq!(text(&[0xDD, 0xE5]), "PUSH IX");
        assert_eq!(text(&[0xDD, 0x09]), "ADD IX,BC");
        assert_eq!(text(&[0xDD, 0x29]), "ADD IX,IX");
        assert_eq!(text(&[0xDD, 0xF9]), "LD SP,IX");
        // the undocumented halves
        assert_eq!(text(&[0xDD, 0x24]), "INC IXH");
        assert_eq!(text(&[0xDD, 0x2C]), "INC IXL");
        assert_eq!(text(&[0xDD, 0x65]), "LD IXH,IXL");
        // H keeps its own name opposite an indexed operand
        assert_eq!(text(&[0xDD, 0x66, 0x04]), "LD H,(IX+04h)");
        assert_eq!(text(&[0xDD, 0x74, 0x04]), "LD (IX+04h),H");
        // DD CB: displacement first, then the opcode
        assert_eq!(text(&[0xDD, 0xCB, 0x03, 0x06]), "RLC (IX+03h)");
        assert_eq!(text(&[0xDD, 0xCB, 0x03, 0x7E]), "BIT 7,(IX+03h)");
        assert_eq!(text(&[0xDD, 0xCB, 0x03, 0x00]), "RLC (IX+03h),B");
        // the last prefix wins
        assert_eq!(text(&[0xDD, 0xFD, 0x21, 0x00, 0x00]), "LD IY,0000h");
    }

    #[test]
    fn lengths_add_up() {
        for (bytes, len) in [
            (vec![0x00], 1),
            (vec![0x3E, 0x12], 2),
            (vec![0x21, 0x34, 0x12], 3),
            (vec![0xCB, 0x00], 2),
            (vec![0xED, 0xB0], 2),
            (vec![0xDD, 0x7E, 0x05], 3),
            (vec![0xDD, 0x36, 0x02, 0x7F], 4),
            (vec![0xDD, 0xCB, 0x03, 0x06], 4),
            (vec![0xED, 0x4B, 0x00, 0x90], 4),
        ] {
            assert_eq!(dis(&bytes).len, len, "{:02X?}", bytes);
        }
    }

    /// Every opcode must decode to something, and never read past four bytes.
    #[test]
    fn nothing_is_left_undecoded() {
        for a in 0u32..=0xFF {
            for b in 0u32..=0xFF {
                let bytes = [a as u8, b as u8, 0x00, 0x00, 0x00];
                let i = disasm(0x1000, &mut |x| bytes.get((x as usize).wrapping_sub(0x1000)).copied().unwrap_or(0));
                assert!(!i.text.is_empty(), "{:02X} {:02X}", a, b);
                assert!(i.len >= 1 && i.len <= 4, "{:02X} {:02X} -> {}", a, b, i.len);
            }
        }
    }
}

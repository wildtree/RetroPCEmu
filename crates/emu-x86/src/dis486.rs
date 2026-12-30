//! 386 / 486 disassembler (Intel syntax) for the debugger: 16 and 32 bit code.
//!
//! Addresses are linear. Branch targets are worked out in the same segment, so the
//! caller passes the linear address of CS:EIP; far pointers have a target only in
//! real mode, where the segment number is its address.

use emu_core::debug::{Insn, InsnKind};

const R8: [&str; 8] = ["AL", "CL", "DL", "BL", "AH", "CH", "DH", "BH"];
const R16: [&str; 8] = ["AX", "CX", "DX", "BX", "SP", "BP", "SI", "DI"];
const R32: [&str; 8] = ["EAX", "ECX", "EDX", "EBX", "ESP", "EBP", "ESI", "EDI"];
const SR: [&str; 8] = ["ES", "CS", "SS", "DS", "FS", "GS", "S6", "S7"];
const ALU: [&str; 8] = ["ADD", "OR", "ADC", "SBB", "AND", "SUB", "XOR", "CMP"];
const SHIFT: [&str; 8] = ["ROL", "ROR", "RCL", "RCR", "SHL", "SHR", "SAL", "SAR"];
const CC: [&str; 16] = ["O", "NO", "B", "NB", "Z", "NZ", "BE", "A", "S", "NS", "PE", "PO", "L", "GE", "LE", "G"];
const EA: [&str; 8] = ["BX+SI", "BX+DI", "BP+SI", "BP+DI", "SI", "DI", "BP", "BX"];

struct Dis<'a> {
    addr: u32,
    rd: &'a mut dyn FnMut(u32) -> u8,
    bytes: Vec<u8>,
    o32: bool,
    a32: bool,
    seg: Option<&'static str>,
    /// the ModR/M byte
    m: u8,
}

fn reg(i: u8, n: u32) -> &'static str {
    match n {
        1 => R8[(i & 7) as usize],
        2 => R16[(i & 7) as usize],
        _ => R32[(i & 7) as usize],
    }
}

impl Dis<'_> {
    fn get(&mut self, n: u32) -> u32 {
        let mut v = 0;
        for i in 0..n {
            let b = (self.rd)(self.addr.wrapping_add(self.bytes.len() as u32));
            self.bytes.push(b);
            v |= (b as u32) << (i * 8);
        }
        v
    }
    /// The next byte, left where it is.
    fn peek(&mut self) -> u8 {
        (self.rd)(self.addr.wrapping_add(self.bytes.len() as u32))
    }
    /// An immediate of `n` bytes.
    fn imm(&mut self, n: u32) -> String {
        format!("{:0w$X}h", self.get(n), w = n as usize * 2)
    }
    /// A signed byte.
    fn s8(&mut self) -> String {
        let d = self.get(1) as i8;
        if d < 0 { format!("-{:02X}h", -(d as i32)) } else { format!("{:02X}h", d) }
    }
    fn w(&self) -> u32 {
        if self.o32 { 4 } else { 2 }
    }
    fn r(&self, n: u32) -> &'static str {
        reg(self.m >> 3, n)
    }
    fn disp(&mut self, md: u8) -> String {
        match md {
            1 => {
                let d = self.s8();
                if d.starts_with('-') { d } else { format!("+{}", d) }
            }
            2 => format!("+{}", self.imm(if self.a32 { 4 } else { 2 })),
            _ => String::new(),
        }
    }
    /// The memory operand of the ModR/M byte in `self.m`, without a size.
    fn mem(&mut self) -> String {
        let (md, rm) = (self.m >> 6, self.m & 7);
        let inner = if !self.a32 {
            if md == 0 && rm == 6 { self.imm(2) } else { EA[rm as usize].to_string() + &self.disp(md) }
        } else if rm == 4 {
            let s = self.get(1) as u8;
            let mut t = if s & 7 == 5 && md == 0 { self.imm(4) } else { R32[(s & 7) as usize].to_string() };
            if (s >> 3) & 7 != 4 {
                t += &format!("+{}", R32[((s >> 3) & 7) as usize]);
                if s >> 6 != 0 {
                    t += &format!("*{}", 1 << (s >> 6));
                }
            }
            t + &self.disp(md)
        } else if md == 0 && rm == 5 {
            self.imm(4)
        } else {
            R32[rm as usize].to_string() + &self.disp(md)
        };
        format!("{}[{}]", self.seg.map(|s| format!("{}:", s)).unwrap_or_default(), inner)
    }
    /// Read the ModR/M byte and its operand of `n` bytes (0: no size shown).
    fn rm(&mut self, n: u32) -> String {
        self.m = self.get(1) as u8;
        if self.m >= 0xC0 {
            return reg(self.m, if n == 0 { self.w() } else { n }).into();
        }
        let size = match n {
            1 => "BYTE PTR ",
            2 => "WORD PTR ",
            4 => "DWORD PTR ",
            _ => "",
        };
        format!("{}{}", size, self.mem())
    }
    /// The target of a relative branch, whose offset is read now.
    fn rel(&mut self, n: u32) -> u32 {
        let d = self.get(n);
        let d = match n {
            1 => d as u8 as i8 as u32,
            2 => d as u16 as i16 as u32,
            _ => d,
        };
        self.addr.wrapping_add(self.bytes.len() as u32).wrapping_add(d)
    }
}

/// `big`: the segment's D bit. `real`: real mode (or virtual 8086 mode).
pub fn disasm(addr: u32, big: bool, real: bool, rd: &mut dyn FnMut(u32) -> u8) -> Insn {
    let mut d = Dis { addr, rd, bytes: vec![], o32: big, a32: big, seg: None, m: 0 };
    let mut prefix = String::new();
    let mut kind = InsnKind::Normal;
    let mut target = None;
    let op = loop {
        let op = d.get(1) as u8;
        match op {
            0x26 | 0x2E | 0x36 | 0x3E => d.seg = Some(SR[((op >> 3) & 3) as usize]),
            0x64 | 0x65 => d.seg = Some(SR[(op & 7) as usize]),
            0x66 => d.o32 = !big,
            0x67 => d.a32 = !big,
            0xF0 => prefix.push_str("LOCK "),
            0xF2 => prefix.push_str("REPNE "),
            0xF3 => prefix.push_str("REP "),
            _ => break op,
        }
        if d.bytes.len() >= 14 {
            break 0x90;
        }
    };
    let w = d.w();
    let n = if op & 1 == 0 { 1 } else { w };
    let wide = d.o32;
    let text: String = match op {
        0x00..=0x3F if op & 7 < 6 => {
            let name = ALU[(op >> 3) as usize];
            match op & 7 {
                0 | 1 => {
                    let m = d.rm(n);
                    format!("{} {},{}", name, m, d.r(n))
                }
                2 | 3 => {
                    let m = d.rm(n);
                    format!("{} {},{}", name, d.r(n), m)
                }
                _ => format!("{} {},{}", name, reg(0, n), d.imm(n)),
            }
        }
        0x06 | 0x0E | 0x16 | 0x1E => format!("PUSH {}", SR[(op >> 3) as usize]),
        0x07 | 0x17 | 0x1F => format!("POP {}", SR[(op >> 3) as usize]),
        0x0F => dis_0f(&mut d, &mut kind, &mut target),
        0x27 => "DAA".into(),
        0x2F => "DAS".into(),
        0x37 => "AAA".into(),
        0x3F => "AAS".into(),
        0x40..=0x47 => format!("INC {}", reg(op, w)),
        0x48..=0x4F => format!("DEC {}", reg(op, w)),
        0x50..=0x57 => format!("PUSH {}", reg(op, w)),
        0x58..=0x5F => format!("POP {}", reg(op, w)),
        0x60 => if wide { "PUSHAD" } else { "PUSHA" }.into(),
        0x61 => if wide { "POPAD" } else { "POPA" }.into(),
        0x62 => {
            let m = d.rm(0);
            format!("BOUND {},{}", d.r(w), m)
        }
        0x63 => {
            let m = d.rm(2);
            format!("ARPL {},{}", m, d.r(2))
        }
        0x68 => format!("PUSH {}", d.imm(w)),
        0x6A => format!("PUSH {}", d.s8()),
        0x69 | 0x6B => {
            let m = d.rm(w);
            let k = if op == 0x69 { d.imm(w) } else { d.s8() };
            format!("IMUL {},{},{}", d.r(w), m, k)
        }
        0x6C..=0x6F | 0xA4..=0xA7 | 0xAA..=0xAF => {
            let name = match op & !1 {
                0x6C => "INS",
                0x6E => "OUTS",
                0xA4 => "MOVS",
                0xA6 => "CMPS",
                0xAA => "STOS",
                0xAC => "LODS",
                _ => "SCAS",
            };
            let seg = if matches!(op & !1, 0x6E | 0xA4 | 0xA6 | 0xAC) { d.seg.map(|s| format!(" {}:", s)).unwrap_or_default() } else { String::new() };
            format!("{}{}{}{}", name, ["B", "W", "", "D"][n as usize - 1], if d.a32 != big { if d.a32 { " (ESI,EDI)" } else { " (SI,DI)" } } else { "" }, seg)
        }
        0x70..=0x7F => {
            kind = InsnKind::CondJump;
            let t = d.rel(1);
            target = Some(t);
            format!("J{} {:05X}h", CC[(op & 15) as usize], t)
        }
        0x80..=0x83 => {
            let m = d.rm(n);
            let name = ALU[((d.m >> 3) & 7) as usize];
            let k = if op == 0x83 { d.s8() } else { d.imm(n) };
            format!("{} {},{}", name, m, k)
        }
        0x84..=0x89 => {
            let m = d.rm(n);
            format!("{} {},{}", ["TEST", "XCHG", "MOV"][(op as usize - 0x84) / 2], m, d.r(n))
        }
        0x8A | 0x8B => {
            let m = d.rm(n);
            format!("MOV {},{}", d.r(n), m)
        }
        0x8C => {
            let m = d.rm(2);
            format!("MOV {},{}", m, SR[((d.m >> 3) & 7) as usize])
        }
        0x8D => {
            let m = d.rm(0);
            format!("LEA {},{}", d.r(w), m)
        }
        0x8E => {
            let m = d.rm(2);
            format!("MOV {},{}", SR[((d.m >> 3) & 7) as usize], m)
        }
        0x8F => format!("POP {}", d.rm(w)),
        0x90 => "NOP".into(),
        0x91..=0x97 => format!("XCHG {},{}", reg(0, w), reg(op, w)),
        0x98 => if wide { "CWDE" } else { "CBW" }.into(),
        0x99 => if wide { "CDQ" } else { "CWD" }.into(),
        0x9A | 0xEA => {
            let off = d.get(w);
            let sel = d.get(2);
            kind = if op == 0x9A { InsnKind::Call } else { InsnKind::Jump };
            if real {
                target = Some((sel << 4).wrapping_add(off));
            }
            format!("{} {:04X}h:{:0z$X}h", if op == 0x9A { "CALL" } else { "JMP" }, sel, off, z = w as usize * 2)
        }
        0x9B => "WAIT".into(),
        0x9C => if wide { "PUSHFD" } else { "PUSHF" }.into(),
        0x9D => if wide { "POPFD" } else { "POPF" }.into(),
        0x9E => "SAHF".into(),
        0x9F => "LAHF".into(),
        0xA0..=0xA3 => {
            let seg = d.seg.map(|s| format!("{}:", s)).unwrap_or_default();
            let m = format!("{}[{}]", seg, d.imm(if d.a32 { 4 } else { 2 }));
            if op & 2 == 0 { format!("MOV {},{}", reg(0, n), m) } else { format!("MOV {},{}", m, reg(0, n)) }
        }
        0xA8 | 0xA9 => format!("TEST {},{}", reg(0, n), d.imm(n)),
        0xB0..=0xB7 => format!("MOV {},{}", reg(op, 1), d.imm(1)),
        0xB8..=0xBF => format!("MOV {},{}", reg(op, w), d.imm(w)),
        0xC0 | 0xC1 | 0xD0..=0xD3 => {
            let m = d.rm(n);
            let k = match op {
                0xC0 | 0xC1 => d.imm(1),
                0xD0 | 0xD1 => "1".into(),
                _ => "CL".into(),
            };
            format!("{} {},{}", SHIFT[((d.m >> 3) & 7) as usize], m, k)
        }
        0xC2 | 0xC3 | 0xCA | 0xCB => {
            kind = InsnKind::Ret;
            let name = if op & 8 == 0 { "RET" } else { "RETF" };
            if op & 1 == 0 { format!("{} {}", name, d.imm(2)) } else { name.into() }
        }
        0xC4 | 0xC5 => {
            let m = d.rm(0);
            format!("{} {},{}", if op == 0xC4 { "LES" } else { "LDS" }, d.r(w), m)
        }
        0xC6 | 0xC7 => {
            let m = d.rm(n);
            format!("MOV {},{}", m, d.imm(n))
        }
        0xC8 => {
            let k = d.imm(2);
            format!("ENTER {},{}", k, d.imm(1))
        }
        0xC9 => "LEAVE".into(),
        0xCC => {
            kind = InsnKind::Call;
            "INT 3".into()
        }
        0xCD => {
            kind = InsnKind::Call;
            format!("INT {}", d.imm(1))
        }
        0xCE => "INTO".into(),
        0xCF => {
            kind = InsnKind::Ret;
            if wide { "IRETD" } else { "IRET" }.into()
        }
        0xD4 => format!("AAM {}", d.imm(1)),
        0xD5 => format!("AAD {}", d.imm(1)),
        0xD6 => "SALC".into(),
        0xD7 => "XLATB".into(),
        0xD8..=0xDF => {
            let m = d.rm(0);
            if d.m >= 0xC0 {
                crate::fpu::dis::register(op, d.m).unwrap_or_else(|| format!("ESC {:02X}h,{:02X}h", op, d.m))
            } else {
                let k = (d.m >> 3) & 7;
                match crate::fpu::dis::memory(op, k) {
                    Some((name, size)) => format!("{} {}{}", name, size, m),
                    None => format!("ESC {:02X}h/{},{}", op, k, m),
                }
            }
        }
        0xE0..=0xE3 => {
            kind = InsnKind::CondJump;
            let t = d.rel(1);
            target = Some(t);
            let name = match op {
                0xE0 => "LOOPNE",
                0xE1 => "LOOPE",
                0xE2 => "LOOP",
                _ if d.a32 => "JECXZ",
                _ => "JCXZ",
            };
            format!("{} {:05X}h", name, t)
        }
        0xE4 | 0xE5 => format!("IN {},{}", reg(0, n), d.imm(1)),
        0xE6 | 0xE7 => {
            let p = d.imm(1);
            format!("OUT {},{}", p, reg(0, n))
        }
        0xEC | 0xED => format!("IN {},DX", reg(0, n)),
        0xEE | 0xEF => format!("OUT DX,{}", reg(0, n)),
        0xE8 | 0xE9 | 0xEB => {
            let t = d.rel(if op == 0xEB { 1 } else { w });
            target = Some(t);
            kind = if op == 0xE8 { InsnKind::Call } else { InsnKind::Jump };
            format!("{} {:05X}h", if op == 0xE8 { "CALL" } else { "JMP" }, t)
        }
        0xF4 => {
            kind = InsnKind::Halt;
            "HLT".into()
        }
        0xF5 => "CMC".into(),
        0xF6 | 0xF7 => {
            let m = d.rm(n);
            match (d.m >> 3) & 7 {
                0 | 1 => format!("TEST {},{}", m, d.imm(n)),
                k => format!("{} {}", ["NOT", "NEG", "MUL", "IMUL", "DIV", "IDIV"][k as usize - 2], m),
            }
        }
        0xF8 => "CLC".into(),
        0xF9 => "STC".into(),
        0xFA => "CLI".into(),
        0xFB => "STI".into(),
        0xFC => "CLD".into(),
        0xFD => "STD".into(),
        0xFE | 0xFF => {
            let m = d.rm(n);
            match (d.m >> 3) & 7 {
                0 => format!("INC {}", m),
                1 => format!("DEC {}", m),
                k @ (2 | 3) if op == 0xFF => {
                    kind = InsnKind::Call;
                    format!("CALL {}{}", if k == 3 { "FAR " } else { "" }, m)
                }
                k @ (4 | 5) if op == 0xFF => {
                    kind = InsnKind::Jump;
                    format!("JMP {}{}", if k == 5 { "FAR " } else { "" }, m)
                }
                6 if op == 0xFF => format!("PUSH {}", m),
                _ => bad(&d, &mut kind),
            }
        }
        _ => bad(&d, &mut kind),
    };
    Insn { addr, len: d.bytes.len() as u32, text: prefix + &text, bytes: d.bytes, kind, target }
}

fn bad(d: &Dis, kind: &mut InsnKind) -> String {
    *kind = InsnKind::Illegal;
    format!("DB {}", d.bytes.iter().map(|b| format!("{:02X}h", b)).collect::<Vec<_>>().join(","))
}

fn dis_0f(d: &mut Dis, kind: &mut InsnKind, target: &mut Option<u32>) -> String {
    let op = d.get(1) as u8;
    let w = d.w();
    let n = if op & 1 == 0 { 1 } else { w };
    match op {
        0x00 | 0x01 => {
            let k = (d.peek() >> 3) & 7;
            let m = d.rm(if op == 1 && (k < 4 || k == 7) { 0 } else { 2 });
            let k = ((d.m >> 3) & 7) as usize;
            let name = if op == 0 { ["SLDT", "STR", "LLDT", "LTR", "VERR", "VERW", "", ""] } else { ["SGDT", "SIDT", "LGDT", "LIDT", "SMSW", "", "LMSW", "INVLPG"] }[k];
            if name.is_empty() { bad(d, kind) } else { format!("{} {}", name, m) }
        }
        0x02 | 0x03 => {
            let m = d.rm(2);
            format!("{} {},{}", if op == 2 { "LAR" } else { "LSL" }, d.r(w), m)
        }
        0x06 => "CLTS".into(),
        0x08 => "INVD".into(),
        0x09 => "WBINVD".into(),
        0x20..=0x24 | 0x26 => {
            let m = d.get(1) as u8;
            let s = format!("{}{}", ["CR", "DR", "CR", "DR", "TR", "", "TR"][op as usize & 7], (m >> 3) & 7);
            if op & 2 == 0 { format!("MOV {},{}", R32[(m & 7) as usize], s) } else { format!("MOV {},{}", s, R32[(m & 7) as usize]) }
        }
        0x80..=0x8F => {
            *kind = InsnKind::CondJump;
            let t = d.rel(w);
            *target = Some(t);
            format!("J{} {:05X}h", CC[(op & 15) as usize], t)
        }
        0x90..=0x9F => format!("SET{} {}", CC[(op & 15) as usize], d.rm(1)),
        0xA0 => "PUSH FS".into(),
        0xA1 => "POP FS".into(),
        0xA8 => "PUSH GS".into(),
        0xA9 => "POP GS".into(),
        0xA3 | 0xAB | 0xB3 | 0xBB => {
            let m = d.rm(w);
            format!("{} {},{}", ["BT", "BTS", "BTR", "BTC"][(op as usize >> 3) & 3], m, d.r(w))
        }
        0xBA => {
            let m = d.rm(w);
            let k = (d.m >> 3) & 7;
            let i = d.imm(1);
            if k < 4 { bad(d, kind) } else { format!("{} {},{}", ["BT", "BTS", "BTR", "BTC"][k as usize - 4], m, i) }
        }
        0xA4 | 0xA5 | 0xAC | 0xAD => {
            let m = d.rm(w);
            let k = if op & 1 == 0 { d.imm(1) } else { "CL".into() };
            format!("{} {},{},{}", if op < 0xA8 { "SHLD" } else { "SHRD" }, m, d.r(w), k)
        }
        0xAF | 0xBC | 0xBD => {
            let m = d.rm(w);
            format!("{} {},{}", if op == 0xAF { "IMUL" } else if op == 0xBC { "BSF" } else { "BSR" }, d.r(w), m)
        }
        0xB0 | 0xB1 | 0xC0 | 0xC1 => {
            let m = d.rm(n);
            format!("{} {},{}", if op < 0xC0 { "CMPXCHG" } else { "XADD" }, m, d.r(n))
        }
        0xB2 | 0xB4 | 0xB5 => {
            let m = d.rm(0);
            format!("{} {},{}", ["LSS", "", "LFS", "LGS"][op as usize - 0xB2], d.r(w), m)
        }
        0xB6 | 0xB7 | 0xBE | 0xBF => {
            let m = d.rm(if op & 1 == 0 { 1 } else { 2 });
            format!("{} {},{}", if op & 8 == 0 { "MOVZX" } else { "MOVSX" }, d.r(w), m)
        }
        0xC8..=0xCF => format!("BSWAP {}", reg(op, 4)),
        _ => bad(d, kind),
    }
}

//! 8086 / V30 disassembler (Intel syntax) for the debugger.
//!
//! Addresses are physical (20 bits); the instruction is read from consecutive
//! physical addresses, and branch targets are worked out in the same segment
//! (`addr - ip + target`), which is right as long as the caller passes the
//! linear address of CS:IP.

use emu_core::debug::{Insn, InsnKind};

const R8: [&str; 8] = ["AL", "CL", "DL", "BL", "AH", "CH", "DH", "BH"];
const R16: [&str; 8] = ["AX", "CX", "DX", "BX", "SP", "BP", "SI", "DI"];
const SR: [&str; 4] = ["ES", "CS", "SS", "DS"];
const ALU: [&str; 8] = ["ADD", "OR", "ADC", "SBB", "AND", "SUB", "XOR", "CMP"];
const SHIFT: [&str; 8] = ["ROL", "ROR", "RCL", "RCR", "SHL", "SHR", "SAL", "SAR"];
const JCC: [&str; 16] = ["JO", "JNO", "JB", "JNB", "JZ", "JNZ", "JBE", "JA", "JS", "JNS", "JPE", "JPO", "JL", "JGE", "JLE", "JG"];
const EA: [&str; 8] = ["BX+SI", "BX+DI", "BP+SI", "BP+DI", "SI", "DI", "BP", "BX"];

struct Rd<'a> {
    addr: u32,
    pos: u32,
    rd: &'a mut dyn FnMut(u32) -> u8,
    bytes: Vec<u8>,
}

impl Rd<'_> {
    fn u8(&mut self) -> u8 {
        let v = (self.rd)((self.addr + self.pos) & 0xF_FFFF);
        self.pos += 1;
        self.bytes.push(v);
        v
    }
    fn u16(&mut self) -> u16 {
        let lo = self.u8();
        let hi = self.u8();
        u16::from_le_bytes([lo, hi])
    }
}

/// ModR/M operand text: (reg field, r/m text).
fn modrm(r: &mut Rd, w: bool, seg: Option<&str>) -> (u8, String) {
    let m = r.u8();
    let reg = (m >> 3) & 7;
    let md = m >> 6;
    let rm = m & 7;
    if md == 3 {
        return (reg, if w { R16[rm as usize] } else { R8[rm as usize] }.to_string());
    }
    let size = if w { "WORD PTR " } else { "BYTE PTR " };
    let sp = seg.map(|s| format!("{}:", s)).unwrap_or_default();
    let inner = if md == 0 && rm == 6 {
        format!("{:04X}h", r.u16())
    } else {
        let base = EA[rm as usize];
        match md {
            1 => {
                let d = r.u8() as i8;
                if d < 0 { format!("{}-{:02X}h", base, -(d as i16)) } else { format!("{}+{:02X}h", base, d) }
            }
            2 => format!("{}+{:04X}h", base, r.u16()),
            _ => base.to_string(),
        }
    };
    (reg, format!("{}{}[{}]", size, sp, inner))
}

pub fn disasm(addr: u32, rd: &mut dyn FnMut(u32) -> u8) -> Insn {
    let mut r = Rd { addr, pos: 0, rd, bytes: vec![] };
    let mut seg: Option<&str> = None;
    let mut prefix = String::new();
    let mut kind = InsnKind::Normal;
    let mut target = None;
    let op = loop {
        let op = r.u8();
        match op {
            0x26 | 0x2E | 0x36 | 0x3E => seg = Some(SR[((op >> 3) & 3) as usize]),
            0xF0 => prefix.push_str("LOCK "),
            0xF2 => prefix.push_str("REPNE "),
            0xF3 => prefix.push_str("REP "),
            0x64 => prefix.push_str("REPNC "),
            0x65 => prefix.push_str("REPC "),
            _ => break op,
        }
        if r.pos >= 6 {
            break 0x90;
        }
    };
    let rel = |r: &Rd, d: i32| -> u32 { (addr as i64 + r.pos as i64 + d as i64) as u32 & 0xF_FFFF };
    let text = match op {
        0x00..=0x3F if op & 7 < 6 => {
            let name = ALU[(op >> 3) as usize];
            let w = op & 1 != 0;
            match op & 7 {
                0 | 1 => {
                    let (reg, rm) = modrm(&mut r, w, seg);
                    format!("{} {},{}", name, rm, if w { R16[reg as usize] } else { R8[reg as usize] })
                }
                2 | 3 => {
                    let (reg, rm) = modrm(&mut r, w, seg);
                    format!("{} {},{}", name, if w { R16[reg as usize] } else { R8[reg as usize] }, rm)
                }
                4 => format!("{} AL,{:02X}h", name, r.u8()),
                _ => format!("{} AX,{:04X}h", name, r.u16()),
            }
        }
        0x06 | 0x0E | 0x16 | 0x1E => format!("PUSH {}", SR[(op >> 3) as usize]),
        0x07 | 0x17 | 0x1F => format!("POP {}", SR[(op >> 3) as usize]),
        0x0F => dis_0f(&mut r, seg),
        0x27 => "DAA".into(),
        0x2F => "DAS".into(),
        0x37 => "AAA".into(),
        0x3F => "AAS".into(),
        0x40..=0x47 => format!("INC {}", R16[(op & 7) as usize]),
        0x48..=0x4F => format!("DEC {}", R16[(op & 7) as usize]),
        0x50..=0x57 => format!("PUSH {}", R16[(op & 7) as usize]),
        0x58..=0x5F => format!("POP {}", R16[(op & 7) as usize]),
        0x60 => "PUSHA".into(),
        0x61 => "POPA".into(),
        0x62 => {
            let (reg, rm) = modrm(&mut r, true, seg);
            format!("BOUND {},{}", R16[reg as usize], rm)
        }
        0x68 => format!("PUSH {:04X}h", r.u16()),
        0x6A => format!("PUSH {:02X}h", r.u8()),
        0x69 | 0x6B => {
            let (reg, rm) = modrm(&mut r, true, seg);
            let k = if op == 0x69 { format!("{:04X}h", r.u16()) } else { format!("{:02X}h", r.u8()) };
            format!("IMUL {},{},{}", R16[reg as usize], rm, k)
        }
        0x6C => "INSB".into(),
        0x6D => "INSW".into(),
        0x6E => "OUTSB".into(),
        0x6F => "OUTSW".into(),
        0x70..=0x7F => {
            let d = r.u8() as i8 as i32;
            let t = rel(&r, d);
            kind = InsnKind::CondJump;
            target = Some(t);
            format!("{} {:05X}h", JCC[(op & 15) as usize], t)
        }
        0x80..=0x83 => {
            let w = op & 1 != 0;
            let (reg, rm) = modrm(&mut r, w, seg);
            let k = match op {
                0x81 => format!("{:04X}h", r.u16()),
                0x83 => format!("{:04X}h", r.u8() as i8 as u16),
                _ => format!("{:02X}h", r.u8()),
            };
            format!("{} {},{}", ALU[reg as usize], rm, k)
        }
        0x84 | 0x85 | 0x86 | 0x87 | 0x88..=0x8B => {
            let w = op & 1 != 0;
            let (reg, rm) = modrm(&mut r, w, seg);
            let rn = if w { R16[reg as usize] } else { R8[reg as usize] };
            match op {
                0x84 | 0x85 => format!("TEST {},{}", rm, rn),
                0x86 | 0x87 => format!("XCHG {},{}", rm, rn),
                0x88 | 0x89 => format!("MOV {},{}", rm, rn),
                _ => format!("MOV {},{}", rn, rm),
            }
        }
        0x8C => {
            let (reg, rm) = modrm(&mut r, true, seg);
            format!("MOV {},{}", rm, SR[(reg & 3) as usize])
        }
        0x8D => {
            let (reg, rm) = modrm(&mut r, true, seg);
            format!("LEA {},{}", R16[reg as usize], rm.replace("WORD PTR ", ""))
        }
        0x8E => {
            let (reg, rm) = modrm(&mut r, true, seg);
            format!("MOV {},{}", SR[(reg & 3) as usize], rm)
        }
        0x8F => format!("POP {}", modrm(&mut r, true, seg).1),
        0x90 => "NOP".into(),
        0x91..=0x97 => format!("XCHG AX,{}", R16[(op & 7) as usize]),
        0x98 => "CBW".into(),
        0x99 => "CWD".into(),
        0x9A => {
            let ip = r.u16();
            let cs = r.u16();
            kind = InsnKind::Call;
            target = Some(crate::x86::linear(cs, ip));
            format!("CALL {:04X}:{:04X}", cs, ip)
        }
        0x9B => "WAIT".into(),
        0x9C => "PUSHF".into(),
        0x9D => "POPF".into(),
        0x9E => "SAHF".into(),
        0x9F => "LAHF".into(),
        0xA0..=0xA3 => {
            let m = format!("[{}{:04X}h]", seg.map(|s| format!("{}:", s)).unwrap_or_default(), r.u16());
            match op {
                0xA0 => format!("MOV AL,BYTE PTR {}", m),
                0xA1 => format!("MOV AX,WORD PTR {}", m),
                0xA2 => format!("MOV BYTE PTR {},AL", m),
                _ => format!("MOV WORD PTR {},AX", m),
            }
        }
        0xA4 => "MOVSB".into(),
        0xA5 => "MOVSW".into(),
        0xA6 => "CMPSB".into(),
        0xA7 => "CMPSW".into(),
        0xA8 => format!("TEST AL,{:02X}h", r.u8()),
        0xA9 => format!("TEST AX,{:04X}h", r.u16()),
        0xAA => "STOSB".into(),
        0xAB => "STOSW".into(),
        0xAC => "LODSB".into(),
        0xAD => "LODSW".into(),
        0xAE => "SCASB".into(),
        0xAF => "SCASW".into(),
        0xB0..=0xB7 => format!("MOV {},{:02X}h", R8[(op & 7) as usize], r.u8()),
        0xB8..=0xBF => format!("MOV {},{:04X}h", R16[(op & 7) as usize], r.u16()),
        0xC0 | 0xC1 => {
            let w = op & 1 != 0;
            let (reg, rm) = modrm(&mut r, w, seg);
            format!("{} {},{:02X}h", SHIFT[reg as usize], rm, r.u8())
        }
        0xC2 => {
            kind = InsnKind::Ret;
            format!("RET {:04X}h", r.u16())
        }
        0xC3 => {
            kind = InsnKind::Ret;
            "RET".into()
        }
        0xC4 | 0xC5 => {
            let (reg, rm) = modrm(&mut r, true, seg);
            format!("{} {},{}", if op == 0xC4 { "LES" } else { "LDS" }, R16[reg as usize], rm.replace("WORD PTR ", "DWORD PTR "))
        }
        0xC6 | 0xC7 => {
            let w = op & 1 != 0;
            let (_, rm) = modrm(&mut r, w, seg);
            let k = if w { format!("{:04X}h", r.u16()) } else { format!("{:02X}h", r.u8()) };
            format!("MOV {},{}", rm, k)
        }
        0xC8 => {
            let a = r.u16();
            format!("ENTER {:04X}h,{:02X}h", a, r.u8())
        }
        0xC9 => "LEAVE".into(),
        0xCA => {
            kind = InsnKind::Ret;
            format!("RETF {:04X}h", r.u16())
        }
        0xCB => {
            kind = InsnKind::Ret;
            "RETF".into()
        }
        0xCC => {
            kind = InsnKind::Call;
            "INT 3".into()
        }
        0xCD => {
            kind = InsnKind::Call;
            format!("INT {:02X}h", r.u8())
        }
        0xCE => "INTO".into(),
        0xCF => {
            kind = InsnKind::Ret;
            "IRET".into()
        }
        0xD0..=0xD3 => {
            let w = op & 1 != 0;
            let (reg, rm) = modrm(&mut r, w, seg);
            format!("{} {},{}", SHIFT[reg as usize], rm, if op & 2 != 0 { "CL" } else { "1" })
        }
        0xD4 => format!("AAM {:02X}h", r.u8()),
        0xD5 => format!("AAD {:02X}h", r.u8()),
        0xD6 => "SALC".into(),
        0xD7 => "XLAT".into(),
        0xD8..=0xDF => {
            let (k, rm) = modrm(&mut r, true, seg);
            // (with a register it is the last byte)
            let m = r.bytes[r.bytes.len() - 1];
            let name = match rm.strip_prefix("WORD PTR ") {
                Some(rm) => crate::fpu::dis::memory(op, k).map(|(name, size)| format!("{} {}{}", name, size, rm)),
                None => crate::fpu::dis::register(op, m),
            };
            name.unwrap_or_else(|| format!("ESC {:02X}h,{}", op & 7, rm))
        }
        0xE0..=0xE3 => {
            let d = r.u8() as i8 as i32;
            let t = rel(&r, d);
            kind = InsnKind::CondJump;
            target = Some(t);
            format!("{} {:05X}h", ["LOOPNZ", "LOOPZ", "LOOP", "JCXZ"][(op & 3) as usize], t)
        }
        0xE4 => format!("IN AL,{:02X}h", r.u8()),
        0xE5 => format!("IN AX,{:02X}h", r.u8()),
        0xE6 => format!("OUT {:02X}h,AL", r.u8()),
        0xE7 => format!("OUT {:02X}h,AX", r.u8()),
        0xE8 => {
            let d = r.u16() as i16 as i32;
            let t = rel(&r, d);
            kind = InsnKind::Call;
            target = Some(t);
            format!("CALL {:05X}h", t)
        }
        0xE9 | 0xEB => {
            let d = if op == 0xE9 { r.u16() as i16 as i32 } else { r.u8() as i8 as i32 };
            let t = rel(&r, d);
            kind = InsnKind::Jump;
            target = Some(t);
            format!("JMP {:05X}h", t)
        }
        0xEA => {
            let ip = r.u16();
            let cs = r.u16();
            kind = InsnKind::Jump;
            target = Some(crate::x86::linear(cs, ip));
            format!("JMP {:04X}:{:04X}", cs, ip)
        }
        0xEC => "IN AL,DX".into(),
        0xED => "IN AX,DX".into(),
        0xEE => "OUT DX,AL".into(),
        0xEF => "OUT DX,AX".into(),
        0xF4 => {
            kind = InsnKind::Halt;
            "HLT".into()
        }
        0xF5 => "CMC".into(),
        0xF6 | 0xF7 => {
            let w = op & 1 != 0;
            let (reg, rm) = modrm(&mut r, w, seg);
            match reg {
                0 | 1 => {
                    let k = if w { format!("{:04X}h", r.u16()) } else { format!("{:02X}h", r.u8()) };
                    format!("TEST {},{}", rm, k)
                }
                _ => format!("{} {}", ["", "", "NOT", "NEG", "MUL", "IMUL", "DIV", "IDIV"][reg as usize], rm),
            }
        }
        0xF8 => "CLC".into(),
        0xF9 => "STC".into(),
        0xFA => "CLI".into(),
        0xFB => "STI".into(),
        0xFC => "CLD".into(),
        0xFD => "STD".into(),
        0xFE => {
            let (reg, rm) = modrm(&mut r, false, seg);
            format!("{} {}", if reg == 0 { "INC" } else if reg == 1 { "DEC" } else { "???" }, rm)
        }
        0xFF => {
            let (reg, rm) = modrm(&mut r, true, seg);
            match reg {
                0 => format!("INC {}", rm),
                1 => format!("DEC {}", rm),
                2 => {
                    kind = InsnKind::Call;
                    format!("CALL {}", rm)
                }
                3 => {
                    kind = InsnKind::Call;
                    format!("CALL FAR {}", rm.replace("WORD PTR ", "DWORD PTR "))
                }
                4 => {
                    kind = InsnKind::Jump;
                    format!("JMP {}", rm)
                }
                5 => {
                    kind = InsnKind::Jump;
                    format!("JMP FAR {}", rm.replace("WORD PTR ", "DWORD PTR "))
                }
                6 => format!("PUSH {}", rm),
                _ => format!("??? {}", rm),
            }
        }
        _ => format!("DB {:02X}h", op),
    };
    let len = r.pos;
    Insn { addr, len, text: format!("{}{}", prefix, text), bytes: r.bytes, kind, target }
}

fn dis_0f(r: &mut Rd, seg: Option<&str>) -> String {
    let op = r.u8();
    match op {
        0x10..=0x1F => {
            let w = op & 1 != 0;
            let name = ["TEST1", "CLR1", "SET1", "NOT1"][((op >> 1) & 3) as usize];
            let (_, rm) = modrm(r, w, seg);
            if op & 8 != 0 { format!("{} {},{:02X}h", name, rm, r.u8()) } else { format!("{} {},CL", name, rm) }
        }
        0x20 => "ADD4S".into(),
        0x22 => "SUB4S".into(),
        0x26 => "CMP4S".into(),
        0x28 => format!("ROL4 {}", modrm(r, false, seg).1),
        0x2A => format!("ROR4 {}", modrm(r, false, seg).1),
        0x31 | 0x33 => {
            let (reg, rm) = modrm(r, false, seg);
            format!("{} {},{}", if op == 0x31 { "INS" } else { "EXT" }, rm, R8[reg as usize])
        }
        0x39 | 0x3B => {
            let (_, rm) = modrm(r, false, seg);
            format!("{} {},{:02X}h", if op == 0x39 { "INS" } else { "EXT" }, rm, r.u8())
        }
        0xFF => format!("BRKEM {:02X}h", r.u8()),
        _ => format!("DB 0Fh,{:02X}h", op),
    }
}

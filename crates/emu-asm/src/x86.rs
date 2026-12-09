//! The 8086 instruction set with the 80186 / V30 additions (PUSH imm, PUSHA / POPA,
//! shifts by an immediate, IMUL r,r/m,imm, ENTER / LEAVE, INS / OUTS), in Intel
//! syntax as NASM / MASM write it:
//!
//! * registers `AL`...`BH`, `AX`...`DI`, `ES CS SS DS`
//! * memory `[BX+SI+disp]` (any 8086 base / index pair, or a bare address), with a
//!   segment override written `ES:[...]` or `[ES:...]`; its size comes from the
//!   other operand or from `BYTE` / `WORD` (`PTR` may follow)
//! * immediates are expressions; displacements and the immediates of the ALU
//!   instructions, PUSH and IMUL take the short (sign-extended byte) form when the
//!   value allows it
//! * `JMP` / `CALL label` (near), `JMP SHORT label`, `JMP FAR seg:off`,
//!   `JMP FAR [mem]`, `CALL FAR seg:off`; conditional jumps out of the short range
//!   become the opposite condition over a near JMP (5 bytes)
//! * prefixes `REP REPE REPZ REPNE REPNZ LOCK` and `ES CS SS DS` may stand before
//!   an instruction on the same line (`REP MOVSB`, `CS LODSB`)

use super::{err, split_args, Asm};

/// Instructions with no operands.
const PLAIN: &[(&str, &[u8])] = &[
    ("aaa", &[0x37]),
    ("aad", &[0xD5, 0x0A]),
    ("aam", &[0xD4, 0x0A]),
    ("aas", &[0x3F]),
    ("cbw", &[0x98]),
    ("clc", &[0xF8]),
    ("cld", &[0xFC]),
    ("cli", &[0xFA]),
    ("cmc", &[0xF5]),
    ("cmpsb", &[0xA6]),
    ("cmpsw", &[0xA7]),
    ("cwd", &[0x99]),
    ("daa", &[0x27]),
    ("das", &[0x2F]),
    ("hlt", &[0xF4]),
    ("insb", &[0x6C]),
    ("insw", &[0x6D]),
    ("int3", &[0xCC]),
    ("into", &[0xCE]),
    ("iret", &[0xCF]),
    ("lahf", &[0x9F]),
    ("leave", &[0xC9]),
    ("lodsb", &[0xAC]),
    ("lodsw", &[0xAD]),
    ("movsb", &[0xA4]),
    ("movsw", &[0xA5]),
    ("nop", &[0x90]),
    ("outsb", &[0x6E]),
    ("outsw", &[0x6F]),
    ("popa", &[0x61]),
    ("popf", &[0x9D]),
    ("pusha", &[0x60]),
    ("pushf", &[0x9C]),
    ("sahf", &[0x9E]),
    ("scasb", &[0xAE]),
    ("scasw", &[0xAF]),
    ("stc", &[0xF9]),
    ("std", &[0xFD]),
    ("sti", &[0xFB]),
    ("stosb", &[0xAA]),
    ("stosw", &[0xAB]),
    ("wait", &[0x9B]),
    ("xlat", &[0xD7]),
    ("xlatb", &[0xD7]),
];

const PREFIX: &[(&str, u8)] = &[
    ("rep", 0xF3),
    ("repe", 0xF3),
    ("repz", 0xF3),
    ("repne", 0xF2),
    ("repnz", 0xF2),
    ("lock", 0xF0),
    ("es", 0x26),
    ("cs", 0x2E),
    ("ss", 0x36),
    ("ds", 0x3E),
];

const ALU: &[&str] = &["add", "or", "adc", "sbb", "and", "sub", "xor", "cmp"];
const SHIFT: &[(&str, u8)] = &[("rol", 0), ("ror", 1), ("rcl", 2), ("rcr", 3), ("shl", 4), ("sal", 4), ("shr", 5), ("sar", 7)];
const UNARY: &[(&str, u8)] = &[("not", 2), ("neg", 3), ("mul", 4), ("imul", 5), ("div", 6), ("idiv", 7)];
const JCC: &[(&str, u8)] = &[
    ("jo", 0x70),
    ("jno", 0x71),
    ("jb", 0x72),
    ("jc", 0x72),
    ("jnae", 0x72),
    ("jnb", 0x73),
    ("jae", 0x73),
    ("jnc", 0x73),
    ("je", 0x74),
    ("jz", 0x74),
    ("jne", 0x75),
    ("jnz", 0x75),
    ("jbe", 0x76),
    ("jna", 0x76),
    ("ja", 0x77),
    ("jnbe", 0x77),
    ("js", 0x78),
    ("jns", 0x79),
    ("jp", 0x7A),
    ("jpe", 0x7A),
    ("jnp", 0x7B),
    ("jpo", 0x7B),
    ("jl", 0x7C),
    ("jnge", 0x7C),
    ("jge", 0x7D),
    ("jnl", 0x7D),
    ("jle", 0x7E),
    ("jng", 0x7E),
    ("jg", 0x7F),
    ("jnle", 0x7F),
];
const LOOPS: &[(&str, u8)] = &[("loopne", 0xE0), ("loopnz", 0xE0), ("loope", 0xE1), ("loopz", 0xE1), ("loop", 0xE2), ("jcxz", 0xE3)];

const R8: &[&str] = &["al", "cl", "dl", "bl", "ah", "ch", "dh", "bh"];
const R16: &[&str] = &["ax", "cx", "dx", "bx", "sp", "bp", "si", "di"];
const SEG: &[&str] = &["es", "cs", "ss", "ds"];

#[derive(Clone, Debug)]
struct Mem {
    /// 1 / 2 bytes, if written
    size: Option<u8>,
    /// segment override prefix
    seg: Option<u8>,
    /// r/m field, None for a bare address
    rm: Option<u8>,
    disp: i64,
    /// a displacement was written (or the base is BP alone)
    has_disp: bool,
}

#[derive(Clone, Debug)]
enum Opnd {
    R8(u8),
    R16(u8),
    Seg(u8),
    Mem(Mem),
    Imm(i64),
    /// seg:off
    Far(i64, i64),
}

/// How a jump was written: SHORT, NEAR, FAR or nothing.
#[derive(Clone, Copy, PartialEq)]
enum Dist {
    Any,
    Short,
    Near,
    Far,
}

fn reg_index(list: &[&str], s: &str) -> Option<u8> {
    list.iter().position(|r| r.eq_ignore_ascii_case(s)).map(|i| i as u8)
}

/// Strip a leading keyword (`byte`, `ptr`, ...), case-insensitive.
fn strip_word<'a>(s: &'a str, w: &str) -> Option<&'a str> {
    let t = s.trim_start();
    if t.len() > w.len() && t[..w.len()].eq_ignore_ascii_case(w) {
        let rest = &t[w.len()..];
        if rest.starts_with(|c: char| c.is_whitespace() || c == '[') {
            return Some(rest.trim_start());
        }
    }
    None
}

fn top_colon(s: &str) -> Option<usize> {
    let mut depth = 0;
    let mut quote = false;
    for (i, c) in s.char_indices() {
        match c {
            '\'' => quote = !quote,
            '(' | '[' if !quote => depth += 1,
            ')' | ']' if !quote => depth -= 1,
            ':' if !quote && depth == 0 => return Some(i),
            _ => {}
        }
    }
    None
}

fn operand(a: &mut Asm, s: &str) -> Result<(Opnd, Dist), String> {
    let mut s = s.trim();
    let mut size = None;
    let mut dist = Dist::Any;
    loop {
        if let Some(r) = strip_word(s, "byte") {
            size = Some(1);
            s = r;
        } else if let Some(r) = strip_word(s, "word") {
            size = Some(2);
            s = r;
        } else if let Some(r) = strip_word(s, "ptr") {
            s = r;
        } else if let Some(r) = strip_word(s, "short") {
            dist = Dist::Short;
            s = r;
        } else if let Some(r) = strip_word(s, "near") {
            dist = Dist::Near;
            s = r;
        } else if let Some(r) = strip_word(s, "far") {
            dist = Dist::Far;
            s = r;
        } else {
            break;
        }
    }
    if let Some(i) = reg_index(R8, s) {
        return Ok((Opnd::R8(i), dist));
    }
    if let Some(i) = reg_index(R16, s) {
        return Ok((Opnd::R16(i), dist));
    }
    if let Some(i) = reg_index(SEG, s) {
        return Ok((Opnd::Seg(i), dist));
    }
    // ES:[...]
    let mut seg = None;
    if let Some(i) = top_colon(s) {
        let (l, r) = (s[..i].trim(), s[i + 1..].trim());
        if let (Some(sg), true) = (reg_index(SEG, l), r.starts_with('[')) {
            seg = Some(sg);
            s = r;
        } else if !s.starts_with('[') {
            let sv = a.expr(l)?;
            let ov = a.expr(r)?;
            return Ok((Opnd::Far(sv, ov), dist));
        }
    }
    if s.starts_with('[') && s.ends_with(']') {
        let mut inner = s[1..s.len() - 1].trim();
        if let Some(i) = top_colon(inner) {
            let sg = reg_index(SEG, inner[..i].trim()).ok_or_else(|| format!("bad segment in '{}'", s))?;
            seg = Some(sg);
            inner = inner[i + 1..].trim();
        }
        let mut m = memory(a, inner)?;
        m.size = size;
        m.seg = seg;
        return Ok((Opnd::Mem(m), dist));
    }
    if size.is_some() {
        return err(format!("'{}': BYTE / WORD needs a memory operand", s));
    }
    Ok((Opnd::Imm(a.expr(s)?), dist))
}

/// The inside of `[...]`: base / index registers and a displacement.
fn memory(a: &mut Asm, s: &str) -> Result<Mem, String> {
    let mut regs: Vec<u8> = vec![];
    let mut expr = String::new();
    let mut depth = 0;
    let mut start = 0;
    let bytes: Vec<char> = s.chars().collect();
    let mut terms: Vec<(char, String)> = vec![];
    let mut sign = '+';
    for (i, &c) in bytes.iter().enumerate() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            '+' | '-' if depth == 0 && i > start => {
                terms.push((sign, bytes[start..i].iter().collect::<String>().trim().to_string()));
                sign = c;
                start = i + 1;
            }
            '+' | '-' if depth == 0 && i == start => {
                // a sign right at the start of a term
                if c == '-' {
                    sign = if sign == '-' { '+' } else { '-' };
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    terms.push((sign, bytes[start..].iter().collect::<String>().trim().to_string()));
    for (sign, t) in terms {
        if t.is_empty() {
            return err(format!("bad address '[{}]'", s));
        }
        if let Some(r) = reg_index(R16, &t) {
            if sign == '-' || ![3, 5, 6, 7].contains(&r) {
                return err(format!("'{}' cannot address memory", t));
            }
            regs.push(r);
        } else {
            expr.push(sign);
            expr.push('(');
            expr.push_str(&t);
            expr.push(')');
        }
    }
    regs.sort();
    // BX 3, BP 5, SI 6, DI 7
    let rm = match regs.as_slice() {
        [] => None,
        [3, 6] => Some(0),
        [3, 7] => Some(1),
        [5, 6] => Some(2),
        [5, 7] => Some(3),
        [6] => Some(4),
        [7] => Some(5),
        [5] => Some(6),
        [3] => Some(7),
        _ => return err(format!("'[{}]' is not an 8086 address", s)),
    };
    let has = !expr.is_empty();
    let disp = if has { a.expr(&expr)? } else { 0 };
    Ok(Mem { size: None, seg: None, rm, disp, has_disp: has || rm == Some(6) })
}

/// The instruction being put together: prefixes, bytes, and the short / long
/// choices made for it (one bit each, in order).
struct Enc<'a> {
    a: &'a mut Asm,
    out: Vec<u8>,
    /// choices: whether each can be short
    wants: Vec<bool>,
    /// pass 3 and later: the choices as made in pass 2
    fixed: Option<u32>,
    n: usize,
}

impl Enc<'_> {
    /// Is choice `n` short? `can` says whether the value allows it now.
    fn short(&mut self, can: bool) -> bool {
        let i = self.n;
        self.n += 1;
        self.wants.push(can);
        match self.fixed {
            Some(f) => f >> i & 1 != 0,
            None => can,
        }
    }
}

fn fits8(v: i64) -> bool {
    (-128..=127).contains(&v)
}

fn imm8(a: &Asm, v: i64) -> Result<u8, String> {
    if a.is_final() && !(-128..=255).contains(&v) {
        return err(format!("{} does not fit in a byte", v));
    }
    Ok(v as u8)
}

fn imm16(a: &Asm, v: i64) -> Result<[u8; 2], String> {
    if a.is_final() && !(-32768..=65535).contains(&v) {
        return err(format!("{} does not fit in a word", v));
    }
    Ok((v as u16).to_le_bytes())
}

/// Encode one instruction (without its prefix words) into `e`.
fn instruction(e: &mut Enc, w: &str, args: &str) -> Result<(), String> {
    if let Some((_, b)) = PLAIN.iter().find(|(n, _)| *n == w) {
        if !args.trim().is_empty() && !(w == "aam" || w == "aad") {
            return err(format!("{} takes no operands", w));
        }
        if (w == "aam" || w == "aad") && !args.trim().is_empty() {
            let v = e.a.expr(args)?;
            e.out.push(b[0]);
            e.out.push(imm8(e.a, v)?);
            return Ok(());
        }
        e.out.extend_from_slice(b);
        return Ok(());
    }
    if let Some((_, p)) = PREFIX.iter().find(|(n, _)| *n == w) {
        let a = args.trim();
        if a.is_empty() {
            e.out.push(*p);
            return Ok(());
        }
        e.out.push(*p);
        let (w2, a2) = match a.find(char::is_whitespace) {
            Some(i) => (&a[..i], a[i..].trim()),
            None => (a, ""),
        };
        return instruction(e, &w2.to_ascii_lowercase(), a2);
    }
    let raw = split_args(args);
    let mut ops = vec![];
    let mut dists = vec![];
    for r in &raw {
        let (o, d) = operand(e.a, r)?;
        ops.push(o);
        dists.push(d);
    }
    let dist = dists.first().copied().unwrap_or(Dist::Any);
    use Opnd::*;

    if let Some(op) = ALU.iter().position(|n| *n == w) {
        let op = op as u8;
        return match ops.as_slice() {
            [R8(d), R8(s)] => Ok(e.out.extend([op * 8, 0xC0 | s << 3 | d])),
            [R16(d), R16(s)] => Ok(e.out.extend([op * 8 + 1, 0xC0 | s << 3 | d])),
            [Mem(m), R8(r)] => rm_op(e, &[op * 8], *r, m),
            [Mem(m), R16(r)] => rm_op(e, &[op * 8 + 1], *r, m),
            [R8(r), Mem(m)] => rm_op(e, &[op * 8 + 2], *r, m),
            [R16(r), Mem(m)] => rm_op(e, &[op * 8 + 3], *r, m),
            [R8(0), Imm(v)] => {
                let b = imm8(e.a, *v)?;
                Ok(e.out.extend([op * 8 + 4, b]))
            }
            [R8(r), Imm(v)] => {
                let b = imm8(e.a, *v)?;
                Ok(e.out.extend([0x80, 0xC0 | op << 3 | r, b]))
            }
            [R16(r), Imm(v)] => {
                let v = *v;
                if e.short(fits8(v)) {
                    let b = imm8(e.a, v)?;
                    Ok(e.out.extend([0x83, 0xC0 | op << 3 | r, b]))
                } else if *r == 0 {
                    let b = imm16(e.a, v)?;
                    e.out.push(op * 8 + 5);
                    Ok(e.out.extend(b))
                } else {
                    let b = imm16(e.a, v)?;
                    e.out.extend([0x81, 0xC0 | op << 3 | r]);
                    Ok(e.out.extend(b))
                }
            }
            [Mem(m), Imm(v)] => {
                let v = *v;
                match need_size(m)? {
                    1 => {
                        rm_op(e, &[0x80], op, m)?;
                        let b = imm8(e.a, v)?;
                        Ok(e.out.push(b))
                    }
                    _ => {
                        if e.short(fits8(v)) {
                            rm_op(e, &[0x83], op, m)?;
                            let b = imm8(e.a, v)?;
                            Ok(e.out.push(b))
                        } else {
                            rm_op(e, &[0x81], op, m)?;
                            let b = imm16(e.a, v)?;
                            Ok(e.out.extend(b))
                        }
                    }
                }
            }
            _ => bad(w, args),
        };
    }
    if let Some((_, op)) = SHIFT.iter().find(|(n, _)| *n == w) {
        let op = *op;
        let (base, target) = match ops.first() {
            Some(R8(r)) => (0, Reg(*r)),
            Some(R16(r)) => (1, Reg(*r)),
            Some(Mem(m)) => (need_size(m)? as u8 - 1, Target::M(m.clone())),
            _ => return bad(w, args),
        };
        return match ops.get(1) {
            Some(Imm(1)) | None => target.emit(e, &[0xD0 + base], op),
            Some(R8(1)) => target.emit(e, &[0xD2 + base], op),
            Some(Imm(v)) => {
                let v = *v;
                target.emit(e, &[0xC0 + base], op)?;
                let b = imm8(e.a, v)?;
                Ok(e.out.push(b))
            }
            _ => bad(w, args),
        };
    }
    if let Some((_, op)) = UNARY.iter().find(|(n, _)| *n == w) {
        // IMUL r16, r/m16, imm (80186)
        if w == "imul" && ops.len() >= 2 {
            let (r, src, v) = match ops.as_slice() {
                [R16(r), R16(s), Imm(v)] => (*r, Reg(*s), *v),
                [R16(r), Mem(m), Imm(v)] => (*r, Target::M(m.clone()), *v),
                [R16(r), Imm(v)] => (*r, Reg(*r), *v),
                _ => return bad(w, args),
            };
            return if e.short(fits8(v)) {
                src.emit(e, &[0x6B], r)?;
                let b = imm8(e.a, v)?;
                Ok(e.out.push(b))
            } else {
                src.emit(e, &[0x69], r)?;
                let b = imm16(e.a, v)?;
                Ok(e.out.extend(b))
            };
        }
        return match ops.as_slice() {
            [R8(r)] => Ok(e.out.extend([0xF6, 0xC0 | op << 3 | r])),
            [R16(r)] => Ok(e.out.extend([0xF7, 0xC0 | op << 3 | r])),
            [Mem(m)] => {
                let s = need_size(m)?;
                rm_op(e, &[0xF5 + s], *op, m)
            }
            _ => bad(w, args),
        };
    }
    match w {
        "mov" => match ops.as_slice() {
            [R8(d), R8(s)] => Ok(e.out.extend([0x88, 0xC0 | s << 3 | d])),
            [R16(d), R16(s)] => Ok(e.out.extend([0x89, 0xC0 | s << 3 | d])),
            [Mem(m), R8(0)] if m.rm.is_none() => direct(e, 0xA2, m),
            [Mem(m), R16(0)] if m.rm.is_none() => direct(e, 0xA3, m),
            [R8(0), Mem(m)] if m.rm.is_none() => direct(e, 0xA0, m),
            [R16(0), Mem(m)] if m.rm.is_none() => direct(e, 0xA1, m),
            [Mem(m), R8(r)] => rm_op(e, &[0x88], *r, m),
            [Mem(m), R16(r)] => rm_op(e, &[0x89], *r, m),
            [R8(r), Mem(m)] => rm_op(e, &[0x8A], *r, m),
            [R16(r), Mem(m)] => rm_op(e, &[0x8B], *r, m),
            [R16(d), Seg(s)] => Ok(e.out.extend([0x8C, 0xC0 | s << 3 | d])),
            [Mem(m), Seg(s)] => rm_op(e, &[0x8C], *s, m),
            [Seg(s), R16(r)] => Ok(e.out.extend([0x8E, 0xC0 | s << 3 | r])),
            [Seg(s), Mem(m)] => rm_op(e, &[0x8E], *s, m),
            [R8(r), Imm(v)] => {
                let b = imm8(e.a, *v)?;
                Ok(e.out.extend([0xB0 + r, b]))
            }
            [R16(r), Imm(v)] => {
                let b = imm16(e.a, *v)?;
                e.out.push(0xB8 + r);
                Ok(e.out.extend(b))
            }
            [Mem(m), Imm(v)] => {
                let v = *v;
                if need_size(m)? == 1 {
                    rm_op(e, &[0xC6], 0, m)?;
                    let b = imm8(e.a, v)?;
                    Ok(e.out.push(b))
                } else {
                    rm_op(e, &[0xC7], 0, m)?;
                    let b = imm16(e.a, v)?;
                    Ok(e.out.extend(b))
                }
            }
            _ => bad(w, args),
        },
        "test" => match ops.as_slice() {
            [R8(d), R8(s)] => Ok(e.out.extend([0x84, 0xC0 | s << 3 | d])),
            [R16(d), R16(s)] => Ok(e.out.extend([0x85, 0xC0 | s << 3 | d])),
            [Mem(m), R8(r)] | [R8(r), Mem(m)] => rm_op(e, &[0x84], *r, m),
            [Mem(m), R16(r)] | [R16(r), Mem(m)] => rm_op(e, &[0x85], *r, m),
            [R8(0), Imm(v)] => {
                let b = imm8(e.a, *v)?;
                Ok(e.out.extend([0xA8, b]))
            }
            [R16(0), Imm(v)] => {
                let b = imm16(e.a, *v)?;
                e.out.push(0xA9);
                Ok(e.out.extend(b))
            }
            [R8(r), Imm(v)] => {
                let b = imm8(e.a, *v)?;
                Ok(e.out.extend([0xF6, 0xC0 | r, b]))
            }
            [R16(r), Imm(v)] => {
                let b = imm16(e.a, *v)?;
                e.out.extend([0xF7, 0xC0 | r]);
                Ok(e.out.extend(b))
            }
            [Mem(m), Imm(v)] => {
                let v = *v;
                if need_size(m)? == 1 {
                    rm_op(e, &[0xF6], 0, m)?;
                    let b = imm8(e.a, v)?;
                    Ok(e.out.push(b))
                } else {
                    rm_op(e, &[0xF7], 0, m)?;
                    let b = imm16(e.a, v)?;
                    Ok(e.out.extend(b))
                }
            }
            _ => bad(w, args),
        },
        "xchg" => match ops.as_slice() {
            [R16(0), R16(r)] | [R16(r), R16(0)] => Ok(e.out.push(0x90 + r)),
            [R8(d), R8(s)] => Ok(e.out.extend([0x86, 0xC0 | s << 3 | d])),
            [R16(d), R16(s)] => Ok(e.out.extend([0x87, 0xC0 | s << 3 | d])),
            [Mem(m), R8(r)] | [R8(r), Mem(m)] => rm_op(e, &[0x86], *r, m),
            [Mem(m), R16(r)] | [R16(r), Mem(m)] => rm_op(e, &[0x87], *r, m),
            _ => bad(w, args),
        },
        "inc" | "dec" => {
            let op = (w == "dec") as u8;
            match ops.as_slice() {
                [R16(r)] => Ok(e.out.push(0x40 + op * 8 + r)),
                [R8(r)] => Ok(e.out.extend([0xFE, 0xC0 | op << 3 | r])),
                [Mem(m)] => {
                    let s = need_size(m)?;
                    rm_op(e, &[0xFD + s], op, m)
                }
                _ => bad(w, args),
            }
        }
        "push" => match ops.as_slice() {
            [R16(r)] => Ok(e.out.push(0x50 + r)),
            [Seg(s)] => Ok(e.out.push(0x06 + s * 8)),
            [Mem(m)] => rm_op(e, &[0xFF], 6, m),
            [Imm(v)] => {
                let v = *v;
                if e.short(fits8(v)) {
                    let b = imm8(e.a, v)?;
                    Ok(e.out.extend([0x6A, b]))
                } else {
                    let b = imm16(e.a, v)?;
                    e.out.push(0x68);
                    Ok(e.out.extend(b))
                }
            }
            _ => bad(w, args),
        },
        "pop" => match ops.as_slice() {
            [R16(r)] => Ok(e.out.push(0x58 + r)),
            [Seg(1)] => err("POP CS is not an 8086 instruction here"),
            [Seg(s)] => Ok(e.out.push(0x07 + s * 8)),
            [Mem(m)] => rm_op(e, &[0x8F], 0, m),
            _ => bad(w, args),
        },
        "lea" | "lds" | "les" => {
            let opc = match w {
                "lea" => 0x8D,
                "lds" => 0xC5,
                _ => 0xC4,
            };
            match ops.as_slice() {
                [R16(r), Mem(m)] => rm_op(e, &[opc], *r, m),
                _ => bad(w, args),
            }
        }
        "in" => match ops.as_slice() {
            [R8(0), Imm(p)] => {
                let b = imm8(e.a, *p)?;
                Ok(e.out.extend([0xE4, b]))
            }
            [R16(0), Imm(p)] => {
                let b = imm8(e.a, *p)?;
                Ok(e.out.extend([0xE5, b]))
            }
            [R8(0), R16(2)] => Ok(e.out.push(0xEC)),
            [R16(0), R16(2)] => Ok(e.out.push(0xED)),
            _ => bad(w, args),
        },
        "out" => match ops.as_slice() {
            [Imm(p), R8(0)] => {
                let b = imm8(e.a, *p)?;
                Ok(e.out.extend([0xE6, b]))
            }
            [Imm(p), R16(0)] => {
                let b = imm8(e.a, *p)?;
                Ok(e.out.extend([0xE7, b]))
            }
            [R16(2), R8(0)] => Ok(e.out.push(0xEE)),
            [R16(2), R16(0)] => Ok(e.out.push(0xEF)),
            _ => bad(w, args),
        },
        "int" => match ops.as_slice() {
            [Imm(v)] => {
                let b = imm8(e.a, *v)?;
                Ok(e.out.extend([0xCD, b]))
            }
            _ => bad(w, args),
        },
        "ret" | "retn" | "retf" => {
            let far = w == "retf";
            match ops.as_slice() {
                [] => Ok(e.out.push(if far { 0xCB } else { 0xC3 })),
                [Imm(v)] => {
                    let b = imm16(e.a, *v)?;
                    e.out.push(if far { 0xCA } else { 0xC2 });
                    Ok(e.out.extend(b))
                }
                _ => bad(w, args),
            }
        }
        "enter" => match ops.as_slice() {
            [Imm(s), Imm(l)] => {
                let s = imm16(e.a, *s)?;
                let l = imm8(e.a, *l)?;
                e.out.push(0xC8);
                e.out.extend(s);
                Ok(e.out.push(l))
            }
            _ => bad(w, args),
        },
        "jmp" | "call" => {
            let call = w == "call";
            match (ops.as_slice(), dist) {
                ([Far(s, o)], _) => {
                    let o = imm16(e.a, *o)?;
                    let s = imm16(e.a, *s)?;
                    e.out.push(if call { 0x9A } else { 0xEA });
                    e.out.extend(o);
                    Ok(e.out.extend(s))
                }
                ([R16(r)], _) => Ok(e.out.extend([0xFF, 0xC0 | (if call { 2 } else { 4 }) << 3 | r])),
                ([Mem(m)], Dist::Far) => rm_op(e, &[0xFF], if call { 3 } else { 5 }, m),
                ([Mem(m)], _) => rm_op(e, &[0xFF], if call { 2 } else { 4 }, m),
                ([Imm(t)], d) => {
                    let t = *t;
                    if call {
                        let d = t - (e.a.pc + e.out.len() as i64 + 3);
                        e.out.push(0xE8);
                        return Ok(e.out.extend((d as u16).to_le_bytes()));
                    }
                    let here = e.a.pc + e.out.len() as i64;
                    let d8 = t - (here + 2);
                    let short = match d {
                        Dist::Short => true,
                        Dist::Near => false,
                        _ => e.short(fits8(d8)),
                    };
                    if short {
                        if e.a.is_final() && !fits8(d8) {
                            return err(format!("short jump out of range ({})", d8));
                        }
                        Ok(e.out.extend([0xEB, d8 as u8]))
                    } else {
                        let d = t - (here + 3);
                        e.out.push(0xE9);
                        Ok(e.out.extend((d as u16).to_le_bytes()))
                    }
                }
                _ => bad(w, args),
            }
        }
        _ => {
            if let Some((_, op)) = JCC.iter().find(|(n, _)| *n == w) {
                let [Imm(t)] = ops.as_slice() else { return bad(w, args) };
                let t = *t;
                let here = e.a.pc + e.out.len() as i64;
                let d8 = t - (here + 2);
                let short = if dist == Dist::Short { true } else { e.short(fits8(d8)) };
                if short {
                    if e.a.is_final() && !fits8(d8) {
                        return err(format!("conditional jump out of range ({})", d8));
                    }
                    return Ok(e.out.extend([*op, d8 as u8]));
                }
                // the opposite condition over a near JMP
                let d = t - (here + 5);
                e.out.extend([op ^ 1, 3, 0xE9]);
                return Ok(e.out.extend((d as u16).to_le_bytes()));
            }
            if let Some((_, op)) = LOOPS.iter().find(|(n, _)| *n == w) {
                let [Imm(t)] = ops.as_slice() else { return bad(w, args) };
                let d8 = *t - (e.a.pc + e.out.len() as i64 + 2);
                if e.a.is_final() && !fits8(d8) {
                    return err(format!("{} out of range ({})", w, d8));
                }
                return Ok(e.out.extend([*op, d8 as u8]));
            }
            err(format!("unknown instruction '{}'", w))
        }
    }
}

use Target::Reg;

/// A register or memory operand of a ModR/M instruction.
enum Target {
    Reg(u8),
    M(Mem),
}

impl Target {
    fn emit(&self, e: &mut Enc, opc: &[u8], reg: u8) -> Result<(), String> {
        match self {
            Target::Reg(r) => {
                e.out.extend_from_slice(opc);
                e.out.push(0xC0 | reg << 3 | r);
                Ok(())
            }
            Target::M(m) => rm_op(e, opc, reg, m),
        }
    }
}

fn bad(w: &str, args: &str) -> Result<(), String> {
    err(format!("{} {}: operands not allowed", w.to_ascii_uppercase(), args))
}

fn need_size(m: &Mem) -> Result<u8, String> {
    m.size.ok_or_else(|| "memory operand needs BYTE or WORD".to_string())
}

/// MOV AL/AX to or from a bare address (A0h-A3h).
fn direct(e: &mut Enc, opc: u8, m: &Mem) -> Result<(), String> {
    if let Some(s) = m.seg {
        e.out.push(0x26 + s * 8);
    }
    let d = imm16(e.a, m.disp)?;
    e.out.push(opc);
    e.out.extend(d);
    Ok(())
}

/// An instruction with a ModR/M byte on memory: prefix, opcode, ModR/M, displacement.
fn rm_op(e: &mut Enc, opc: &[u8], reg: u8, m: &Mem) -> Result<(), String> {
    if let Some(s) = m.seg {
        e.out.push(0x26 + s * 8);
    }
    e.out.extend_from_slice(opc);
    let reg = (reg & 7) << 3;
    match m.rm {
        None => {
            let d = imm16(e.a, m.disp)?;
            e.out.push(reg | 6);
            e.out.extend(d);
        }
        Some(rm) if !m.has_disp => e.out.push(reg | rm),
        Some(rm) => {
            if e.short(fits8(m.disp)) {
                if e.a.is_final() && !fits8(m.disp) {
                    return err(format!("displacement {} no longer fits in a byte", m.disp));
                }
                e.out.push(0x40 | reg | rm);
                e.out.push(m.disp as u8);
            } else {
                let d = imm16(e.a, m.disp)?;
                e.out.push(0x80 | reg | rm);
                e.out.extend(d);
            }
        }
    }
    Ok(())
}

pub(crate) fn encode(a: &mut Asm, w: &str, args: &str) -> Result<Vec<u8>, String> {
    a.unresolved.set(false);
    // pass 2 chooses; later passes repeat the choices of pass 2
    let fixed = if a.pass > 2 { Some(a.forms.get(&a.stmt).copied().unwrap_or(0) as u32) } else { None };
    let mut e = Enc { a, out: vec![], wants: vec![], fixed, n: 0 };
    instruction(&mut e, w, args)?;
    let (wants, out) = (std::mem::take(&mut e.wants), std::mem::take(&mut e.out));
    if fixed.is_some() || wants.is_empty() {
        return Ok(out);
    }
    if a.unresolved.get() {
        // a symbol not known yet (pass 1): every choice long
        a.forms.insert(a.stmt, 0);
        let mut e = Enc { a, out: vec![], wants: vec![], fixed: Some(0), n: 0 };
        instruction(&mut e, w, args)?;
        return Ok(e.out);
    }
    let mask = wants.iter().enumerate().fold(0u8, |m, (i, w)| m | (*w as u8) << i);
    a.forms.insert(a.stmt, mask);
    Ok(out)
}

#[cfg(test)]
mod tests {
    fn bytes(src: &str) -> Vec<u8> {
        let src = format!("cpu 8086\n org 100h\n{}", src);
        crate::assemble(&src).unwrap_or_else(|e| panic!("{}", e)).bytes
    }

    fn one(line: &str, want: &[u8]) {
        assert_eq!(bytes(line), want, "{}", line);
    }

    #[test]
    fn encodings() {
        one("mov ax, 1234h", &[0xB8, 0x34, 0x12]);
        one("mov al, 5", &[0xB0, 0x05]);
        one("mov bh, al", &[0x88, 0xC7]);
        one("mov ds, ax", &[0x8E, 0xD8]);
        one("mov ax, es", &[0x8C, 0xC0]);
        one("mov [bx+si], al", &[0x88, 0x00]);
        one("mov ax, [bp]", &[0x8B, 0x46, 0x00]);
        one("mov ax, [bp+di-2]", &[0x8B, 0x43, 0xFE]);
        one("mov cx, [si+300h]", &[0x8B, 0x8C, 0x00, 0x03]);
        one("mov al, [0500h]", &[0xA0, 0x00, 0x05]);
        one("mov es:[0500h], ax", &[0x26, 0xA3, 0x00, 0x05]);
        one("mov dx, [es:di+4]", &[0x26, 0x8B, 0x55, 0x04]);
        one("mov byte [di], 41h", &[0xC6, 0x05, 0x41]);
        one("mov word ptr [bx+2], 1", &[0xC7, 0x47, 0x02, 0x01, 0x00]);
        one("mov word [0600h], 0E800h", &[0xC7, 0x06, 0x00, 0x06, 0x00, 0xE8]);
        one("add ax, bx", &[0x01, 0xD8]);
        one("add al, 1", &[0x04, 0x01]);
        one("add ax, 1000h", &[0x05, 0x00, 0x10]);
        one("add sp, 4", &[0x83, 0xC4, 0x04]);
        one("sub bx, -2", &[0x83, 0xEB, 0xFE]);
        one("cmp cx, 200h", &[0x81, 0xF9, 0x00, 0x02]);
        one("and byte [bx], 0Fh", &[0x80, 0x27, 0x0F]);
        one("or word [si], 8000h", &[0x81, 0x0C, 0x00, 0x80]);
        one("xor dl, [bx+di]", &[0x32, 0x11]);
        one("cmp word [0484h], 1", &[0x83, 0x3E, 0x84, 0x04, 0x01]);
        one("test al, 80h", &[0xA8, 0x80]);
        one("test byte [bx], 1", &[0xF6, 0x07, 0x01]);
        one("inc cx", &[0x41]);
        one("dec byte [si]", &[0xFE, 0x0C]);
        one("inc word [0600h]", &[0xFF, 0x06, 0x00, 0x06]);
        one("neg ax", &[0xF7, 0xD8]);
        one("mul bl", &[0xF6, 0xE3]);
        one("div word [bx]", &[0xF7, 0x37]);
        one("shl ax, 1", &[0xD1, 0xE0]);
        one("shr al, cl", &[0xD2, 0xE8]);
        one("rol bx, 4", &[0xC1, 0xC3, 0x04]);
        one("sar word [bp+2], 1", &[0xD1, 0x7E, 0x02]);
        one("push ax", &[0x50]);
        one("push ds", &[0x1E]);
        one("pop es", &[0x07]);
        one("push word [bx]", &[0xFF, 0x37]);
        one("push 12h", &[0x6A, 0x12]);
        one("push 1234h", &[0x68, 0x34, 0x12]);
        one("pusha", &[0x60]);
        one("xchg ax, dx", &[0x92]);
        one("xchg al, ah", &[0x86, 0xE0]);
        one("lea si, [bx+10h]", &[0x8D, 0x77, 0x10]);
        one("les di, [bp+4]", &[0xC4, 0x7E, 0x04]);
        one("in al, 41h", &[0xE4, 0x41]);
        one("in ax, dx", &[0xED]);
        one("out 0A2h, al", &[0xE6, 0xA2]);
        one("out dx, al", &[0xEE]);
        one("int 18h", &[0xCD, 0x18]);
        one("iret", &[0xCF]);
        one("ret", &[0xC3]);
        one("retf 2", &[0xCA, 0x02, 0x00]);
        one("rep movsw", &[0xF3, 0xA5]);
        one("repne scasb", &[0xF2, 0xAE]);
        one("cs lodsb", &[0x2E, 0xAC]);
        one("jmp far 0F800h:1234h", &[0xEA, 0x34, 0x12, 0x00, 0xF8]);
        one("call 1FC0h:0000h", &[0x9A, 0x00, 0x00, 0xC0, 0x1F]);
        one("jmp far [bx]", &[0xFF, 0x2F]);
        one("call word [bx+si]", &[0xFF, 0x10]);
        one("call ax", &[0xFF, 0xD0]);
        one("jmp bx", &[0xFF, 0xE3]);
        one("imul ax, bx, 10", &[0x6B, 0xC3, 0x0A]);
        one("enter 4, 0", &[0xC8, 0x04, 0x00, 0x00]);
        one("aam", &[0xD4, 0x0A]);
        one("aam 16", &[0xD4, 0x10]);
    }

    #[test]
    fn jumps_pick_their_size() {
        // 100h: JMP to 104h short; JE back to 100h short; CALL near
        assert_eq!(bytes("top: jmp .a\n nop\n nop\n.a: je top\n call top"), vec![0xEB, 0x02, 0x90, 0x90, 0x74, 0xFA, 0xE8, 0xF7, 0xFF]);
        // out of range: JMP near, Jcc as the opposite over a JMP
        let b = bytes("jz far_away\n jmp far_away\n ds 200\nfar_away: nop");
        // JZ at 100h: JNZ +3, JMP to 108h + 200 = 1D0h: 1D0h - 105h = CBh
        // JMP at 105h: to 1D0h - 108h = C8h
        assert_eq!(&b[..8], &[0x75, 0x03, 0xE9, 0xCB, 0x00, 0xE9, 0xC8, 0x00]);
    }

    #[test]
    fn forward_displacements_shrink() {
        // a forward symbol small enough for a byte displacement takes the short form
        assert_eq!(bytes("mov al, [bx+off]\noff equ 4"), vec![0x8A, 0x47, 0x04]);
        assert_eq!(bytes("mov al, [bx+off]\noff equ 400h"), vec![0x8A, 0x87, 0x00, 0x04]);
        assert_eq!(bytes("add ax, n\nn equ 3"), vec![0x83, 0xC0, 0x03]);
    }

    #[test]
    fn errors() {
        assert!(crate::assemble("cpu 8086\n inc [bx]").is_err(), "size needed");
        assert!(crate::assemble("cpu 8086\n mov ax, [ax]").is_err());
        assert!(crate::assemble("cpu 8086\n mov [bx+bp], al").is_err());
        assert!(crate::assemble("cpu 8086\n loop x\n ds 300\nx: nop").is_err());
    }
}

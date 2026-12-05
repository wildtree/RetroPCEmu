//! The MC6809 instruction set, in Motorola syntax:
//!
//! * immediate `#expr`, direct `<expr`, extended `>expr`; a bare address is direct
//!   when it lies in the `setdp` page, extended otherwise
//! * indexed `,X` `expr,X` `A,X` `B,X` `D,X` `,X+` `,X++` `,-X` `,--X` `expr,PCR`
//!   (X Y U S), indirect `[...]` of any of these but `,X+` / `,-X`, and `[expr]`;
//!   `<expr,X` forces an 8-bit offset, `>expr,X` a 16-bit one. Otherwise offsets get
//!   the shortest form (none, 5 bits, 8 bits, 16 bits) that the second pass allows.
//! * register lists for PSHS / PULS / PSHU / PULU, register pairs for TFR / EXG
//! * short branches `bra`... and long ones `lbra`...

use super::{err, split_args, Asm};

/// Inherent instructions.
const INHERENT: &[(&str, &[u8])] = &[
    ("abx", &[0x3A]),
    ("asla", &[0x48]),
    ("aslb", &[0x58]),
    ("asra", &[0x47]),
    ("asrb", &[0x57]),
    ("clra", &[0x4F]),
    ("clrb", &[0x5F]),
    ("coma", &[0x43]),
    ("comb", &[0x53]),
    ("daa", &[0x19]),
    ("deca", &[0x4A]),
    ("decb", &[0x5A]),
    ("inca", &[0x4C]),
    ("incb", &[0x5C]),
    ("lsla", &[0x48]),
    ("lslb", &[0x58]),
    ("lsra", &[0x44]),
    ("lsrb", &[0x54]),
    ("mul", &[0x3D]),
    ("nega", &[0x40]),
    ("negb", &[0x50]),
    ("nop", &[0x12]),
    ("rola", &[0x49]),
    ("rolb", &[0x59]),
    ("rora", &[0x46]),
    ("rorb", &[0x56]),
    ("rti", &[0x3B]),
    ("rts", &[0x39]),
    ("sex", &[0x1D]),
    ("swi", &[0x3F]),
    ("swi1", &[0x3F]),
    ("swi2", &[0x10, 0x3F]),
    ("swi3", &[0x11, 0x3F]),
    ("sync", &[0x13]),
    ("tsta", &[0x4D]),
    ("tstb", &[0x5D]),
];

/// Read-modify-write instructions: direct op, indexed 60h+op, extended 70h+op.
const MODIFY: &[(&str, u8)] = &[
    ("neg", 0x00),
    ("com", 0x03),
    ("lsr", 0x04),
    ("ror", 0x06),
    ("asr", 0x07),
    ("asl", 0x08),
    ("lsl", 0x08),
    ("rol", 0x09),
    ("dec", 0x0A),
    ("inc", 0x0C),
    ("tst", 0x0D),
    ("jmp", 0x0E),
    ("clr", 0x0F),
];

/// Register instructions: (name, prefix, immediate opcode, 16-bit operand, has an
/// immediate form). Direct is +10h, indexed +20h, extended +30h.
const REGISTER: &[(&str, u8, u8, bool, bool)] = &[
    ("suba", 0, 0x80, false, true),
    ("cmpa", 0, 0x81, false, true),
    ("sbca", 0, 0x82, false, true),
    ("subd", 0, 0x83, true, true),
    ("anda", 0, 0x84, false, true),
    ("bita", 0, 0x85, false, true),
    ("lda", 0, 0x86, false, true),
    ("sta", 0, 0x87, false, false),
    ("eora", 0, 0x88, false, true),
    ("adca", 0, 0x89, false, true),
    ("ora", 0, 0x8A, false, true),
    ("adda", 0, 0x8B, false, true),
    ("cmpx", 0, 0x8C, true, true),
    ("jsr", 0, 0x8D, true, false),
    ("ldx", 0, 0x8E, true, true),
    ("stx", 0, 0x8F, true, false),
    ("subb", 0, 0xC0, false, true),
    ("cmpb", 0, 0xC1, false, true),
    ("sbcb", 0, 0xC2, false, true),
    ("addd", 0, 0xC3, true, true),
    ("andb", 0, 0xC4, false, true),
    ("bitb", 0, 0xC5, false, true),
    ("ldb", 0, 0xC6, false, true),
    ("stb", 0, 0xC7, false, false),
    ("eorb", 0, 0xC8, false, true),
    ("adcb", 0, 0xC9, false, true),
    ("orb", 0, 0xCA, false, true),
    ("addb", 0, 0xCB, false, true),
    ("ldd", 0, 0xCC, true, true),
    ("std", 0, 0xCD, true, false),
    ("ldu", 0, 0xCE, true, true),
    ("stu", 0, 0xCF, true, false),
    ("cmpd", 0x10, 0x83, true, true),
    ("cmpy", 0x10, 0x8C, true, true),
    ("ldy", 0x10, 0x8E, true, true),
    ("sty", 0x10, 0x8F, true, false),
    ("lds", 0x10, 0xCE, true, true),
    ("sts", 0x10, 0xCF, true, false),
    ("cmpu", 0x11, 0x83, true, true),
    ("cmps", 0x11, 0x8C, true, true),
];

/// Conditional branches: the short opcode (the long one is 10h then it).
const BRANCH: &[(&str, u8)] = &[
    ("bra", 0x20),
    ("brn", 0x21),
    ("bhi", 0x22),
    ("bls", 0x23),
    ("bcc", 0x24),
    ("bhs", 0x24),
    ("bcs", 0x25),
    ("blo", 0x25),
    ("bne", 0x26),
    ("beq", 0x27),
    ("bvc", 0x28),
    ("bvs", 0x29),
    ("bpl", 0x2A),
    ("bmi", 0x2B),
    ("bge", 0x2C),
    ("blt", 0x2D),
    ("bgt", 0x2E),
    ("ble", 0x2F),
    ("bsr", 0x8D),
];

/// An addressing mode with its bytes after the opcode.
enum Mode {
    Imm(i64),
    Direct(u8),
    Extended(u16),
    /// postbyte and offset bytes
    Indexed(Vec<u8>),
}

pub(crate) fn encode(a: &mut Asm, w: &str, args: &str) -> Result<Vec<u8>, String> {
    let bad = || err(format!("bad operand for {}: {}", w, args));
    if let Some((_, b)) = INHERENT.iter().find(|(n, _)| *n == w) {
        if !args.is_empty() {
            return err(format!("{} takes no operand", w));
        }
        return Ok(b.to_vec());
    }
    if let Some(&(_, op)) = MODIFY.iter().find(|(n, _)| *n == w) {
        return Ok(match mode(a, args, 1)? {
            Mode::Direct(d) => vec![op, d],
            Mode::Indexed(p) => [&[0x60 | op][..], &p].concat(),
            Mode::Extended(e) => vec![0x70 | op, (e >> 8) as u8, e as u8],
            Mode::Imm(_) => return bad(),
        });
    }
    if let Some(&(_, pfx, op, wide, imm)) = REGISTER.iter().find(|r| r.0 == w) {
        let mut out = if pfx != 0 { vec![pfx] } else { vec![] };
        let oplen = out.len() as i64 + 1;
        match mode(a, args, oplen)? {
            Mode::Imm(v) if imm => {
                out.push(op);
                if wide {
                    let v = word(a, v)?;
                    out.extend_from_slice(&v.to_be_bytes());
                } else {
                    out.push(byte(a, v)?);
                }
            }
            Mode::Imm(_) => return bad(),
            Mode::Direct(d) => out.extend_from_slice(&[op + 0x10, d]),
            Mode::Indexed(p) => {
                out.push(op + 0x20);
                out.extend_from_slice(&p);
            }
            Mode::Extended(e) => {
                out.push(op + 0x30);
                out.extend_from_slice(&e.to_be_bytes());
            }
        }
        return Ok(out);
    }
    let lea = ["leax", "leay", "leas", "leau"];
    if let Some(i) = lea.iter().position(|n| *n == w) {
        return match mode(a, args, 1)? {
            Mode::Indexed(p) => Ok([&[0x30 + i as u8][..], &p].concat()),
            _ => err(format!("{} needs an indexed operand", w)),
        };
    }
    if let Some(op) = match w {
        "orcc" => Some(0x1A),
        "andcc" => Some(0x1C),
        "cwai" => Some(0x3C),
        _ => None,
    } {
        return match mode(a, args, 1)? {
            Mode::Imm(v) => Ok(vec![op, byte(a, v)?]),
            _ => err(format!("{} needs #data", w)),
        };
    }
    if let Some(op) = match w {
        "pshs" => Some((0x34, 'u')),
        "puls" => Some((0x35, 'u')),
        "pshu" => Some((0x36, 's')),
        "pulu" => Some((0x37, 's')),
        _ => None,
    } {
        let mut post = 0u8;
        for r in split_args(args) {
            let r = r.to_ascii_lowercase();
            post |= match r.as_str() {
                "cc" => 0x01,
                "a" => 0x02,
                "b" => 0x04,
                "d" => 0x06,
                "dp" => 0x08,
                "x" => 0x10,
                "y" => 0x20,
                "pc" => 0x80,
                s if s.len() == 1 && s.starts_with(op.1) => 0x40,
                _ => return err(format!("{} cannot stack '{}'", w, r)),
            };
        }
        return Ok(vec![op.0, post]);
    }
    if w == "tfr" || w == "exg" {
        let regs = split_args(args);
        if regs.len() != 2 {
            return bad();
        }
        let code = |r: &str| -> Result<u8, String> {
            Ok(match r.to_ascii_lowercase().as_str() {
                "d" => 0,
                "x" => 1,
                "y" => 2,
                "u" => 3,
                "s" => 4,
                "pc" => 5,
                "a" => 8,
                "b" => 9,
                "cc" => 10,
                "dp" => 11,
                _ => return err(format!("'{}' is not a register", r)),
            })
        };
        let (r1, r2) = (code(&regs[0])?, code(&regs[1])?);
        if (r1 & 8) != (r2 & 8) {
            return err(format!("{} between registers of different sizes", w));
        }
        return Ok(vec![if w == "tfr" { 0x1F } else { 0x1E }, r1 << 4 | r2]);
    }
    let long = w.strip_prefix('l');
    if let Some(&(_, op)) = BRANCH.iter().find(|(n, _)| *n == w) {
        let t = a.expr(args)?;
        let d = t - (a.pc + 2);
        if a.is_final() && !(-128..=127).contains(&d) {
            return err(format!("branch out of range ({}): use l{}", d, w));
        }
        return Ok(vec![op, d as u8]);
    }
    if let Some(&(_, op)) = long.and_then(|s| BRANCH.iter().find(|(n, _)| *n == s)) {
        let t = a.expr(args)?;
        let mut out = match op {
            0x20 => vec![0x16],
            0x8D => vec![0x17],
            _ => vec![0x10, op],
        };
        let d = t - (a.pc + out.len() as i64 + 2);
        out.extend_from_slice(&(d as u16).to_be_bytes());
        return Ok(out);
    }
    err(format!("unknown instruction '{}'", w))
}

fn byte(a: &Asm, v: i64) -> Result<u8, String> {
    if a.is_final() && !(-128..=255).contains(&v) {
        return err(format!("{} does not fit in a byte", v));
    }
    Ok(v as u8)
}

fn word(a: &Asm, v: i64) -> Result<u16, String> {
    if a.is_final() && !(-32768..=65535).contains(&v) {
        return err(format!("{} does not fit in a word", v));
    }
    Ok(v as u16)
}

/// Evaluate `s`, noting whether every symbol in it was known.
fn value(a: &mut Asm, s: &str) -> Result<i64, String> {
    a.unresolved.set(false);
    a.expr(s)
}

/// The top-level comma of an indexed operand.
fn index_comma(s: &str) -> Option<usize> {
    let mut depth = 0;
    let mut quote = false;
    let mut last = None;
    for (i, c) in s.char_indices() {
        match c {
            '\'' => quote = !quote,
            '(' if !quote => depth += 1,
            ')' if !quote => depth -= 1,
            ',' if !quote && depth == 0 => last = Some(i),
            _ => {}
        }
    }
    last
}

/// Parse an operand; `oplen` is the length of the opcode (for PC-relative offsets).
fn mode(a: &mut Asm, s: &str, oplen: i64) -> Result<Mode, String> {
    let s = s.trim();
    if s.is_empty() {
        return err("operand expected");
    }
    if let Some(v) = s.strip_prefix('#') {
        return Ok(Mode::Imm(a.expr(v)?));
    }
    let (ind, inner) = match s.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
        Some(t) => (true, t.trim()),
        None => (false, s),
    };
    if let Some(c) = index_comma(inner) {
        return indexed(a, inner[..c].trim(), inner[c + 1..].trim(), ind, oplen).map(Mode::Indexed);
    }
    if ind {
        let v = value(a, inner.trim_start_matches(['<', '>']))?;
        let v = word(a, v)?;
        return Ok(Mode::Indexed(vec![0x9F, (v >> 8) as u8, v as u8]));
    }
    if let Some(e) = s.strip_prefix('<') {
        let v = value(a, e)?;
        if a.is_final() {
            if let Some(dp) = a.dp {
                if (v >> 8) & 0xFF != dp || !(0..=0xFFFF).contains(&v) {
                    return err(format!("{:04X}h is not in the direct page {:02X}h", v, dp));
                }
            }
        }
        return Ok(Mode::Direct(v as u8));
    }
    if let Some(e) = s.strip_prefix('>') {
        let v = value(a, e)?;
        return Ok(Mode::Extended(word(a, v)?));
    }
    let v = value(a, s)?;
    let direct = matches!(a.dp, Some(dp) if (0..=0xFFFF).contains(&v) && (v >> 8) == dp);
    if a.form(if direct { 0 } else { 1 }, 1) == 0 {
        if a.is_final() && !matches!(a.dp, Some(dp) if (v >> 8) == dp) {
            return err(format!("{:04X}h left the direct page between passes: write >", v));
        }
        Ok(Mode::Direct(v as u8))
    } else {
        Ok(Mode::Extended(word(a, v)?))
    }
}

/// The postbyte and offset of `off,reg` (`ind`: inside brackets).
fn indexed(a: &mut Asm, off: &str, reg: &str, ind: bool, oplen: i64) -> Result<Vec<u8>, String> {
    let ib = if ind { 0x10 } else { 0 };
    let r = reg.to_ascii_lowercase();
    if r == "pcr" || r == "pc" {
        let (force, e) = match off.as_bytes().first() {
            Some(b'<') => (Some(2u8), &off[1..]),
            Some(b'>') => (Some(3u8), &off[1..]),
            _ => (None, off),
        };
        let t = value(a, e)?;
        // 8-bit: opcode, postbyte, offset
        let d8 = t - (a.pc + oplen + 2);
        let want = force.unwrap_or(if (-128..=127).contains(&d8) { 2 } else { 3 });
        let f = if force.is_some() { want } else { a.form(want, 3) };
        return if f == 2 {
            if a.is_final() && !(-128..=127).contains(&d8) {
                return err(format!("PC-relative offset {} does not fit in 8 bits", d8));
            }
            Ok(vec![0x8C | ib, d8 as u8])
        } else {
            let d16 = t - (a.pc + oplen + 3);
            Ok(vec![0x8D | ib, (d16 >> 8) as u8, d16 as u8])
        };
    }
    let (pre, rest) = if let Some(x) = r.strip_prefix("--") {
        (2, x)
    } else if let Some(x) = r.strip_prefix('-') {
        (1, x)
    } else {
        (0, r.as_str())
    };
    let (post, name) = if let Some(x) = rest.strip_suffix("++") {
        (2, x)
    } else if let Some(x) = rest.strip_suffix('+') {
        (1, x)
    } else {
        (0, rest)
    };
    let rr: u8 = match name {
        "x" => 0x00,
        "y" => 0x20,
        "u" => 0x40,
        "s" => 0x60,
        _ => return err(format!("'{}' is not an index register", reg)),
    };
    if pre != 0 || post != 0 {
        if !off.is_empty() || (pre != 0 && post != 0) {
            return err(format!("bad auto increment / decrement: {},{}", off, reg));
        }
        let code = match (pre, post) {
            (0, 1) => 0x80,
            (0, 2) => 0x81,
            (1, 0) => 0x82,
            _ => 0x83,
        };
        if ind && (code == 0x80 || code == 0x82) {
            return err("[,R+] and [,-R] do not exist: use ++ or --");
        }
        return Ok(vec![0x80 | rr | code | ib]);
    }
    match off.to_ascii_lowercase().as_str() {
        "" => return Ok(vec![0x84 | rr | ib]),
        "a" => return Ok(vec![0x86 | rr | ib]),
        "b" => return Ok(vec![0x85 | rr | ib]),
        "d" => return Ok(vec![0x8B | rr | ib]),
        _ => {}
    }
    let (force, e) = match off.as_bytes().first() {
        Some(b'<') => (Some(2u8), &off[1..]),
        Some(b'>') => (Some(3u8), &off[1..]),
        _ => (None, off),
    };
    let v = value(a, e)?;
    // 0: no offset, 1: 5 bits, 2: 8 bits, 3: 16 bits
    let want = if v == 0 && !a.unresolved.get() {
        0
    } else if (-16..=15).contains(&v) && !ind {
        1
    } else if (-128..=127).contains(&v) {
        2
    } else {
        3
    };
    let f = match force {
        Some(f) => f,
        None => a.form(want, 3),
    };
    if a.is_final() {
        let fits = match f {
            0 => v == 0,
            1 => (-16..=15).contains(&v),
            2 => (-128..=127).contains(&v),
            _ => (-32768..=65535).contains(&v),
        };
        if !fits {
            return err(format!("offset {} does not fit its form any more", v));
        }
    }
    Ok(match f {
        0 => vec![0x84 | rr | ib],
        1 => vec![rr | (v as u8 & 0x1F)],
        2 => vec![0x88 | rr | ib, v as u8],
        _ => vec![0x89 | rr | ib, (v >> 8) as u8, v as u8],
    })
}

#[cfg(test)]
mod tests {
    use crate::assemble;

    fn bytes(src: &str) -> Vec<u8> {
        match assemble(&format!(" cpu 6809\n{}", src)) {
            Ok(a) => a.bytes,
            Err(e) => panic!("{}", e),
        }
    }

    #[test]
    fn encodings() {
        let cases: &[(&str, &[u8])] = &[
            ("nop", &[0x12]),
            ("rts", &[0x39]),
            ("swi2", &[0x10, 0x3F]),
            ("lda #$12", &[0x86, 0x12]),
            ("ldx #1234h", &[0x8E, 0x12, 0x34]),
            ("ldy #1234h", &[0x10, 0x8E, 0x12, 0x34]),
            ("lds #0FC00h", &[0x10, 0xCE, 0xFC, 0x00]),
            ("cmpu #1", &[0x11, 0x83, 0x00, 0x01]),
            ("sta 1234h", &[0xB7, 0x12, 0x34]),
            ("sta <12h", &[0x97, 0x12]),
            ("sta >12h", &[0xB7, 0x00, 0x12]),
            ("ldd ,x", &[0xEC, 0x84]),
            ("ldd 0,x", &[0xEC, 0x84]),
            ("ldd 5,y", &[0xEC, 0x25]),
            ("ldd -16,u", &[0xEC, 0x50]),
            ("ldd 16,s", &[0xEC, 0xE8, 0x10]),
            ("ldd -129,x", &[0xEC, 0x89, 0xFF, 0x7F]),
            ("ldd <1,x", &[0xEC, 0x88, 0x01]),
            ("ldd >1,x", &[0xEC, 0x89, 0x00, 0x01]),
            ("lda a,x", &[0xA6, 0x86]),
            ("lda b,y", &[0xA6, 0xA5]),
            ("lda d,u", &[0xA6, 0xCB]),
            ("lda ,x+", &[0xA6, 0x80]),
            ("ldd ,x++", &[0xEC, 0x81]),
            ("lda ,-y", &[0xA6, 0xA2]),
            ("ldd ,--s", &[0xEC, 0xE3]),
            ("ldd [,x]", &[0xEC, 0x94]),
            ("ldd [2,x]", &[0xEC, 0x98, 0x02]),
            ("ldd [,u++]", &[0xEC, 0xD1]),
            ("jmp [0FBFAh]", &[0x6E, 0x9F, 0xFB, 0xFA]),
            ("jsr [0FBFAh]", &[0xAD, 0x9F, 0xFB, 0xFA]),
            ("jsr 0D0BEh", &[0xBD, 0xD0, 0xBE]),
            ("jsr ,x", &[0xAD, 0x84]),
            ("clr 0FD00h", &[0x7F, 0xFD, 0x00]),
            ("inc ,x", &[0x6C, 0x84]),
            ("leax 1,x", &[0x30, 0x01]),
            ("leas -2,s", &[0x32, 0x7E]),
            ("leau ,y", &[0x33, 0xA4]),
            ("pshs a,b,x,y,u,pc,cc,dp", &[0x34, 0xFF]),
            ("puls d,x", &[0x35, 0x16]),
            ("pshu s", &[0x36, 0x40]),
            ("tfr a,dp", &[0x1F, 0x8B]),
            ("exg x,y", &[0x1E, 0x12]),
            ("tfr s,d", &[0x1F, 0x40]),
            ("orcc #50h", &[0x1A, 0x50]),
            ("andcc #0AFh", &[0x1C, 0xAF]),
            ("cwai #0EFh", &[0x3C, 0xEF]),
            ("bra $", &[0x20, 0xFE]),
            ("lbra $", &[0x16, 0xFF, 0xFD]),
            ("lbsr $", &[0x17, 0xFF, 0xFD]),
            ("lbeq $", &[0x10, 0x27, 0xFF, 0xFC]),
            ("bsr $+2", &[0x8D, 0x00]),
            ("subd #1", &[0x83, 0x00, 0x01]),
            ("addd 1234h", &[0xF3, 0x12, 0x34]),
            ("std ,u", &[0xED, 0xC4]),
            ("stu ,x", &[0xEF, 0x84]),
            ("sty ,x", &[0x10, 0xAF, 0x84]),
            ("cmps ,x", &[0x11, 0xAC, 0x84]),
            ("lsl ,x", &[0x68, 0x84]),
            ("tst 10h", &[0x7D, 0x00, 0x10]),
            ("mul", &[0x3D]),
            ("abx", &[0x3A]),
            ("sex", &[0x1D]),
            ("daa", &[0x19]),
            ("sync", &[0x13]),
        ];
        for (src, want) in cases {
            assert_eq!(bytes(src), *want, "{}", src);
        }
    }

    #[test]
    fn direct_page_and_pc_relative() {
        let src = "
            setdp 0
        wk  equ 33h
            org 8000h
        start:
            lda wk          ; direct: known and in page 0
            sta later       ; direct too: known by the second pass
            sta >later      ; extended, forced
            leax msg,pcr    ; 8-bit PC-relative
            fdb start
            fcc \"OK\"
        msg:    fcb 0
        later   equ 34h
        ";
        let a = assemble(&format!(" cpu 6809\n{}", src)).unwrap();
        assert_eq!(a.origin, 0x8000);
        assert_eq!(a.bytes, vec![0x96, 0x33, 0x97, 0x34, 0xB7, 0x00, 0x34, 0x30, 0x8C, 0x04, 0x80, 0x00, b'O', b'K', 0x00]);
    }

    #[test]
    fn org_auto_fills_the_gaps() {
        let src = "
            pool 8000h, 800Fh
            org 8004h
        entry: jmp body     ; a fixed entry point
            org auto
        body:  lda #1       ; 2 bytes: fits before the entry
            rts
            org auto
        more:  ldx #body    ; 3 bytes: does not fit there any more
            bra more
        ";
        let a = assemble(&format!(" cpu 6809\n{}", src)).unwrap();
        assert_eq!(a.symbols["body"], 0x8000);
        assert_eq!(a.symbols["more"], 0x8007);
        assert_eq!(a.bytes, vec![0x86, 0x01, 0x39, 0xFF, 0x7E, 0x80, 0x00, 0x8E, 0x80, 0x00, 0x20, 0xFB]);
    }

    #[test]
    fn errors() {
        let e = |s: &str| assemble(&format!(" cpu 6809\n{}", s)).err().unwrap_or_else(|| panic!("{} assembled", s));
        e("lda ,x+]");
        e("sta #1");
        e("lda [,x+]");
        e("tfr a,x");
        e("bra far\n org 1000h\nfar: nop");
        e(" org 0\n nop\n org 0\n nop");
        e(" pool 0,1\n org auto\n ldx #0");
    }
}

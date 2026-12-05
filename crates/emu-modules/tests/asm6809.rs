//! The assembler's MC6809 mode against the emulator's MC6809 disassembler: every
//! documented opcode (and every indexed postbyte) is disassembled, assembled again
//! from that text and disassembled once more; both texts must name the same thing.

use emu_m6809::dis::disasm;

/// `$hex` numbers as decimal, so `$0005,X` and `5,X` compare equal; a zero offset
/// as none (`0,X` is `,X`).
fn normalize(t: &str) -> String {
    let mut out = String::new();
    let c: Vec<char> = t.chars().collect();
    let mut i = 0;
    while i < c.len() {
        if c[i] == '$' {
            let mut j = i + 1;
            while j < c.len() && c[j].is_ascii_hexdigit() {
                j += 1;
            }
            let h: String = c[i + 1..j].iter().collect();
            out.push_str(&i64::from_str_radix(&h, 16).unwrap().to_string());
            i = j;
        } else {
            out.push(c[i]);
            i += 1;
        }
    }
    out.replace(" 0,", " ,").replace("[0,", "[,")
}

fn dis(bytes: &[u8]) -> (String, usize) {
    let mut rd = |a: u32| bytes.get((a - 0x4000) as usize).copied().unwrap_or(0);
    let i = disasm(0x4000, &mut rd);
    (i.text, i.len as usize)
}

fn round_trip(bytes: &[u8], checked: &mut usize) {
    let (text, len) = dis(bytes);
    // undocumented opcodes, and stores / JSR with an immediate operand
    if text.contains('*') || text.contains('?') || text.starts_with("FCB") || text.is_empty() || ((text.starts_with("ST") || text.starts_with("JSR")) && text.contains('#')) {
        return;
    }
    let src = format!(" cpu 6809\n org 4000h\n {}", text);
    let a = emu_asm::assemble(&src).unwrap_or_else(|e| panic!("{:02X?} '{}': {}", &bytes[..len], text, e));
    let (again, _) = dis(&a.bytes);
    assert_eq!(normalize(&again), normalize(&text), "{:02X?} -> '{}' -> {:02X?}", &bytes[..len], text, a.bytes);
    if a.bytes != bytes[..len] {
        // only another form of the same operand, never a longer one (0,X is ,X)
        assert!(a.bytes.len() <= len, "{:02X?} '{}' -> {:02X?}", &bytes[..len], text, a.bytes);
    }
    *checked += 1;
}

#[test]
fn every_opcode_round_trips() {
    let mut checked = 0;
    for pfx in [None, Some(0x10u8), Some(0x11u8)] {
        for op in 0..=255u8 {
            if pfx.is_none() && (op == 0x10 || op == 0x11) {
                continue;
            }
            let mut b: Vec<u8> = pfx.into_iter().collect();
            b.push(op);
            // indexed modes: every postbyte
            let indexed = matches!(op >> 4, 0x3 if op < 0x34) || matches!(op >> 4, 0x6 | 0xA | 0xE);
            if indexed {
                for pb in 0..=255u8 {
                    // undocumented postbytes: extended without brackets, [,R+],
                    // [,-R], and the unused low nibbles 7, A, E
                    if pb & 0x80 != 0 && (matches!(pb & 0x1F, 0x0F | 0x10 | 0x12) || matches!(pb & 0x0F, 0x7 | 0xA | 0xE)) {
                        continue;
                    }
                    let mut x = b.clone();
                    x.extend_from_slice(&[pb, 0x12, 0x34, 0x56]);
                    round_trip(&x, &mut checked);
                }
            } else {
                b.extend_from_slice(&[0x12, 0x34, 0x56]);
                round_trip(&b, &mut checked);
            }
        }
    }
    assert!(checked > 5000, "only {} checked", checked);
}

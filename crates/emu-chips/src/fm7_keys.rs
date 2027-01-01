//! The codes of the FM-7's keyboard encoder: physical key number -> 9-bit code. What a
//! key gives depends on the plane that the modifiers choose, and on SHIFT.

use crate::jis_kana;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Plane {
    Normal,
    Caps,
    Kana,
    Graph,
    Ctrl,
}

/// The character keys: the number of a row's first key, and the row's characters
/// without and with SHIFT (a space: nothing).
const ROWS: [(u8, &str, &str); 4] = [
    (0x02, "1234567890-^\\", "!\"#$%&'() =~|"),
    (0x11, "qwertyuiop@[", "QWERTYUIOP`{"),
    (0x1E, "asdfghjkl;:]", "ASDFGHJKL+*}"),
    (0x2A, "zxcvbnm,./\"", "ZXCVBNM<>?_"),
];

/// The same keys' graphic characters (SHIFT changes nothing).
#[rustfmt::skip]
const GRAPH_ROWS: [&[u8]; 4] = [
    &[0xF9, 0xFA, 0xFB, 0xFC, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0x8C, 0x8B, 0xF1],
    &[0xFD, 0xF8, 0xE4, 0xE5, 0x9C, 0x9D, 0xF0, 0xE8, 0xE9, 0x8D, 0x8A, 0xED],
    &[0x95, 0x96, 0xE6, 0xE7, 0x9E, 0x9F, 0xEA, 0xEB, 0x8E, 0x99, 0x94, 0xEC],
    &[0x80, 0x81, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x97, 0xE0],
];

/// The ten-key pad from key 36h on, and its graphic characters (0: nothing).
const PAD: (u8, &[u8; 18]) = (0x36, b"*/+-789=456,123\r0.");
#[rustfmt::skip]
const PAD_GRAPH: [u8; 18] = [
    0x98, 0x91, 0x99, 0xEE, 0xE1, 0xE2, 0xE3, 0xEF, 0x93, 0x8F, 0x92, 0, 0x9A, 0x90, 0x9B, 0x0D, 0, 0];

/// INS, EL, CLS, DEL, DUP, ↑, HOME, ←, ↓, → from key 48h on: (alone, with SHIFT).
const EDIT: (u8, [(u8, u8); 10]) = (
    0x48,
    [(0x12, 0x12), (0x05, 0x05), (0x0C, 0x0C), (0x7F, 0x7F), (0x11, 0x11), (0x1E, 0x19), (0x0B, 0x0B), (0x1D, 0x02), (0x1F, 0x1A), (0x1C, 0x06)],
);

/// Key `k`'s code (None: it gives nothing).
pub fn code(plane: Plane, k: u8, shift: bool) -> Option<u16> {
    let row = ROWS.iter().position(|(first, keys, _)| (*first..*first + keys.len() as u8).contains(&k));
    if let Some(r) = row {
        let (first, plain, shifted) = ROWS[r];
        let i = (k - first) as usize;
        return character(plane, r, i, plain.as_bytes()[i], shifted.as_bytes()[i], shift).map(u16::from);
    }
    if plane == Plane::Ctrl {
        return None;
    }
    let c = match k {
        0x01 => 0x1B,                // ESC
        0x0F => 0x08,                // BS
        0x10 => 0x09,                // TAB
        0x1D => 0x0D,                // RETURN
        0x35 | 0x57 | 0x58 => 0x20,  // space
        0x36..=0x47 => {
            let i = (k - PAD.0) as usize;
            match if plane == Plane::Graph { PAD_GRAPH[i] } else { PAD.1[i] } {
                0 => return None,
                c => c,
            }
        }
        0x48..=0x51 => {
            let (plain, shifted) = EDIT.1[(k - EDIT.0) as usize];
            if shift { shifted } else { plain }
        }
        // PF1-PF10: the codes with bit 8
        0x5D..=0x66 if !shift => return Some(0x101 + (k - 0x5D) as u16),
        _ => return None,
    };
    Some(c as u16)
}

/// A character key: key `i` of row `r`, with its characters.
fn character(plane: Plane, r: usize, i: usize, plain: u8, shifted: u8, shift: bool) -> Option<u8> {
    let c = if shift { shifted } else { plain };
    match plane {
        Plane::Normal => (c != b' ').then_some(c),
        Plane::Caps if c.is_ascii_alphabetic() => Some(c ^ 0x20),
        Plane::Caps => (c != b' ').then_some(c),
        Plane::Graph => Some(GRAPH_ROWS[r][i]),
        Plane::Kana => {
            // the last key's cap is the _ of the JIS keyboard
            let cap = if plain == b'"' { '_' } else { plain.to_ascii_uppercase() as char };
            let (alone, with_shift) = jis_kana::on_key(cap)?;
            if shift { with_shift } else { Some(alone) }
        }
        // the control code of the key's letter or mark; - and ^ have their own
        Plane::Ctrl => match plain {
            b'-' => Some(0x1E),
            b'^' => Some(0x1C),
            b'"' => Some(0x1F),
            b'@' | b'[' | b']' | b'a'..=b'z' => Some(plain & 0x1F),
            _ => None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_in_every_plane() {
        // 1Eh is A, 33h is /, 0Bh is 0
        assert_eq!(code(Plane::Normal, 0x1E, false), Some(b'a'.into()));
        assert_eq!(code(Plane::Normal, 0x1E, true), Some(b'A'.into()));
        assert_eq!(code(Plane::Caps, 0x1E, false), Some(b'A'.into()));
        assert_eq!(code(Plane::Kana, 0x1E, false), Some(0xC1));
        assert_eq!(code(Plane::Kana, 0x1E, true), None);
        assert_eq!(code(Plane::Graph, 0x1E, true), Some(0x95));
        assert_eq!(code(Plane::Ctrl, 0x1E, false), Some(1));
        assert_eq!(code(Plane::Kana, 0x33, true), Some(0xA5));
        assert_eq!(code(Plane::Normal, 0x0B, true), None);
        assert_eq!(code(Plane::Kana, 0x0B, true), Some(0xA6));
        // CTRL with SHIFT is the same control code
        assert_eq!(code(Plane::Ctrl, 0x19, true), Some(0x0F));
    }

    #[test]
    fn keys_without_characters() {
        assert_eq!(code(Plane::Kana, 0x5D, false), Some(0x101));
        assert_eq!(code(Plane::Normal, 0x66, false), Some(0x10A));
        assert_eq!(code(Plane::Normal, 0x66, true), None);
        assert_eq!(code(Plane::Graph, 0x4D, true), Some(0x19));
        assert_eq!(code(Plane::Graph, 0x46, false), None);
        assert_eq!(code(Plane::Normal, 0x46, false), Some(b'0'.into()));
        assert_eq!(code(Plane::Ctrl, 0x1D, false), None);
        assert_eq!(code(Plane::Normal, 0x52, false), None);
    }
}

//! The kana of the JIS keyboard (JIS X 6002), which the Japanese machines of the time
//! share: the character keys by rows, as their caps show them, with the kana on them.
//! Kana are given as their JIS X 0201 codes (A1h-DFh).

/// A key's cap, its kana, and its kana with SHIFT (a space: none of its own).
const ROWS: [(&str, &str, &str); 4] = [
    ("1234567890-^\\", "ﾇﾌｱｳｴｵﾔﾕﾖﾜﾎﾍｰ", "  ｧｩｪｫｬｭｮｦ   "),
    ("QWERTYUIOP@[", "ﾀﾃｲｽｶﾝﾅﾆﾗｾﾞﾟ", "  ｨ        ｢"),
    ("ASDFGHJKL;:]", "ﾁﾄｼﾊｷｸﾏﾉﾘﾚｹﾑ", "           ｣"),
    ("ZXCVBNM,./_", "ﾂｻｿﾋｺﾐﾓﾈﾙﾒﾛ", "ｯ      ､｡･ "),
];

/// JIS X 0201 code of a half-width kana.
pub fn code(c: char) -> Option<u8> {
    ('｡'..='ﾟ').contains(&c).then(|| (c as u32 - '｡' as u32) as u8 + 0xA1)
}

/// The kana on the key with this cap (letters upper case): (alone, with SHIFT).
pub fn on_key(cap: char) -> Option<(u8, Option<u8>)> {
    ROWS.iter().find_map(|(caps, kana, shifted)| {
        let i = caps.chars().position(|c| c == cap)?;
        Some((code(kana.chars().nth(i)?)?, code(shifted.chars().nth(i)?)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_has_its_own_kana() {
        let mut seen = std::collections::HashSet::new();
        for (caps, kana, shifted) in ROWS {
            assert_eq!(caps.chars().count(), kana.chars().count());
            assert_eq!(caps.chars().count(), shifted.chars().count());
            for c in caps.chars() {
                let (a, b) = on_key(c).unwrap();
                assert!(seen.insert(a), "{} twice", c);
                assert!(b.is_none_or(|b| seen.insert(b)), "{} twice with SHIFT", c);
            }
        }
        // 48 keys, 15 of them with a small kana or a mark on SHIFT: all there are
        assert_eq!(seen.len(), 0xDF - 0xA1 + 1);
        assert_eq!(on_key('A'), Some((0xC1, None)));
        assert_eq!(on_key('Z'), Some((0xC2, Some(0xAF))));
        assert_eq!(on_key(' '), None);
    }
}

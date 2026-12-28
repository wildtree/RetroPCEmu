//! type_text: text to key presses.
//!
//! ASCII goes in as character input where the keyboard has it (`Machine::char_typed`).
//! Everything else, kana above all, is found on the machine's on-screen keyboard:
//! its legends say which key makes a character, with SHIFT or without, and which key
//! switches kana input. There are three kinds of that one:
//!
//! * `mode = "lock"`: a switch that stays down (PC-8001, PC-8801);
//! * with a lamp (`led`): each press turns kana on or off, as the lamp tells;
//! * neither: one key for kana, the one beside it (`label_en = "ALPHA"`) for letters
//!   (MZ-700).
//!
//! Graphic characters (♠, ┌, 年 and so on) come from the layout's `graph`, typed with the
//! GRAPH key held, or on the MZ-700, where it is a mode, between GRAPH and 英数.
//!
//! The machine runs meanwhile, and kana, SHIFT and CAPS are at the end as they were.

use crate::audio::{self, Recording};
use emu_modules::emu_core::config::{KeyboardLayout, SoftKeyCfg};
use emu_modules::emu_core::host::{key_code, KeyCode};
use emu_modules::emu_core::{Machine, Time, MS};
use std::collections::HashMap;

/// How long before a character's key SHIFT, CAPS or the kana lock changes for it: the
/// PC-8001 loses SHIFT or the key when they come together.
const LEAD: Time = 150 * MS;
/// How long software may take to light the lamp of a lock key.
const LAMP_WAIT: Time = 1000 * MS;

/// The kana of the JIS half-width set, A1h to DFh.
const HALF_WIDTH: &str = "。「」、・ヲァィゥェォャュョッーアイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワン゛゜";
/// Voiced and half voiced kana, each before its plain one.
const VOICED: &str = "ガカギキグクゲケゴコザサジシズスゼセゾソダタヂチヅツデテドトバハビヒブフベヘボホヴウ";
const HALF_VOICED: &str = "パハピヒプフペヘポホ";
/// The kana typed with SHIFT, and the key's plain one, on a JIS keyboard.
const SHIFTED: &str = "ァアィイゥウェエォオャヤュユョヨッツヲワ、ネ。ル・メ「゜」ム";

/// Characters taken for one another where the keyboard has only the second.
const GRAPH_TWINS: &str = "■█━─┃│┏┌┓┐┗└┛┘┣├┫┤┳┬┻┴╋┼×╳╳×／╱＼╲◯○￣▔";

#[derive(Clone, Copy, PartialEq, Debug)]
enum Script {
    Hiragana,
    Katakana,
    /// ー, 。 and the like: the same in both
    Either,
}

/// The key presses a kana takes: katakana for the look-up, ゛ and ゜ apart. None for
/// what is not kana.
fn kana_parts(c: char) -> Option<(Vec<char>, Script)> {
    let (c, script) = match c {
        '\u{3099}' => ('゛', Script::Either),
        '\u{309A}' => ('゜', Script::Either),
        'ぁ'..='ゖ' => (char::from_u32(c as u32 + 0x60)?, Script::Hiragana),
        'ァ'..='ヺ' => (c, Script::Katakana),
        '\u{FF61}'..='\u{FF9F}' => (HALF_WIDTH.chars().nth(c as usize - 0xFF61)?, Script::Katakana),
        '。' | '「' | '」' | '、' | '・' | 'ー' | '゛' | '゜' => (c, Script::Either),
        _ => return None,
    };
    let script = if ('ァ'..='ヺ').contains(&c) { script } else { Script::Either };
    let pair = |table: &str| after(table, c);
    Some(match (pair(VOICED), pair(HALF_VOICED)) {
        (Some(plain), _) => (vec![plain, '゛'], script),
        (_, Some(plain)) => (vec![plain, '゜'], script),
        _ => (vec![c], script),
    })
}

/// The character paired with `c` in a table of pairs.
fn after(table: &str, c: char) -> Option<char> {
    let t: Vec<char> = table.chars().collect();
    t.chunks(2).find(|p| p[0] == c).map(|p| p[1])
}

/// A kana in half width, as most of these machines have it; "" for 漢.
#[cfg(test)]
pub fn half_width(c: char) -> String {
    match kana_parts(c) {
        Some((parts, _)) => parts.iter().filter_map(|p| char::from_u32(0xFF61 + HALF_WIDTH.chars().position(|h| h == *p)? as u32)).collect(),
        None if c == '漢' => String::new(),
        None => c.to_string(),
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum KanaKey {
    /// down as long as kana are on
    Switch(KeyCode),
    /// pressed to change, and the lamp that tells
    Lamp(KeyCode, u32),
    /// pressed for kana, and the key for letters again
    Pair(KeyCode, KeyCode),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum GraphKey {
    /// held for the character
    Hold(KeyCode),
    /// pressed for graphics, and the key for letters again
    Pair(KeyCode, KeyCode),
}

/// What the legends of the on-screen keyboard tell about the keyboard.
#[derive(Default)]
struct Legends {
    /// character -> key, with SHIFT
    plain: HashMap<char, (KeyCode, bool)>,
    /// the same with kana on (as katakana)
    kana: HashMap<char, (KeyCode, bool)>,
    kana_key: Option<KanaKey>,
    /// characters with GRAPH
    graph: HashMap<char, KeyCode>,
    graph_key: Option<GraphKey>,
    /// the lamp of CAPS: letters are capitals with it or with SHIFT, small with both
    caps: Option<u32>,
    /// kana come as katakana while this lamp is on: the key that changes it, with SHIFT
    katakana: Option<(KeyCode, bool, u32)>,
}

impl Legends {
    fn new(l: &KeyboardLayout) -> Legends {
        let mut t = Legends::default();
        let pages = l.wide.iter().flat_map(|w| &w.page).chain(&l.page);
        let keys: Vec<SoftKeyCfg> = pages.flat_map(|p| p.rows.iter().flatten()).map(|k| k.full()).collect();
        let named = |en: &str| keys.iter().find(|k| k.label_en == en).and_then(|k| Some((k, key_code(&k.key)?)));
        t.kana_key = named("KANA").and_then(|(k, code)| match k.led {
            _ if k.mode == "lock" => Some(KanaKey::Switch(code)),
            Some(bit) => Some(KanaKey::Lamp(code, bit)),
            None => Some(KanaKey::Pair(code, named("ALPHA")?.1)),
        });
        t.caps = keys.iter().find(|k| k.label == "CAPS").and_then(|k| k.led);
        t.graph_key = keys.iter().find(|k| k.label == "GRAPH" || k.label == "GRPH").and_then(|k| {
            let code = key_code(&k.key)?;
            Some(if k.mode == "sticky" { GraphKey::Hold(code) } else { GraphKey::Pair(code, named("ALPHA")?.1) })
        });
        for (c, k) in l.graph_keys().unwrap_or_default() {
            t.graph.entry(c).or_insert(k);
        }
        t.katakana = l.katakana.as_ref().and_then(|k| Some((key_code(&k.key)?, k.shift, k.led)));
        for k in &keys {
            // (the arrows on cursor keys and the ten-key pad are not characters to type)
            let Some(code) = key_code(&k.key).filter(|_| !["Arrow", "Numpad", "Enter", "Backspace"].iter().any(|p| k.key.starts_with(p))) else { continue };
            for (legend, shift, kana) in [(&k.label, false, false), (&k.shift, true, false), (&k.kana, false, true), (&k.kana_shift, true, true)] {
                let mut it = legend.chars();
                let (Some(c), None) = (it.next(), it.next()) else { continue };
                if kana {
                    if let Some(c) = kana_parts(c).and_then(|p| p.0.first().copied()) {
                        t.kana.entry(c).or_insert((code, shift));
                    }
                } else if !c.is_alphanumeric() || !c.is_ascii() {
                    t.plain.entry(c).or_insert((code, shift));
                }
            }
        }
        // key tops without the kana of SHIFT (X68000): they are where JIS has them
        if !t.kana.values().any(|k| k.1) {
            for p in SHIFTED.chars().collect::<Vec<_>>().chunks(2) {
                if let Some(&(code, _)) = t.kana.get(&p[1]) {
                    t.kana.insert(p[0], (code, true));
                }
            }
        }
        t
    }

    /// A character that is not a kana. 5Ch and 7Eh look like ¥ and ‾ on these machines.
    fn plain(&self, c: char) -> Option<(KeyCode, bool)> {
        let twin = match c {
            '\\' => '¥',
            '¥' => '\\',
            '~' => '‾',
            '‾' => '~',
            c => c,
        };
        self.plain.get(&c).or_else(|| self.plain.get(&twin)).copied()
    }

    /// The key that gives a graphic character with GRAPH.
    fn graph(&self, c: char) -> Option<KeyCode> {
        self.graph_key?;
        self.graph.get(&c).or_else(|| self.graph.get(&after(GRAPH_TWINS, c)?)).copied()
    }
}

/// What came of a text.
#[derive(Default)]
pub struct Typed {
    pub count: usize,
    /// the characters this machine's keyboard cannot make
    pub skipped: String,
    /// kana were among them because the kana key did nothing
    pub kana_stuck: bool,
}

struct Typist<'a> {
    m: &'a mut Machine,
    rec: &'a mut Option<Recording>,
    keys: Legends,
    hold: Time,
    gap: Time,
    /// SHIFT as pressed here, and the SHIFT keys the user holds, let go meanwhile
    shift: bool,
    parked: Vec<KeyCode>,
    held: &'a [KeyCode],
    /// kana on, where no lamp tells
    kana_on: bool,
    /// GRAPH held, or its mode on
    graph_on: bool,
    /// the kana key did not turn them on
    kana_stuck: bool,
    /// nor off: the lamp may mean nothing in this program, so letters are typed anyway
    lamp_dead: bool,
}

/// Type `s`; `rec` gets the sound meanwhile, `held`: the keys the user holds down.
pub fn type_text(m: &mut Machine, rec: &mut Option<Recording>, held: &[KeyCode], s: &str, hold: Time, gap: Time) -> Typed {
    let keys = m.keyboard().map(Legends::new).unwrap_or_default();
    let kana_on = matches!(keys.kana_key, Some(KanaKey::Switch(k)) if held.contains(&k));
    let mut t = Typist { m, rec, keys, hold, gap, shift: false, parked: vec![], held, kana_on, graph_on: false, kana_stuck: false, lamp_dead: false };
    let (kana, katakana) = (t.kana(), t.katakana());
    let mut r = Typed::default();
    for c in s.chars() {
        if t.character(c) {
            r.count += 1;
        } else {
            r.skipped.push(c);
        }
    }
    t.set_graph(false);
    t.set_katakana(katakana);
    t.set_kana(kana);
    t.set_shift(false);
    t.m.char_ahead(None);
    for k in std::mem::take(&mut t.parked) {
        t.m.key_event(k, true);
    }
    r.kana_stuck = t.kana_stuck;
    r
}

impl Typist<'_> {
    fn run_for(&mut self, dt: Time) {
        audio::run_for(self.m, self.rec, dt);
    }

    fn character(&mut self, c: char) -> bool {
        let special = match c {
            '\n' | '\r' => Some("Enter"),
            '\t' => Some("Tab"),
            '\u{8}' => Some("Backspace"),
            '\u{1b}' => Some("Escape"),
            _ => None,
        };
        if let Some(k) = special.and_then(key_code) {
            self.set_graph(false);
            self.char_ahead(None);
            self.set_shift(false);
            self.press(k);
            return true;
        }
        if let Some((parts, script)) = kana_parts(c) {
            let Some(keys) = parts.iter().map(|p| self.keys.kana.get(p).copied()).collect::<Option<Vec<_>>>() else { return false };
            self.char_ahead(None);
            self.set_graph(false);
            if self.kana_stuck || !self.set_kana(true) {
                self.kana_stuck = true;
                return false;
            }
            if script != Script::Either {
                self.set_katakana(script == Script::Katakana);
            }
            for k in keys {
                self.stroke(k);
            }
            return true;
        }
        // letters, digits and space also have a key by position: a keyboard whose
        // character table leaves them out falls back to that key
        let by_pos = match c {
            'a'..='z' | 'A'..='Z' => key_code(&format!("Key{}", c.to_ascii_uppercase())),
            '0'..='9' => key_code(&format!("Digit{}", c)),
            ' ' => key_code("Space"),
            _ => None,
        };
        let stroke = self.keys.plain(c);
        let graphic = if c.is_ascii() || stroke.is_some() { None } else { self.keys.graph(c) };
        if by_pos.is_none() && stroke.is_none() && graphic.is_none() && !c.is_ascii() {
            return false;
        }
        if c != ' ' && self.kana() && !self.lamp_dead {
            // (a PC-6001 has no graphics with kana on, and GRAPH may stop the kana key)
            self.set_graph(false);
            self.lamp_dead = !self.set_kana(false);
        }
        if let Some(k) = graphic {
            self.char_ahead(None);
            self.park_shift();
            self.set_shift(false);
            self.set_graph(true);
            self.press(k);
            return true;
        }
        self.set_graph(false);
        if self.m.has_char_input() {
            self.set_shift(false);
            // SHIFT and CAPS go where the character needs them ahead of its key, as a
            // person does it, and stay there while the next ones need the same
            self.char_ahead(Some(c));
            let k = by_pos.or(key_code("KeyA")).unwrap_or(0);
            if self.m.char_typed(k, Some(c), true) {
                self.run_for(self.hold);
                self.m.char_event(k, None, false);
                self.run_for(self.gap);
                return true;
            }
        }
        if let Some(k) = by_pos {
            // (the MZ-700 has no CAPS: its keys are the capitals)
            match self.keys.caps.filter(|_| c.is_ascii_alphabetic() && !self.m.has_char_input()) {
                Some(bit) => self.stroke((k, c.is_ascii_uppercase() != self.lit(bit))),
                None => {
                    self.set_shift(false);
                    self.press(k);
                }
            }
        } else if let Some(k) = stroke {
            self.char_ahead(None);
            self.stroke(k);
        } else {
            return false;
        }
        true
    }

    fn char_ahead(&mut self, c: Option<char>) {
        if self.m.char_ahead(c) {
            self.run_for(LEAD);
        }
    }

    fn press(&mut self, k: KeyCode) {
        self.m.key_event(k, true);
        self.run_for(self.hold);
        self.m.key_event(k, false);
        self.run_for(self.gap);
    }

    /// A key as the keyboard's legends have it.
    fn stroke(&mut self, (k, shift): (KeyCode, bool)) {
        self.park_shift();
        self.set_shift(shift);
        self.press(k);
    }

    /// Let go of the SHIFT the user holds, until the text is typed.
    fn park_shift(&mut self) {
        if !self.parked.is_empty() {
            return;
        }
        let shifts = [key_code("ShiftLeft"), key_code("ShiftRight")];
        self.parked = self.held.iter().copied().filter(|k| shifts.contains(&Some(*k))).collect();
        for k in &self.parked {
            self.m.key_event(*k, false);
        }
        if !self.parked.is_empty() {
            self.run_for(LEAD);
        }
    }

    fn set_shift(&mut self, on: bool) {
        if self.shift != on {
            self.shift = on;
            if let Some(k) = key_code("ShiftLeft") {
                self.m.key_event(k, on);
                self.run_for(LEAD);
            }
        }
    }

    fn set_graph(&mut self, on: bool) {
        if self.graph_on == on {
            return;
        }
        self.graph_on = on;
        match self.keys.graph_key {
            Some(GraphKey::Hold(k)) => {
                self.m.key_event(k, on);
                self.run_for(LEAD);
            }
            Some(GraphKey::Pair(graph, alpha)) => self.stroke((if on { graph } else { alpha }, false)),
            None => {}
        }
    }

    fn lit(&self, bit: u32) -> bool {
        self.m.keyboard_lamps() >> bit & 1 != 0
    }

    /// Press a lock key and wait for its lamp; false if it stays as it was.
    fn set_lamp(&mut self, key: (KeyCode, bool), bit: u32, on: bool) -> bool {
        if self.lit(bit) == on {
            return true;
        }
        self.stroke(key);
        for _ in 0..LAMP_WAIT / (20 * MS) {
            if self.lit(bit) == on {
                self.run_for(LEAD);
                return true;
            }
            self.run_for(20 * MS);
        }
        false
    }

    fn kana(&self) -> bool {
        match self.keys.kana_key {
            Some(KanaKey::Lamp(_, bit)) => self.lit(bit),
            _ => self.kana_on,
        }
    }

    fn set_kana(&mut self, on: bool) -> bool {
        let Some(key) = self.keys.kana_key else { return !on };
        if self.kana() == on {
            return true;
        }
        self.kana_on = on;
        match key {
            KanaKey::Lamp(k, bit) => return self.set_lamp((k, false), bit, on),
            KanaKey::Switch(k) => {
                self.m.key_event(k, on);
            }
            KanaKey::Pair(kana, alpha) => self.stroke((if on { kana } else { alpha }, false)),
        }
        self.run_for(LEAD);
        true
    }

    fn katakana(&self) -> bool {
        self.keys.katakana.is_some_and(|k| self.lit(k.2))
    }

    fn set_katakana(&mut self, on: bool) {
        if let Some((k, shift, bit)) = self.keys.katakana {
            self.set_lamp((k, shift), bit, on);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kana_come_apart_into_keys() {
        let k = |c| kana_parts(c).map(|(p, s)| (p.into_iter().collect::<String>(), s));
        let is = |c, p: &str, s| assert_eq!(k(c), Some((p.to_string(), s)), "{}", c);
        is('ア', "ア", Script::Katakana);
        is('あ', "ア", Script::Hiragana);
        is('ガ', "カ゛", Script::Katakana);
        is('ぱ', "ハ゜", Script::Hiragana);
        is('ヴ', "ウ゛", Script::Katakana);
        is('ｱ', "ア", Script::Katakana);
        is('ﾝ', "ン", Script::Katakana);
        is('ﾞ', "゛", Script::Either);
        is('ｯ', "ッ", Script::Katakana);
        is('ー', "ー", Script::Either);
        is('。', "。", Script::Either);
        for c in ['A', '#', '漢', '♠', '¥'] {
            assert_eq!(k(c), None);
        }
    }

    /// Every keyboard with a kana key has all the kana, and a way to them.
    #[test]
    fn the_keyboards_have_all_the_kana() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../machines");
        let mut seen = 0;
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let name = p.file_name().unwrap().to_string_lossy().to_string();
            if !name.ends_with("_keyboard.toml") {
                continue;
            }
            let t = Legends::new(&KeyboardLayout::parse(&std::fs::read_to_string(&p).unwrap()).unwrap());
            if t.kana_key.is_none() {
                assert!(t.kana.is_empty(), "{}: kana but no key for them", name);
                continue;
            }
            seen += 1;
            // the MZ-700 has these three with GRAPH only
            if !name.starts_with("x68000") {
                assert!(t.graph_key.is_some() && t.graph.len() > 30, "{}: {} graphic characters", name, t.graph.len());
                for c in "♠♥┌┼┘─│年月日時分秒円●".chars() {
                    assert!(t.graph(c).is_some(), "{}: no {}", name, c);
                }
            }
            let missing: String = HALF_WIDTH.chars().filter(|c| !t.kana.contains_key(c)).collect();
            assert_eq!(missing, if name.starts_with("mz700") { "「」・" } else { "" }, "{}", name);
        }
        assert!(seen >= 12, "{} keyboards", seen);
    }
}

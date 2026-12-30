//! Machine definition file schema (TOML).
//!
//! See `machines/README.md` for the user-facing description of every section.

use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize, Clone, Debug)]
#[serde(untagged)]
pub enum NumExpr {
    Int(i64),
    Float(f64),
    Str(String),
}

impl NumExpr {
    pub fn to_src(&self) -> String {
        match self {
            NumExpr::Int(v) => v.to_string(),
            NumExpr::Float(v) => format!("{}", *v as i64),
            NumExpr::Str(s) => s.clone(),
        }
    }
}

#[derive(Deserialize, Clone, Debug)]
#[serde(untagged)]
pub enum StrList {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize, Clone, Debug)]
#[serde(untagged)]
pub enum PortSpec {
    One(i64),
    Range([i64; 2]),
}

impl PortSpec {
    pub fn ports(&self) -> std::ops::RangeInclusive<i64> {
        match self {
            PortSpec::One(p) => *p..=*p,
            PortSpec::Range([a, b]) => *a..=*b,
        }
    }
}

#[derive(Deserialize, Default, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct MachineCfg {
    pub machine: MachineInfo,
    pub include: Vec<String>,
    pub scheduler: SchedCfg,
    pub clock: BTreeMap<String, ClockCfg>,
    pub switch: Vec<SwitchCfg>,
    pub switch_group: Vec<SwitchGroupCfg>,
    pub latch: Vec<LatchCfg>,
    pub signal: Vec<DerivedCfg>,
    pub region: Vec<RegionCfg>,
    pub space: Vec<SpaceCfg>,
    pub iospace: Vec<IoSpaceCfg>,
    pub map: Vec<MapCfg>,
    pub io: Vec<IoCfg>,
    pub device: Vec<toml::Table>,
    pub hotkey: Vec<HotkeyCfg>,
    pub boot_key: Vec<BootKeyCfg>,
    pub gamepad: Vec<GamepadCfg>,
}

/// How a host gamepad drives the keyboard (for software, or machines, without a
/// joystick). Several entries are offered as choices; the first is the default.
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct GamepadCfg {
    pub label: String,
    #[serde(default)]
    pub label_ja: String,
    /// Host key names (W3C codes, as in the keymap) for the four directions
    pub up: String,
    pub down: String,
    pub left: String,
    pub right: String,
    /// Host keys for buttons 1, 2, ... (A, B, X, Y, L, R, Select, Start)
    #[serde(default)]
    pub buttons: Vec<String>,
}

/// The page a soft key's `goto` names to show the built-in gamepad (unless the
/// layout has a page of that name itself). As `[machine] keyboard`, it makes the
/// soft keyboard the gamepad alone.
pub const PAD_PAGE: &str = "pad";

/// An on-screen keyboard (for touch screens): the file named by `[machine]
/// keyboard`. Pages of rows of keys; each key sends a host key (W3C code), which
/// the machine's keymap turns into its own key, so the layout can show the
/// machine's keys and legends while the keymap stays the one source of positions.
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct KeyboardLayout {
    pub page: Vec<KeyboardPage>,
    /// The keyboard for a window wide enough (`[[wide.page]]`): the whole keyboard,
    /// with its cursor keys and ten-key pad, where the pages above have them apart
    #[serde(default)]
    pub wide: Option<Box<KeyboardLayout>>,
    /// Where the keyboard has hiragana and katakana: the key that changes between them
    #[serde(default)]
    pub katakana: Option<KatakanaKey>,
    /// The graphic characters the keys give with GRAPH: "KeyQ ╭  KeyW ╮ ...", for
    /// scripts that type text (the keyboard on the screen does not show them)
    #[serde(default)]
    pub graph: Vec<String>,
    /// No keys at all, only the gamepad (`[machine] keyboard = "pad"`)
    #[serde(skip)]
    pub pad_only: bool,
}

/// `katakana = { key = "CapsLock", led = 0 }`: with kana on they are katakana while
/// that lamp is lit, else hiragana. For scripts that type text (emu-mcp).
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct KatakanaKey {
    /// Host key that changes it (W3C code)
    pub key: String,
    /// The key is pressed with SHIFT
    #[serde(default)]
    pub shift: bool,
    /// The bit in the keyboard's `lamps`
    pub led: u32,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct KeyboardPage {
    /// Name, for keys that switch to this page (`goto`)
    pub name: String,
    pub rows: Vec<Vec<SoftKey>>,
}

/// A key of an on-screen keyboard: a table, or just a letter or digit ("A", "7"),
/// which sends that host key (KeyA, Digit7).
#[derive(Deserialize, Debug, Clone)]
#[serde(untagged)]
pub enum SoftKey {
    Short(String),
    Full(SoftKeyCfg),
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct SoftKeyCfg {
    /// The legend (`\n` splits it into lines)
    #[serde(default)]
    pub label: String,
    /// Legend for an interface without Japanese text (when `label` has some)
    #[serde(default)]
    pub label_en: String,
    /// The shifted legend, drawn small in the corner
    #[serde(default)]
    pub shift: String,
    /// The kana legend, drawn small in the lower corner (where the font has kana)
    #[serde(default)]
    pub kana: String,
    /// The shifted kana (a small ァ, 「 and the like), over the kana legend
    #[serde(default)]
    pub kana_shift: String,
    /// The key has a lamp: its bit in the keyboard's `lamps`
    #[serde(default)]
    pub led: Option<u32>,
    /// Host key sent (W3C code, as in the keymap)
    #[serde(default)]
    pub key: String,
    /// Width in key widths (default 1)
    #[serde(default)]
    pub w: Option<f32>,
    /// Height in rows (default 1): a key of 2 reaches over the row below, which
    /// leaves the room with `gap`
    #[serde(default)]
    pub h: Option<f32>,
    /// An L-shaped key (RETURN), two rows tall: its width in the lower row (`w` is
    /// that in the upper one), its right side straight. The row below leaves the
    /// room with `gap`.
    #[serde(default)]
    pub w2: Option<f32>,
    /// Blank space before the key, in key widths
    #[serde(default)]
    pub gap: f32,
    /// "" (held while touched), "sticky" (a modifier: a tap holds it down for the
    /// next key; a second tap locks it) or "lock" (each tap presses or releases it)
    #[serde(default)]
    pub mode: String,
    /// A key that shows another page (by name) instead of sending a key
    #[serde(default)]
    pub goto: String,
    /// The keyboard split in two (landscape, on each side of the screen): the
    /// right half of this row starts with this key. A row without one is split
    /// where it comes nearest the page's middle (a wide key there, the space bar,
    /// is cut in two, a piece in each half).
    #[serde(default)]
    pub split: bool,
}

impl SoftKey {
    /// The key with the shorthand expanded.
    pub fn full(&self) -> SoftKeyCfg {
        match self {
            SoftKey::Full(k) => k.clone(),
            SoftKey::Short(s) => {
                let key = match s.chars().next() {
                    Some(c) if s.len() == 1 && c.is_ascii_uppercase() => format!("Key{}", c),
                    Some(c) if s.len() == 1 && c.is_ascii_digit() => format!("Digit{}", c),
                    _ => String::new(),
                };
                SoftKeyCfg { label: s.clone(), key, ..Default::default() }
            }
        }
    }
}

impl KeyboardLayout {
    /// The soft keyboard of a machine played with the gamepad alone
    /// (`[machine] keyboard = "pad"`): no keys, no way to any.
    pub fn pad_only() -> KeyboardLayout {
        KeyboardLayout { pad_only: true, ..Default::default() }
    }

    /// Read a layout file and check it: every key sends a known host key or goes
    /// to a page that exists.
    pub fn parse(text: &str) -> Result<KeyboardLayout, String> {
        let k: KeyboardLayout = toml::from_str(text).map_err(|e| e.to_string())?;
        k.check()?;
        if let Some(w) = &k.wide {
            w.check()?;
        }
        Ok(k)
    }

    /// `graph` read: characters and the host keys that give them with GRAPH.
    pub fn graph_keys(&self) -> Result<Vec<(char, crate::KeyCode)>, String> {
        let mut out = vec![];
        for line in &self.graph {
            let words: Vec<&str> = line.split_whitespace().collect();
            for w in words.chunks(2) {
                let c = w.get(1).and_then(|c| c.chars().next().filter(|x| x.len_utf8() == c.len()));
                let (Some(c), Some(k)) = (c, crate::host::key_code(w[0])) else {
                    return Err(format!("graph: '{}' is not a host key and a character", w.join(" ")));
                };
                out.push((c, k));
            }
        }
        Ok(out)
    }

    fn check(&self) -> Result<(), String> {
        let k = self;
        if k.page.is_empty() {
            return Err("no [[page]]".into());
        }
        if let Some(c) = k.katakana.as_ref().filter(|c| crate::host::key_code(&c.key).is_none()) {
            return Err(format!("katakana: unknown host key '{}'", c.key));
        }
        k.graph_keys()?;
        for p in &k.page {
            for key in p.rows.iter().flatten() {
                let c = key.full();
                if !c.goto.is_empty() {
                    if c.goto != PAD_PAGE && !k.page.iter().any(|q| q.name == c.goto) {
                        return Err(format!("page '{}': key '{}' goes to unknown page '{}'", p.name, c.label, c.goto));
                    }
                } else if crate::host::key_code(&c.key).is_none() {
                    return Err(format!("page '{}': key '{}' sends unknown host key '{}'", p.name, c.label, c.key));
                }
                if !matches!(c.mode.as_str(), "" | "sticky" | "lock") {
                    return Err(format!("page '{}': key '{}': unknown mode '{}'", p.name, c.label, c.mode));
                }
            }
        }
        Ok(())
    }
}

/// A key the machine's ROM looks at while it starts: the front ends offer to reset
/// the machine with it held down (nobody can hold a key of the on-screen keyboard
/// and choose a menu at once).
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct BootKeyCfg {
    /// The key's name, a colon and what it does: "STOP: keep the program"
    pub label: String,
    #[serde(default)]
    pub label_ja: String,
    /// Host key names (W3C codes, as in the keymap), held together
    pub keys: Vec<String>,
    /// How long after the reset they are let go (emulated time)
    #[serde(default = "BootKeyCfg::hold_default")]
    pub hold_ms: u32,
}

impl BootKeyCfg {
    fn hold_default() -> u32 {
        2000
    }
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct HotkeyCfg {
    /// Host key (W3C code name, e.g. "F11")
    pub key: String,
    /// "reset", "toggle", "cycle", "set" (switch actions) or a frontend action
    /// such as "filter" / "fullscreen"
    pub action: String,
    #[serde(default)]
    pub switch: String,
    #[serde(default)]
    pub value: i64,
}

#[derive(Deserialize, Default, Debug)]
#[serde(default)]
pub struct MachineInfo {
    pub name: String,
    pub description: String,
    /// Directory ROM files are loaded from (relative to the definition file).
    pub rom_dir: String,
    /// On-screen keyboard layout file ([`KeyboardLayout`]); none: a generic one
    pub keyboard: String,
    /// The keyboard's lamps that the machine's own ports light, a bit each (an
    /// expression; `led` of the layout's keys), beside those its keyboard tells of
    pub keyboard_lamps: String,
}

#[derive(Deserialize, Debug)]
#[serde(default)]
pub struct SchedCfg {
    /// Maximum time slice before executing devices are interleaved again.
    pub quantum_us: f64,
}

impl Default for SchedCfg {
    fn default() -> Self {
        SchedCfg { quantum_us: 20.0 }
    }
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct ClockCfg {
    /// Frequency in Hz; may be an expression (e.g. `"sw_8mhz ? 7987200 : 3993600"`).
    pub hz: NumExpr,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct ChoiceCfg {
    pub label: String,
    #[serde(default)]
    pub label_ja: String,
    pub value: i64,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct SwitchCfg {
    pub name: String,
    #[serde(default)]
    pub label: String,
    /// Japanese label (frontends pick it when showing a Japanese UI)
    #[serde(default)]
    pub label_ja: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub default: i64,
    #[serde(default)]
    pub choices: Vec<ChoiceCfg>,
    /// Takes effect only after a reset (read by the ROM at boot).
    #[serde(default)]
    pub reset: bool,
    /// The switch of an earlier definition this one was part of, so that a setting
    /// saved under the old name still counts.
    #[serde(default)]
    pub was: Option<SwitchWas>,
}

/// `[[switch]] was`: this switch's value is `(old value >> shift) & mask`.
#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct SwitchWas {
    pub switch: String,
    #[serde(default)]
    pub shift: u32,
    #[serde(default = "one_bit")]
    pub mask: u32,
}

fn one_bit() -> u32 {
    1
}

/// A page of its own in the settings menu for the switches whose `group` is `name`
/// (those of other groups are listed in the menu itself).
#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct SwitchGroupCfg {
    pub name: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub label_ja: String,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct LatchCfg {
    pub name: String,
    #[serde(default)]
    pub reset: i64,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct DerivedCfg {
    pub name: String,
    pub expr: NumExpr,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct RegionFile {
    pub file: String,
    #[serde(default)]
    pub offset: i64,
    /// A file loaded in its place when `file` is missing (e.g. one font standing in
    /// for another that a ROM set lacks).
    #[serde(default)]
    pub alt: Option<String>,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct RegionCfg {
    pub name: String,
    pub size: i64,
    #[serde(default)]
    pub fill: i64,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub files: Vec<RegionFile>,
    /// Missing files are not an error.
    #[serde(default)]
    pub optional: bool,
    /// Where the contents come from when a file is missing: part of a region
    /// defined earlier, if that one loaded (e.g. the text font kept inside a
    /// kanji ROM).
    #[serde(default)]
    pub fallback: Option<RegionFallback>,
    /// Kept by a battery while the machine is off.
    #[serde(default)]
    pub battery: Option<BatteryCfg>,
    /// Bytes to change once the files are loaded, where the ROM of a sister model has to
    /// do. Only when all of `old` is there: another ROM stays as it is.
    #[serde(default)]
    pub patch: Vec<RegionPatch>,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct RegionPatch {
    pub offset: usize,
    pub old: Vec<u8>,
    pub new: Vec<u8>,
}

/// `[[region]] battery`: which bytes are kept (by default all of them), and what the
/// user interface calls them.
#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct BatteryCfg {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub label_ja: String,
    #[serde(default)]
    pub start: i64,
    /// Distance from one kept byte to the next.
    #[serde(default = "d1")]
    pub step: i64,
    /// How many bytes (default: up to the end of the region).
    #[serde(default)]
    pub count: Option<i64>,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct RegionFallback {
    pub region: String,
    #[serde(default)]
    pub offset: i64,
}

fn d1() -> i64 {
    1
}
fn d16() -> u32 {
    16
}
fn d8() -> u32 {
    8
}
fn dff() -> i64 {
    0xFF
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct SpaceCfg {
    pub name: String,
    #[serde(default = "d16")]
    pub addr_bits: u32,
    #[serde(default = "d8")]
    pub page_bits: u32,
    #[serde(default = "dff")]
    pub unmapped: i64,
    /// Extra wait states on every access (expression; e.g. a bus request while
    /// the display reads memory)
    #[serde(default)]
    pub wait: Option<NumExpr>,
    /// Device asked before every access whether the CPU must wait, as `[[map]] hold`
    /// is for some pages, and the condition for asking it (expression; always)
    #[serde(default)]
    pub hold: Option<String>,
    #[serde(default)]
    pub hold_when: Option<String>,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct IoSpaceCfg {
    pub name: String,
    #[serde(default = "dff")]
    pub mask: i64,
    #[serde(default = "dff")]
    pub unmapped: i64,
    /// Extra wait states on every port access (expression)
    #[serde(default)]
    pub wait: Option<NumExpr>,
    /// A device that takes over the space while a signal is set (see `IoSpace::hook`)
    #[serde(default)]
    pub hook: Option<IoHookCfg>,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct IoHookCfg {
    pub device: String,
    /// signal name
    pub when: String,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct MapCfg {
    pub space: String,
    pub range: [i64; 2],
    #[serde(default)]
    pub read: Option<String>,
    #[serde(default)]
    pub write: Option<String>,
    #[serde(default)]
    pub rw: Option<String>,
    #[serde(default)]
    pub offset: Option<NumExpr>,
    #[serde(default)]
    pub when: Option<String>,
    /// Wait states per access to these pages (number or expression)
    #[serde(default)]
    pub wait: Option<NumExpr>,
    /// Device asked before every access to these pages whether the CPU must wait
    /// (`Device::bus_hold`, e.g. VRAM usable only in the blanking)
    #[serde(default)]
    pub hold: Option<String>,
    #[serde(default)]
    pub comment: String,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct IoCfg {
    pub space: String,
    pub port: PortSpec,
    /// Read value expression (vars: port).
    #[serde(default)]
    pub read: Option<NumExpr>,
    /// Signal assigned on write; a list assigns port n of a range to the n-th signal.
    #[serde(default)]
    pub write: Option<StrList>,
    /// Value written to `write` (vars: data, port, old). Default: `data`.
    #[serde(default)]
    pub value: Option<String>,
    /// Shorthand: write = latch, read = latch.
    #[serde(default)]
    pub latch: Option<String>,
    #[serde(default)]
    pub comment: String,
}

/// Merge `src` into `dst`: arrays are concatenated, tables merged, scalars overridden.
pub fn merge_tables(dst: &mut toml::Table, src: toml::Table) {
    for (k, v) in src {
        match (dst.get_mut(&k), v) {
            (Some(toml::Value::Array(a)), toml::Value::Array(b)) => a.extend(b),
            (Some(toml::Value::Table(a)), toml::Value::Table(b)) => merge_tables(a, b),
            (_, v) => {
                dst.insert(k, v);
            }
        }
    }
}

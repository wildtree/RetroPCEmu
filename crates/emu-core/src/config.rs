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
    pub latch: Vec<LatchCfg>,
    pub signal: Vec<DerivedCfg>,
    pub region: Vec<RegionCfg>,
    pub space: Vec<SpaceCfg>,
    pub iospace: Vec<IoSpaceCfg>,
    pub map: Vec<MapCfg>,
    pub io: Vec<IoCfg>,
    pub device: Vec<toml::Table>,
    pub hotkey: Vec<HotkeyCfg>,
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
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct RegionFallback {
    pub region: String,
    #[serde(default)]
    pub offset: i64,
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

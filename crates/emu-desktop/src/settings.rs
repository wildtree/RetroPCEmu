//! Persistent frontend settings (per user): last machine, display mode, and per-machine
//! switch values and recently used media.
//!
//! Location: `<config dir>/settings.toml` (see [`crate::paths`]).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const MAX_RECENT: usize = 10;

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct MachineSettings {
    /// switch name -> value
    pub switches: BTreeMap<String, u32>,
    /// gamepad use: "joystick", "keys:<n>" (n-th [[gamepad]] of the definition), "off"
    pub gamepad: Option<String>,
    /// media kind ("floppy", "tape") -> recently used files, newest first
    pub recent: BTreeMap<String, Vec<String>>,
    /// hard disk slot -> the image attached at every start ("Keep attached")
    pub attached: BTreeMap<String, String>,
    /// serial port (its device's name) -> where it leads: "COM3", "/dev/ttyUSB0", "tcp:host:port",
    /// "listen:address:port"
    pub serial: BTreeMap<String, String>,
    /// a serial port's CTS, DSR and CD reach the machine (else they count as on)
    pub serial_lines: bool,
    /// a TCP connection stops at the machine's XOFF until its XON
    pub serial_xon: bool,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Settings {
    pub last_machine: Option<String>,
    pub scale: Option<String>,
    pub window: Option<[u32; 2]>,
    /// Root of the per-machine ROM/DISK/TAPE/SLOT folders, when not the default.
    pub data_dir: Option<String>,
    /// Keyboard input: "char" (characters of the host layout) or "position"
    /// (key positions, laid out like a Japanese keyboard). Unset: by host layout.
    pub key_input: Option<String>,
    /// Run at full speed while a tape is moving (default on).
    pub tape_turbo: Option<bool>,
    /// Size of the interface (toolbar, panels, dialogs): 1.0, 1.25, 1.5
    pub ui_scale: Option<f32>,
    /// Show the on-screen keyboard (for touch screens)
    pub soft_keyboard: Option<bool>,
    /// The addresses last typed for a serial port: to call, to listen on
    pub serial_connect: Option<String>,
    pub serial_listen: Option<String>,
    /// No sound (the status bar's 🔊 / 🔇)
    pub muted: Option<bool>,
    /// Where the GUI writes its messages: a file (relative: inside the settings
    /// folder), or "" for nowhere. Unset: `emu.log` there when started without a
    /// terminal (Windows), else the terminal.
    pub log_file: Option<String>,
    /// machine definition path -> settings
    pub machines: BTreeMap<String, MachineSettings>,
    /// Environment switches set at start-up, e.g. `EMU_PAD_LOG = "2"` (see README)
    pub env: BTreeMap<String, String>,
}

impl Settings {
    pub fn path() -> Option<PathBuf> {
        crate::paths::config_dir().map(|d| d.join("settings.toml"))
    }

    pub fn load() -> Settings {
        let mut s: Settings = Self::path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default();
        // earlier versions stored Windows verbatim paths (\\?\C:\...): normalize them
        let strip = |k: &str| k.strip_prefix(r"\\?\").unwrap_or(k).to_string();
        let old = std::mem::take(&mut s.machines);
        for (k, v) in old {
            let e = s.machines.entry(strip(&k)).or_default();
            // (named one by one: a setting added later cannot be left behind here)
            let MachineSettings { switches, gamepad, recent, attached, serial, serial_lines, serial_xon } = v;
            e.gamepad = e.gamepad.take().or(gamepad);
            for (sw, val) in switches {
                e.switches.entry(sw).or_insert(val);
            }
            e.serial_lines |= serial_lines;
            e.serial_xon |= serial_xon;
            for (port, to) in serial {
                e.serial.entry(port).or_insert(to);
            }
            for (slot, file) in attached {
                e.attached.entry(slot).or_insert(file);
            }
            for (kind, list) in recent {
                let dst = e.recent.entry(kind).or_default();
                for f in list {
                    if !dst.contains(&f) {
                        dst.push(f);
                    }
                }
            }
        }
        s.last_machine = s.last_machine.map(|p| strip(&p));
        s
    }

    pub fn save(&self) {
        let Some(p) = Self::path() else { return };
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(s) = toml::to_string_pretty(self) {
            let _ = std::fs::write(p, s);
        }
    }

    pub fn machine(&mut self, path: &Path) -> &mut MachineSettings {
        self.machines.entry(path.to_string_lossy().to_string()).or_default()
    }
}

impl MachineSettings {
    pub fn add_recent(&mut self, kind: &str, file: &Path) {
        let list = self.recent.entry(kind.to_string()).or_default();
        let f = file.to_string_lossy().to_string();
        list.retain(|x| *x != f);
        list.insert(0, f);
        list.truncate(MAX_RECENT);
    }
}

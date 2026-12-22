//! Host-facing types: file access, video frames and key codes. Frontends (desktop,
//! web, Android) implement or consume only these; nothing here touches a GUI library.

use std::path::{Path, PathBuf};

/// File access used while building a machine (ROMs, keymaps, included configs).
/// Paths are relative to the machine definition file's directory.
pub trait FileSystem {
    fn read(&self, path: &str) -> Result<Vec<u8>, String>;

    /// Read a ROM image of the machine called `machine` (`[machine] name`).
    /// `rom_dir` is the definition's `rom_dir`. Frontends override this to look in
    /// the user's data directory first (see [`DataLayout`]); the default reads
    /// `rom_dir/file` through [`read`](Self::read).
    fn read_rom(&self, machine: &str, rom_dir: &str, file: &str) -> Result<Vec<u8>, String> {
        let _ = machine;
        self.read(&if rom_dir.is_empty() { file.to_string() } else { format!("{}/{}", rom_dir.trim_end_matches('/'), file) })
    }
}

/// Where a user's own files for each machine live, independent of where the
/// program is installed:
///
/// ```text
/// <root>/<machine name>/ROM    ROM images
///                      /DISK   floppy images
///                      /TAPE   cassette images
///                      /SLOT   cartridges and other media
///                      /battery.dat   what the machine's battery keeps (SRAM, clock)
/// ```
///
/// The frontend picks `root` for its platform (e.g. `~/.local/share/emu`).
#[derive(Clone, Debug)]
pub struct DataLayout {
    pub root: PathBuf,
}

impl DataLayout {
    pub const SUBDIRS: [&'static str; 5] = ["ROM", "DISK", "TAPE", "SLOT", "STATE"];

    pub fn new(root: impl Into<PathBuf>) -> DataLayout {
        DataLayout { root: root.into() }
    }

    /// Directory of one machine. Characters that are not allowed in file names on
    /// some systems are replaced by '_'.
    pub fn machine_dir(&self, machine: &str) -> PathBuf {
        let name: String = machine
            .trim()
            .chars()
            .map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '_' } else { c })
            .collect();
        self.root.join(if name.is_empty() { "_".to_string() } else { name })
    }

    pub fn rom_dir(&self, machine: &str) -> PathBuf {
        self.machine_dir(machine).join("ROM")
    }

    /// Default directory for a kind of media.
    pub fn media_dir(&self, machine: &str, kind: crate::MediaKind) -> PathBuf {
        self.machine_dir(machine).join(match kind {
            crate::MediaKind::Floppy | crate::MediaKind::QuickDisk => "DISK",
            crate::MediaKind::Tape => "TAPE",
            crate::MediaKind::HardDisk => "HDD",
            crate::MediaKind::Other => "SLOT",
        })
    }

    /// Where state snapshots of a machine are kept.
    pub fn state_dir(&self, machine: &str) -> PathBuf {
        self.machine_dir(machine).join("STATE")
    }

    /// The machine's battery-backed memory ([`Machine::save_battery`](crate::Machine::save_battery)).
    pub fn battery_file(&self, machine: &str) -> PathBuf {
        self.machine_dir(machine).join("battery.dat")
    }

    /// Create the machine's directory tree (ignored when it cannot be created).
    pub fn create(&self, machine: &str) {
        let d = self.machine_dir(machine);
        for s in Self::SUBDIRS {
            let _ = std::fs::create_dir_all(d.join(s));
        }
    }

    /// Find `file` in the machine's ROM directory; file names compare
    /// case-insensitively (ROM dumps come as N88.ROM as often as n88.rom).
    pub fn find_rom(&self, machine: &str, file: &str) -> Option<PathBuf> {
        let dir = self.rom_dir(machine);
        let p = dir.join(file);
        if p.is_file() {
            return Some(p);
        }
        let want = file.to_lowercase();
        std::fs::read_dir(&dir).ok()?.flatten().map(|e| e.path()).find(|p| {
            p.is_file() && p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase() == want)
        })
    }
}

/// Plain `std::fs` access rooted at a base directory.
pub struct StdFs {
    pub base: PathBuf,
}

impl StdFs {
    pub fn new(base: impl AsRef<Path>) -> StdFs {
        StdFs { base: base.as_ref().to_path_buf() }
    }
}

impl FileSystem for StdFs {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        let p = self.base.join(path);
        std::fs::read(&p).map_err(|e| format!("{}: {}", p.display(), e))
    }
}

/// In-memory file system (for WebAssembly or tests).
#[derive(Default)]
pub struct MemFs {
    pub files: std::collections::HashMap<String, Vec<u8>>,
}

impl FileSystem for MemFs {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        let norm = path.replace('\\', "/");
        self.files.get(&norm).cloned().ok_or_else(|| format!("{}: not found", path))
    }
}

/// Mouse button bits (`Machine::mouse`).
pub const MOUSE_LEFT: u32 = 1 << 0;
pub const MOUSE_RIGHT: u32 = 1 << 1;
pub const MOUSE_MIDDLE: u32 = 1 << 2;

/// Gamepad state bits (`Machine::pad`): directions, then buttons 1..8 in the order
/// A (south), B (east), X (west), Y (north), L, R, Select, Start.
pub const PAD_UP: u32 = 1 << 0;
pub const PAD_DOWN: u32 = 1 << 1;
pub const PAD_LEFT: u32 = 1 << 2;
pub const PAD_RIGHT: u32 = 1 << 3;
/// Button n (0-based) is `PAD_B0 << n`.
pub const PAD_B0: u32 = 1 << 4;
pub const PAD_BUTTONS: usize = 8;
pub const PAD_SELECT: u32 = PAD_B0 << 6;
pub const PAD_START: u32 = PAD_B0 << 7;
/// The keys SELECT and START press on a joystick port that has no such buttons
/// (most machines'): ESC, and P for a pause.
pub const PAD_SELECT_KEY: &str = "Escape";
pub const PAD_START_KEY: &str = "KeyP";

/// A rendered screen. Pixels are 0x00RRGGBB.
#[derive(Clone, Default)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
    /// Incremented every time a new frame is completed.
    pub seq: u64,
    /// Display aspect ratio (width / height) the frontend should present.
    pub aspect: f32,
}

impl Frame {
    pub fn resize(&mut self, w: u32, h: u32) {
        if self.width != w || self.height != h {
            self.width = w;
            self.height = h;
            self.pixels = vec![0; (w * h) as usize];
        }
    }
}

/// A layer bitmap produced by a display device and composited by a `screen`.
/// Pixels are 0xAARRGGBB; alpha 0 means transparent (lower layers show through).
#[derive(Clone, Default)]
pub struct Layer {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
}

pub const OPAQUE: u32 = 0xFF00_0000;

impl Layer {
    pub fn resize(&mut self, w: u32, h: u32) {
        if self.width != w || self.height != h {
            self.width = w;
            self.height = h;
            self.pixels = vec![0; (w * h) as usize];
        }
    }
    pub fn clear(&mut self, v: u32) {
        self.pixels.iter_mut().for_each(|p| *p = v);
    }
}

/// Host key codes, named after the W3C `KeyboardEvent.code` values (which winit's
/// `KeyCode` and browsers both use), so keymaps are portable across frontends.
pub type KeyCode = u16;

pub const KEY_NAMES: &[&str] = &[
    "Escape", "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12",
    "Backquote", "Digit1", "Digit2", "Digit3", "Digit4", "Digit5", "Digit6", "Digit7", "Digit8",
    "Digit9", "Digit0", "Minus", "Equal", "IntlYen", "Backspace", "Tab", "KeyQ", "KeyW", "KeyE",
    "KeyR", "KeyT", "KeyY", "KeyU", "KeyI", "KeyO", "KeyP", "BracketLeft", "BracketRight", "Enter",
    "CapsLock", "KeyA", "KeyS", "KeyD", "KeyF", "KeyG", "KeyH", "KeyJ", "KeyK", "KeyL", "Semicolon",
    "Quote", "Backslash", "ShiftLeft", "IntlBackslash", "KeyZ", "KeyX", "KeyC", "KeyV", "KeyB",
    "KeyN", "KeyM", "Comma", "Period", "Slash", "IntlRo", "ShiftRight", "ControlLeft", "MetaLeft",
    "AltLeft", "NonConvert", "Space", "Convert", "KanaMode", "AltRight", "MetaRight", "ContextMenu",
    "ControlRight", "PrintScreen", "ScrollLock", "Pause", "Insert", "Home", "PageUp", "Delete", "End",
    "PageDown", "ArrowUp", "ArrowLeft", "ArrowDown", "ArrowRight", "NumLock", "NumpadDivide",
    "NumpadMultiply", "NumpadSubtract", "Numpad7", "Numpad8", "Numpad9", "NumpadAdd", "Numpad4",
    "Numpad5", "Numpad6", "Numpad1", "Numpad2", "Numpad3", "NumpadEnter", "Numpad0", "NumpadDecimal",
    "NumpadEqual", "NumpadComma", "Lang1", "Lang2", "Help", "F13", "F14", "F15",
];

pub fn key_code(name: &str) -> Option<KeyCode> {
    KEY_NAMES.iter().position(|n| *n == name).map(|i| i as KeyCode)
}

pub fn key_name(code: KeyCode) -> &'static str {
    KEY_NAMES.get(code as usize).copied().unwrap_or("?")
}

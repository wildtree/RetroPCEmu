//! Where things live on the host, kept apart from the program itself.
//!
//! | | settings, own machine definitions | user data (ROM / DISK / TAPE / SLOT) |
//! |---|---|---|
//! | Windows | `%APPDATA%\emu` | `Documents\emu` |
//! | Linux | `$XDG_CONFIG_HOME/emu` (`~/.config/emu`) | `$XDG_DATA_HOME/emu` (`~/.local/share/emu`) |
//! | macOS | `~/Library/Application Support/emu` | `~/Library/Application Support/emu` |
//!
//! `EMU_CONFIG_DIR` / `EMU_DATA_DIR` override both (e.g. for a portable install on a
//! USB stick), and `data_dir` in settings.toml overrides the data location.
//!
//! Machine definitions: the stock ones are built into the program. A file of the
//! same name in `<config>/machines/` replaces a stock one, and further definitions
//! there are offered alongside them.

use emu_modules::emu_core::{DataLayout, FileSystem};
use std::path::{Path, PathBuf};

/// Prefix of a machine reference that names a stock (built-in) definition.
pub const BUILTIN: &str = "builtin:";

fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
}

#[allow(unreachable_code)]
fn home() -> Option<PathBuf> {
    #[cfg(windows)]
    return env_dir("USERPROFILE");
    env_dir("HOME")
}

pub fn config_dir() -> Option<PathBuf> {
    if let Some(d) = env_dir("EMU_CONFIG_DIR") {
        return Some(d);
    }
    #[cfg(windows)]
    {
        env_dir("APPDATA").map(|p| p.join("emu"))
    }
    #[cfg(target_os = "macos")]
    {
        home().map(|h| h.join("Library/Application Support/emu"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        env_dir("XDG_CONFIG_HOME").or_else(|| home().map(|h| h.join(".config"))).map(|p| p.join("emu"))
    }
}

/// Root of the per-machine user data, before the settings override.
pub fn default_data_dir() -> Option<PathBuf> {
    if let Some(d) = env_dir("EMU_DATA_DIR") {
        return Some(d);
    }
    #[cfg(windows)]
    {
        windows_documents().or_else(|| home().map(|h| h.join("Documents"))).map(|p| p.join("emu"))
    }
    #[cfg(target_os = "macos")]
    {
        home().map(|h| h.join("Library/Application Support/emu"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        env_dir("XDG_DATA_HOME").or_else(|| home().map(|h| h.join(".local/share"))).map(|p| p.join("emu"))
    }
}

/// The real Documents folder (it may be redirected, e.g. to OneDrive).
#[cfg(windows)]
fn windows_documents() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);
    // FOLDERID_Documents {FDD39AD0-238F-46AF-ADB4-6C85480369C7}
    const DOCUMENTS: Guid = Guid(0xFDD39AD0, 0x238F, 0x46AF, [0xAD, 0xB4, 0x6C, 0x85, 0x48, 0x03, 0x69, 0xC7]);
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHGetKnownFolderPath(id: *const Guid, flags: u32, token: *mut core::ffi::c_void, path: *mut *mut u16) -> i32;
    }
    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoTaskMemFree(p: *mut core::ffi::c_void);
    }
    unsafe {
        let mut p: *mut u16 = std::ptr::null_mut();
        let hr = SHGetKnownFolderPath(&DOCUMENTS, 0, std::ptr::null_mut(), &mut p);
        let out = if hr >= 0 && !p.is_null() {
            let mut n = 0;
            while *p.add(n) != 0 {
                n += 1;
            }
            Some(PathBuf::from(std::ffi::OsString::from_wide(std::slice::from_raw_parts(p, n))))
        } else {
            None
        };
        if !p.is_null() {
            CoTaskMemFree(p.cast());
        }
        out
    }
}

pub fn data_layout() -> Option<DataLayout> {
    let over = crate::settings::Settings::load().data_dir.filter(|d| !d.is_empty()).map(PathBuf::from);
    over.or_else(default_data_dir).map(DataLayout::new)
}

/// User's own machine definitions.
pub fn user_machines_dir() -> Option<PathBuf> {
    config_dir().map(|d| d.join("machines"))
}

/// File access for building a machine: the definition's own directory, then the
/// user's machine directory, then the stock files; ROMs from the user's data
/// directory first.
pub struct HostFs {
    bases: Vec<PathBuf>,
    data: Option<DataLayout>,
}

impl HostFs {
    /// `machine`: a definition file path, or `builtin:<file>`. Returns the file
    /// system and the definition's name within it.
    pub fn for_machine(machine: &Path) -> (HostFs, String) {
        let s = machine.to_string_lossy();
        let mut bases = vec![];
        let file = if let Some(name) = s.strip_prefix(BUILTIN) {
            name.to_string()
        } else {
            if let Some(dir) = machine.parent() {
                bases.push(if dir.as_os_str().is_empty() { PathBuf::from(".") } else { dir.to_path_buf() });
            }
            machine.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()
        };
        bases.extend(user_machines_dir());
        (HostFs { bases, data: data_layout() }, file)
    }
}

impl FileSystem for HostFs {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        for b in &self.bases {
            let p = b.join(path);
            if p.is_file() {
                return std::fs::read(&p).map_err(|e| format!("{}: {}", p.display(), e));
            }
        }
        emu_modules::builtin_file(path).map(|d| d.to_vec()).ok_or_else(|| format!("{}: not found", path))
    }

    fn read_rom(&self, machine: &str, rom_dir: &str, file: &str) -> Result<Vec<u8>, String> {
        if let Some(p) = self.data.as_ref().and_then(|d| d.find_rom(machine, file)) {
            return std::fs::read(&p).map_err(|e| format!("{}: {}", p.display(), e));
        }
        // the definition's own rom_dir (a source checkout keeps ROMs in ROM/<machine>)
        let fallback = if rom_dir.is_empty() { file.to_string() } else { format!("{}/{}", rom_dir.trim_end_matches('/'), file) };
        for b in &self.bases {
            let p = b.join(&fallback);
            if p.is_file() {
                return std::fs::read(&p).map_err(|e| format!("{}: {}", p.display(), e));
            }
        }
        // the emulator's own replacement ROMs, built in beside the stock definitions
        // (or named by their path under machines/, "roms/...")
        if let Some(d) = emu_modules::builtin_file(&fallback).or_else(|| emu_modules::builtin_file(file)) {
            return Ok(d.to_vec());
        }
        Err(match &self.data {
            Some(d) => format!("ROM '{}' not found in {}", file, d.rom_dir(machine).display()),
            None => format!("ROM '{}' not found", file),
        })
    }
}

/// `[machine] name` of a definition (stock or file).
pub fn machine_name(machine: &Path) -> Option<String> {
    let (fs, file) = HostFs::for_machine(machine);
    emu_modules::machine_name(&fs.read(&file).ok()?)
}

/// Machines to offer in the menu: (name, reference). User definitions replace stock
/// ones with the same file name.
pub fn list_machines(current: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = vec![];
    let mut seen = std::collections::HashSet::new();
    let mut add_dir = |dir: &Path, out: &mut Vec<(String, PathBuf)>, builtin_names: bool| {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut v: Vec<_> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "toml")).collect();
        v.sort();
        for p in v {
            let Ok(text) = std::fs::read(&p) else { continue };
            let Some(name) = emu_modules::machine_name(&text) else { continue };
            let fname = p.file_name().unwrap().to_string_lossy().to_string();
            if !seen.insert(fname.clone()) {
                continue;
            }
            // a user file overriding a stock one keeps the stock reference
            let r = if builtin_names && emu_modules::builtin_file(&fname).is_some() { PathBuf::from(format!("{}{}", BUILTIN, fname)) } else { p };
            out.push((name, r));
        }
    };
    if let Some(d) = user_machines_dir() {
        add_dir(&d, &mut out, true);
    }
    if !current.to_string_lossy().starts_with(BUILTIN) {
        if let Some(d) = current.parent() {
            add_dir(d, &mut out, false);
        }
    }
    for (file, name) in emu_modules::builtin_machines() {
        if seen.insert(file.to_string()) {
            out.push((name, PathBuf::from(format!("{}{}", BUILTIN, file))));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Turn a command-line machine argument into a reference: an existing file, or a
/// stock machine by file name ("pc8801fh", "pc8801fh.toml") or by machine name
/// ("PC-8801FH").
pub fn resolve_machine_arg(arg: &Path) -> PathBuf {
    if arg.is_file() || arg.to_string_lossy().starts_with(BUILTIN) {
        return arg.to_path_buf();
    }
    let s = arg.to_string_lossy().to_string();
    let file = if s.ends_with(".toml") { s.clone() } else { format!("{}.toml", s) };
    if let Some(d) = user_machines_dir() {
        if d.join(&file).is_file() && emu_modules::builtin_file(&file).is_none() {
            return d.join(&file);
        }
    }
    if emu_modules::builtin_file(&file).is_some() {
        return PathBuf::from(format!("{}{}", BUILTIN, file));
    }
    for (f, name) in emu_modules::builtin_machines() {
        if name.eq_ignore_ascii_case(&s) {
            return PathBuf::from(format!("{}{}", BUILTIN, f));
        }
    }
    arg.to_path_buf()
}

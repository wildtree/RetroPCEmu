//! Where the program's messages (stderr) go.
//!
//! On Windows emu is a GUI program (no console window of its own). Started from a
//! terminal it writes to that terminal; with its output redirected it writes there.
//! The log can also go to a file: `log_file` in settings.toml, and on Windows by
//! default `emu.log` in the settings folder when there is no terminal to write to.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The log file in use, if any (shown in the About dialog).
pub static LOG_FILE: OnceLock<PathBuf> = OnceLock::new();

#[cfg(windows)]
mod win {
    pub const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
    pub const STD_ERROR_HANDLE: u32 = -12i32 as u32;
    pub const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    pub const FILE_TYPE_CHAR: u32 = 2;
    pub const GENERIC_READ: u32 = 0x8000_0000;
    pub const GENERIC_WRITE: u32 = 0x4000_0000;
    pub const FILE_SHARE_READ: u32 = 1;
    pub const FILE_SHARE_WRITE: u32 = 2;
    pub const OPEN_EXISTING: u32 = 3;
    pub const INVALID: isize = -1;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn AttachConsole(pid: u32) -> i32;
        pub fn GetStdHandle(id: u32) -> isize;
        pub fn SetStdHandle(id: u32, h: isize) -> i32;
        pub fn GetFileType(h: isize) -> u32;
        pub fn CreateFileW(name: *const u16, access: u32, share: u32, sa: *const core::ffi::c_void, disp: u32, flags: u32, template: isize) -> isize;
    }
}

/// Windows: write to the terminal emu was started from, unless the output is
/// redirected (a pipe or a file is used as it is). Returns whether messages have
/// somewhere to go.
pub fn attach() -> bool {
    #[cfg(windows)]
    unsafe {
        use win::*;
        let redirected = |id: u32| {
            let h = GetStdHandle(id);
            h != 0 && h != INVALID && GetFileType(h) != FILE_TYPE_CHAR
        };
        let (out_r, err_r) = (redirected(STD_OUTPUT_HANDLE), redirected(STD_ERROR_HANDLE));
        if out_r && err_r {
            return true;
        }
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            return err_r;
        }
        let name: Vec<u16> = "CONOUT$\0".encode_utf16().collect();
        let con = CreateFileW(name.as_ptr(), GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, 0);
        if con == INVALID {
            return err_r;
        }
        if !out_r {
            SetStdHandle(STD_OUTPUT_HANDLE, con);
        }
        if !err_r {
            SetStdHandle(STD_ERROR_HANDLE, con);
        }
        true
    }
    #[cfg(not(windows))]
    {
        true
    }
}

/// Send stderr to `path` (overwritten), with a first line naming the version and time.
pub fn log_to_file(path: &Path) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let f = std::fs::File::create(path)?;
    #[cfg(windows)]
    unsafe {
        use std::os::windows::io::IntoRawHandle;
        win::SetStdHandle(win::STD_ERROR_HANDLE, f.into_raw_handle() as isize);
    }
    #[cfg(unix)]
    {
        use std::os::fd::IntoRawFd;
        unsafe extern "C" {
            fn dup2(old: i32, new: i32) -> i32;
        }
        let fd = f.into_raw_fd();
        unsafe {
            dup2(fd, 2);
        }
    }
    let _ = LOG_FILE.set(path.to_path_buf());
    eprintln!("emu {} started {}", env!("CARGO_PKG_VERSION"), utc_now());
    Ok(())
}

/// The current time as "YYYY-MM-DD hh:mm:ss UTC".
fn utc_now() -> String {
    let (y, m, d, h, mi, s) = utc_fields();
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC", y, m, d, h, mi, s)
}

/// The current time as "YYYYMMDD-hhmmss" (UTC), for file names.
pub fn utc_stamp() -> String {
    let (y, m, d, h, mi, s) = utc_fields();
    format!("{:04}{:02}{:02}-{:02}{:02}{:02}", y, m, d, h, mi, s)
}

/// Year, month, day, hour, minute, second (UTC) now.
fn utc_fields() -> (i64, i64, i64, i64, i64, i64) {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // civil date from days since 1970-01-01 (Howard Hinnant's algorithm)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    (y, m, d, rem / 3600, rem / 60 % 60, rem % 60)
}

/// Apply the settings: environment switches first, then the log file for the GUI.
/// `log_file`: a path (relative: inside the settings folder) or "" for none; unset
/// means `emu.log` in the settings folder when messages have nowhere else to go.
pub fn apply_settings(env: &std::collections::BTreeMap<String, String>, log_file: Option<&str>, has_console: bool) {
    for (k, v) in env {
        // SAFETY: still single-threaded (called first thing in main)
        unsafe { std::env::set_var(k, v) };
    }
    let path: Option<PathBuf> = match log_file {
        Some("") => None,
        Some(p) => {
            let p = PathBuf::from(p);
            if p.is_absolute() { Some(p) } else { crate::paths::config_dir().map(|d| d.join(p)) }
        }
        None if !has_console => crate::paths::config_dir().map(|d| d.join("emu.log")),
        None => None,
    };
    if let Some(p) = path {
        if let Err(e) = log_to_file(&p) {
            eprintln!("log file {}: {}", p.display(), e);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn utc_date_is_formatted() {
        let s = super::utc_now();
        assert_eq!(s.len(), "2026-11-29 08:43:00 UTC".len());
        assert!(s.starts_with("20"), "{}", s);
    }
}

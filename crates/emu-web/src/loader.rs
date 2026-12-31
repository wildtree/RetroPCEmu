//! Building a machine in the browser. Building is synchronous, ROM lookups are
//! not: the machine is built, every ROM it asked for and that is not known yet is
//! looked up (browser storage, then the server), and it is built again until no
//! new ROM is asked for.

use crate::glue;
use emu_modules::emu_core::{self, DataLayout, FileSystem, Machine};
use std::cell::RefCell;
use std::collections::HashMap;

/// Where a machine definition comes from.
#[derive(Clone, PartialEq)]
pub enum MachineRef {
    /// A stock definition by file name ("pc8801fh.toml").
    Builtin(String),
    /// A definition the user added (file name, contents).
    User(String, Vec<u8>),
    /// A definition on the site (path from site.toml, contents).
    Site(String, Vec<u8>),
}

impl MachineRef {
    pub fn key(&self) -> String {
        match self {
            MachineRef::Builtin(f) => format!("builtin:{}", f),
            MachineRef::User(f, _) => format!("user:{}", f),
            MachineRef::Site(p, _) => format!("site:{}", p),
        }
    }

    pub fn file(&self) -> &str {
        match self {
            MachineRef::Builtin(f) | MachineRef::User(f, _) => f,
            // the file name alone: the parts and keymaps it names are the stock ones
            MachineRef::Site(p, _) => p.rsplit('/').next().unwrap_or(p),
        }
    }

    /// `[machine] name` of the definition.
    pub fn name(&self) -> Option<String> {
        match self {
            MachineRef::Builtin(f) => emu_modules::machine_name(emu_modules::builtin_file(f)?),
            MachineRef::User(_, d) | MachineRef::Site(_, d) => emu_modules::machine_name(d),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum RomSrc {
    /// Added by the user, kept in the browser.
    Browser,
    /// From the server's data folder.
    Server,
    Missing,
}

#[derive(Clone)]
pub struct RomEntry {
    pub machine: String,
    pub file: String,
    pub src: RomSrc,
}

type RomMap = HashMap<(String, String), Option<(Vec<u8>, RomSrc)>>;

struct WebFs<'a> {
    main: Option<(&'a str, &'a [u8])>,
    roms: &'a RomMap,
    asked: RefCell<Vec<(String, String)>>,
}

impl FileSystem for WebFs<'_> {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        if let Some((name, data)) = self.main {
            if path == name {
                return Ok(data.to_vec());
            }
        }
        emu_modules::builtin_file(path).map(|d| d.to_vec()).ok_or_else(|| format!("{}: not found", path))
    }

    fn read_rom(&self, machine: &str, rom_dir: &str, file: &str) -> Result<Vec<u8>, String> {
        // the emulator's own replacement ROMs, built in beside the stock definitions
        // (or named by their path under machines/, "roms/...")
        let mut builtin = if rom_dir.is_empty() { file.to_string() } else { format!("{}/{}", rom_dir.trim_end_matches('/'), file) };
        if emu_modules::builtin_file(&builtin).is_none() && emu_modules::builtin_file(file).is_some() {
            builtin = file.to_string();
        }
        match self.roms.get(&(machine.to_string(), file.to_lowercase())) {
            Some(Some((d, _))) => Ok(d.clone()),
            _ if emu_modules::builtin_file(&builtin).is_some() => Ok(emu_modules::builtin_file(&builtin).unwrap().to_vec()),
            Some(None) => Err(format!("ROM '{}' not found", file)),
            None => {
                self.asked.borrow_mut().push((machine.to_string(), file.to_string()));
                Err(format!("ROM '{}' not found", file))
            }
        }
    }
}

/// Folder of a machine under the data root (as on the desktop: `<name>/ROM`).
pub fn machine_dir(machine: &str) -> String {
    DataLayout::new("").machine_dir(machine).to_string_lossy().to_string()
}

/// Browser storage key of a ROM image.
pub fn rom_key(machine: &str, file: &str) -> String {
    format!("rom/{}/{}", machine, file)
}

/// URL of a file under the machine's folder in the server's data folder
/// (`rel` with `/` between folders).
pub fn data_url(machine: &str, rel: &str) -> String {
    let parts: Vec<String> = rel.split('/').map(|p| String::from(js_sys::encode_uri_component(p))).collect();
    format!("{}{}/{}", glue::data_base(), String::from(js_sys::encode_uri_component(&machine_dir(machine))), parts.join("/"))
}

/// URL of a ROM image in the server's data folder.
pub fn rom_url(machine: &str, file: &str) -> String {
    format!(
        "{}{}/ROM/{}",
        glue::data_base(),
        String::from(js_sys::encode_uri_component(&machine_dir(machine))),
        String::from(js_sys::encode_uri_component(file))
    )
}

/// The site's media.toml for a machine (None: there is none).
pub async fn media_config(machine: &str) -> Option<Result<emu_modules::ServerMedia, String>> {
    let b = glue::fetch_bytes(&data_url(machine, "media.toml")).await?;
    Some(emu_modules::ServerMedia::parse(&b))
}

/// Does the site keep this machine to its own ROMs (`lock_roms`)? A media.toml that
/// cannot be read keeps it too.
pub async fn roms_locked(machine: &str) -> bool {
    match media_config(machine).await {
        None => false,
        Some(Ok(m)) => m.lock_roms,
        Some(Err(_)) => true,
    }
}

/// Does the site keep this machine's settings as its definition has them
/// (`lock_settings`)?
pub async fn settings_locked(machine: &str) -> bool {
    match media_config(machine).await {
        None => false,
        Some(Ok(m)) => m.lock_settings,
        Some(Err(_)) => true,
    }
}

async fn find_rom(machine: &str, file: &str, browser: bool) -> Option<(Vec<u8>, RomSrc)> {
    let prefix = rom_key(machine, "");
    let want = file.to_lowercase();
    for k in if browser { glue::db_keys(&prefix).await } else { vec![] } {
        if k[prefix.len()..].to_lowercase() == want {
            if let Some(d) = glue::db_get(&k).await {
                return Some((d, RomSrc::Browser));
            }
        }
    }
    let mut names = vec![file.to_string()];
    for n in [file.to_lowercase(), file.to_uppercase()] {
        if !names.contains(&n) {
            names.push(n);
        }
    }
    for n in names {
        if let Some(d) = glue::fetch_bytes(&rom_url(machine, &n)).await {
            return Some((d, RomSrc::Server));
        }
    }
    None
}

/// Build the machine, fetching the ROMs it asks for. Also returns every ROM it
/// asked for and where it came from.
pub async fn build(r: &MachineRef) -> (Result<Machine, String>, Vec<RomEntry>) {
    let mut roms: RomMap = HashMap::new();
    let mut order: Vec<(String, String)> = vec![];
    let registry = emu_modules::registry();
    // machines the site keeps to its own ROMs (media.toml lock_roms)
    let mut locked: HashMap<String, bool> = HashMap::new();
    loop {
        let (res, asked) = {
            let fs = WebFs {
                main: match r {
                    MachineRef::User(_, d) | MachineRef::Site(_, d) => Some((r.file(), d.as_slice())),
                    MachineRef::Builtin(_) => None,
                },
                roms: &roms,
                asked: RefCell::new(vec![]),
            };
            let res = emu_core::build(r.file(), &fs, &registry);
            (res, fs.asked.into_inner())
        };
        let mut new = false;
        for (m, f) in asked {
            let k = (m.clone(), f.to_lowercase());
            if roms.contains_key(&k) {
                continue;
            }
            if !locked.contains_key(&m) {
                locked.insert(m.clone(), roms_locked(&m).await);
            }
            let found = find_rom(&m, &f, !locked[&m]).await;
            roms.insert(k, found);
            order.push((m, f));
            new = true;
        }
        if !new {
            let entries = order
                .into_iter()
                .map(|(m, f)| {
                    let src = roms.get(&(m.clone(), f.to_lowercase())).and_then(|x| x.as_ref().map(|(_, s)| *s)).unwrap_or(RomSrc::Missing);
                    RomEntry { machine: m, file: f, src }
                })
                .collect();
            return (res, entries);
        }
    }
}

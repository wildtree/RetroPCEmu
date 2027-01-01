//! Every device module linked into one registry. Frontends call [`registry()`] and
//! then build any machine definition that only uses these types.

pub use emu_core;

mod pc98_romdisk;
pub use pc98_romdisk::{pc98_romdump_disk, pc98_romdump_files};

pub fn registry() -> emu_core::Registry {
    let mut r = emu_core::Registry::new();
    emu_z80::register(&mut r);
    emu_m6809::register(&mut r);
    emu_x86::register(&mut r);
    emu_chips::register(&mut r);
    emu_pc88::register(&mut r);
    emu_pc98::register(&mut r);
    emu_m68k::register(&mut r);
    emu_x68k::register(&mut r);
    r
}

include!(concat!(env!("OUT_DIR"), "/builtin_machines.rs"));

/// A stock machine file by its path relative to machines/ ("pc8801fh.toml",
/// "parts/pc80s31.toml").
pub fn builtin_file(path: &str) -> Option<&'static [u8]> {
    let norm = path.replace('\\', "/");
    let norm = norm.trim_start_matches("./");
    BUILTIN_FILES.iter().find(|(p, _)| *p == norm).map(|(_, d)| *d)
}

/// The on-screen keyboard for a machine whose definition names none: the keys
/// of a Japanese 106/109-key keyboard (machines/generic_keyboard.toml).
pub fn generic_keyboard() -> emu_core::config::KeyboardLayout {
    let text = std::str::from_utf8(builtin_file("generic_keyboard.toml").expect("built in")).expect("UTF-8");
    emu_core::config::KeyboardLayout::parse(text).expect("generic_keyboard.toml is valid")
}

/// Stock machine definitions: (file name, `[machine] name`).
pub fn builtin_machines() -> Vec<(&'static str, String)> {
    let mut v: Vec<_> = BUILTIN_FILES
        .iter()
        .filter(|(p, _)| !p.contains('/'))
        .filter_map(|(p, d)| Some((*p, machine_name(d)?)))
        .collect();
    v.sort_by(|a, b| a.1.cmp(&b.1));
    v
}

/// The machine a visitor's link asks for (`?m=SlimeDungeon98`) among those offered,
/// (file, name) each: by its name, or else by its file name with or without ".toml".
/// Upper and lower case are the same.
pub fn find_machine<'a>(machines: impl Iterator<Item = (&'a str, &'a str)>, asked: &str) -> Option<usize> {
    let asked = asked.to_lowercase();
    let mut by_file = None;
    for (i, (file, name)) in machines.enumerate() {
        if name.to_lowercase() == asked {
            return Some(i);
        }
        let file = file.to_lowercase();
        if by_file.is_none() && (file == asked || file.strip_suffix(".toml") == Some(asked.as_str())) {
            by_file = Some(i);
        }
    }
    by_file
}

/// FM-7-COMPAT's built-in ROMs under the file names the FM-7 uses (fm7.toml), so
/// they can serve as the FM-7's ROM files: (name, image).
pub fn fm7_compat_roms() -> Vec<(&'static str, &'static [u8])> {
    ["boot_bas.rom", "boot_dos.rom", "fbasic30.rom", "subsys_c.rom", "KANJI.ROM"]
        .into_iter()
        .map(|f| (f, builtin_file(&format!("roms/fm7/{}", f)).expect("built in")))
        .collect()
}

/// A Fake-BASIC system disk for FM-7-COMPAT (a .d77 image, 2D): booted with the
/// built-in F-BASIC compatible ROM it starts the disk BASIC
/// (machines/roms/fm7/fbboot.asm and fbdisk.asm). The disk is in the F-BASIC
/// format: the boot sector, the ID sector ("S"), the disk BASIC in the system
/// sectors of cylinder 0, the FAT and directory on cylinder 1, and the disk
/// utilities the F-BASIC grammar manual lists (3.3): DFMCD and MCOPY (machine
/// code, dfmcd.asm and mcopy.asm), SYSDSK, VOLCOPY, AUTOUTY and PFDEF (BASIC in
/// ascii, util/*.bas).
pub fn fm7_system_disk() -> Vec<u8> {
    use emu_chips::d88::{Disk, Sector, Track};
    let boot = builtin_file("roms/fm7/fbboot.rom").expect("fbboot.asm is built in");
    let sys = builtin_file("roms/fm7/fbdisk.rom").expect("fbdisk.asm is built in");
    let mut disk = Disk::blank(0x00);
    disk.name = "FAKE-BASIC".into();
    disk.tracks.truncate(80);
    for (t, track) in disk.tracks.iter_mut().enumerate() {
        *track = Track {
            sectors: (1..=16)
                .map(|r| Sector { c: (t / 2) as u8, h: (t % 2) as u8, r, n: 1, density: 0, deleted: false, status: 0, rate: 0, data: vec![0; 256] })
                .collect(),
        };
    }
    let mut put = |t: usize, r: usize, data: &[u8]| disk.tracks[t].sectors[r - 1].data[..data.len()].copy_from_slice(data);
    put(0, 1, boot);
    put(0, 3, b"S");
    // the system sectors: side 0 sectors 2, 4-16, then side 1
    let places = std::iter::once((0, 2)).chain((4..=16).map(|r| (0, r))).chain((1..=16).map(|r| (1, r)));
    for (chunk, (t, r)) in sys.chunks(256).zip(places) {
        put(t, r, chunk);
    }
    // the files: (name, type (0 BASIC, 2 machine code), ascii, the bytes)
    let savem = |code: &[u8], at: u16| -> Vec<u8> {
        // SAVEM's form: 00, length, address, the bytes; FFh, 00 00, the start
        let mut v = vec![0];
        v.extend_from_slice(&(code.len() as u16).to_be_bytes());
        v.extend_from_slice(&at.to_be_bytes());
        v.extend_from_slice(code);
        v.extend_from_slice(&[0xFF, 0, 0]);
        v.extend_from_slice(&at.to_be_bytes());
        v
    };
    let ascii = |text: &str| -> Vec<u8> {
        let mut v: Vec<u8> = text.lines().flat_map(|l| l.bytes().chain(*b"\r\n")).collect();
        v.push(0x1A);
        v
    };
    let files: [(&str, u8, bool, Vec<u8>); 6] = [
        ("DFMCD", 2, false, savem(builtin_file("roms/fm7/dfmcd.rom").expect("dfmcd.asm is built in"), 0x5000)),
        ("MCOPY", 2, false, savem(builtin_file("roms/fm7/mcopy.rom").expect("mcopy.asm is built in"), 0x2000)),
        ("SYSDSK", 0, true, ascii(include_str!("../../../machines/roms/fm7/util/sysdsk.bas"))),
        ("VOLCOPY", 0, true, ascii(include_str!("../../../machines/roms/fm7/util/volcopy.bas"))),
        ("AUTOUTY", 0, true, ascii(include_str!("../../../machines/roms/fm7/util/autouty.bas"))),
        ("PFDEF", 0, true, ascii(include_str!("../../../machines/roms/fm7/util/pfdef.bas"))),
    ];
    let mut fat = [0xFFu8; 256];
    fat[0] = 0;
    let mut dir = vec![0xFFu8; 29 * 256];
    let mut next = 0usize; // the next free cluster (c: track c / 2 + 4, sectors (c & 1) * 8 + 1..)
    for (i, (name, kind, asc, data)) in files.iter().enumerate() {
        let sectors: Vec<&[u8]> = data.chunks(256).collect();
        let first = next;
        for (k, chunk) in sectors.chunks(8).enumerate() {
            let c = next;
            for (j, sec) in chunk.iter().enumerate() {
                put(c / 2 + 4, (c & 1) * 8 + 1 + j, sec);
            }
            next += 1;
            let last = (k + 1) * 8 >= sectors.len();
            fat[5 + c] = if last { 0xC0 + (chunk.len() as u8 - 1) } else { next as u8 };
        }
        let e = &mut dir[i * 32..i * 32 + 32];
        e.fill(0);
        e[..8].copy_from_slice(format!("{:<8}", name).as_bytes());
        e[11] = *kind;
        e[12] = if *asc { 0xFF } else { 0 };
        e[14] = first as u8;
    }
    put(2, 1, &fat);
    put(2, 2, &[0xFF; 256]);
    put(2, 3, &[0xFF; 256]);
    for ((t, r), sec) in (4..=16).map(|r| (2, r)).chain((1..=16).map(|r| (3, r))).zip(dir.chunks(256)) {
        put(t, r, sec);
    }
    disk.to_d88()
}

/// The data of each sector of the first disk of a D88 image: (C, H, R), where its
/// data starts, its length.
fn d88_sectors(img: &[u8]) -> Result<Vec<((u8, u8, u8), usize, usize)>, String> {
    let rd16 = |a: usize| img.get(a..a + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize);
    let rd32 = |a: usize| img.get(a..a + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let size = rd32(0x1C).filter(|&n| n >= 0x2A0 && n <= img.len()).ok_or("not a D88 image")?;
    let mut out = vec![];
    // the tracks' offsets: from 20h up to the first track's data
    let mut first = size;
    let mut t = 0x20;
    while t < first && t < 0x2B0 {
        let off = rd32(t).ok_or("not a D88 image")?;
        t += 4;
        if off == 0 || off >= size {
            continue;
        }
        first = first.min(off);
        let mut p = off;
        let count = rd16(p + 4).ok_or("a track past the end")?;
        for _ in 0..count {
            let len = rd16(p + 14).ok_or("a sector past the end")?;
            if p + 16 + len > size {
                return Err("a sector past the end".into());
            }
            out.push(((img[p], img[p + 1], img[p + 2]), p + 16, len));
            p += 16 + len;
        }
    }
    Ok(out)
}

/// The Fake-BASIC system (the boot sector and the disk BASIC's sectors: track 0
/// but its ID sector, side 0 sector 3) written into an F-BASIC disk image, the
/// rest (the ID sector, the files) as it was. Every byte but those sectors' data
/// stays. Returns how many sectors were written.
pub fn fm7_put_system(img: &mut [u8]) -> Result<usize, String> {
    let sys = fm7_system_disk();
    let mut n = 0;
    let dst = d88_sectors(img)?;
    for (chr, at, len) in d88_sectors(&sys)?.into_iter().filter(|(chr, ..)| chr.0 == 0 && *chr != (0, 0, 3)) {
        let Some(&(_, to, tlen)) = dst.iter().find(|d| d.0 == chr) else {
            return Err(format!("no sector C{} H{} R{} on the disk", chr.0, chr.1, chr.2));
        };
        if tlen != len {
            return Err(format!("sector C{} H{} R{} holds {} bytes, not {}", chr.0, chr.1, chr.2, tlen, len));
        }
        img[to..to + len].copy_from_slice(&sys[at..at + len]);
        n += 1;
    }
    Ok(n)
}

/// `[machine] name` of a definition file, if it is one.
pub fn machine_name(toml_text: &[u8]) -> Option<String> {
    let t: toml::Table = toml::from_str(std::str::from_utf8(toml_text).ok()?).ok()?;
    Some(t.get("machine")?.get("name")?.as_str()?.to_string())
}

/// What a site serving the browser version offers: `site.toml` next to the page's
/// index.html. Without the file every stock machine is offered and visitors may
/// open their own definitions.
///
/// ```toml
/// # machines offered, in menu order: stock ones (file names in machines/ or
/// # `[machine] name`s), definitions on the site (paths ending in .toml, relative
/// # to index.html) and "*" for every stock machine not named; the first is the
/// # default
/// machines = ["machines/shiba88.toml", "*", "MSX2"]
/// # false: no "open definition" item, and definitions dropped on the page or
/// # stored in the browser earlier are not used
/// open_definitions = false
/// # false: no debug window, and Ctrl+F9 does not open one
/// debugger = false
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct SiteConfig {
    /// the machines offered, in order (None: all the stock ones): file names of
    /// stock definitions, or paths of definitions on the site (see `site_paths`)
    pub machines: Option<Vec<String>>,
    pub open_definitions: bool,
    /// the debug window can be opened
    pub debugger: bool,
}

impl Default for SiteConfig {
    fn default() -> Self {
        SiteConfig { machines: None, open_definitions: true, debugger: true }
    }
}

impl SiteConfig {
    /// Parse `site.toml`. Returns the configuration and notes on entries that were
    /// skipped (unknown machines); a file that cannot be used at all is an error.
    pub fn parse(text: &[u8]) -> Result<(SiteConfig, Vec<String>), String> {
        let text = std::str::from_utf8(text).map_err(|_| "site.toml is not UTF-8".to_string())?;
        let t: toml::Table = toml::from_str(text).map_err(|e| format!("site.toml: {}", e))?;
        let mut cfg = SiteConfig::default();
        let mut notes = vec![];
        for (k, v) in &t {
            match k.as_str() {
                "machines" => {
                    let list = v.as_array().ok_or("site.toml: machines must be a list of names")?;
                    let stock = builtin_machines();
                    // entries, with None where "*" (every stock machine not named) goes
                    let mut entries: Vec<Option<String>> = vec![];
                    for x in list {
                        let want = x.as_str().ok_or("site.toml: machines must be a list of names")?;
                        if want == "*" {
                            entries.push(None);
                            continue;
                        }
                        let hit = stock.iter().find(|(f, n)| f.eq_ignore_ascii_case(want) || n.eq_ignore_ascii_case(want) || f.trim_end_matches(".toml").eq_ignore_ascii_case(want));
                        match hit {
                            Some((f, _)) => entries.push(Some(f.to_string())),
                            // a definition kept on the site
                            None if want.to_lowercase().ends_with(".toml") => entries.push(Some(want.trim_start_matches("./").trim_start_matches('/').to_string())),
                            None => notes.push(format!("site.toml: no machine '{}'", want)),
                        }
                    }
                    let named: Vec<String> = entries.iter().flatten().cloned().collect();
                    let mut files: Vec<String> = vec![];
                    for e in entries {
                        let add: Vec<String> = match e {
                            Some(f) => vec![f],
                            None => stock.iter().map(|(f, _)| f.to_string()).filter(|f| !named.contains(f)).collect(),
                        };
                        for f in add {
                            if !files.contains(&f) {
                                files.push(f);
                            }
                        }
                    }
                    if files.is_empty() {
                        return Err("site.toml: none of the listed machines exists".into());
                    }
                    cfg.machines = Some(files);
                }
                "open_definitions" => cfg.open_definitions = v.as_bool().ok_or("site.toml: open_definitions must be true or false")?,
                "debugger" => cfg.debugger = v.as_bool().ok_or("site.toml: debugger must be true or false")?,
                _ => notes.push(format!("site.toml: unknown setting '{}'", k)),
            }
        }
        Ok((cfg, notes))
    }

    /// The stock machines offered: (file name, `[machine] name`), in menu order.
    pub fn machines(&self) -> Vec<(&'static str, String)> {
        let all = builtin_machines();
        match &self.machines {
            None => all,
            Some(list) => list.iter().filter_map(|f| all.iter().find(|(g, _)| g == f).cloned()).collect(),
        }
    }

    /// Is this entry of `machines` a stock definition (else a path on the site)?
    pub fn is_stock(entry: &str) -> bool {
        builtin_machines().iter().any(|(f, _)| *f == entry)
    }

    /// The definitions to fetch from the site, in order.
    pub fn site_paths(&self) -> Vec<String> {
        self.machines.iter().flatten().filter(|e| !Self::is_stock(e)).cloned().collect()
    }

    /// Is this stock definition offered?
    pub fn allows(&self, file: &str) -> bool {
        self.machines.as_ref().is_none_or(|l| l.iter().any(|f| f == file))
    }
}

#[cfg(test)]
mod site_tests {
    use super::*;

    #[test]
    fn a_link_names_a_machine() {
        let m = [("msx2.toml", "MSX2"), ("slime98.toml", "SlimeDungeon98"), ("x.toml", "MSX2+"), ("y.toml", "slime98")];
        let find = |a: &str| find_machine(m.iter().copied(), a);
        assert_eq!(find("SlimeDungeon98"), Some(1));
        assert_eq!(find("slimedungeon98"), Some(1));
        assert_eq!(find("MSX2+"), Some(2));
        assert_eq!((find("x"), find("X.TOML")), (Some(2), Some(2)));
        // a name goes before a file name
        assert_eq!(find("slime98"), Some(3));
        assert_eq!((find("PC-8801FH"), find("")), (None, None));
    }

    #[test]
    fn site_config_limits_and_orders_machines() {
        let (c, notes) = SiteConfig::parse(b"machines = [\"msx2.toml\", \"PC-8801FH\", \"pc6001\", \"nope\", \"./machines/shiba88.toml\"]\nopen_definitions = false\n").unwrap();
        assert_eq!(c.site_paths(), vec!["machines/shiba88.toml".to_string()]);
        assert_eq!(c.machines.as_deref(), Some(&["msx2.toml".to_string(), "pc8801fh.toml".into(), "pc6001.toml".into(), "machines/shiba88.toml".into()][..]));
        assert!(!c.open_definitions);
        assert_eq!(notes.len(), 1, "{:?}", notes);
        let m = c.machines();
        assert_eq!(m.len(), 3);
        assert_eq!(m[0].0, "msx2.toml");
        assert!(c.allows("pc6001.toml") && !c.allows("mz700.toml"));
        // without the file (or keys): everything
        let (d, _) = SiteConfig::parse(b"").unwrap();
        assert_eq!(d, SiteConfig::default());
        assert!(d.allows("mz700.toml") && d.machines().len() == builtin_machines().len());
        // unusable files are errors
        assert!(SiteConfig::parse(b"machines = [\"nope\"]").is_err());
        // "*": every stock machine not named elsewhere, at that place
        let (c, _) = SiteConfig::parse(b"machines = [\"machines/a.toml\", \"*\", \"msx2.toml\", \"machines/b.toml\"]\n").unwrap();
        let m = c.machines.unwrap();
        let n = builtin_machines().len();
        assert_eq!(m.len(), n + 2);
        assert_eq!(m[0], "machines/a.toml");
        assert_eq!(&m[n..], &["msx2.toml".to_string(), "machines/b.toml".into()]);
        assert!(!m[1..n].contains(&"msx2.toml".to_string()));
        assert!(SiteConfig::parse(b"machines = \"msx2.toml\"").is_err());
        assert!(SiteConfig::parse(b"machines = [").is_err());
        // the debug window is offered unless the site says not to
        assert!(SiteConfig::default().debugger);
        assert!(!SiteConfig::parse(b"debugger = false\n").unwrap().0.debugger);
        assert!(SiteConfig::parse(b"debugger = true\n").unwrap().0.debugger);
        assert!(SiteConfig::parse(b"debugger = 1").is_err());
    }
}

/// Media images a site offers for one machine in the browser version: files in
/// `data/<machine>/DISK`, `TAPE` and `SLOT`, and `data/<machine>/media.toml`:
///
/// ```toml
/// # the files offered (without these lists the page reads files.txt, which
/// # packaging/web/build.sh writes, or the folders' listing when the server makes one)
/// disk = ["SHIBA88.D88"]
/// tape = []
/// slot = []
/// # put in at start (slot = folder/file); a file of the same name the visitor
/// # keeps in the browser is used instead
/// [insert]
/// fdd0 = "DISK/SHIBA88.D88"
/// ```
///
/// `lock_media = true`: only these images (and blank ones, and what the machine
/// writes to them) can be used: no opening or dropping files.
/// `lock_roms = true`: only the site's ROMs (data/<machine>/ROM) and the built-in
/// ones: none added in the browser.
/// `lock_download = true`: images in the drives cannot be downloaded.
/// `lock_settings = true`: the machine's own settings (switches, battery-backed memory,
/// serial ports) are not in the menu, and stay as the definition has them.
///
/// What the machine writes to one of these images is kept in the browser and used
/// from then on. When the site's file changes later, `on_update` says what happens:
/// "ask" (the default: the visitor chooses), "server" (the new file; the copy in the
/// browser is dropped) or "local" (the copy stays). A table sets it per file, with
/// "*" for the rest: `[on_update]` `"*" = "server"`, `"SAVE.D88" = "local"`.
/// A plain `on_update` and the table may both be given. The plain settings are
/// also taken when written below `[insert]` or `[on_update]` (inside the table, to TOML).
/// What to do when the site's image changed after the browser made its copy.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum OnUpdate {
    #[default]
    Ask,
    Server,
    Local,
}

impl OnUpdate {
    fn parse(v: &toml::Value) -> Result<OnUpdate, String> {
        match v.as_str() {
            Some("ask") => Ok(OnUpdate::Ask),
            Some("server") => Ok(OnUpdate::Server),
            Some("local") => Ok(OnUpdate::Local),
            _ => Err("media.toml: on_update is \"ask\", \"server\" or \"local\"".into()),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ServerMedia {
    /// (folder: "DISK" / "TAPE" / "SLOT" / "HDD", file name)
    pub files: Vec<(String, String)>,
    /// (slot, "FOLDER/file")
    pub insert: Vec<(String, String)>,
    /// the lists were given (no need to look for others)
    pub listed: bool,
    pub lock_media: bool,
    pub lock_roms: bool,
    pub lock_download: bool,
    pub lock_settings: bool,
    pub on_update: OnUpdate,
    /// per file (lower-case names)
    pub on_update_files: Vec<(String, OnUpdate)>,
}

/// The folders of `ServerMedia`.
pub const MEDIA_FOLDERS: [&str; 4] = ["DISK", "TAPE", "SLOT", "HDD"];

/// `[on_update]` as read (beside a plain `on_update`).
const ON_UPDATE_TABLE: &str = "__on_update_table";
/// media.toml's plain settings.
const TOP_LEVEL: [&str; 9] = ["disk", "tape", "slot", "hdd", "lock_media", "lock_roms", "lock_download", "lock_settings", "on_update"];

impl ServerMedia {
    /// `media.toml`.
    pub fn parse(text: &[u8]) -> Result<ServerMedia, String> {
        let text = std::str::from_utf8(text).map_err(|_| "media.toml is not UTF-8".to_string())?;
        // `on_update = "..."` and an `[on_update]` table may both be there (a TOML
        // duplicate): the table is read under another name
        let text: String = text
            .lines()
            .map(|l| {
                let t = l.trim();
                let head = t.split('#').next().unwrap_or("").trim();
                if head.strip_prefix('[').and_then(|r| r.strip_suffix(']')).map(|r| r.trim()) == Some("on_update") {
                    format!("[{}]", ON_UPDATE_TABLE)
                } else {
                    l.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let mut t: toml::Table = toml::from_str(&text).map_err(|e| format!("media.toml: {}", e))?;
        // Settings written below `[insert]` / `[on_update]` land in that table in
        // TOML; they are never slot or file names, so they are taken as top-level.
        for table in ["insert", ON_UPDATE_TABLE] {
            if let Some(toml::Value::Table(tb)) = t.get_mut(table) {
                let moved: Vec<String> = tb.keys().filter(|k| TOP_LEVEL.contains(&k.as_str())).cloned().collect();
                let moved: Vec<(String, toml::Value)> = moved.into_iter().filter_map(|k| tb.remove(&k).map(|v| (k, v))).collect();
                for (k, v) in moved {
                    if t.contains_key(&k) {
                        return Err(format!("media.toml: '{}' is set twice", k));
                    }
                    t.insert(k, v);
                }
            }
        }
        let mut m = ServerMedia::default();
        let mut keys: Vec<&String> = t.keys().collect();
        // the table (per file, and "*") after a plain `on_update`
        keys.sort_by_key(|k| k.as_str() == ON_UPDATE_TABLE);
        for k in keys {
            let v = &t[k];
            match k.as_str() {
                "disk" | "tape" | "slot" | "hdd" => {
                    let a = v.as_array().ok_or_else(|| format!("media.toml: {} must be a list of file names", k))?;
                    for x in a {
                        let n = x.as_str().ok_or_else(|| format!("media.toml: {} must be a list of file names", k))?;
                        m.files.push((k.to_uppercase(), n.trim_start_matches(&format!("{}/", k.to_uppercase())).to_string()));
                    }
                    m.listed = true;
                }
                "insert" => {
                    let tb = v.as_table().ok_or("media.toml: [insert] must be a table of slot = \"FOLDER/file\"")?;
                    for (slot, p) in tb {
                        let p = p.as_str().ok_or("media.toml: [insert] values are \"FOLDER/file\"")?;
                        m.insert.push((slot.clone(), p.to_string()));
                    }
                }
                "lock_media" => m.lock_media = v.as_bool().ok_or("media.toml: lock_media must be true or false")?,
                "lock_roms" => m.lock_roms = v.as_bool().ok_or("media.toml: lock_roms must be true or false")?,
                "lock_download" => m.lock_download = v.as_bool().ok_or("media.toml: lock_download must be true or false")?,
                "lock_settings" => m.lock_settings = v.as_bool().ok_or("media.toml: lock_settings must be true or false")?,
                "on_update" | ON_UPDATE_TABLE => match v.as_table() {
                    Some(tb) => {
                        for (f, p) in tb {
                            let p = OnUpdate::parse(p)?;
                            if f == "*" {
                                m.on_update = p;
                            } else {
                                m.on_update_files.push((f.to_lowercase(), p));
                            }
                        }
                    }
                    None => m.on_update = OnUpdate::parse(v)?,
                },
                _ => return Err(format!("media.toml: unknown setting '{}'", k)),
            }
        }
        Ok(m)
    }

    /// `files.txt`: one "FOLDER/file" per line.
    pub fn add_list(&mut self, text: &str) {
        for line in text.lines() {
            let line = line.trim();
            if let Some((dir, name)) = line.split_once('/') {
                let dir = dir.to_uppercase();
                if MEDIA_FOLDERS.contains(&dir.as_str()) && !name.is_empty() && !name.contains('/') {
                    self.files.push((dir, name.to_string()));
                }
            }
        }
    }

    /// File names linked from a server's folder listing (HTML), without folders,
    /// parent links or queries.
    pub fn listing_names(html: &str) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        let mut rest = html;
        while let Some(i) = rest.find("href=") {
            rest = &rest[i + 5..];
            let q = rest.chars().next().unwrap_or(' ');
            let (end_ch, start) = if q == '"' || q == '\'' { (q, 1) } else { (' ', 0) };
            let body = &rest[start..];
            let end = body.find([end_ch, '>']).unwrap_or(body.len());
            let href = &body[..end];
            let href = href.rsplit('/').next().unwrap_or("");
            if href.is_empty() || href.starts_with('?') || href.starts_with('.') || href.contains('?') || href.contains('#') {
                continue;
            }
            let name = percent_decode(href);
            if name.contains('.') && !out.contains(&name) {
                out.push(name);
            }
        }
        out
    }

    /// `on_update` for a file.
    pub fn update_policy(&self, name: &str) -> OnUpdate {
        let n = name.to_lowercase();
        self.on_update_files.iter().find(|(f, _)| *f == n).map(|(_, p)| *p).unwrap_or(self.on_update)
    }

    /// The files in a folder.
    pub fn in_folder<'a>(&'a self, folder: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.files.iter().filter(move |(d, _)| d == folder).map(|(_, n)| n.as_str())
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod media_tests {
    use super::*;

    #[test]
    fn server_media_lists_and_inserts() {
        let m = ServerMedia::parse(b"disk = [\"SHIBA88.D88\", \"DISK/b.d88\"]\n[insert]\nfdd0 = \"DISK/SHIBA88.D88\"\n").unwrap();
        assert_eq!(m.files, vec![("DISK".to_string(), "SHIBA88.D88".to_string()), ("DISK".into(), "b.d88".into())]);
        assert_eq!(m.insert, vec![("fdd0".to_string(), "DISK/SHIBA88.D88".to_string())]);
        assert!(m.listed);
        assert!(ServerMedia::parse(b"disc = []").is_err());
        let l = ServerMedia::parse(b"lock_media = true\nlock_roms = true\nlock_download = true\n").unwrap();
        assert!(l.lock_media && l.lock_roms && l.lock_download && !l.listed);
        assert!(!l.lock_settings && ServerMedia::parse(b"[insert]\nfdd0 = \"DISK/A.D88\"\nlock_settings = true\n").unwrap().lock_settings);
        assert!(ServerMedia::parse(b"lock_roms = 1").is_err() && ServerMedia::parse(b"lock_settings = 1").is_err());
        let u = ServerMedia::parse(b"on_update = \"server\"").unwrap();
        assert_eq!(u.update_policy("X.D88"), OnUpdate::Server);
        let u = ServerMedia::parse(b"[on_update]\n\"*\" = \"server\"\n\"SAVE.D88\" = \"local\"\n").unwrap();
        assert_eq!((u.update_policy("save.d88"), u.update_policy("game.d88")), (OnUpdate::Local, OnUpdate::Server));
        assert_eq!(ServerMedia::default().update_policy("a"), OnUpdate::Ask);
        assert!(ServerMedia::parse(b"on_update = \"never\"").is_err());
        // settings written below a table still count; a plain on_update beside the table
        let u = ServerMedia::parse(b"disk = [\"A.D88\"]\n[insert]\nfdd0 = \"DISK/A.D88\"\non_update = \"local\"\nlock_media = true\n").unwrap();
        assert_eq!(u.insert, vec![("fdd0".to_string(), "DISK/A.D88".to_string())]);
        assert!(u.lock_media && u.update_policy("A.D88") == OnUpdate::Local);
        let u = ServerMedia::parse(b"on_update = \"local\"\n[on_update]  # per file\n\"SAVE.D88\" = \"server\"\nlock_roms = true\n").unwrap();
        assert_eq!((u.update_policy("save.d88"), u.update_policy("game.d88")), (OnUpdate::Server, OnUpdate::Local));
        assert!(u.lock_roms);
        let u = ServerMedia::parse(b"[on_update]\n\"*\" = \"server\"\n[insert]\nfdd0 = \"DISK/A.D88\"\non_update = \"local\"\n").unwrap();
        assert_eq!(u.update_policy("x"), OnUpdate::Server);
        assert!(ServerMedia::parse(b"lock_media = true\n[insert]\nlock_media = true\n").is_err());
        let mut m = ServerMedia::default();
        m.add_list("DISK/a.d88\nTAPE/x.tap\nROM/no.rom\n\n");
        assert_eq!(m.in_folder("TAPE").collect::<Vec<_>>(), vec!["x.tap"]);
        assert_eq!(m.files.len(), 2);
        // a directory listing (python http.server / nginx style)
        let html = "<a href=\"../\">../</a><a href=\"SHIBA%2088.D88\">x</a><a href='game.tap'>g</a><a href=\"?C=N\">n</a><a href=\"sub/\">s</a>";
        assert_eq!(ServerMedia::listing_names(html), vec!["SHIBA 88.D88".to_string(), "game.tap".into()]);
    }
}

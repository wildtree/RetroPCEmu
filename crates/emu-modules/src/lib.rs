//! Every device module linked into one registry. Frontends call [`registry()`] and
//! then build any machine definition that only uses these types.

pub use emu_core;

pub fn registry() -> emu_core::Registry {
    let mut r = emu_core::Registry::new();
    emu_z80::register(&mut r);
    emu_chips::register(&mut r);
    emu_pc88::register(&mut r);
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
/// # stock machines offered, in menu order (file names in machines/ or
/// # `[machine] name`s); the first is the default
/// machines = ["pc8801fh.toml", "MSX2"]
/// # false: no "open definition" item, and definitions dropped on the page or
/// # stored in the browser earlier are not used
/// open_definitions = false
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct SiteConfig {
    /// file names of the stock definitions offered, in order (None: all of them)
    pub machines: Option<Vec<String>>,
    pub open_definitions: bool,
}

impl Default for SiteConfig {
    fn default() -> Self {
        SiteConfig { machines: None, open_definitions: true }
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
                    let mut files: Vec<String> = vec![];
                    for x in list {
                        let want = x.as_str().ok_or("site.toml: machines must be a list of names")?;
                        let hit = stock.iter().find(|(f, n)| f.eq_ignore_ascii_case(want) || n.eq_ignore_ascii_case(want) || f.trim_end_matches(".toml").eq_ignore_ascii_case(want));
                        match hit {
                            Some((f, _)) if !files.iter().any(|g| g == f) => files.push(f.to_string()),
                            Some(_) => {}
                            None => notes.push(format!("site.toml: no machine '{}'", want)),
                        }
                    }
                    if files.is_empty() {
                        return Err("site.toml: none of the listed machines exists".into());
                    }
                    cfg.machines = Some(files);
                }
                "open_definitions" => cfg.open_definitions = v.as_bool().ok_or("site.toml: open_definitions must be true or false")?,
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

    /// Is this stock definition offered?
    pub fn allows(&self, file: &str) -> bool {
        self.machines.as_ref().is_none_or(|l| l.iter().any(|f| f == file))
    }
}

#[cfg(test)]
mod site_tests {
    use super::*;

    #[test]
    fn site_config_limits_and_orders_machines() {
        let (c, notes) = SiteConfig::parse(b"machines = [\"msx2.toml\", \"PC-8801FH\", \"pc6001\", \"nope\"]\nopen_definitions = false\n").unwrap();
        assert_eq!(c.machines.as_deref(), Some(&["msx2.toml".to_string(), "pc8801fh.toml".into(), "pc6001.toml".into()][..]));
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
        assert!(SiteConfig::parse(b"machines = \"msx2.toml\"").is_err());
        assert!(SiteConfig::parse(b"machines = [").is_err());
    }
}

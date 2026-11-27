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

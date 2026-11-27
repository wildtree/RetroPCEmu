//! Embeds every file under machines/ (definitions, keymaps, parts) into the library,
//! so a frontend binary carries the stock machines with it and needs nothing from
//! the source tree at run time.

use std::path::{Path, PathBuf};

fn walk(dir: &Path, rel: &str, out: &mut Vec<(String, PathBuf)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        let r = if rel.is_empty() { name.clone() } else { format!("{}/{}", rel, name) };
        if p.is_dir() {
            walk(&p, &r, out);
        } else if p.extension().is_some_and(|x| x == "toml") {
            out.push((r, p));
        }
    }
}

fn main() {
    let root = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../machines");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut files = vec![];
    walk(&root, "", &mut files);
    let mut src = String::from("/// Stock machine files: (path relative to machines/, contents).\npub static BUILTIN_FILES: &[(&str, &[u8])] = &[\n");
    for (rel, p) in &files {
        let abs = p.canonicalize().unwrap();
        let abs = abs.to_string_lossy();
        let abs = abs.strip_prefix(r"\\?\").unwrap_or(&abs);
        src.push_str(&format!("    ({:?}, include_bytes!({:?})),\n", rel, abs));
    }
    src.push_str("];\n");
    let out = Path::new(&std::env::var("OUT_DIR").unwrap()).join("builtin_machines.rs");
    std::fs::write(out, src).unwrap();
}

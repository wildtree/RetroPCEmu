//! Embeds every file under machines/ (definitions, keymaps, parts) into the library,
//! so a frontend binary carries the stock machines with it and needs nothing from
//! the source tree at run time. Z80 and MC6809 sources there (`*.asm`, the emulator's
//! own replacement ROMs, with the `*.inc` files they include) are assembled and
//! embedded as `*.rom` beside them; ROM images
//! kept there (`*.rom` / `*.ROM`, `*.X1`: the font ROMs built from free fonts) are embedded as they are.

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
        } else if p.extension().is_some_and(|x| x == "toml" || x == "asm" || x.eq_ignore_ascii_case("rom") || x.eq_ignore_ascii_case("x1")) {
            out.push((r, p));
        }
    }
}

fn main() {
    let root = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../machines");
    println!("cargo:rerun-if-changed={}", root.display());
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let mut files = vec![];
    walk(&root, "", &mut files);
    let mut src = String::from("/// Stock machine files: (path relative to machines/, contents).\npub static BUILTIN_FILES: &[(&str, &[u8])] = &[\n");
    for (rel, p) in &files {
        println!("cargo:rerun-if-changed={}", p.display());
        let (rel, p) = match rel.strip_suffix(".asm") {
            Some(stem) => {
                let text = std::fs::read_to_string(p).unwrap();
                // `include "x.inc"` reads x.inc beside the source
                let dir = p.parent().unwrap().to_path_buf();
                let include = |name: &str| std::fs::read_to_string(dir.join(name)).map_err(|e| format!("{}: {}", name, e));
                let rom = emu_asm::assemble_with(&text, &include).unwrap_or_else(|e| panic!("{}: {}", p.display(), e));
                let dst = out_dir.join(format!("{}.rom", stem.replace('/', "_")));
                std::fs::write(&dst, &rom.bytes).unwrap();
                (format!("{}.rom", stem), dst)
            }
            None => (rel.clone(), p.clone()),
        };
        let abs = p.canonicalize().unwrap();
        let abs = abs.to_string_lossy();
        let abs = abs.strip_prefix(r"\\?\").unwrap_or(&abs);
        src.push_str(&format!("    ({:?}, include_bytes!({:?})),\n", rel, abs));
    }
    src.push_str("];\n");
    std::fs::write(out_dir.join("builtin_machines.rs"), src).unwrap();
}

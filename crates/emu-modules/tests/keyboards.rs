//! The on-screen keyboards of the stock machines (`[machine] keyboard`): every key
//! sends a host key the machine's keymap knows, so no key of the layout is dead.

use emu_modules::{builtin_file, builtin_machines};

fn table(path: &str) -> toml::Table {
    let text = std::str::from_utf8(builtin_file(path).unwrap_or_else(|| panic!("{} is built in", path))).unwrap();
    toml::from_str(text).unwrap_or_else(|e| panic!("{}: {}", path, e))
}

/// The definition with its `include`s taken in, as the loader does: arrays are
/// joined, tables merged, and the including file's own values win.
fn definition(path: &str) -> toml::Table {
    let mut own = table(path);
    let mut out = toml::Table::new();
    if let Some(inc) = own.remove("include") {
        for f in inc.as_array().unwrap() {
            merge(&mut out, definition(f.as_str().unwrap()));
        }
    }
    merge(&mut out, own);
    out
}

fn merge(into: &mut toml::Table, from: toml::Table) {
    for (k, v) in from {
        match (into.get_mut(&k), v) {
            (Some(toml::Value::Table(a)), toml::Value::Table(b)) => merge(a, b),
            (Some(toml::Value::Array(a)), toml::Value::Array(b)) => a.extend(b),
            (_, v) => {
                into.insert(k, v);
            }
        }
    }
}

/// The key that makes the letters capitals (`capitals`), for scripts that type: CAPS on
/// the PC-8801, where it is a plain switch, SHIFT on the PC-8001 and the MSX. The MZ-700
/// has none: its bare letter keys are the capitals.
#[test]
fn capitals_are_typed_with_the_right_key() {
    for (file, _) in builtin_machines() {
        let key = definition(file)["device"].as_array().unwrap().iter().filter_map(|d| d.get("keymap")?.as_str()).find_map(|k| table(k).get("capitals")?.as_str().map(str::to_string));
        let want = match file {
            f if f.starts_with("pc8801") => Some("CapsLock"),
            f if f.starts_with("pc8001") || f.starts_with("msx") => Some("ShiftLeft"),
            _ => None,
        };
        assert_eq!(key.as_deref(), want, "{}", file);
    }
}

#[test]
fn every_key_is_in_the_keymap() {
    let mut checked = 0;
    for (file, name) in builtin_machines() {
        let def = definition(file);
        let Some(kbd) = def["machine"].get("keyboard").and_then(|v| v.as_str()) else {
            panic!("{} ({}) has no on-screen keyboard", file, name)
        };
        let layout = emu_modules::emu_core::config::KeyboardLayout::parse(std::str::from_utf8(builtin_file(kbd).unwrap()).unwrap())
            .unwrap_or_else(|e| panic!("{}: {}", kbd, e));
        let keymaps: Vec<String> = def["device"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|d| d.get("keymap").and_then(|v| v.as_str()).map(|s| s.to_string()))
            .collect();
        assert_eq!(keymaps.len(), 1, "{}: one keymap", file);
        let keys = table(&keymaps[0])["keys"].as_table().unwrap().clone();
        for p in layout.page.iter().chain(layout.wide.iter().flat_map(|w| &w.page)) {
            for k in p.rows.iter().flatten() {
                let k = k.full();
                if k.goto.is_empty() {
                    assert!(keys.contains_key(&k.key), "{}: page '{}' key '{}' sends {}, which {} does not map", kbd, p.name, k.label, k.key, keymaps[0]);
                }
            }
        }
        checked += 1;
    }
    assert!(checked >= 6);
}

/// The X68000's on-screen keyboard has all 113 keys, on the whole keyboard once
/// each and on the narrow window's two pages together.
#[test]
fn the_x68000_keyboard_is_complete() {
    let layout = emu_modules::emu_core::config::KeyboardLayout::parse(std::str::from_utf8(builtin_file("x68000_keyboard.toml").unwrap()).unwrap()).unwrap();
    let keys = table("x68000_keymap.toml")["keys"].as_table().unwrap().clone();
    let codes = |l: &emu_modules::emu_core::config::KeyboardLayout| -> Vec<i64> {
        let all = l.page.iter().flat_map(|p| p.rows.iter().flatten()).map(|k| k.full()).filter(|k| k.goto.is_empty());
        let mut v: Vec<i64> = all.map(|k| keys[&k.key].as_integer().unwrap()).collect();
        v.sort();
        v
    };
    // 01h-6Ch, SHIFT (two of them), CTRL, OPT.1 and OPT.2
    let mut real: Vec<i64> = (0x01..=0x6C).chain([0x70, 0x70, 0x71, 0x72, 0x73]).collect();
    assert_eq!(real.len(), 113);
    assert_eq!(codes(layout.wide.as_ref().unwrap()), real);
    let mut pages = codes(&layout);
    pages.dedup();
    real.dedup();
    assert_eq!(pages, real);
}

/// The narrow window's pages have every key of the whole keyboard, and nothing the
/// real one lacks but the keys that spare a SHIFT.
#[test]
fn the_pages_have_the_keys_of_the_whole_keyboard() {
    let files = emu_modules::BUILTIN_FILES.iter().map(|(p, _)| *p).filter(|p| p.ends_with("_keyboard.toml") && *p != "generic_keyboard.toml");
    let mut n = 0;
    for f in files {
        let layout = emu_modules::emu_core::config::KeyboardLayout::parse(std::str::from_utf8(builtin_file(f).unwrap()).unwrap()).unwrap();
        let codes = |l: &emu_modules::emu_core::config::KeyboardLayout| -> std::collections::BTreeSet<String> {
            l.page.iter().flat_map(|p| p.rows.iter().flatten()).map(|k| k.full().key).collect()
        };
        let mut whole = codes(layout.wide.as_ref().unwrap_or_else(|| panic!("{}: no whole keyboard", f)));
        if f.starts_with("pc8001") {
            whole.extend(["ArrowDown", "ArrowLeft"].map(String::from));
        }
        assert_eq!(codes(&layout), whole, "{}", f);
        n += 1;
    }
    assert_eq!(n, 13 - 1);
}

/// The definitions from the source tree, the ROMs from the built-in set only.
struct BuiltinRoms(emu_modules::emu_core::StdFs);

impl emu_modules::emu_core::FileSystem for BuiltinRoms {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        self.0.read(path)
    }
    fn read_rom(&self, _machine: &str, rom_dir: &str, file: &str) -> Result<Vec<u8>, String> {
        builtin_file(&format!("{}/{}", rom_dir, file)).map(|d| d.to_vec()).ok_or_else(|| format!("{}: not built in", file))
    }
}

/// A key with a lamp lights its own and puts it out again (machines whose ROMs are
/// built in, and whose keyboards keep the locks themselves).
#[test]
fn lamps_show_the_locks() {
    use emu_modules::emu_core::{build, key_code, StdFs, MS, SEC};
    let fs = BuiltinRoms(StdFs::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../machines")));
    // (the FM-7's INS lamp besides: the BASIC's editor lights it)
    for (file, locks) in [("fm7_compat.toml", 3), ("pc9801vm2_compat.toml", 2)] {
        let mut m = build(file, &fs, &emu_modules::registry()).unwrap_or_else(|e| panic!("{}: {}", file, e));
        m.reset();
        m.run_for(2 * SEC);
        let wide = m.keyboard().unwrap().wide.clone().unwrap();
        let keys: Vec<_> = wide.page[0].rows.iter().flatten().map(|k| k.full()).filter(|k| k.led.is_some()).collect();
        assert_eq!(keys.len(), locks, "{}", file);
        assert_eq!(m.keyboard_lamps(), 0, "{}", file);
        for k in keys {
            for lit in [1 << k.led.unwrap(), 0] {
                for down in [true, false] {
                    m.key_event(key_code(&k.key).unwrap(), down);
                    m.run_for(60 * MS);
                }
                assert_eq!(m.keyboard_lamps(), lit, "{}: {:?}", file, k.label);
            }
        }
    }
}

#[test]
fn generic_keyboard_is_valid() {
    let k = emu_modules::generic_keyboard();
    assert!(k.page[0].rows.len() >= 5);
}

/// Keys that belong in the same column line up: the cursor cross (up over down) and
/// the ten-key pad's columns.
#[test]
fn soft_keyboards_line_up() {
    let files: Vec<&str> = emu_modules::BUILTIN_FILES.iter().map(|(p, _)| *p).filter(|p| p.ends_with("keyboard.toml")).collect();
    let mut bad = vec![];
    for f in files {
        let layout = emu_modules::emu_core::config::KeyboardLayout::parse(std::str::from_utf8(builtin_file(f).unwrap()).unwrap()).unwrap();
        for p in layout.page.iter().chain(layout.wide.iter().flat_map(|w| &w.page)) {
            // (row, left, right) of each host key
            let mut pos: std::collections::HashMap<String, Vec<(usize, f32, f32)>> = Default::default();
            let mut widths = vec![];
            for (ri, row) in p.rows.iter().enumerate() {
                let mut x = 0.0f32;
                for k in row {
                    let k = k.full();
                    x += k.gap;
                    let w = k.w.unwrap_or(1.0);
                    pos.entry(k.key.clone()).or_default().push((ri, x, x + w));
                    x += w;
                }
                widths.push(x);
            }
            eprintln!("{} [{}] row widths {:?}", f, p.name, widths);
            let centre = |s: &(usize, f32, f32)| (s.1 + s.2) / 2.0;
            let get = |k: &str| pos.get(k).cloned().unwrap_or_default();
            for u in get("ArrowUp") {
                for d in get("ArrowDown") {
                    if d.0 == u.0 + 1 && (centre(&u) - centre(&d)).abs() > 0.01 {
                        bad.push(format!("{} [{}]: ↑ at {} is not over ↓ at {}", f, p.name, u.1, d.1));
                    }
                }
            }
            for col in [["Numpad7", "Numpad4", "Numpad1"], ["Numpad8", "Numpad5", "Numpad2"], ["Numpad9", "Numpad6", "Numpad3"]] {
                let xs: Vec<f32> = col.iter().filter_map(|k| get(k).first().map(|s| s.1)).collect();
                if xs.windows(2).any(|w| (w[0] - w[1]).abs() > 0.01) {
                    bad.push(format!("{} [{}]: {:?} not in one column: {:?}", f, p.name, col, xs));
                }
            }
            if let (Some(z), Some(one)) = (get("Numpad0").first(), get("Numpad1").first()) {
                if (z.1 - one.1).abs() > 0.01 {
                    bad.push(format!("{} [{}]: 0 at {} not under 1 at {}", f, p.name, z.1, one.1));
                }
            }
        }
    }
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

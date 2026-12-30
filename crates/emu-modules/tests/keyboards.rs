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

/// Every stock machine can type the characters of the host's own layout: its keyboard
/// sends characters, or the keymap has `[chars]` with each ASCII symbol the legends of
/// the on-screen keyboard show, on the key and with the SHIFT they show.
#[test]
fn every_machine_types_the_characters_of_the_host() {
    let mut tables = 0;
    for (file, _) in builtin_machines() {
        let def = definition(file);
        let dev = def["device"].as_array().unwrap().iter().find(|d| d.get("keymap").is_some()).unwrap();
        if ["fm7_keyboard", "p6_sub", "x1_sub"].contains(&dev["type"].as_str().unwrap()) {
            continue;
        }
        let map = table(dev["keymap"].as_str().unwrap());
        let chars = map.get("chars").and_then(|v| v.as_table()).unwrap_or_else(|| panic!("{}: no [chars]", file));
        // (two names may be one key)
        let press = |spec: &str| (spec.starts_with("Shift+"), map["keys"][spec.trim_start_matches("Shift+")].clone());
        let kbd = std::str::from_utf8(builtin_file(def["machine"]["keyboard"].as_str().unwrap()).unwrap()).unwrap();
        let layout = emu_modules::emu_core::config::KeyboardLayout::parse(kbd).unwrap();
        let mut legends = std::collections::BTreeMap::<char, Vec<(bool, toml::Value)>>::new();
        for k in layout.page.iter().chain(layout.wide.iter().flat_map(|w| &w.page)).flat_map(|p| p.rows.iter().flatten()).map(|k| k.full()) {
            for (text, shift) in [(&k.label, false), (&k.shift, true)] {
                if let (Some(c), None) = (text.chars().next().filter(|c| c.is_ascii_punctuation()), text.chars().nth(1)) {
                    legends.entry(c).or_default().push((shift, map["keys"][&k.key].clone()));
                }
            }
        }
        assert!(legends.len() >= 20, "{}: {} symbols", file, legends.len());
        for (c, keys) in legends {
            let spec = chars.get(&c.to_string()).and_then(|v| v.as_str()).unwrap_or_else(|| panic!("{}: [chars] has no {}", file, c));
            let (shift, key) = press(spec);
            // (the _ key has that one legend, and gives it with SHIFT only)
            let there = keys.contains(&(shift, key.clone())) || c == '_' && keys.contains(&(false, key));
            assert!(there, "{}: {} is not on {}", file, c, spec);
        }
        tables += 1;
    }
    assert!(tables >= 10, "{}", tables);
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

/// So has the later PC-98s', vf･1 to vf･5 (52h-56h) too.
#[test]
fn the_later_pc98_keyboard_is_complete() {
    let layout = emu_modules::emu_core::config::KeyboardLayout::parse(std::str::from_utf8(builtin_file("pc98vf_keyboard.toml").unwrap()).unwrap()).unwrap();
    let keys = table("pc98_keymap.toml")["keys"].as_table().unwrap().clone();
    let real: Vec<i64> = (0x00..=0x56).chain(0x60..=0x6B).chain(0x70..=0x74).collect();
    for l in [layout.wide.as_ref().unwrap(), &layout] {
        let all = l.page.iter().flat_map(|p| p.rows.iter().flatten()).map(|k| k.full()).filter(|k| k.goto.is_empty());
        let mut v: Vec<i64> = all.map(|k| keys[&k.key].as_integer().unwrap()).collect();
        v.sort();
        v.dedup();
        assert_eq!(v, real);
    }
    for (n, code) in (0x52..=0x56).enumerate() {
        let key = layout.wide.as_ref().unwrap().page[0].rows[0].iter().map(|k| k.full()).find(|k| k.label == format!("vf･{}", n + 1)).unwrap();
        assert_eq!(keys[&key.key].as_integer(), Some(code));
    }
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
    assert_eq!(n, 14 - 1);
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

/// A key matrix, with SHIFT and a character table.
fn matrix() -> emu_modules::emu_core::Machine {
    let def = r#"
[machine]
name = "matrix"

[[boot_key]]
label = "A: a test"
keys = ["KeyA"]
hold_ms = 500

[[iospace]]
name = "io"
mask = 0xFFFF

[[device]]
name = "kbd"
type = "matrix_keyboard"
keymap = "k.toml"
rows = 2
io = { space = "io", base = 0, count = 2 }
"#;
    let keys = "[keys]\nKeyA = [0, 0]\nDigit2 = [0, 1]\nShiftLeft = [1, 0]\n[chars]\n\"@\" = \"Digit2\"\n";
    let mut fs = emu_modules::emu_core::MemFs::default();
    fs.files.insert("t.toml".into(), def.as_bytes().to_vec());
    fs.files.insert("k.toml".into(), keys.as_bytes().to_vec());
    let mut m = emu_modules::emu_core::build("t.toml", &fs, &emu_modules::registry()).expect("builds");
    m.reset();
    m
}

/// A reset by the user leaves no key down but those really held: not one whose
/// release never came, nor one down in a snapshot.
#[test]
fn a_reset_lets_every_key_go_but_those_held() {
    let k = |n: &str| emu_modules::emu_core::key_code(n).unwrap();
    let rows = |m: &mut emu_modules::emu_core::Machine| [m.io_read("io", 0).unwrap(), m.io_read("io", 1).unwrap()];
    let mut m = matrix();
    m.key_event(k("KeyA"), true);
    m.key_event(k("ShiftLeft"), true);
    assert_eq!(rows(&mut m), [0xFE, 0xFE]);
    let snapshot = m.save_state();
    // the machine's own reset does not touch the switches of the keyboard
    m.reset();
    assert_eq!(rows(&mut m), [0xFE, 0xFE]);
    m.reset_keys(&[k("ShiftLeft")]);
    assert_eq!(rows(&mut m), [0xFF, 0xFE]);
    m.key_event(k("ShiftLeft"), false);
    assert_eq!(rows(&mut m), [0xFF, 0xFF]);
    let mut m = matrix();
    m.load_state(&snapshot).unwrap();
    assert_eq!(rows(&mut m), [0xFE, 0xFE]);
    m.reset_keys(&[]);
    assert_eq!(rows(&mut m), [0xFF, 0xFF]);
}

/// A boot key is down from the reset until its time is over, however long the run is;
/// the key the user holds as well stays, and another reset forgets it.
#[test]
fn a_boot_key_is_held_for_its_time() {
    use emu_modules::emu_core::MS;
    let k = |n: &str| emu_modules::emu_core::key_code(n).unwrap();
    let rows = |m: &mut emu_modules::emu_core::Machine| [m.io_read("io", 0).unwrap(), m.io_read("io", 1).unwrap()];
    let mut m = matrix();
    assert_eq!(m.boot_keys().len(), 1);
    m.run_for(100 * MS);
    m.reset_with_boot_key(0, &[k("ShiftLeft")]);
    assert_eq!(rows(&mut m), [0xFE, 0xFE]);
    m.run_for(499 * MS);
    assert_eq!(rows(&mut m), [0xFE, 0xFE]);
    m.run_for(2 * MS);
    assert_eq!(rows(&mut m), [0xFF, 0xFE]);
    // one long run
    m.reset_with_boot_key(0, &[]);
    m.run_for(5000 * MS);
    assert_eq!(rows(&mut m), [0xFF, 0xFF]);
    // held by the user too: theirs to let go
    m.reset_with_boot_key(0, &[k("KeyA")]);
    m.run_for(1000 * MS);
    assert_eq!(rows(&mut m), [0xFE, 0xFF]);
    // a plain reset in the middle
    m.reset_with_boot_key(0, &[]);
    m.run_for(100 * MS);
    m.reset_keys(&[]);
    assert_eq!(rows(&mut m), [0xFF, 0xFF]);
    m.key_event(k("KeyA"), true);
    m.run_for(1000 * MS);
    assert_eq!(rows(&mut m), [0xFE, 0xFF], "the old hold does not let go of a new press");
}

/// The boot keys of the stock machines are keys of the machine, named in both
/// languages, and few enough for one short page.
#[test]
fn boot_keys_are_keys_of_the_machine() {
    let mut with = 0;
    for (file, _) in builtin_machines() {
        let def = definition(file);
        let Some(list) = def.get("boot_key").and_then(|v| v.as_array()) else { continue };
        with += 1;
        assert!(list.len() <= 3, "{}: {} boot keys", file, list.len());
        let maps: Vec<toml::Table> = def["device"].as_array().unwrap().iter().filter_map(|d| Some(table(d.get("keymap")?.as_str()?))).collect();
        for b in list {
            for l in ["label", "label_ja"] {
                assert!(b[l].as_str().unwrap().contains(": "), "{}: {} says the key and what it does", file, l);
            }
            for k in b["keys"].as_array().unwrap() {
                let k = k.as_str().unwrap();
                assert!(maps.iter().any(|m| m["keys"].as_table().unwrap().contains_key(k)), "{}: boot key {} is not in the keymap", file, k);
            }
        }
    }
    assert!(with >= 9, "{} machines", with);
}

/// A key that typed a character comes up with a plain release too (Ctrl went down
/// before it was let go, and the front end sent it by position).
#[test]
fn a_typed_character_comes_up_with_the_key() {
    let k = emu_modules::emu_core::key_code("Digit2").unwrap();
    let mut m = matrix();
    m.char_event(k, Some('@'), true);
    assert_eq!(m.io_read("io", 0), Some(0xFD));
    m.key_event(k, false);
    assert_eq!(m.io_read("io", 0), Some(0xFF));
}

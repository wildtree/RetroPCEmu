//! The on-screen keyboards of the stock machines (`[machine] keyboard`): every key
//! sends a host key the machine's keymap knows, so no key of the layout is dead.

use emu_modules::{builtin_file, builtin_machines};

fn table(path: &str) -> toml::Table {
    let text = std::str::from_utf8(builtin_file(path).unwrap_or_else(|| panic!("{} is built in", path))).unwrap();
    toml::from_str(text).unwrap_or_else(|e| panic!("{}: {}", path, e))
}

#[test]
fn every_key_is_in_the_keymap() {
    let mut checked = 0;
    for (file, name) in builtin_machines() {
        let def = table(file);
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
        for p in &layout.page {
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

#[test]
fn generic_keyboard_is_valid() {
    let k = emu_modules::generic_keyboard();
    assert!(k.page[0].rows.len() >= 5);
}

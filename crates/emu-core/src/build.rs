//! Turns a machine definition (TOML) into a wired `Machine`.

use crate::audio::StreamId;
use crate::battery::{BatteryItem, BatteryRegion};
use crate::config::*;
use crate::device::Hotkey;
use crate::device::*;
use crate::expr;
use crate::host::{FileSystem, Frame};
use crate::io::{IoId, IoRead, IoSpace, IoWrite};
use crate::machine::Machine;
use crate::memory::{MapRule, RegionId, Space, SpaceId, Target};
use crate::registry::Registry;
use crate::signal::{Listener, SigId, SigKind};
use crate::time::{Freq, SEC};
use serde::Deserialize;
use std::cell::RefCell;
use std::collections::HashMap;

/// Handed to device factories.
pub struct BuildCtx<'a> {
    pub id: DevId,
    pub name: String,
    pub table: &'a toml::Table,
    pub w: &'a mut World,
    fs: &'a dyn FileSystem,
    rom_dir: &'a str,
    machine_name: &'a str,
    dev_ids: &'a HashMap<String, DevId>,
    deferred: &'a mut Vec<(SigId, String)>,
    deferred_exprs: &'a mut Vec<(u32, String, Vec<String>)>,
    pub(crate) streams: Vec<StreamId>,
}

impl<'a> BuildCtx<'a> {
    fn err(&self, msg: impl std::fmt::Display) -> String {
        format!("device '{}': {}", self.name, msg)
    }

    fn sub_table(&self, key: &str) -> Option<&toml::Table> {
        self.table.get(key).and_then(|v| v.as_table())
    }

    pub fn has_input(&self, port: &str) -> bool {
        self.sub_table("inputs").is_some_and(|t| t.contains_key(port))
    }

    fn resolve_input(&mut self, port: &str, default: u32) -> SigId {
        let v = self.sub_table("inputs").and_then(|t| t.get(port)).cloned();
        match v {
            Some(toml::Value::String(s)) if expr::is_identifier(&s) => self.w.signals.get_or_create(s.trim()),
            Some(toml::Value::String(s)) => {
                let id = self.w.signals.create_anon(&format!("{}.{}", self.name, port));
                self.deferred.push((id, s));
                id
            }
            Some(toml::Value::Integer(i)) => {
                let id = self.w.signals.create_anon(&format!("{}.{}", self.name, port));
                self.w.signals.set_reset(id, i as u32);
                id
            }
            Some(toml::Value::Boolean(b)) => {
                let id = self.w.signals.create_anon(&format!("{}.{}", self.name, port));
                self.w.signals.set_reset(id, b as u32);
                id
            }
            _ => {
                let id = self.w.signals.create_anon(&format!("{}.{}", self.name, port));
                self.w.signals.set_reset(id, default);
                id
            }
        }
    }

    /// An input the device polls (no change notification).
    pub fn input(&mut self, port: &str, default: u32) -> SigId {
        self.resolve_input(port, default)
    }

    /// An input that calls `Device::on_signal(index, ...)` when it changes.
    pub fn input_listen(&mut self, port: &str, default: u32, index: u32) -> SigId {
        let id = self.resolve_input(port, default);
        self.w.signals.listen(id, Listener::Device { dev: self.id, input: index });
        id
    }

    /// A device-owned expression, compiled once every signal exists. `vars` names the
    /// context variables the device will pass to `Ctx::eval` (in slot order).
    pub fn expr(&mut self, src: &str, vars: &[&str]) -> u32 {
        let idx = self.w.exprs.len() as u32;
        self.w.exprs.push(crate::expr::Expr::constant(0));
        self.deferred_exprs.push((idx, src.to_string(), vars.iter().map(|v| v.to_string()).collect()));
        idx
    }

    /// A device-owned expression from parameter `key` (string or number), or `default`.
    pub fn expr_param(&mut self, key: &str, default: &str, vars: &[&str]) -> u32 {
        let src = match self.table.get(key) {
            Some(toml::Value::String(s)) => s.clone(),
            Some(toml::Value::Integer(i)) => i.to_string(),
            Some(toml::Value::Boolean(b)) => (*b as i64).to_string(),
            _ => default.to_string(),
        };
        self.expr(&src, vars)
    }

    /// A signal holding the value of an expression (name, number or formula).
    pub fn signal_expr(&mut self, hint: &str, src: &toml::Value) -> SigId {
        match src {
            toml::Value::String(s) if expr::is_identifier(s) => self.w.signals.get_or_create(s.trim()),
            toml::Value::String(s) => {
                let id = self.w.signals.create_anon(&format!("{}.{}", self.name, hint));
                self.deferred.push((id, s.clone()));
                id
            }
            v => {
                let id = self.w.signals.create_anon(&format!("{}.{}", self.name, hint));
                let n = v.as_integer().or_else(|| v.as_bool().map(|b| b as i64)).unwrap_or(0);
                self.w.signals.set_reset(id, n as u32);
                id
            }
        }
    }

    /// Resolve a device name (for parameters that are nested inside tables).
    pub fn device_named(&self, name: &str) -> Result<DevId, String> {
        self.dev_ids.get(name).copied().ok_or_else(|| self.err(format!("unknown device '{}'", name)))
    }

    /// Call `Device::on_signal(index, ..)` when `sig` changes.
    pub fn listen(&mut self, sig: SigId, index: u32) {
        self.w.signals.listen(sig, Listener::Device { dev: self.id, input: index });
    }

    /// An output signal the device drives.
    pub fn output(&mut self, port: &str) -> SigId {
        let v = self.sub_table("outputs").and_then(|t| t.get(port)).and_then(|v| v.as_str()).map(|s| s.to_string());
        let id = match v {
            Some(s) => self.w.signals.get_or_create(s.trim()),
            None => self.w.signals.get_or_create(&format!("{}.{}", self.name, port)),
        };
        if self.w.signals.kinds[id as usize] == SigKind::Wire {
            self.w.signals.set_kind(id, SigKind::Output);
        }
        id
    }

    pub fn str(&self, key: &str) -> Option<&str> {
        self.table.get(key).and_then(|v| v.as_str())
    }
    pub fn int(&self, key: &str, default: i64) -> i64 {
        match self.table.get(key) {
            Some(toml::Value::Integer(i)) => *i,
            Some(toml::Value::Float(f)) => *f as i64,
            Some(toml::Value::Boolean(b)) => *b as i64,
            _ => default,
        }
    }
    pub fn float(&self, key: &str, default: f64) -> f64 {
        match self.table.get(key) {
            Some(toml::Value::Integer(i)) => *i as f64,
            Some(toml::Value::Float(f)) => *f,
            _ => default,
        }
    }
    pub fn bool(&self, key: &str, default: bool) -> bool {
        match self.table.get(key) {
            Some(toml::Value::Boolean(b)) => *b,
            Some(toml::Value::Integer(i)) => *i != 0,
            _ => default,
        }
    }
    pub fn str_list(&self, key: &str) -> Option<Vec<String>> {
        self.table
            .get(key)
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
    }
    pub fn int_list(&self, key: &str) -> Vec<i64> {
        self.table
            .get(key)
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_integer()).collect())
            .unwrap_or_default()
    }

    pub fn region(&self, key: &str) -> Result<RegionId, String> {
        let name = self.str(key).ok_or_else(|| self.err(format!("missing '{}'", key)))?;
        self.w.mem.find(name).ok_or_else(|| self.err(format!("unknown region '{}'", name)))
    }
    pub fn region_opt(&self, key: &str) -> Result<Option<RegionId>, String> {
        if self.table.contains_key(key) { self.region(key).map(Some) } else { Ok(None) }
    }
    pub fn space(&self, key: &str) -> Result<SpaceId, String> {
        let name = self.str(key).ok_or_else(|| self.err(format!("missing '{}'", key)))?;
        self.w
            .spaces
            .iter()
            .position(|s| s.name == name)
            .map(|i| i as SpaceId)
            .ok_or_else(|| self.err(format!("unknown space '{}'", name)))
    }
    pub fn iospace(&self, key: &str) -> Result<IoId, String> {
        let name = self.str(key).ok_or_else(|| self.err(format!("missing '{}'", key)))?;
        self.w
            .iospaces
            .iter()
            .position(|s| s.name == name)
            .map(|i| i as IoId)
            .ok_or_else(|| self.err(format!("unknown iospace '{}'", name)))
    }
    pub fn device(&self, key: &str) -> Result<Option<DevId>, String> {
        match self.str(key) {
            None => Ok(None),
            Some(n) => self.dev_ids.get(n).copied().map(Some).ok_or_else(|| self.err(format!("unknown device '{}'", n))),
        }
    }
    /// The device's clock domain (`clock = "..."`).
    pub fn clock(&self) -> Result<ClockId, String> {
        let name = self.str("clock").ok_or_else(|| self.err("missing 'clock'"))?;
        self.w
            .clocks
            .iter()
            .position(|c| c.name == name)
            .map(|i| i as ClockId)
            .ok_or_else(|| self.err(format!("unknown clock '{}'", name)))
    }

    /// Read a file relative to the machine definition.
    pub fn load_file(&self, path: &str) -> Result<Vec<u8>, String> {
        self.fs.read(path).map_err(|e| self.err(e))
    }
    /// Read a file relative to the ROM directory.
    pub fn load_rom(&self, path: &str) -> Result<Vec<u8>, String> {
        self.fs.read_rom(self.machine_name, self.rom_dir, path).map_err(|e| self.err(e))
    }

    /// Create an audio stream; `volume = x` in the device table scales it.
    pub fn add_stream(&mut self, rate: Freq) -> StreamId {
        let vol = self.float("volume", 1.0) as f32;
        let id = self.w.audio.add_stream(&self.name, rate, vol, 0);
        self.streams.push(id);
        id
    }

    pub fn add_screen(&mut self, w: u32, h: u32, aspect: f32) -> u32 {
        let mut f = Frame::default();
        f.resize(w, h);
        f.aspect = if aspect > 0.0 { aspect } else { w as f32 / h as f32 };
        self.w.screens.push(f);
        (self.w.screens.len() - 1) as u32
    }
}

/// What outer files change in the modules of the files they include: by prefix, and
/// whether such a module was there.
type ModuleChanges = Vec<(String, toml::Table, bool)>;

fn load_tree(fs: &dyn FileSystem, path: &str, depth: u32, changes: &mut ModuleChanges) -> Result<toml::Table, String> {
    if depth > 8 {
        return Err("include nesting too deep".into());
    }
    let bytes = fs.read(path)?;
    let text = String::from_utf8(bytes).map_err(|_| format!("{}: not UTF-8", path))?;
    let mut t: toml::Table = toml::from_str(&text).map_err(|e| format!("{}: {}", path, e))?;
    let incs: Vec<String> = t
        .remove("include")
        .and_then(|v| v.as_array().cloned())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();
    let mods: Vec<toml::Table> = t
        .remove("module")
        .and_then(|v| v.as_array().cloned())
        .map(|a| a.iter().filter_map(|x| x.as_table().cloned()).collect())
        .unwrap_or_default();
    // (modules are put in with the file that has them: `extend = true` is for the files below)
    let (more, mods): (Vec<_>, Vec<_>) = mods.into_iter().partition(|m| m.get("extend").and_then(|v| v.as_bool()) == Some(true));
    let outer = changes.len();
    for mut m in more {
        m.remove("extend");
        let prefix = m.get("prefix").and_then(|v| v.as_str()).ok_or("module needs 'prefix'")?.to_string();
        changes.push((prefix, m, false));
    }
    let mut root = toml::Table::new();
    for inc in incs {
        let sub = load_tree(fs, &inc, depth + 1, changes)?;
        merge_tables(&mut root, sub);
    }
    if let Some((prefix, ..)) = changes.drain(outer..).find(|c| !c.2) {
        return Err(format!("{}: [[module]] '{}': nothing to extend", path, prefix));
    }
    // the file's own content, then its modules: a module is an add-on whose [[map]]
    // rules overlay the host's (later rules win)
    merge_tables(&mut root, t);
    extend_entries(&mut root).map_err(|e| format!("{}: {}", path, e))?;
    for mut m in mods {
        // (the outermost file has the last word)
        for (prefix, more, used) in changes.iter_mut().rev() {
            if m.get("prefix").and_then(|v| v.as_str()) == Some(prefix) {
                merge_tables(&mut m, more.clone());
                *used = true;
            }
        }
        let file = m.get("file").and_then(|v| v.as_str()).ok_or("module needs 'file'")?;
        let prefix = m.get("prefix").and_then(|v| v.as_str()).ok_or("module needs 'prefix'")?;
        let mut connect = HashMap::new();
        if let Some(c) = m.get("connect").and_then(|v| v.as_table()) {
            for (k, v) in c {
                let v = v.as_str().ok_or_else(|| format!("module {}: connect values must be names", prefix))?;
                connect.insert(k.clone(), v.to_string());
            }
        }
        let mut sub = load_tree(fs, file, depth + 1, &mut vec![])?;
        sub.remove("machine");
        sub.remove("scheduler");
        // a signal connected to one the host defines is the host's: the module's own
        // is only its default (connected to any other name, it is an output)
        let defines = |name: &str| {
            ["switch", "latch", "signal"].iter().any(|sec| {
                let list = root.get(*sec).and_then(|v| v.as_array());
                list.is_some_and(|a| a.iter().any(|e| e.get("name").and_then(|v| v.as_str()) == Some(name)))
            })
        };
        if let Some(toml::Value::Array(a)) = sub.get_mut("signal") {
            a.retain(|e| {
                let host = e.get("name").and_then(|v| v.as_str()).and_then(|n| connect.get(n));
                !host.is_some_and(|h| defines(h))
            });
        }
        let sub = namespace(sub, prefix, &connect);
        merge_tables(&mut root, sub);
    }
    Ok(root)
}

/// Merge every entry with `extend = true` into the one of the same name before it (of an
/// included file): its arrays are added, its tables merged, its other keys replaced.
fn extend_entries(root: &mut toml::Table) -> Result<(), String> {
    for (section, v) in root.iter_mut() {
        let toml::Value::Array(list) = v else { continue };
        let mut i = 0;
        while i < list.len() {
            let Some(true) = list[i].as_table_mut().and_then(|t| t.remove("extend")).and_then(|v| v.as_bool()) else {
                i += 1;
                continue;
            };
            let toml::Value::Table(more) = list.remove(i) else { continue };
            let name = more.get("name").and_then(|v| v.as_str()).unwrap_or_default().to_string();
            let first = list[..i].iter_mut().filter_map(|e| e.as_table_mut()).find(|e| e.get("name").and_then(|v| v.as_str()) == Some(&name));
            merge_tables(first.ok_or_else(|| format!("[[{}]] '{}': nothing to extend", section, name))?, more);
        }
    }
    Ok(())
}

/// Context variable names that are never treated as signals when renaming.
const RESERVED_VARS: &[&str] = &["data", "port", "old", "addr", "code", "attr", "col", "row", "frame", "v", "i", "x", "y"];

/// Put every name of a sub-assembly under `prefix.` except those mapped by `connect`.
fn namespace(mut t: toml::Table, prefix: &str, connect: &HashMap<String, String>) -> toml::Table {
    use std::cell::RefCell;
    use toml::Value;
    let ren = |n: &str| connect.get(n).cloned().unwrap_or_else(|| format!("{}.{}", prefix, n));
    let ren_expr = |s: &str| expr::rename_identifiers(s, RESERVED_VARS, &|n| ren(n));
    // names this module defines or implicitly creates
    let known: RefCell<std::collections::HashSet<String>> = RefCell::new(connect.keys().cloned().collect());
    let note_expr = |s: &str| {
        expr::rename_identifiers(s, RESERVED_VARS, &|n| {
            known.borrow_mut().insert(n.to_string());
            n.to_string()
        });
    };
    let arr = |t: &toml::Table, k: &str| -> Vec<toml::Table> {
        t.get(k).and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_table().cloned()).collect()).unwrap_or_default()
    };
    for sec in ["switch", "latch", "signal", "region", "space", "iospace", "device"] {
        for e in arr(&t, sec) {
            if let Some(n) = e.get("name").and_then(|v| v.as_str()) {
                known.borrow_mut().insert(n.to_string());
            }
            if let Some(x) = e.get("expr").and_then(|v| v.as_str()) {
                note_expr(x);
            }
            for io_key in ["inputs", "outputs"] {
                if let Some(io) = e.get(io_key).and_then(|v| v.as_table()) {
                    for v in io.values() {
                        if let Some(x) = v.as_str() {
                            note_expr(x);
                        }
                    }
                }
            }
        }
    }
    if let Some(c) = t.get("clock").and_then(|v| v.as_table()) {
        for k in c.keys() {
            known.borrow_mut().insert(k.clone());
        }
    }
    let known = known.into_inner();
    // generic device parameters: only rename identifiers the module knows about
    let ren_known = |s: &str| expr::rename_identifiers(s, RESERVED_VARS, &|n| if known.contains(n) { ren(n) } else { n.to_string() });
    fn walk(v: &mut Value, f: &dyn Fn(&str) -> String) {
        match v {
            Value::String(s) => *s = f(s),
            Value::Array(a) => a.iter_mut().for_each(|x| walk(x, f)),
            Value::Table(t) => t.iter_mut().for_each(|(_, x)| walk(x, f)),
            _ => {}
        }
    }
    fn set_str(e: &mut toml::Table, k: &str, f: &dyn Fn(&str) -> String) {
        if let Some(Value::String(s)) = e.get_mut(k) {
            *s = f(s);
        }
    }
    let map_target = |s: &str| -> String {
        if s == "none" {
            s.to_string()
        } else if let Some(d) = s.strip_prefix('@') {
            format!("@{}", ren(d))
        } else if let Some(d) = s.strip_prefix("io:") {
            format!("io:{}", ren(d))
        } else {
            ren(s)
        }
    };
    fn each(t: &mut toml::Table, k: &str, f: &dyn Fn(&mut toml::Table)) {
        if let Some(Value::Array(a)) = t.get_mut(k) {
            for x in a.iter_mut() {
                if let Value::Table(e) = x {
                    f(e);
                }
            }
        }
    }
    for sec in ["switch", "latch", "region", "space", "iospace"] {
        each(&mut t, sec, &|e| set_str(e, "name", &|n| ren(n)));
    }
    each(&mut t, "region", &|e| {
        if let Some(Value::Table(fb)) = e.get_mut("fallback") {
            set_str(fb, "region", &|n| ren(n));
        }
    });
    each(&mut t, "signal", &|e| {
        set_str(e, "name", &|n| ren(n));
        set_str(e, "expr", &|x| ren_expr(x));
    });
    each(&mut t, "map", &|e| {
        set_str(e, "space", &|n| ren(n));
        for k in ["read", "write", "rw"] {
            set_str(e, k, &map_target);
        }
        set_str(e, "offset", &|x| ren_expr(x));
        set_str(e, "when", &|x| ren_expr(x));
    });
    each(&mut t, "io", &|e| {
        set_str(e, "space", &|n| ren(n));
        set_str(e, "latch", &|n| ren(n));
        set_str(e, "read", &|x| ren_expr(x));
        set_str(e, "value", &|x| ren_expr(x));
        if let Some(w) = e.get_mut("write") {
            walk(w, &|n| ren(n));
        }
    });
    each(&mut t, "hotkey", &|e| set_str(e, "switch", &|n| ren(n)));
    each(&mut t, "device", &|e| {
        for (k, v) in e.iter_mut() {
            match k.as_str() {
                "name" | "clock" => walk(v, &|n| ren(n)),
                "type" => {}
                "inputs" => walk(v, &|x| ren_expr(x)),
                "outputs" => walk(v, &|n| ren(n)),
                "io" => {
                    if let Value::Table(io) = v {
                        set_str(io, "space", &|n| ren(n));
                    } else if let Value::Array(a) = v {
                        for x in a.iter_mut() {
                            if let Value::Table(io) = x {
                                set_str(io, "space", &|n| ren(n));
                            }
                        }
                    }
                }
                _ => walk(v, &|x| ren_known(x)),
            }
        }
    });
    if let Some(Value::Table(c)) = t.remove("clock") {
        let mut nc = toml::Table::new();
        for (k, mut v) in c {
            if let Value::Table(ct) = &mut v {
                set_str(ct, "hz", &|x| ren_expr(x));
            }
            nc.insert(ren(&k), v);
        }
        t.insert("clock".into(), Value::Table(nc));
    }
    t
}


fn compile(w: &mut World, src: &str, vars: &[&str]) -> Result<u32, String> {
    let sigs = &w.signals;
    let e = expr::compile_vars(src, vars, &mut |n| sigs.find(n))?;
    w.exprs.push(e);
    Ok((w.exprs.len() - 1) as u32)
}

/// Build a machine from a definition file.
pub fn build(path: &str, fs: &dyn FileSystem, reg: &Registry) -> Result<Machine, String> {
    let tree = load_tree(fs, path, 0, &mut vec![])?;
    let cfg = MachineCfg::deserialize(toml::Value::Table(tree)).map_err(|e| format!("{}: {}", path, e))?;
    let mut w = World::default();
    let rom_dir = cfg.machine.rom_dir.clone();

    // switches and latches first: everything else may reference them
    for s in &cfg.switch {
        let id = w.signals.get_or_create(&s.name);
        w.signals.set_kind(id, SigKind::Switch);
        w.signals.set_reset(id, s.default as u32);
        w.switches.push(SwitchInfo {
            name: s.name.clone(),
            reset: s.reset,
            label: if s.label.is_empty() { s.name.clone() } else { s.label.clone() },
            label_ja: s.label_ja.clone(),
            group: s.group.clone(),
            sig: id,
            default: s.default as u32,
            choices: s.choices.iter().map(|c| (c.label.clone(), c.value as u32)).collect(),
            choices_ja: s.choices.iter().map(|c| c.label_ja.clone()).collect(),
            was: s.was.clone(),
        });
    }
    w.switch_groups = cfg.switch_group.clone();
    for l in &cfg.latch {
        let id = w.signals.get_or_create(&l.name);
        w.signals.set_kind(id, SigKind::Latch);
        w.signals.set_reset(id, l.reset as u32);
    }
    // derived signal names exist before devices so inputs can name them
    for d in &cfg.signal {
        let id = w.signals.get_or_create(&d.name);
        w.signals.set_kind(id, SigKind::Derived);
    }

    // memory
    // regions whose files all loaded (what a later region may fall back on)
    let mut loaded: HashMap<&str, RegionId> = HashMap::new();
    for r in &cfg.region {
        let size = r.size as u32;
        if size % 256 != 0 {
            return Err(format!("region '{}': size must be a multiple of 256", r.name));
        }
        let id = w.mem.add_region(&r.name, size, r.fill as u8);
        if let Some(b) = &r.battery {
            let end = r.size;
            if b.start < 0 || b.start >= end || b.step < 1 {
                return Err(format!("region '{}': battery: bad start or step", r.name));
            }
            let room = (end - 1 - b.start) / b.step + 1;
            let count = b.count.unwrap_or(room);
            if count < 1 || count > room {
                return Err(format!("region '{}': battery: {} bytes do not fit", r.name, count));
            }
            w.battery.push(BatteryRegion { region: id, start: b.start as u32, step: b.step as u32, count: count as u32 });
            let label = if b.label.is_empty() { r.name.clone() } else { b.label.clone() };
            w.battery_items.push(BatteryItem { name: r.name.clone(), label, label_ja: b.label_ja.clone() });
        }
        let mut files: Vec<(String, i64, Option<String>)> = r.files.iter().map(|f| (f.file.clone(), f.offset, f.alt.clone())).collect();
        if let Some(f) = &r.file {
            files.insert(0, (f.clone(), 0, None));
        }
        let mut missing = None;
        for (f, off, alt) in files.iter() {
            let mut got = fs.read_rom(&cfg.machine.name, &rom_dir, f);
            if let (Err(e), Some(alt)) = (&got, alt) {
                if let Ok(d) = fs.read_rom(&cfg.machine.name, &rom_dir, alt) {
                    eprintln!("note: region '{}': {}; using {} in its place", r.name, e, alt);
                    got = Ok(d);
                }
            }
            match got {
                Ok(data) => {
                    let dst = w.mem.region_mut(id);
                    let off = *off as usize;
                    if off >= dst.len() {
                        return Err(format!("region '{}': offset {:#x} out of range", r.name, off));
                    }
                    let n = data.len().min(dst.len() - off);
                    dst[off..off + n].copy_from_slice(&data[..n]);
                }
                // the files that are there still load (an optional region)
                Err(e) => {
                    missing.get_or_insert(e);
                }
            }
        }
        let Some(e) = missing else {
            if !files.is_empty() {
                loaded.insert(&r.name, id);
            }
            continue;
        };
        if let Some(fb) = &r.fallback {
            if let Some(&src) = loaded.get(fb.region.as_str()) {
                let off = fb.offset as usize;
                let data = w.mem.region(src).get(off..).ok_or_else(|| format!("region '{}': fallback offset {:#x} out of range", r.name, off))?.to_vec();
                let dst = w.mem.region_mut(id);
                dst.fill(r.fill as u8);
                let n = data.len().min(dst.len());
                dst[..n].copy_from_slice(&data[..n]);
                eprintln!("note: region '{}': {}; using region '{}' from {:#x}", r.name, e, fb.region, off);
                loaded.insert(&r.name, id);
                continue;
            }
            if !r.optional {
                return Err(format!("region '{}': {} (and region '{}', which could stand in, is missing too)", r.name, e, fb.region));
            }
        }
        if !r.optional {
            return Err(format!("region '{}': {}", r.name, e));
        }
        eprintln!("note: region '{}': {}", r.name, e);
    }
    for r in &cfg.region {
        let Some(id) = w.mem.find(&r.name).filter(|_| !r.patch.is_empty()) else { continue };
        let mem = w.mem.region_mut(id);
        if r.patch.iter().any(|p| p.old.len() != p.new.len() || p.offset + p.old.len() > mem.len()) {
            return Err(format!("region '{}': bad patch", r.name));
        }
        if r.patch.iter().all(|p| mem[p.offset..].starts_with(&p.old)) {
            for p in &r.patch {
                mem[p.offset..][..p.new.len()].copy_from_slice(&p.new);
            }
        }
    }
    for s in &cfg.space {
        if s.page_bits == 0 || s.page_bits > s.addr_bits || s.addr_bits > 32 {
            return Err(format!("space '{}': bad addr_bits/page_bits", s.name));
        }
        w.spaces.push(Space::new(&s.name, s.addr_bits, s.page_bits, s.unmapped as u8));
    }
    for s in &cfg.iospace {
        w.iospaces.push(IoSpace::new(&s.name, s.mask as u32, s.unmapped as u8));
    }
    for name in cfg.clock.keys() {
        w.clocks.push(ClockDomain { name: name.clone(), freq: Freq::STOPPED, expr: expr::Expr::constant(0), devices: vec![] });
    }

    // devices
    let mut dev_ids = HashMap::new();
    for (i, t) in cfg.device.iter().enumerate() {
        let name = t.get("name").and_then(|v| v.as_str()).ok_or_else(|| format!("device #{} has no name", i))?;
        if dev_ids.insert(name.to_string(), i as DevId).is_some() {
            return Err(format!("duplicate device name '{}'", name));
        }
        w.dev_names.push(name.to_string());
    }
    let mut deferred: Vec<(SigId, String)> = vec![];
    let mut deferred_exprs: Vec<(u32, String, Vec<String>)> = vec![];
    let mut devs: Vec<DevCell> = vec![];
    let mut sound_devs = vec![];
    for (i, t) in cfg.device.iter().enumerate() {
        let name = w.dev_names[i].clone();
        let ty = t.get("type").and_then(|v| v.as_str()).ok_or_else(|| format!("device '{}' has no type", name))?;
        let factory = reg.get(ty).ok_or_else(|| format!("device '{}': unknown type '{}'", name, ty))?;
        w.dev_types.push(ty.to_string());
        let mut bc = BuildCtx {
            id: i as DevId,
            name: name.clone(),
            table: t,
            w: &mut w,
            fs,
            rom_dir: &rom_dir,
            machine_name: &cfg.machine.name,
            dev_ids: &dev_ids,
            deferred: &mut deferred,
            deferred_exprs: &mut deferred_exprs,
            streams: vec![],
        };
        let mut dev = factory(&mut bc)?;
        if !bc.streams.is_empty() {
            sound_devs.push(i as DevId);
        }
        let mut kept = crate::state::StateIo::writer();
        dev.battery(&mut kept);
        if !kept.into_bytes().is_empty() {
            let text = |key: &str, or: &str| t.get(key).and_then(|v| v.as_str()).unwrap_or(or).to_string();
            let [en, ja] = dev.battery_label();
            let label = text("battery_label", if en.is_empty() { &name } else { en });
            w.battery_items.push(BatteryItem { name: name.clone(), label, label_ja: text("battery_label_ja", ja) });
        }
        // clock binding
        if let Some(cname) = t.get("clock").and_then(|v| v.as_str()) {
            let c = w.clocks.iter().position(|c| c.name == cname).ok_or_else(|| format!("device '{}': unknown clock '{}'", name, cname))?;
            w.clocks[c].devices.push(i as DevId);
            if dev.is_cpu() {
                w.cpus.push(CpuSlot { dev: i as DevId, clock: c as ClockId, base_time: 0, cycle_base: 0, cycles: 0 });
            }
        } else if dev.is_cpu() {
            return Err(format!("device '{}': CPUs need a clock", name));
        }
        // I/O bindings
        let regs = dev.io_regs();
        let ios: Vec<toml::Table> = match t.get("io") {
            Some(toml::Value::Table(x)) => vec![x.clone()],
            Some(toml::Value::Array(a)) => a.iter().filter_map(|x| x.as_table().cloned()).collect(),
            _ => vec![],
        };
        for io in ios {
            let sname = io.get("space").and_then(|v| v.as_str()).ok_or_else(|| format!("device '{}': io needs 'space'", name))?;
            let sp = w.iospaces.iter().position(|s| s.name == sname).ok_or_else(|| format!("device '{}': unknown iospace '{}'", name, sname))?;
            let base = io.get("base").or_else(|| io.get("port")).and_then(|v| v.as_integer()).ok_or_else(|| format!("device '{}': io needs 'base'", name))?;
            let reg0 = io.get("reg").and_then(|v| v.as_integer()).unwrap_or(0);
            // `step`: ports per register (mirrors), `cycle`: registers before they repeat
            let step = io.get("step").and_then(|v| v.as_integer()).unwrap_or(1).max(1);
            let cycle = io.get("cycle").and_then(|v| v.as_integer()).unwrap_or(i64::MAX).max(1);
            // `stride`: ports from one register to the next, the ports between them
            // left alone (a 16-bit bus's chip on the odd bytes); `count` then counts
            // registers
            let stride = io.get("stride").and_then(|v| v.as_integer()).unwrap_or(0).max(0);
            let count = io.get("count").and_then(|v| v.as_integer()).unwrap_or(if stride > 0 { regs as i64 - reg0 } else { (regs as i64 - reg0) * step });
            let dir = io.get("dir").and_then(|v| v.as_str()).unwrap_or("rw");
            for k in 0..count {
                let (h, port) = if stride > 0 {
                    ((i as u32, (reg0 + k % cycle) as u32), (base + k * stride) as u32)
                } else {
                    ((i as u32, (reg0 + (k / step) % cycle) as u32), (base + k) as u32)
                };
                if dir.contains('r') {
                    w.iospaces[sp].bind_read(port, IoRead::Dev { dev: h.0, reg: h.1 }).map_err(|e| format!("device '{}': {}", name, e))?;
                }
                if dir.contains('w') {
                    w.iospaces[sp].bind_write(port, IoWrite::Dev { dev: h.0, reg: h.1 }).map_err(|e| format!("device '{}': {}", name, e))?;
                }
            }
        }
        devs.push(RefCell::new(dev));
    }

    // derived signals (named, then anonymous input expressions)
    let mut derived_src: Vec<(SigId, String)> =
        cfg.signal.iter().map(|d| (w.signals.find(&d.name).unwrap(), d.expr.to_src())).collect();
    derived_src.extend(deferred);
    for (sig, src) in derived_src {
        let e = compile(&mut w, &src, &[]).map_err(|e| format!("signal '{}': {}", w.signals.name(sig), e))?;
        let k = w.derived.len() as u32;
        w.derived.push(Derived { sig, expr: e });
        for d in w.exprs[e as usize].deps.clone() {
            w.signals.listen(d, Listener::Derived(k));
        }
    }

    // device-owned expressions
    for (idx, src, vars) in deferred_exprs {
        let v: Vec<&str> = vars.iter().map(|s| s.as_str()).collect();
        let sigs = &w.signals;
        let e = expr::compile_vars(&src, &v, &mut |n| sigs.find(n)).map_err(|e| format!("device expression: {}", e))?;
        w.exprs[idx as usize] = e;
    }

    // space-wide and I/O waits
    for (i, s) in cfg.space.iter().enumerate() {
        if let Some(src) = &s.wait {
            let k = compile(&mut w, &src.to_src(), &[]).map_err(|e| format!("space '{}': wait: {}", s.name, e))?;
            let e = w.exprs[k as usize].clone();
            for d in e.deps.iter().copied() {
                w.signals.listen(d, Listener::SpaceWait(i as u32));
            }
            w.spaces[i].bus_wait = Some(e);
        }
        if let Some(n) = &s.hold {
            let d = *dev_ids.get(n.as_str()).ok_or_else(|| format!("space '{}': hold: unknown device '{}'", s.name, n))?;
            w.spaces[i].hold_dev = d as u16 + 1;
        }
        if let Some(src) = &s.hold_when {
            let k = compile(&mut w, src, &[]).map_err(|e| format!("space '{}': hold_when: {}", s.name, e))?;
            let e = w.exprs[k as usize].clone();
            for d in e.deps.iter().copied() {
                w.signals.listen(d, Listener::SpaceWait(i as u32));
            }
            w.spaces[i].hold_when = Some(e);
        }
    }
    for (i, s) in cfg.iospace.iter().enumerate() {
        if let Some(h) = &s.hook {
            let dev = *dev_ids.get(h.device.as_str()).ok_or_else(|| format!("iospace '{}': hook: unknown device '{}'", s.name, h.device))?;
            let sig = w.signals.find(&h.when).ok_or_else(|| format!("iospace '{}': hook: unknown signal '{}'", s.name, h.when))?;
            w.iospaces[i].hook = Some((dev, sig));
        }
        if let Some(src) = &s.wait {
            let k = compile(&mut w, &src.to_src(), &[]).map_err(|e| format!("iospace '{}': wait: {}", s.name, e))?;
            let e = w.exprs[k as usize].clone();
            for d in e.deps.iter().copied() {
                w.signals.listen(d, Listener::IoWait(i as u32));
            }
            w.iospaces[i].wait = Some(e);
        }
    }

    // map rules
    for m in &cfg.map {
        let sp = w.spaces.iter().position(|s| s.name == m.space).ok_or_else(|| format!("map: unknown space '{}'", m.space))?;
        let target = |w: &World, s: &Option<String>| -> Result<Option<Target>, String> {
            match s.as_deref() {
                None => Ok(None),
                Some("none") => Ok(Some(Target::None)),
                Some(n) if n.starts_with("io:") => w
                    .iospaces
                    .iter()
                    .position(|s| s.name == n[3..])
                    .map(|i| Some(Target::Io(i as u32)))
                    .ok_or_else(|| format!("map: unknown iospace '{}'", &n[3..])),
                Some(n) if n.starts_with('@') => dev_ids
                    .get(&n[1..])
                    .map(|d| Some(Target::Device(*d)))
                    .ok_or_else(|| format!("map: unknown device '{}'", &n[1..])),
                Some(n) => w.mem.find(n).map(|r| Some(Target::Region(r))).ok_or_else(|| format!("map: unknown region '{}'", n)),
            }
        };
        let hold = match &m.hold {
            None => None,
            Some(n) => Some(*dev_ids.get(n.as_str()).ok_or_else(|| format!("map: hold: unknown device '{}'", n))?),
        };
        let mut read = target(&w, &m.read)?;
        let mut write = target(&w, &m.write)?;
        if m.rw.is_some() {
            let t = target(&w, &m.rw)?;
            read = read.or(t);
            write = write.or(t);
        }
        let offset = match &m.offset {
            None => expr::Expr::constant(0),
            Some(o) => {
                let i = compile(&mut w, &o.to_src(), &[]).map_err(|e| format!("map {:#x}: {}", m.range[0], e))?;
                w.exprs[i as usize].clone()
            }
        };
        let when = match &m.when {
            None => None,
            Some(s) => {
                let i = compile(&mut w, s, &[]).map_err(|e| format!("map {:#x}: {}", m.range[0], e))?;
                Some(w.exprs[i as usize].clone())
            }
        };
        let wait = match &m.wait {
            None => expr::Expr::constant(0),
            Some(o) => {
                let i = compile(&mut w, &o.to_src(), &[]).map_err(|e| format!("map {:#x}: wait: {}", m.range[0], e))?;
                w.exprs[i as usize].clone()
            }
        };
        let mut deps = offset.deps.clone();
        deps.extend(wait.deps.iter().copied());
        if let Some(e) = &when {
            deps.extend(e.deps.iter().copied());
        }
        let rule = MapRule {
            start: m.range[0] as u32,
            end: m.range[1] as u32,
            read,
            write,
            offset,
            when,
            wait,
            hold,
            active: false,
            off_val: 0,
            wait_val: 0,
        };
        let ri = w.spaces[sp].add_rule(rule)?;
        for d in deps {
            w.signals.listen(d, Listener::MapRule { space: sp as u32, rule: ri });
        }
    }

    // I/O port bindings
    for io in &cfg.io {
        let sp = w.iospaces.iter().position(|s| s.name == io.space).ok_or_else(|| format!("io: unknown iospace '{}'", io.space))?;
        let (wr, rd) = match &io.latch {
            Some(l) => (Some(StrList::One(l.clone())), Some(NumExpr::Str(l.clone()))),
            None => (io.write.clone(), io.read.clone()),
        };
        let ctx = |e: String| format!("io {:?}: {}", io.port, e);
        if let Some(targets) = wr {
            let names: Vec<String> = match targets {
                StrList::One(n) => vec![n],
                StrList::Many(v) => v,
            };
            let mut sigs = vec![];
            for n in &names {
                sigs.push(w.signals.find(n).ok_or_else(|| ctx(format!("unknown signal '{}' (declare it as a [[latch]])", n)))?);
            }
            let e = compile(&mut w, io.value.as_deref().unwrap_or("data"), expr::IO_VARS).map_err(ctx)?;
            for (k, p) in io.port.ports().enumerate() {
                let sig = if sigs.len() == 1 { sigs[0] } else { *sigs.get(k).ok_or_else(|| ctx("fewer write targets than ports".into()))? };
                w.iospaces[sp].bind_write(p as u32, IoWrite::Assign { sig, expr: e }).map_err(ctx)?;
            }
        }
        if let Some(r) = rd {
            let e = compile(&mut w, &r.to_src(), expr::IO_VARS).map_err(ctx)?;
            for p in io.port.ports() {
                w.iospaces[sp].bind_read(p as u32, IoRead::Expr(e)).map_err(ctx)?;
            }
        }
    }

    // clocks
    for (i, (name, c)) in cfg.clock.iter().enumerate() {
        let e = compile(&mut w, &c.hz.to_src(), &[]).map_err(|e| format!("clock '{}': {}", name, e))?;
        let ex = w.exprs[e as usize].clone();
        for d in &ex.deps {
            w.signals.listen(*d, Listener::Clock(i as ClockId));
        }
        w.clocks[i].expr = ex;
    }

    for h in &cfg.hotkey {
        if !h.switch.is_empty() && !w.switches.iter().any(|x| x.name == h.switch) {
            return Err(format!("hotkey {}: unknown switch '{}'", h.key, h.switch));
        }
        w.hotkeys.push(Hotkey { key: h.key.clone(), action: h.action.clone(), switch: h.switch.clone(), value: h.value as u32 });
    }
    for b in &cfg.boot_key {
        if b.keys.is_empty() {
            return Err(format!("boot_key '{}': no keys", b.label));
        }
        if let Some(k) = b.keys.iter().find(|k| crate::host::key_code(k).is_none()) {
            return Err(format!("boot_key '{}': unknown host key '{}'", b.label, k));
        }
        w.boot_keys.push(b.clone());
    }
    for g in &cfg.gamepad {
        for k in [&g.up, &g.down, &g.left, &g.right].into_iter().chain(g.buttons.iter()) {
            if !k.is_empty() && crate::host::key_code(k).is_none() {
                return Err(format!("gamepad '{}': unknown host key '{}'", g.label, k));
            }
        }
        w.gamepad_keys.push(g.clone());
    }
    if !cfg.machine.keyboard_lamps.is_empty() {
        w.keyboard_lamps = Some(compile(&mut w, &cfg.machine.keyboard_lamps, &[]).map_err(|e| format!("keyboard_lamps: {}", e))?);
    }
    if cfg.machine.keyboard == crate::config::PAD_PAGE {
        w.keyboard = Some(crate::config::KeyboardLayout::pad_only());
    } else if !cfg.machine.keyboard.is_empty() {
        let f = &cfg.machine.keyboard;
        let text = String::from_utf8(fs.read(f)?).map_err(|_| format!("{}: not UTF-8", f))?;
        w.keyboard = Some(crate::config::KeyboardLayout::parse(&text).map_err(|e| format!("{}: {}", f, e))?);
    }

    // undriven named signals are almost always typos
    for (i, n) in w.signals.names.iter().enumerate() {
        if !n.starts_with('~') && !n.contains('.') && w.signals.kinds[i] == SigKind::Wire {
            eprintln!("warning: signal '{}' is never driven", n);
        }
    }

    let quantum = ((cfg.scheduler.quantum_us.max(0.1)) * (SEC as f64 / 1e6)) as u64;
    let mut m = Machine::from_parts(w, devs, dev_ids, cfg.machine, quantum, sound_devs);
    m.reset();
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_namespacing() {
        let src = r#"
            [[latch]]
            name = "ctl"
            [[space]]
            name = "mem"
            [[iospace]]
            name = "io"
            [[region]]
            name = "rom"
            size = 256
            [[signal]]
            name = "x"
            expr = "ctl[0] && host_sig"
            [[device]]
            name = "cpu"
            type = "z80"
            clock = "clk"
            space = "mem"
            iospace = "io"
            inputs = { int = "fdc_int" }
            keymap = "keys.toml"
            [[map]]
            space = "mem"
            range = [0, 0xFF]
            rw = "rom"
            when = "ctl == 1"
            [[device]]
            name = "ppi"
            type = "i8255"
            io = { space = "hostio", base = 0xFC }
            [clock.clk]
            hz = 4000000
        "#;
        let t: toml::Table = toml::from_str(src).unwrap();
        let mut c = HashMap::new();
        c.insert("host_sig".to_string(), "main_pb".to_string());
        c.insert("hostio".to_string(), "main_io".to_string());
        let r = namespace(t, "disk", &c);
        let s = toml::to_string(&r).unwrap();
        assert!(s.contains("name = \"disk.ctl\""), "{}", s);
        assert!(s.contains("disk.ctl[0] && main_pb"), "{}", s);
        assert!(s.contains("space = \"main_io\""), "{}", s);
        assert!(s.contains("int = \"disk.fdc_int\""), "{}", s);
        assert!(s.contains("space = \"disk.mem\""), "{}", s);
        assert!(!s.contains("space = \"mem\""), "{}", s);
        assert!(s.contains("iospace = \"disk.io\""), "{}", s);
        assert!(s.contains("keymap = \"keys.toml\""), "{}", s);
        assert!(s.contains("disk.clk"), "{}", s);
        assert!(s.contains("disk.ctl == 1"), "{}", s);
        assert!(s.contains("rw = \"disk.rom\""), "{}", s);
    }

    /// A machine whose 256-byte "font" comes from font.rom or, without it, from
    /// 100h in an optional "kanji" region; `files` are the ROMs present.
    fn font_machine(files: &[(&str, u8)]) -> Result<Machine, String> {
        let def = r#"
            [machine]
            name = "t"
            [[region]]
            name = "kanji"
            size = 0x200
            file = "kanji.rom"
            optional = true
            [[region]]
            name = "font"
            size = 0x100
            file = "font.rom"
            fallback = { region = "kanji", offset = 0x100 }
            [[space]]
            name = "cg"
            addr_bits = 8
            [[map]]
            space = "cg"
            range = [0, 0xFF]
            read = "font"
        "#;
        let mut fs = crate::host::MemFs::default();
        fs.files.insert("m.toml".into(), def.as_bytes().to_vec());
        for (f, v) in files {
            let size = if f.starts_with("kanji") { 0x200 } else { 0x100 };
            let mut d = vec![0u8; size];
            d[size - 0x100] = *v;
            fs.files.insert(f.to_string(), d);
        }
        build("m.toml", &fs, &Registry::new())
    }

    #[test]
    fn region_fallback() {
        let font = |m: &Machine| m.peek("cg", 0).unwrap();
        // font.rom wins over the kanji ROM
        assert_eq!(font(&font_machine(&[("font.rom", 0x11), ("kanji.rom", 0x22)]).unwrap()), 0x11);
        // no font.rom: the kanji ROM's copy at 100h
        assert_eq!(font(&font_machine(&[("kanji.rom", 0x22)]).unwrap()), 0x22);
        // font.rom alone: the kanji ROM is optional
        assert_eq!(font(&font_machine(&[("font.rom", 0x11)]).unwrap()), 0x11);
        // neither: an error naming both
        let e = font_machine(&[]).err().unwrap();
        assert!(e.contains("font") && e.contains("kanji"), "{}", e);
    }

    #[test]
    fn region_patch() {
        let def = r#"
            [machine]
            name = "t"
            [[region]]
            name = "rom"
            size = 0x100
            file = "a.rom"
            patch = [{ offset = 1, old = [2, 3], new = [9, 8] }, { offset = 3, old = [4], new = [7] }]
        "#;
        let load = |rom: &[u8]| {
            let mut fs = crate::host::MemFs::default();
            fs.files.insert("m.toml".into(), def.as_bytes().to_vec());
            fs.files.insert("a.rom".into(), rom.to_vec());
            let m = build("m.toml", &fs, &Registry::new()).unwrap();
            let id = m.w.mem.find("rom").unwrap();
            m.w.mem.region(id)[..4].to_vec()
        };
        assert_eq!(load(&[1, 2, 3, 4]), [1, 9, 8, 7]);
        // one of the two differs: another ROM, left alone
        assert_eq!(load(&[1, 2, 3, 5]), [1, 2, 3, 5]);
    }

    #[test]
    fn entries_extend_those_of_an_include() {
        let mut fs = crate::host::MemFs::default();
        fs.files.insert("base.toml".into(), b"[[signal]]\nname = \"a\"\nexpr = \"1\"\n[[signal]]\nname = \"b\"\nexpr = \"a + 1\"\n".to_vec());
        fs.files.insert("m.toml".into(), b"include = [\"base.toml\"]\n[machine]\nname = \"t\"\n[[signal]]\nname = \"a\"\nextend = true\nexpr = \"5\"\n".to_vec());
        let m = build("m.toml", &fs, &Registry::new()).unwrap();
        assert_eq!((m.signal_value("a"), m.signal_value("b")), (Some(5), Some(6)));
        fs.files.insert("m.toml".into(), b"[machine]\nname = \"t\"\n[[signal]]\nname = \"c\"\nextend = true\nexpr = \"5\"\n".to_vec());
        assert!(build("m.toml", &fs, &Registry::new()).err().unwrap().contains("nothing to extend"));
        // a module, two files below
        fs.files.insert("p1.toml".into(), b"[[signal]]\nname = \"v\"\nexpr = \"in + 1\"\n".to_vec());
        fs.files.insert("p2.toml".into(), b"[[signal]]\nname = \"v\"\nexpr = \"in + 100\"\n".to_vec());
        fs.files.insert("base.toml".into(), b"[[signal]]\nname = \"a\"\nexpr = \"1\"\n[[module]]\nfile = \"p1.toml\"\nprefix = \"x\"\nconnect = { in = \"a\" }\n".to_vec());
        fs.files.insert("mid.toml".into(), b"include = [\"base.toml\"]\n".to_vec());
        fs.files.insert("m.toml".into(), b"include = [\"mid.toml\"]\n[machine]\nname = \"t\"\n[[module]]\nprefix = \"x\"\nextend = true\nfile = \"p2.toml\"\n".to_vec());
        assert_eq!(build("m.toml", &fs, &Registry::new()).unwrap().signal_value("x.v"), Some(101));
        fs.files.insert("m.toml".into(), b"include = [\"mid.toml\"]\n[machine]\nname = \"t\"\n[[module]]\nprefix = \"y\"\nextend = true\nfile = \"p2.toml\"\n".to_vec());
        assert!(build("m.toml", &fs, &Registry::new()).err().unwrap().contains("nothing to extend"));
    }

    #[test]
    fn region_file_alt() {
        let def = r#"
            [machine]
            name = "t"
            [[region]]
            name = "cg"
            size = 0x200
            files = [{ file = "a.rom", offset = 0 }, { file = "b.rom", offset = 0x100, alt = "a.rom" }]
            [[space]]
            name = "m"
            addr_bits = 9
            [[map]]
            space = "m"
            range = [0, 0x1FF]
            read = "cg"
        "#;
        let make = |files: &[(&str, u8)]| {
            let mut fs = crate::host::MemFs::default();
            fs.files.insert("m.toml".into(), def.as_bytes().to_vec());
            for (f, v) in files {
                fs.files.insert(f.to_string(), vec![*v; 0x100]);
            }
            build("m.toml", &fs, &Registry::new())
        };
        let m = make(&[("a.rom", 0x11), ("b.rom", 0x22)]).unwrap();
        assert_eq!((m.peek("m", 0), m.peek("m", 0x100)), (Some(0x11), Some(0x22)));
        // no b.rom: a.rom stands in for it
        let m = make(&[("a.rom", 0x11)]).unwrap();
        assert_eq!(m.peek("m", 0x100), Some(0x11));
        // neither: still an error
        assert!(make(&[]).is_err());
    }
}

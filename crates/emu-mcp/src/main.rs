//! emu-mcp: the emulator as an MCP (Model Context Protocol) server.
//!
//! It speaks JSON-RPC 2.0 over stdin / stdout, one message per line, and holds one
//! machine at a time. The tools start a machine, let it run, type and press keys,
//! move gamepads, take screenshots (PNG), insert and save media, change switches,
//! and read or write memory, I/O ports and device state. Nothing runs in real time:
//! emulated time only moves in `run` and in the key / typing tools.
//!
//!     emu-mcp [--machines <dir>] [--data <dir>]
//!
//! --machines  machine definitions tried before the built-in ones (default:
//!             ./machines when it exists, so a source checkout's edited definitions
//!             are used without a rebuild; their rom_dir also finds ROM/<machine>)
//! --data      the data folder (<data>/<machine>/ROM); default: EMU_DATA_DIR, else
//!             the desktop version's default (Documents/emu, ~/.local/share/emu)
//!
//! Notes from building machines go to stderr; stdout carries only the protocol.

use base64::Engine;
use emu_modules::emu_core::host::{self, key_code};
use emu_modules::emu_core::{self, DataLayout, FileSystem, Machine, MediaCmd, MS};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

const PROTOCOL: &str = "2025-06-18";

// ====================================================================== files

/// Definitions: the given folders, then the built-in files. ROMs: the data folder,
/// the definition's rom_dir next to it, then the built-in replacements.
struct Fs {
    bases: Vec<PathBuf>,
    data: Option<DataLayout>,
}

impl FileSystem for Fs {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        for b in &self.bases {
            let p = b.join(path);
            if p.is_file() {
                return std::fs::read(&p).map_err(|e| format!("{}: {}", p.display(), e));
            }
        }
        emu_modules::builtin_file(path).map(|d| d.to_vec()).ok_or_else(|| format!("{}: not found", path))
    }

    fn read_rom(&self, machine: &str, rom_dir: &str, file: &str) -> Result<Vec<u8>, String> {
        if let Some(p) = self.data.as_ref().and_then(|d| d.find_rom(machine, file)) {
            return std::fs::read(&p).map_err(|e| format!("{}: {}", p.display(), e));
        }
        let rel = if rom_dir.is_empty() { file.to_string() } else { format!("{}/{}", rom_dir.trim_end_matches('/'), file) };
        for b in &self.bases {
            let p = b.join(&rel);
            if p.is_file() {
                return std::fs::read(&p).map_err(|e| format!("{}: {}", p.display(), e));
            }
        }
        if let Some(d) = emu_modules::builtin_file(&rel).or_else(|| emu_modules::builtin_file(file)) {
            return Ok(d.to_vec());
        }
        Err(format!("ROM '{}' not found", file))
    }
}

fn default_data_dir() -> Option<PathBuf> {
    let env = |v: &str| std::env::var_os(v).filter(|x| !x.is_empty()).map(PathBuf::from);
    if let Some(d) = env("EMU_DATA_DIR") {
        return Some(d);
    }
    if cfg!(windows) {
        env("USERPROFILE").map(|h| h.join("Documents").join("emu"))
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Application Support/emu"))
    } else {
        env("XDG_DATA_HOME").or_else(|| env("HOME").map(|h| h.join(".local/share"))).map(|p| p.join("emu"))
    }
}

// ====================================================================== server

struct Server {
    machines_dir: Option<PathBuf>,
    data: Option<DataLayout>,
    m: Option<Machine>,
    /// what `start` was given, for `reset` with a rebuild
    current: String,
}

type ToolResult = Result<Vec<Value>, String>;

fn text(s: impl Into<String>) -> Value {
    json!({ "type": "text", "text": s.into() })
}

fn arg_str<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(|v| v.as_str())
}

fn arg_u64(a: &Value, k: &str) -> Option<u64> {
    a.get(k).and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(parse_num)))
}

/// 1234, 0x4D2, 4D2h, $4D2
fn parse_num(s: &str) -> Option<u64> {
    let s = s.trim();
    if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).or_else(|| s.strip_prefix('$')) {
        return u64::from_str_radix(h, 16).ok();
    }
    if let Some(h) = s.strip_suffix('h').or_else(|| s.strip_suffix('H')) {
        return u64::from_str_radix(h, 16).ok();
    }
    s.parse().ok()
}

impl Server {
    fn machine(&mut self) -> Result<&mut Machine, String> {
        self.m.as_mut().ok_or_else(|| "no machine: call start first".to_string())
    }

    /// (file system, definition file) for a machine argument: a path to a .toml, a
    /// file in the machines folder / built in ("x1turbo", "x1turbo.toml"), or a
    /// machine name ("X1turbo").
    fn locate(&self, want: &str) -> Result<(Fs, String), String> {
        let mut bases = vec![];
        let p = Path::new(want);
        if p.is_file() {
            bases.push(p.parent().map(|d| if d.as_os_str().is_empty() { PathBuf::from(".") } else { d.to_path_buf() }).unwrap_or_else(|| PathBuf::from(".")));
            bases.extend(self.machines_dir.clone());
            let file = p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
            return Ok((Fs { bases, data: self.data.clone() }, file));
        }
        bases.extend(self.machines_dir.clone());
        let file = if want.to_lowercase().ends_with(".toml") { want.to_string() } else { format!("{}.toml", want) };
        let fs = Fs { bases, data: self.data.clone() };
        if fs.read(&file).is_ok() {
            return Ok((fs, file));
        }
        for (f, name) in self.machine_list() {
            if name.eq_ignore_ascii_case(want) {
                return Ok((fs, f));
            }
        }
        Err(format!("no machine '{}' (list_machines shows them)", want))
    }

    /// (file, name): the machines folder's definitions and the built-in ones.
    fn machine_list(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = vec![];
        if let Some(d) = &self.machines_dir {
            if let Ok(rd) = std::fs::read_dir(d) {
                for e in rd.flatten() {
                    let p = e.path();
                    if p.extension().is_some_and(|x| x == "toml") {
                        if let Some(name) = std::fs::read(&p).ok().and_then(|t| emu_modules::machine_name(&t)) {
                            out.push((p.file_name().unwrap().to_string_lossy().to_string(), name));
                        }
                    }
                }
            }
        }
        for (f, name) in emu_modules::builtin_machines() {
            if !out.iter().any(|o| o.0 == f) {
                out.push((f.to_string(), name));
            }
        }
        out.sort_by(|a, b| a.1.cmp(&b.1));
        out
    }

    fn build(&mut self, want: &str) -> Result<String, String> {
        let (fs, file) = self.locate(want)?;
        let mut m = emu_core::build(&file, &fs, &emu_modules::registry())?;
        m.set_audio_rate(48000.0);
        m.reset();
        self.m = Some(m);
        self.current = want.to_string();
        Ok(file)
    }

    fn info(&mut self) -> Result<String, String> {
        let m = self.machine()?;
        let mut s = format!("machine: {}\ntime: {:.3} s\n", m.info.name, m.now() as f64 / emu_core::SEC as f64);
        for (name, hz) in m.cpus() {
            s += &format!("cpu {}: {:.4} MHz, {} cycles\n", name, hz / 1e6, m.cpu_cycles(&name).unwrap_or(0));
        }
        let spaces: Vec<&str> = m.w.spaces.iter().map(|x| x.name.as_str()).collect();
        let ios: Vec<&str> = m.w.iospaces.iter().map(|x| x.name.as_str()).collect();
        s += &format!("memory spaces: {}\nI/O spaces: {}\n", spaces.join(", "), ios.join(", "));
        for i in 0..m.w.screens.len() {
            let f = m.screen(i).unwrap();
            s += &format!("screen {}: {}x{} (aspect {:.3}), frame {}\n", i, f.width, f.height, f.aspect, f.seq);
        }
        for slot in m.media_slots() {
            let st = m.media_status(&slot.name).unwrap_or_default();
            let mut line = format!("media {} ({}, {:?}, .{}): ", slot.name, slot.info.label, slot.info.kind, slot.info.extensions.join("/."));
            line += &if st.loaded { format!("{}{}", st.name, if st.modified { " (modified)" } else { "" }) } else { "empty".into() };
            if let Some(t) = &st.tape {
                line += &format!(" [{:?}{} {:.1}/{:.1} s]", t.state, if t.moving { ", moving" } else { "" }, t.position_s, t.length_s);
            }
            s += &line;
            s += "\n";
        }
        for sw in m.switches() {
            let v = m.switch_value(&sw.name).unwrap_or(0);
            let choices: Vec<String> = sw.choices.iter().map(|(l, n)| format!("{}={}", n, l)).collect();
            s += &format!("switch {} = {} ({}; {}){}\n", sw.name, v, sw.label, choices.join(", "), if sw.reset { " [needs reset]" } else { "" });
        }
        s += &format!("character input: {}\njoysticks: {}\n", m.has_char_input(), m.joysticks());
        Ok(s)
    }

    fn screenshot(&mut self, a: &Value) -> ToolResult {
        let m = self.machine()?;
        let idx = arg_u64(a, "screen").unwrap_or(0) as usize;
        let scale = arg_u64(a, "scale").unwrap_or(1).clamp(1, 8) as usize;
        let f = m.screen(idx).ok_or("no such screen")?;
        let (w, h) = (f.width as usize / scale, f.height as usize / scale);
        if w == 0 || h == 0 {
            return Err("the screen is empty".into());
        }
        let mut rgb = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                let p = f.pixels[y * scale * f.width as usize + x * scale];
                rgb.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
            }
        }
        let mut png_data = vec![];
        {
            let mut enc = png::Encoder::new(&mut png_data, w as u32, h as u32);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            let mut wr = enc.write_header().map_err(|e| e.to_string())?;
            wr.write_image_data(&rgb).map_err(|e| e.to_string())?;
        }
        let mut note = format!("screen {}: {}x{} shown at {}x{} (aspect {:.3}), frame {}, t = {:.3} s", idx, f.width, f.height, w, h, f.aspect, f.seq, m.now() as f64 / emu_core::SEC as f64);
        if let Some(path) = arg_str(a, "path") {
            std::fs::write(path, &png_data).map_err(|e| format!("{}: {}", path, e))?;
            note += &format!("; saved to {}", path);
        }
        Ok(vec![text(note), json!({ "type": "image", "data": base64::engine::general_purpose::STANDARD.encode(&png_data), "mimeType": "image/png" })])
    }

    /// Optionally a screenshot after an action.
    fn with_shot(&mut self, a: &Value, mut out: Vec<Value>) -> ToolResult {
        if a.get("screenshot").and_then(|v| v.as_bool()).unwrap_or(false) {
            out.extend(self.screenshot(a)?);
        }
        Ok(out)
    }

    fn key_names(a: &Value) -> Result<Vec<host::KeyCode>, String> {
        let names: Vec<String> = match a.get("keys") {
            Some(Value::Array(v)) => v.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect(),
            Some(Value::String(s)) => s.split('+').map(|x| x.trim().to_string()).collect(),
            _ => return Err("keys: a list of key names (KeyA, Digit1, Enter, ShiftLeft, F1...)".into()),
        };
        names.iter().map(|n| key_code(n).ok_or_else(|| format!("unknown key '{}'", n))).collect()
    }

    fn call(&mut self, name: &str, a: &Value) -> ToolResult {
        match name {
            "list_machines" => {
                let lines: Vec<String> = self.machine_list().into_iter().map(|(f, n)| format!("{} ({})", n, f)).collect();
                Ok(vec![text(lines.join("\n"))])
            }
            "start" => {
                let want = arg_str(a, "machine").ok_or("machine: a name, file or path")?.to_string();
                let file = self.build(&want)?;
                if let Some(Value::Object(sw)) = a.get("switches") {
                    let m = self.machine()?;
                    for (k, v) in sw {
                        let v = v.as_u64().ok_or_else(|| format!("switch {}: a number", k))? as u32;
                        m.set_switch(k, v)?;
                    }
                    m.reset();
                }
                if let Some(Value::Object(media)) = a.get("media") {
                    for (slot, path) in media {
                        let path = path.as_str().ok_or("media: slot = path")?;
                        let data = std::fs::read(path).map_err(|e| format!("{}: {}", path, e))?;
                        let fname = Path::new(path).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
                        self.machine()?.insert_media(slot, data, &fname)?;
                    }
                }
                let info = self.info()?;
                self.with_shot(a, vec![text(format!("started {}\n{}", file, info))])
            }
            "reset" => {
                if a.get("rebuild").and_then(|v| v.as_bool()).unwrap_or(false) {
                    let want = self.current.clone();
                    self.build(&want)?;
                } else {
                    self.machine()?.reset();
                }
                self.with_shot(a, vec![text("reset")])
            }
            "info" => Ok(vec![text(self.info()?)]),
            "run" => {
                let ms = arg_u64(a, "ms").ok_or("ms: how long to run (emulated milliseconds)")?.min(600_000);
                let m = self.machine()?;
                m.run_for(ms * MS);
                let t = m.now() as f64 / emu_core::SEC as f64;
                self.with_shot(a, vec![text(format!("ran {} ms; t = {:.3} s", ms, t))])
            }
            "screenshot" => self.screenshot(a),
            "type_text" => {
                let s = arg_str(a, "text").ok_or("text: what to type")?.to_string();
                let hold = arg_u64(a, "hold_ms").unwrap_or(50) * MS;
                let gap = arg_u64(a, "gap_ms").unwrap_or(50) * MS;
                let m = self.machine()?;
                let any = key_code("KeyA").unwrap();
                let mut skipped = String::new();
                for c in s.chars() {
                    let special = match c {
                        '\n' | '\r' => Some("Enter"),
                        '\t' => Some("Tab"),
                        '\u{8}' => Some("Backspace"),
                        '\u{1b}' => Some("Escape"),
                        _ => None,
                    };
                    if let Some(k) = special {
                        let k = key_code(k).unwrap();
                        m.key_event(k, true);
                        m.run_for(hold);
                        m.key_event(k, false);
                    } else if m.has_char_input() {
                        m.char_event(any, Some(c), true);
                        m.run_for(hold);
                        m.char_event(any, None, false);
                    } else {
                        // by position: letters, digits and space
                        let k = match c {
                            'a'..='z' | 'A'..='Z' => key_code(&format!("Key{}", c.to_ascii_uppercase())),
                            '0'..='9' => key_code(&format!("Digit{}", c)),
                            ' ' => key_code("Space"),
                            _ => None,
                        };
                        let Some(k) = k else {
                            skipped.push(c);
                            continue;
                        };
                        m.key_event(k, true);
                        m.run_for(hold);
                        m.key_event(k, false);
                    }
                    m.run_for(gap);
                }
                let mut msg = format!("typed {} characters", s.chars().count());
                if !skipped.is_empty() {
                    msg += &format!("; skipped (no character input on this machine): {:?}", skipped);
                }
                self.with_shot(a, vec![text(msg)])
            }
            "key" => {
                let keys = Self::key_names(a)?;
                let action = arg_str(a, "action").unwrap_or("tap");
                let hold = arg_u64(a, "hold_ms").unwrap_or(80) * MS;
                let m = self.machine()?;
                match action {
                    "down" => keys.iter().for_each(|k| m.key_event(*k, true)),
                    "up" => keys.iter().rev().for_each(|k| m.key_event(*k, false)),
                    "tap" => {
                        for k in &keys {
                            m.key_event(*k, true);
                            m.run_for(MS);
                        }
                        m.run_for(hold);
                        for k in keys.iter().rev() {
                            m.key_event(*k, false);
                            m.run_for(MS);
                        }
                        m.run_for(hold);
                    }
                    _ => return Err("action: tap, down or up".into()),
                }
                self.with_shot(a, vec![text(format!("{} {}", action, keys.len()))])
            }
            "pad" => {
                let pad = arg_u64(a, "pad").unwrap_or(0) as u32;
                let mut state = 0u32;
                if let Some(Value::Array(b)) = a.get("buttons") {
                    for x in b {
                        let n = x.as_str().unwrap_or("");
                        state |= match n {
                            "up" => host::PAD_UP,
                            "down" => host::PAD_DOWN,
                            "left" => host::PAD_LEFT,
                            "right" => host::PAD_RIGHT,
                            "a" => host::PAD_B0,
                            "b" => host::PAD_B0 << 1,
                            _ => match n.strip_prefix('b').and_then(|d| d.parse::<u32>().ok()) {
                                Some(i) if (i as usize) < host::PAD_BUTTONS => host::PAD_B0 << i,
                                _ => return Err(format!("unknown button '{}' (up, down, left, right, a, b, b0-b7)", n)),
                            },
                        };
                    }
                }
                let hold = arg_u64(a, "hold_ms");
                let m = self.machine()?;
                if !m.pad(pad, state) {
                    return Err(format!("no joystick takes pad {}", pad));
                }
                if let Some(h) = hold {
                    m.run_for(h * MS);
                    m.pad(pad, 0);
                }
                self.with_shot(a, vec![text(format!("pad {} = {:#X}{}", pad, state, if hold.is_some() { ", then released" } else { "" }))])
            }
            "media" => {
                let action = arg_str(a, "action").unwrap_or("list");
                let m = self.machine()?;
                let slot = || arg_str(a, "slot").ok_or("slot: a media slot (info lists them)".to_string());
                let msg = match action {
                    "list" => {
                        let mut s = String::new();
                        for sl in m.media_slots() {
                            let st = m.media_status(&sl.name).unwrap_or_default();
                            s += &format!("{} ({}): {}\n", sl.name, sl.info.label, if st.loaded { st.name } else { "empty".into() });
                        }
                        s
                    }
                    "insert" => {
                        let path = arg_str(a, "path").ok_or("path: the image file")?;
                        let data = std::fs::read(path).map_err(|e| format!("{}: {}", path, e))?;
                        let fname = Path::new(path).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
                        m.insert_media(slot()?, data, &fname)?;
                        format!("inserted {} into {}", fname, slot()?)
                    }
                    "eject" => {
                        let data = m.eject_media(slot()?);
                        match (data, arg_str(a, "path")) {
                            (Some(d), Some(p)) => {
                                std::fs::write(p, &d).map_err(|e| format!("{}: {}", p, e))?;
                                format!("ejected; saved to {}", p)
                            }
                            _ => "ejected".into(),
                        }
                    }
                    "save" => {
                        let p = arg_str(a, "path").ok_or("path: where to write the image")?;
                        let d = m.save_media(slot()?).ok_or("nothing to save")?;
                        std::fs::write(p, &d).map_err(|e| format!("{}: {}", p, e))?;
                        format!("saved {} bytes to {}", d.len(), p)
                    }
                    "play" | "stop" | "rewind" | "record" | "blank" => {
                        let cmd = match action {
                            "play" => MediaCmd::Play,
                            "stop" => MediaCmd::Stop,
                            "rewind" => MediaCmd::Rewind,
                            "record" => MediaCmd::Record,
                            _ => MediaCmd::NewBlank,
                        };
                        m.media_command(slot()?, cmd)?;
                        format!("{} on {}", action, slot()?)
                    }
                    "select" => {
                        let i = arg_u64(a, "image").ok_or("image: the image number inside the file")? as usize;
                        m.media_command(slot()?, MediaCmd::SelectImage(i))?;
                        format!("image {} of {}", i, slot()?)
                    }
                    _ => return Err("action: list, insert, eject, save, play, stop, rewind, record, blank, select".into()),
                };
                Ok(vec![text(msg)])
            }
            "set_switch" => {
                let name = arg_str(a, "name").ok_or("name: the switch")?.to_string();
                let v = arg_u64(a, "value").ok_or("value: a number")? as u32;
                let m = self.machine()?;
                m.set_switch(&name, v)?;
                let reset = m.switches().iter().any(|s| s.name == name && s.reset);
                if reset && a.get("reset").and_then(|v| v.as_bool()).unwrap_or(true) {
                    m.reset();
                    Ok(vec![text(format!("{} = {}; reset", name, v))])
                } else {
                    Ok(vec![text(format!("{} = {}", name, v))])
                }
            }
            "read_memory" => {
                let m = self.machine()?;
                let space = arg_str(a, "space").map(|s| s.to_string()).or_else(|| m.w.spaces.first().map(|s| s.name.clone())).ok_or("no memory space")?;
                let addr = arg_u64(a, "addr").ok_or("addr")? as u32;
                let len = arg_u64(a, "length").unwrap_or(256).min(0x10000) as u32;
                let side_effects = a.get("side_effects").and_then(|v| v.as_bool()).unwrap_or(false);
                let mut bytes = vec![];
                for i in 0..len {
                    let v = if side_effects { m.mem_read(&space, addr + i) } else { m.peek(&space, addr + i) };
                    bytes.push(v.ok_or_else(|| format!("no space '{}'", space))?);
                }
                Ok(vec![text(hexdump(addr, &bytes))])
            }
            "write_memory" => {
                let m = self.machine()?;
                let space = arg_str(a, "space").map(|s| s.to_string()).or_else(|| m.w.spaces.first().map(|s| s.name.clone())).ok_or("no memory space")?;
                let addr = arg_u64(a, "addr").ok_or("addr")? as u32;
                let bytes = parse_bytes(a.get("bytes").ok_or("bytes: hex string or list")?)?;
                for (i, b) in bytes.iter().enumerate() {
                    m.mem_write(&space, addr + i as u32, *b).ok_or_else(|| format!("no space '{}'", space))?;
                }
                Ok(vec![text(format!("wrote {} bytes at {:04X}", bytes.len(), addr))])
            }
            "io" => {
                let m = self.machine()?;
                let space = arg_str(a, "iospace").map(|s| s.to_string()).or_else(|| m.w.iospaces.first().map(|s| s.name.clone())).ok_or("no I/O space")?;
                let port = arg_u64(a, "port").ok_or("port")? as u32;
                match arg_u64(a, "value") {
                    Some(v) => {
                        m.io_write(&space, port, v as u8).ok_or_else(|| format!("no I/O space '{}'", space))?;
                        Ok(vec![text(format!("OUT {:04X} <- {:02X}", port, v))])
                    }
                    None => {
                        let v = m.io_read(&space, port).ok_or_else(|| format!("no I/O space '{}'", space))?;
                        Ok(vec![text(format!("IN {:04X} -> {:02X}", port, v))])
                    }
                }
            }
            "devices" => {
                let m = self.machine()?;
                let want = arg_str(a, "name");
                let mut names: Vec<(&String, &u32)> = m.dev_ids.iter().collect();
                names.sort_by_key(|(_, id)| **id);
                let mut s = String::new();
                for (n, id) in names {
                    if want.is_some_and(|w| w != n) {
                        continue;
                    }
                    let st = m.devs[*id as usize].borrow().debug_state();
                    s += &format!("{}: {}\n", n, if st.is_empty() { "-" } else { &st });
                }
                if s.is_empty() {
                    return Err("no such device".into());
                }
                Ok(vec![text(s)])
            }
            "query" => {
                let m = self.machine()?;
                let dev = arg_str(a, "device").ok_or("device")?;
                let key = arg_str(a, "key").ok_or("key")?;
                let id = m.device_id(dev).ok_or("no such device")?;
                let v = m.devs[id as usize].borrow().query(key);
                Ok(vec![text(match v {
                    Some(v) => format!("{} {} = {} ({:#X})", dev, key, v, v),
                    None => format!("{} has no '{}'", dev, key),
                })])
            }
            "signal" => {
                let m = self.machine()?;
                let n = arg_str(a, "name").ok_or("name")?;
                Ok(vec![text(match m.signal_value(n) {
                    Some(v) => format!("{} = {} ({:#X})", n, v, v),
                    None => format!("no signal '{}'", n),
                })])
            }
            _ => Err(format!("unknown tool '{}'", name)),
        }
    }
}

fn hexdump(addr: u32, bytes: &[u8]) -> String {
    let mut s = String::new();
    for (i, chunk) in bytes.chunks(16).enumerate() {
        let hex: Vec<String> = chunk.iter().map(|b| format!("{:02X}", b)).collect();
        let asc: String = chunk.iter().map(|&b| if (0x20..0x7F).contains(&b) { b as char } else { '.' }).collect();
        s += &format!("{:04X}: {:<47}  {}\n", addr as usize + i * 16, hex.join(" "), asc);
    }
    s
}

fn parse_bytes(v: &Value) -> Result<Vec<u8>, String> {
    match v {
        Value::String(s) => {
            let h: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
            if h.len() % 2 != 0 {
                return Err("bytes: an even number of hex digits".into());
            }
            (0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16).map_err(|e| e.to_string())).collect()
        }
        Value::Array(a) => a.iter().map(|x| x.as_u64().filter(|n| *n < 256).map(|n| n as u8).ok_or("bytes: numbers 0-255".to_string())).collect(),
        _ => Err("bytes: hex string or list".into()),
    }
}

// ====================================================================== tools

fn tools() -> Value {
    let shot = json!({ "type": "boolean", "description": "also return a screenshot afterwards" });
    let t = |name: &str, desc: &str, props: Value, required: &[&str]| {
        json!({ "name": name, "description": desc, "inputSchema": { "type": "object", "properties": props, "required": required } })
    };
    json!([
        t("list_machines", "The machines that can be started: name (definition file).", json!({}), &[]),
        t("start", "Build and power on a machine (replacing the current one). ROMs come from the data folder, the definition's rom_dir (ROM/<machine> in a source checkout) or the built-in replacements.",
          json!({ "machine": { "type": "string", "description": "machine name (X1turbo), file (x1turbo.toml) or a path to a definition" },
                  "switches": { "type": "object", "description": "switch name -> value, set before power on" },
                  "media": { "type": "object", "description": "slot -> image path, inserted at power on (e.g. {\"fdd0\": \"C:/disks/game.d88\"})" },
                  "screenshot": shot }), &["machine"]),
        t("reset", "Reset the machine (rebuild: re-read the definition and ROMs, media removed).", json!({ "rebuild": { "type": "boolean" }, "screenshot": shot }), &[]),
        t("info", "The machine's state: time, CPUs, memory and I/O spaces, screens, media slots, switches.", json!({}), &[]),
        t("run", "Let the machine run for some emulated time (nothing runs between calls).", json!({ "ms": { "type": "integer", "description": "emulated milliseconds (up to 600000)" }, "screenshot": shot }), &["ms"]),
        t("screenshot", "The screen as a PNG image.", json!({ "screen": { "type": "integer" }, "scale": { "type": "integer", "description": "shrink by this factor (1-8)" }, "path": { "type": "string", "description": "also save the PNG here" } }), &[]),
        t("type_text", "Type text as characters (\\n = RETURN, \\t = TAB); the machine runs while keys are held and between them.",
          json!({ "text": { "type": "string" }, "hold_ms": { "type": "integer", "description": "default 50" }, "gap_ms": { "type": "integer", "description": "default 50" }, "screenshot": shot }), &["text"]),
        t("key", "Press keys by position (host key names: KeyA, Digit1, Enter, Space, ShiftLeft, ControlLeft, AltLeft, F1, ArrowUp, Numpad5...). tap: press together, hold, release.",
          json!({ "keys": { "description": "key names: a list, or one string joined with +", "type": ["array", "string"], "items": { "type": "string" } },
                  "action": { "type": "string", "enum": ["tap", "down", "up"] }, "hold_ms": { "type": "integer", "description": "tap: held this long (default 80)" }, "screenshot": shot }), &["keys"]),
        t("pad", "Set a gamepad's buttons (up, down, left, right, a, b, b0-b7); with hold_ms they are released after that time.",
          json!({ "pad": { "type": "integer" }, "buttons": { "type": "array", "items": { "type": "string" } }, "hold_ms": { "type": "integer" }, "screenshot": shot }), &["buttons"]),
        t("media", "Media slots: list, insert (path), eject (path: save there), save (path), play / stop / rewind / record (tapes), blank (a blank medium), select (image number in a multi-image file).",
          json!({ "action": { "type": "string" }, "slot": { "type": "string" }, "path": { "type": "string" }, "image": { "type": "integer" } }), &["action"]),
        t("set_switch", "Change a switch (info lists them); switches that are read at power on reset the machine unless reset = false.",
          json!({ "name": { "type": "string" }, "value": { "type": "integer" }, "reset": { "type": "boolean" } }), &["name", "value"]),
        t("read_memory", "Hex dump of a memory space (default: the first). Without side_effects it peeks (no device reacts).",
          json!({ "space": { "type": "string" }, "addr": { "type": ["integer", "string"], "description": "number or hex (0x8000, 8000h)" }, "length": { "type": "integer", "description": "default 256" }, "side_effects": { "type": "boolean" } }), &["addr"]),
        t("write_memory", "Write bytes into a memory space as the CPU would.",
          json!({ "space": { "type": "string" }, "addr": { "type": ["integer", "string"] }, "bytes": { "type": ["string", "array"], "description": "hex string (\"3E 01 C9\") or numbers" } }), &["addr", "bytes"]),
        t("io", "Read an I/O port, or write it when value is given (as the CPU would: devices react).",
          json!({ "iospace": { "type": "string" }, "port": { "type": ["integer", "string"] }, "value": { "type": ["integer", "string"] } }), &["port"]),
        t("devices", "Each device's internal state (registers and so on), or one device's.", json!({ "name": { "type": "string" } }), &[]),
        t("query", "A device's query value (e.g. x1_video crtc9, z80dma count).", json!({ "device": { "type": "string" }, "key": { "type": "string" } }), &["device", "key"]),
        t("signal", "The value of a signal of the definition (a latch, a device output).", json!({ "name": { "type": "string" } }), &["name"]),
    ])
}

// ====================================================================== protocol

fn handle(srv: &mut Server, req: &Value) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let result = match method {
        "initialize" => {
            let ver = req.pointer("/params/protocolVersion").and_then(|v| v.as_str()).unwrap_or(PROTOCOL);
            Ok(json!({
                "protocolVersion": ver,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "emu", "version": env!("CARGO_PKG_VERSION") },
                "instructions": "Retro PC emulator. list_machines, then start a machine (with media), run it for emulated milliseconds, type_text / key, and take screenshots. read_memory / io / devices inspect it. Emulated time only moves inside run, type_text, key and pad."
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => {
            let name = req.pointer("/params/name").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let args = req.pointer("/params/arguments").cloned().unwrap_or(json!({}));
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| srv.call(&name, &args)));
            Ok(match r {
                Ok(Ok(content)) => json!({ "content": content, "isError": false }),
                Ok(Err(e)) => json!({ "content": [text(e)], "isError": true }),
                Err(p) => {
                    srv.m = None;
                    let msg = p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                    json!({ "content": [text(format!("the emulator panicked ({}); the machine was dropped, start it again", msg))], "isError": true })
                }
            })
        }
        m if m.starts_with("notifications/") => return None,
        _ => Err(json!({ "code": -32601, "message": format!("unknown method '{}'", method) })),
    };
    let id = id?;
    Some(match result {
        Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
        Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": e }),
    })
}

fn main() {
    let mut machines_dir: Option<PathBuf> = Some(PathBuf::from("machines")).filter(|p| p.is_dir());
    let mut data_dir = default_data_dir();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--machines" => machines_dir = args.next().map(PathBuf::from),
            "--data" => data_dir = args.next().map(PathBuf::from),
            "--help" | "-h" => {
                eprintln!("emu-mcp [--machines <dir>] [--data <dir>]: the emulator as an MCP server on stdin / stdout");
                return;
            }
            _ => {
                eprintln!("emu-mcp: unknown argument '{}'", a);
                std::process::exit(2);
            }
        }
    }
    let mut srv = Server { machines_dir, data: data_dir.map(DataLayout::new), m: None, current: String::new() };
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(Value::Array(batch)) => {
                let r: Vec<Value> = batch.iter().filter_map(|q| handle(&mut srv, q)).collect();
                if r.is_empty() { None } else { Some(Value::Array(r)) }
            }
            Ok(req) => handle(&mut srv, &req),
            Err(e) => Some(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": e.to_string() } })),
        };
        if let Some(r) = reply {
            let _ = writeln!(out, "{}", r);
            let _ = out.flush();
        }
    }
}

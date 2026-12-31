//! emu-mcp: the emulator as an MCP (Model Context Protocol) server.
//!
//! It speaks JSON-RPC 2.0 over stdin / stdout, one message per line, and holds one
//! machine at a time. The tools start a machine, let it run, type and press keys,
//! move gamepads, take screenshots (PNG), record the sound (WAV), insert and save media, change switches,
//! and read or write memory, I/O ports and device state. Nothing runs in real time:
//! emulated time only moves in `run`, `step` and the key / typing tools.
//!
//! It also drives the target debugger (`debug`, `registers`, `disassemble`,
//! `breakpoint`, `step`) and takes snapshots of the whole machine (`state`), so a
//! session can be checkpointed and put back exactly where it was.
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

mod audio;
mod typing;

use base64::Engine;
use emu_modules::emu_core::host::{self, key_code};
use emu_modules::emu_core::{self, Bp, BpKind, DataLayout, FileSystem, Machine, MediaCmd, StateHeader, StepAction, MS};
use serde_json::{json, Value};
use std::collections::HashMap;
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
    /// snapshots kept in memory, as checkpoints to come back to
    slots: HashMap<String, Vec<u8>>,
    /// keys that `key` holds down
    keys_down: Vec<host::KeyCode>,
    /// the sound going into a file, and the file of the last one
    rec: Option<audio::Recording>,
    last_wav: Option<PathBuf>,
}

type ToolResult = Result<Vec<Value>, String>;

fn text(s: impl Into<String>) -> Value {
    json!({ "type": "text", "text": s.into() })
}

fn arg_str<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(|v| v.as_str())
}

fn arg_f64(a: &Value, k: &str) -> Option<f64> {
    a.get(k).and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())))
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

    /// The machine, and the recording that its sound goes to while it runs: tools that
    /// move emulated time do it with `audio::run_for`.
    fn runner(&mut self) -> Result<(&mut Machine, &mut Option<audio::Recording>), String> {
        let m = self.m.as_mut().ok_or("no machine: call start first")?;
        Ok((m, &mut self.rec))
    }

    /// Finish the recording, with a line saying so, or nothing when there is none.
    fn end_recording(&mut self) -> String {
        let Some(mut r) = self.rec.take() else { return String::new() };
        if let Err(e) = r.sync() {
            r.failed.get_or_insert(e);
        }
        self.last_wav = Some(r.path.clone());
        format!("finished {}\n", audio::progress(&r))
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
        self.keys_down.clear();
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
        if m.debug_active() {
            s += &format!("debugger: on, machine {}, {} breakpoint(s)\n", held(m), m.debug().bps.len());
        }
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

    /// After an action: how far the recording is, and optionally a screenshot.
    fn with_shot(&mut self, a: &Value, mut out: Vec<Value>) -> ToolResult {
        if let Some(r) = &self.rec {
            out.push(text(audio::progress(r)));
        }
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

    /// Which executing device a tool means: an index, or a device name.
    fn cpu_of(&mut self, a: &Value) -> Result<usize, String> {
        let m = self.machine()?;
        let n = m.cpu_count();
        if n == 0 {
            return Err("this machine has no processor the debugger can follow".into());
        }
        let want = match a.get("cpu") {
            None | Some(Value::Null) => return Ok(0),
            Some(Value::String(s)) => s.clone(),
            Some(v) => v.to_string(),
        };
        if let Some(i) = want.parse::<usize>().ok().filter(|i| *i < n) {
            return Ok(i);
        }
        if let Some(i) = (0..n).find(|i| m.cpu_name(*i).is_some_and(|x| x.eq_ignore_ascii_case(&want))) {
            return Ok(i);
        }
        let all: Vec<&str> = (0..n).filter_map(|i| m.cpu_name(i)).collect();
        Err(format!("no processor '{}' (this machine has: {})", want, all.join(", ")))
    }

    /// Breakpoints and stepping only mean anything while the debugger is on, so
    /// the tools that need it switch it on; true when this call did.
    fn debug_on(&mut self) -> Result<bool, String> {
        let m = self.machine()?;
        if m.debug_active() {
            return Ok(false);
        }
        m.set_debug_active(true);
        Ok(true)
    }

    /// Tools that move emulated time let a stopped machine go again, with a line
    /// saying so: while a breakpoint holds it, they would quietly do nothing.
    fn thaw(&mut self) -> Result<String, String> {
        let m = self.machine()?;
        if m.debug_stopped() {
            m.debug_resume();
            return Ok("the debugger had stopped the machine; it is running again\n".to_string());
        }
        Ok(String::new())
    }

    /// The debugger in words: on or off, where every processor is, and the
    /// breakpoints.
    fn debug_status(&mut self) -> Result<String, String> {
        let m = self.machine()?;
        let mut s = format!(
            "debugger: {}, machine {}\nt = {:.6} s\n",
            if m.debug_active() { "on" } else { "off" },
            held(m),
            m.now() as f64 / emu_core::SEC as f64
        );
        if m.debug_active() && m.debug().keep_history {
            s += "recent program counters: kept\n";
        }
        for i in 0..m.cpu_count() {
            s += &at(m, i);
            s += "\n";
        }
        s += &bps_text(m);
        Ok(s)
    }

    /// Where a snapshot file is: a bare name belongs to the machine's STATE
    /// folder, anything with a directory in it is taken as given.
    fn state_path(&mut self, name: &str, make: bool) -> Result<PathBuf, String> {
        let p = Path::new(name);
        if p.is_absolute() || p.components().count() > 1 {
            return Ok(p.to_path_buf());
        }
        let machine = self.machine()?.info.name.clone();
        let dir = self.data.as_ref().ok_or("no data folder: give a path with a directory in it")?.state_dir(&machine);
        if make {
            std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {}", dir.display(), e))?;
        }
        let file = if name.contains('.') { name.to_string() } else { format!("{}.emustate", name) };
        Ok(dir.join(file))
    }

    /// The snapshot a tool is pointed at: a file, or a slot kept in memory.
    fn state_data(&mut self, path: Option<&str>, slot: Option<&str>) -> Result<(Vec<u8>, String), String> {
        match path {
            Some(p) => {
                let file = self.state_path(p, false)?;
                let d = std::fs::read(&file).map_err(|e| format!("{}: {}", file.display(), e))?;
                Ok((d, file.display().to_string()))
            }
            None => {
                let name = slot.unwrap_or("default");
                let d = self.slots.get(name).cloned().ok_or_else(|| format!("no slot '{}' (state action = list shows them)", name))?;
                Ok((d, format!("slot '{}'", name)))
            }
        }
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
                let ended = self.end_recording();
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
                        if read_only(path) {
                            self.machine()?.protect_all_images(slot)?;
                        }
                    }
                }
                let info = self.info()?;
                self.with_shot(a, vec![text(format!("started {}\n{}{}", file, ended, info))])
            }
            "reset" => {
                let mut go = self.thaw()?;
                if a.get("rebuild").and_then(|v| v.as_bool()).unwrap_or(false) {
                    let want = self.current.clone();
                    self.build(&want)?;
                    go += &self.end_recording();
                } else if let Some(k) = arg_str(a, "boot_key") {
                    let m = self.machine()?;
                    let name = |b: &str| b.split(':').next().unwrap_or("").to_string();
                    let names: Vec<String> = m.boot_keys().iter().map(|b| name(&b.label)).collect();
                    let i = names.iter().position(|n| n.eq_ignore_ascii_case(k)).ok_or_else(|| format!("no boot key '{}' (this machine has: {})", k, if names.is_empty() { "none".into() } else { names.join(", ") }))?;
                    m.reset_with_boot_key(i, &[]);
                    let label = m.boot_keys()[i].label.clone();
                    return self.with_shot(a, vec![text(format!("{}reset, holding {}", go, label))]);
                } else {
                    self.machine()?.reset();
                }
                self.with_shot(a, vec![text(format!("{}reset", go))])
            }
            "info" => Ok(vec![text(self.info()?)]),
            "run" => {
                let ms = arg_u64(a, "ms").ok_or("ms: how long to run (emulated milliseconds)")?.min(600_000);
                let go = self.thaw()?;
                let (m, rec) = self.runner()?;
                let t0 = m.now();
                audio::run_for(m, rec, ms * MS);
                let t = m.now() as f64 / emu_core::SEC as f64;
                // a breakpoint may have cut the run short
                let mut msg = if m.debug_stopped() {
                    let mut s = format!("{}; ran {:.3} of {} ms; t = {:.6} s\n", held(m), (m.now() - t0) as f64 / MS as f64, ms, t);
                    for i in 0..m.cpu_count() {
                        s += &at(m, i);
                        s += "\n";
                    }
                    s
                } else {
                    format!("ran {} ms; t = {:.3} s", ms, t)
                };
                msg.insert_str(0, &go);
                self.with_shot(a, vec![text(msg)])
            }
            "screenshot" => self.screenshot(a),
            "audio" => {
                let path = arg_str(a, "path").map(PathBuf::from);
                let part = audio::Part { from: arg_f64(a, "from"), to: arg_f64(a, "to"), interval_ms: arg_u64(a, "interval_ms") };
                let msg = match arg_str(a, "action").unwrap_or("status") {
                    "status" => match (&self.rec, &self.last_wav) {
                        (Some(r), _) => audio::progress(r),
                        (None, Some(p)) => format!("not recording; the last one is {}", p.display()),
                        (None, None) => "not recording".into(),
                    },
                    "start" => {
                        let path = path.ok_or("path: the WAV file to write")?;
                        if let Some(r) = &self.rec {
                            return Err(format!("already {}; stop it first", audio::progress(r)));
                        }
                        let r = audio::Recording::start(&path, self.machine()?)?;
                        let msg = audio::progress(&r);
                        self.rec = Some(r);
                        msg
                    }
                    "stop" => {
                        if self.rec.is_none() {
                            return Err("not recording".into());
                        }
                        let ended = self.end_recording();
                        let file = self.last_wav.clone().unwrap_or_default();
                        // (the recording is safe, whatever is wrong with the part asked for)
                        ended + &audio::report(&file, &part).unwrap_or_else(|e| format!("no summary: {}\n", e))
                    }
                    "analyze" => {
                        if let Some(r) = &mut self.rec {
                            r.sync()?;
                        }
                        let file = path.or_else(|| self.rec.as_ref().map(|r| r.path.clone())).or_else(|| self.last_wav.clone());
                        audio::report(&file.ok_or("path: a WAV file (nothing was recorded yet)")?, &part)?
                    }
                    _ => return Err("action: status, start, stop or analyze".into()),
                };
                Ok(vec![text(msg)])
            }
            "type_text" => {
                let s = arg_str(a, "text").ok_or("text: what to type")?.to_string();
                let go = self.thaw()?;
                let hold = arg_u64(a, "hold_ms").unwrap_or(50) * MS;
                let gap = arg_u64(a, "gap_ms").unwrap_or(50) * MS;
                let keys_down = self.keys_down.clone();
                let (m, rec) = self.runner()?;
                let r = typing::type_text(m, rec, &keys_down, &s, hold, gap);
                let mut msg = format!("{}typed {} characters", go, r.count);
                if !r.skipped.is_empty() {
                    msg += &format!("; skipped (this machine's keyboard cannot type them{}): {:?}", if r.kana_stuck { ", or its kana key does nothing now" } else { "" }, r.skipped);
                }
                if m.debug_stopped() {
                    msg += &format!("; the debugger stopped the machine part-way ({}), so the rest went in with time frozen", held(m));
                }
                self.with_shot(a, vec![text(msg)])
            }
            "key" => {
                let keys = Self::key_names(a)?;
                let action = arg_str(a, "action").unwrap_or("tap");
                let hold = arg_u64(a, "hold_ms").unwrap_or(80) * MS;
                let go = self.thaw()?;
                self.keys_down.retain(|k| !keys.contains(k));
                if action == "down" {
                    self.keys_down.extend(&keys);
                }
                let (m, rec) = self.runner()?;
                match action {
                    "down" => keys.iter().for_each(|k| m.key_event(*k, true)),
                    "up" => keys.iter().rev().for_each(|k| m.key_event(*k, false)),
                    "tap" => {
                        for k in &keys {
                            m.key_event(*k, true);
                            audio::run_for(m, rec, MS);
                        }
                        audio::run_for(m, rec, hold);
                        for k in keys.iter().rev() {
                            m.key_event(*k, false);
                            audio::run_for(m, rec, MS);
                        }
                        audio::run_for(m, rec, hold);
                    }
                    _ => return Err("action: tap, down or up".into()),
                }
                self.with_shot(a, vec![text(format!("{}{} {}", go, action, keys.len()))])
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
                let go = self.thaw()?;
                let (m, rec) = self.runner()?;
                if !m.pad(pad, state) {
                    return Err(format!("no joystick takes pad {}", pad));
                }
                if let Some(h) = hold {
                    audio::run_for(m, rec, h * MS);
                    m.pad(pad, 0);
                }
                self.with_shot(a, vec![text(format!("{}pad {} = {:#X}{}", go, pad, state, if hold.is_some() { ", then released" } else { "" }))])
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
                            let what = if st.loaded { format!("{}{}", st.name, media_flags(&st)) } else { "empty".into() };
                            let sizes = m.media_blank_sizes(&sl.name);
                            let sizes = if sizes.is_empty() { String::new() } else { format!(" [new: {} MB]", sizes.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(" / ")) };
                            s += &format!("{} ({}): {}{}\n", sl.name, sl.info.label, what, sizes);
                        }
                        s
                    }
                    "insert" => {
                        let path = arg_str(a, "path").ok_or("path: the image file")?;
                        let data = std::fs::read(path).map_err(|e| format!("{}: {}", path, e))?;
                        let fname = Path::new(path).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
                        m.insert_media(slot()?, data, &fname)?;
                        // a read-only file goes in write-protected; protect = true/false decides it
                        let protect = a.get("protect").and_then(|v| v.as_bool()).unwrap_or_else(|| read_only(path));
                        if protect {
                            m.protect_all_images(slot()?)?;
                        }
                        format!("inserted {} into {}{}", fname, slot()?, if protect { " (write-protected)" } else { "" })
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
                            _ => match arg_u64(a, "size") {
                                Some(mb) => MediaCmd::NewHardDisk(mb as u32),
                                None => MediaCmd::NewBlank,
                            },
                        };
                        m.media_command(slot()?, cmd)?;
                        format!("{} on {}", action, slot()?)
                    }
                    "select" => {
                        let i = arg_u64(a, "image").ok_or("image: the image number inside the file")? as usize;
                        m.media_command(slot()?, MediaCmd::SelectImage(i))?;
                        format!("image {} of {}", i, slot()?)
                    }
                    "protect" | "unprotect" => {
                        m.media_command(slot()?, MediaCmd::WriteProtect(action == "protect"))?;
                        let st = m.media_status(slot()?).unwrap_or_default();
                        if !st.loaded {
                            return Err(format!("{}: no media", slot()?));
                        }
                        format!("{}: {}", slot()?, if st.write_protected { "write-protected" } else { "writable" })
                    }
                    "status" => {
                        let st = m.media_status(slot()?).ok_or_else(|| format!("no media slot '{}'", slot().unwrap_or_default()))?;
                        if st.loaded {
                            let mut s = format!("{}: {}{}", slot()?, st.name, media_flags(&st));
                            if st.images.len() > 1 {
                                s += &format!("; image {} of {}", st.current_image, st.images.join(", "));
                            }
                            s
                        } else {
                            format!("{}: empty", slot()?)
                        }
                    }
                    _ => return Err("action: list, status, insert, eject, save, play, stop, rewind, record, blank, select, protect, unprotect".into()),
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
            // --------------------------------------------------------- debugger
            "debug" => {
                match arg_str(a, "action").unwrap_or("status") {
                    "status" => {}
                    "on" => {
                        self.machine()?.set_debug_active(true);
                    }
                    "off" => {
                        self.machine()?.set_debug_active(false);
                    }
                    "break" => {
                        self.debug_on()?;
                        self.machine()?.debug_break();
                    }
                    "resume" => {
                        self.machine()?.debug_resume();
                    }
                    "history" => {
                        let on = a.get("value").and_then(|v| v.as_bool()).unwrap_or(true);
                        self.debug_on()?;
                        self.machine()?.debug_mut().keep_history = on;
                    }
                    _ => return Err("action: status, on, off, break, resume or history".into()),
                }
                let s = self.debug_status()?;
                self.with_shot(a, vec![text(s)])
            }
            "registers" => {
                let cpu = self.cpu_of(a)?;
                let mut set: Vec<(String, u32)> = vec![];
                if let Some(Value::Object(o)) = a.get("set") {
                    for (k, v) in o {
                        let n = v.as_u64().or_else(|| v.as_str().and_then(parse_num)).ok_or_else(|| format!("register {}: a number", k))?;
                        set.push((k.clone(), n as u32));
                    }
                }
                let depth = arg_u64(a, "stack").unwrap_or(8).min(64) as usize;
                let m = self.machine()?;
                for (k, v) in set {
                    if !m.set_cpu_reg(cpu, &k, v) {
                        let have: Vec<&str> = m.cpu_view(cpu).map(|v| v.regs.iter().map(|r| r.name).collect()).unwrap_or_default();
                        return Err(format!("no register '{}' (this processor has: {})", k, have.join(", ")));
                    }
                }
                let w = m.cpu_view(cpu).map(|v| (v.addr_bits as usize).div_ceil(4)).unwrap_or(4);
                let mut s = format!("{}\n{}\n", at(m, cpu), regs_text(m, cpu));
                if depth > 0 {
                    let items: Vec<String> = m.cpu_stack(cpu, depth).into_iter().map(|(p, v)| format!("{:0w$X}={:0w$X}", p, v, w = w)).collect();
                    s += &format!("stack  {}\n", items.join("  "));
                }
                let h = m.cpu_history(cpu);
                let keep = arg_u64(a, "history").unwrap_or(24).min(256) as usize;
                if !h.is_empty() && keep > 0 {
                    let tail = &h[h.len().saturating_sub(keep)..];
                    let more = if tail.len() < h.len() { format!(" (last {} of {})", tail.len(), h.len()) } else { String::new() };
                    s += &format!("recent PCs{}  {}\n", more, tail.iter().map(|p| format!("{:0w$X}", p, w = w)).collect::<Vec<_>>().join(" "));
                }
                Ok(vec![text(s)])
            }
            "disassemble" => {
                let cpu = self.cpu_of(a)?;
                let count = arg_u64(a, "count").unwrap_or(16).clamp(1, 512) as usize;
                let back = arg_u64(a, "back").unwrap_or(0).min(64) as u32;
                let m = self.machine()?;
                let addr = match arg_u64(a, "addr") {
                    Some(x) => x as u32,
                    None => m.cpu_view(cpu).map(|v| v.pc).unwrap_or(0),
                };
                let start = if back > 0 { m.disasm_start(cpu, addr, back) } else { addr };
                Ok(vec![text(disasm_text(m, cpu, start, count + back as usize))])
            }
            "breakpoint" => {
                let action = arg_str(a, "action").unwrap_or("list").to_string();
                let mut note = String::new();
                match action.as_str() {
                    "list" => {}
                    "add" => {
                        if self.debug_on()? {
                            note += "the debugger was switched on\n";
                        }
                        let cpu = self.cpu_of(a)?;
                        let kind = match arg_str(a, "kind").unwrap_or("exec") {
                            "exec" => BpKind::Exec,
                            "read" => BpKind::Read,
                            "write" => BpKind::Write,
                            "in" => BpKind::IoRead,
                            "out" => BpKind::IoWrite,
                            k => return Err(format!("kind '{}': exec, read, write, in or out", k)),
                        };
                        let addr = arg_u64(a, "addr").ok_or("addr: the address (or port) to stop on")? as u32;
                        let len = arg_u64(a, "length").unwrap_or(1).max(1) as u32;
                        let value = match arg_u64(a, "value") {
                            Some(v) if v < 256 => Some(v as u8),
                            Some(_) => return Err("value: a byte, 0-255".into()),
                            None => None,
                        };
                        let pass = arg_u64(a, "pass").unwrap_or(0) as u32;
                        let once = a.get("once").and_then(|v| v.as_bool()).unwrap_or(false);
                        let space_name = arg_str(a, "space").map(|s| s.to_string());
                        let m = self.machine()?;
                        let space = bp_space(m, cpu, kind, space_name.as_deref())?;
                        let id = m.debug_mut().add_bp(Bp { id: 0, kind, addr, len, space, enabled: true, value, pass, once, hits: 0 });
                        note += &format!("breakpoint {} added\n", id);
                    }
                    "remove" => {
                        let id = arg_u64(a, "id").ok_or("id: which breakpoint (list shows them)")? as u32;
                        let m = self.machine()?;
                        if !m.debug().bps.iter().any(|b| b.id == id) {
                            return Err(format!("no breakpoint {}", id));
                        }
                        m.debug_mut().remove_bp(id);
                        note += &format!("breakpoint {} removed\n", id);
                    }
                    "clear" => {
                        let m = self.machine()?;
                        let n = m.debug().bps.len();
                        m.debug_mut().clear_bps();
                        note += &format!("{} breakpoint(s) removed\n", n);
                    }
                    "enable" | "disable" => {
                        let on = action == "enable";
                        let id = arg_u64(a, "id").ok_or("id: which breakpoint (list shows them)")? as u32;
                        let d = self.machine()?.debug_mut();
                        d.bp_mut(id).ok_or_else(|| format!("no breakpoint {}", id))?.enabled = on;
                        d.refresh();
                        note += &format!("breakpoint {} {}d\n", id, action);
                    }
                    _ => return Err("action: list, add, remove, clear, enable or disable".into()),
                }
                let m = self.machine()?;
                Ok(vec![text(format!("{}{}", note, bps_text(m)))])
            }
            "step" => {
                let switched = self.debug_on()?;
                let cpu = self.cpu_of(a)?;
                let action = arg_str(a, "action").unwrap_or("into").to_string();
                let max = arg_u64(a, "max_ms").unwrap_or(1000).clamp(1, 600_000);
                let count = arg_u64(a, "count").unwrap_or(1).clamp(1, 1_000_000) as u32;
                let to = arg_u64(a, "addr").map(|x| x as u32);
                let (m, rec) = self.runner()?;
                match action.as_str() {
                    "into" => m.debug_step(cpu, StepAction::Into),
                    "over" => m.debug_step(cpu, StepAction::Over),
                    "out" => m.debug_step(cpu, StepAction::Out),
                    "count" => m.debug_step(cpu, StepAction::Count(count)),
                    "to" => m.debug_run_to(cpu, to.ok_or("addr: where to run to")?),
                    _ => return Err("action: into, over, out, count or to".into()),
                }
                let t0 = m.now();
                audio::run_for(m, rec, max * MS);
                let mut s = String::new();
                if switched {
                    s += "the debugger was switched on\n";
                }
                if m.debug_stopped() {
                    s += &format!("{} ({:.6} ms of emulated time)\n", held(m), (m.now() - t0) as f64 / MS as f64);
                } else {
                    let left = if action == "to" { "the one-shot breakpoint is still set, so run or step again" } else { "the step is still on, so step again" };
                    s += &format!("still running after {} ms of emulated time; {}\n", max, left);
                }
                s += &format!("{}\n{}\n", at(m, cpu), regs_text(m, cpu));
                self.with_shot(a, vec![text(s)])
            }
            "state" => {
                let action = arg_str(a, "action").unwrap_or("list").to_string();
                let path = arg_str(a, "path").map(|s| s.to_string());
                let slot = arg_str(a, "slot").map(|s| s.to_string());
                match action.as_str() {
                    "save" => {
                        let data = self.machine()?.save_state();
                        let mut msg = format!("saved {} bytes", data.len());
                        if let Some(p) = &path {
                            let file = self.state_path(p, true)?;
                            std::fs::write(&file, &data).map_err(|e| format!("{}: {}", file.display(), e))?;
                            msg += &format!(" to {}", file.display());
                        }
                        if path.is_none() || slot.is_some() {
                            let name = slot.unwrap_or_else(|| "default".to_string());
                            msg += &format!("{} as slot '{}' (kept until this server stops)", if path.is_some() { " and" } else { "" }, name);
                            self.slots.insert(name, data);
                        }
                        let t = self.machine()?.now() as f64 / emu_core::SEC as f64;
                        Ok(vec![text(format!("{}\nt = {:.6} s\n", msg, t))])
                    }
                    "load" => {
                        let (data, from) = self.state_data(path.as_deref(), slot.as_deref())?;
                        let m = self.machine()?;
                        let notes = m.load_state(&data)?;
                        let mut s = format!("loaded {} ({} bytes)\nt = {:.6} s\n", from, data.len(), m.now() as f64 / emu_core::SEC as f64);
                        for n in notes {
                            s += &format!("note: {}\n", n);
                        }
                        self.with_shot(a, vec![text(s)])
                    }
                    "info" => {
                        let (data, from) = self.state_data(path.as_deref(), slot.as_deref())?;
                        let h = Machine::state_header(&data)?;
                        Ok(vec![text(format!("{}: {}\n", from, header_text(&h, data.len())))])
                    }
                    "list" => {
                        let mut s = String::new();
                        let mut names: Vec<String> = self.slots.keys().cloned().collect();
                        names.sort();
                        for n in &names {
                            let d = &self.slots[n];
                            s += &format!("slot {}: {}\n", n, Machine::state_header(d).map(|h| header_text(&h, d.len())).unwrap_or_else(|e| e));
                        }
                        let dir = self.data.as_ref().zip(self.m.as_ref()).map(|(d, m)| d.state_dir(&m.info.name));
                        if let Some(dir) = dir {
                            s += &format!("{}:\n", dir.display());
                            let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
                            files.sort();
                            if files.is_empty() {
                                s += "  (empty)\n";
                            }
                            for f in files {
                                let d = std::fs::read(&f).unwrap_or_default();
                                let what = Machine::state_header(&d).map(|h| header_text(&h, d.len())).unwrap_or_else(|e| e);
                                s += &format!("  {}: {}\n", f.file_name().unwrap_or_default().to_string_lossy(), what);
                            }
                        }
                        if s.is_empty() {
                            s = "nothing saved yet, and no data folder to look in\n".to_string();
                        }
                        Ok(vec![text(s)])
                    }
                    _ => Err("action: save, load, list or info".into()),
                }
            }
            _ => Err(format!("unknown tool '{}'", name)),
        }
    }
}

/// A file that cannot be written: media from it go in write-protected.
fn read_only(path: &str) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.permissions().readonly())
}

/// " [protected, modified]" and the like, for a slot's line.
fn media_flags(st: &emu_core::MediaStatus) -> String {
    let mut f = vec![];
    if st.write_protected {
        f.push("protected");
    }
    if st.modified {
        f.push("modified");
    }
    if f.is_empty() {
        String::new()
    } else {
        format!(" [{}]", f.join(", "))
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

// ====================================================================== debugger

/// Whether the machine is running or stopped, and what stopped it. The reason
/// for a plain stop is the word "stopped" itself, so it is not said twice.
fn held(m: &Machine) -> String {
    if !m.debug_stopped() {
        return "running".to_string();
    }
    match m.stop_reason() {
        Some(r) if r != "stopped" => format!("stopped: {}", r),
        _ => "stopped".to_string(),
    }
}

/// Where one processor is: its name, the program counter and the instruction
/// waiting there.
fn at(m: &Machine, cpu: usize) -> String {
    let Some(v) = m.cpu_view(cpu) else { return format!("cpu {}: nothing to debug", cpu) };
    let w = (v.addr_bits as usize).div_ceil(4);
    let i = m.disasm(cpu, v.pc, 1).into_iter().next().unwrap_or_default();
    format!("{} ({}) PC={:0w$X} SP={:0w$X}{}  {:<11} {}", v.name, v.arch, v.pc, v.sp, if v.halted { " HALT" } else { "" }, i.hex(), i.text, w = w)
}

/// One processor's registers, a flag register spelled out as letters (a dot for
/// a bit that is clear).
fn regs_text(m: &Machine, cpu: usize) -> String {
    let Some(v) = m.cpu_view(cpu) else { return String::new() };
    let mut parts: Vec<String> = vec![];
    for r in &v.regs {
        let mut p = format!("{}={:0w$X}", r.name, r.value, w = (r.bits as usize).div_ceil(4).max(1));
        if let Some(letters) = r.flags {
            let n = letters.chars().count();
            let f: String = letters
                .chars()
                .enumerate()
                .map(|(i, c)| if c == '-' { '-' } else if r.value & (1 << (n - 1 - i)) != 0 { c } else { '.' })
                .collect();
            p += &format!(" [{}]", f);
        }
        parts.push(p);
    }
    parts.chunks(6).map(|row| row.join("  ")).collect::<Vec<_>>().join("\n")
}

/// A disassembly listing: `>` marks the program counter, `*` a breakpoint.
fn disasm_text(m: &Machine, cpu: usize, addr: u32, count: usize) -> String {
    let Some(v) = m.cpu_view(cpu) else { return String::new() };
    let w = (v.addr_bits as usize).div_ceil(4);
    let mut s = String::new();
    for i in m.disasm(cpu, addr, count) {
        let bp = m.debug().bps.iter().any(|b| b.enabled && b.kind == BpKind::Exec && b.space == v.space && b.covers(i.addr));
        s += &format!("{}{} {:0w$X}  {:<11} {}\n", if i.addr == v.pc { '>' } else { ' ' }, if bp { '*' } else { ' ' }, i.addr, i.hex(), i.text, w = w);
    }
    s
}

/// The breakpoints, with the space each one belongs to and how often it fired.
fn bps_text(m: &Machine) -> String {
    if m.debug().bps.is_empty() {
        return "no breakpoints\n".to_string();
    }
    let (spaces, ios) = (m.space_names(), m.iospace_names());
    let mut s = String::new();
    for b in &m.debug().bps {
        let list = if matches!(b.kind, BpKind::IoRead | BpKind::IoWrite) { &ios } else { &spaces };
        s += &format!(
            "{:>3}: {} in {}{}{}, {} hit(s)\n",
            b.id,
            b.text(),
            list.get(b.space as usize).map(|x| x.as_str()).unwrap_or("?"),
            if b.enabled { "" } else { ", disabled" },
            if b.once { ", one-shot" } else { "" },
            b.hits
        );
    }
    s
}

/// Which space a breakpoint belongs to: the named one, or the chosen
/// processor's own memory (or I/O) space.
fn bp_space(m: &Machine, cpu: usize, kind: BpKind, name: Option<&str>) -> Result<u32, String> {
    let io = matches!(kind, BpKind::IoRead | BpKind::IoWrite);
    match name {
        Some(n) if io => m
            .iospace_names()
            .iter()
            .position(|x| x == n)
            .map(|i| i as u32)
            .ok_or_else(|| format!("no I/O space '{}' ({})", n, m.iospace_names().join(", "))),
        Some(n) => m.space_id(n).ok_or_else(|| format!("no memory space '{}' ({})", n, m.space_names().join(", "))),
        None => {
            let v = m.cpu_view(cpu).ok_or("no such processor")?;
            if io {
                v.iospace.ok_or_else(|| "this processor has no I/O space; name one with space".to_string())
            } else {
                Ok(v.space)
            }
        }
    }
}

/// What a snapshot is, from its header.
fn header_text(h: &StateHeader, bytes: usize) -> String {
    let media: Vec<String> = h.media.iter().filter(|(_, n)| !n.is_empty()).map(|(s, n)| format!("{}={}", s, n)).collect();
    format!(
        "{}, t = {:.3} s, {} bytes, emu {}{}{}",
        h.machine,
        h.now as f64 / emu_core::SEC as f64,
        bytes,
        h.emu_version,
        if h.wall > 0 { format!(", taken {}", utc(h.wall)) } else { String::new() },
        if media.is_empty() { String::new() } else { format!(", media {}", media.join(" ")) }
    )
}

/// Seconds since the Unix epoch as a UTC date, without a date library
/// (Howard Hinnant's civil-from-days).
fn utc(t: u64) -> String {
    let (days, secs) = (t / 86400, t % 86400);
    let z = days as i64 + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(mo <= 2);
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC", y, mo, d, secs / 3600, secs / 60 % 60, secs % 60)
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
        t("reset", "Reset the machine (rebuild: re-read the definition and ROMs, media removed; boot_key: hold that key until the ROM has looked at it, e.g. STOP on the PC-8801 to keep the BASIC program, OPT.1 on the X68000 to start from the floppy).", json!({ "rebuild": { "type": "boolean" }, "boot_key": { "type": "string", "description": "one of the definition's [[boot_key]] names" }, "screenshot": shot }), &[]),
        t("info", "The machine's state: time, CPUs, memory and I/O spaces, screens, media slots, switches.", json!({}), &[]),
        t("run", "Let the machine run for some emulated time (nothing runs between calls).", json!({ "ms": { "type": "integer", "description": "emulated milliseconds (up to 600000)" }, "screenshot": shot }), &["ms"]),
        t("screenshot", "The screen as a PNG image.", json!({ "screen": { "type": "integer" }, "scale": { "type": "integer", "description": "shrink by this factor (1-8)" }, "path": { "type": "string", "description": "also save the PNG here" } }), &[]),
        t("audio", "Record what the machine plays, as a WAV file (48 kHz, 16-bit stereo), and describe it in numbers. start (path) begins; the sound of run, step, type_text, key and pad then goes into the file, on to stop; right after the tool start it catches the power-on beep. stop and analyze report the length, the peak, the level over time (RMS in dBFS per interval) and the strongest frequencies with their notes, of the whole or of the part between from and to: look at the levels first, then at the frequencies of a part, e.g. of a note that does not end. analyze reads the running or last recording, or any 16-bit WAV file (path). status (default) tells how far it is. Starting or rebuilding a machine finishes the recording.",
          json!({ "action": { "type": "string", "enum": ["status", "start", "stop", "analyze"] }, "path": { "type": "string", "description": "start: the WAV file to write (overwritten); analyze: a file to read" },
                  "from": { "type": "number", "description": "stop / analyze: seconds from the start of the recording" }, "to": { "type": "number", "description": "stop / analyze: seconds from the start of the recording" },
                  "interval_ms": { "type": "integer", "description": "stop / analyze: one level per this long (default: 40 levels at most)" } }), &[]),
        t("type_text", "Type text as characters (\\n = RETURN, \\t = TAB); the machine runs while keys are held and between them. Letters keep their case, but on the MZ-700 and MZ-1500 their keys are pressed without SHIFT and give capitals. Kana, full or half width, go in with the kana key (ガ as カ and ゛; hiragana as katakana where the machine has no others), which is put back afterwards. Graphic characters of the machine's own set (♠ ┌ █ 年 and so on) go in with its GRAPH key. Characters the keyboard cannot type (kanji) are skipped and named in the result.",
          json!({ "text": { "type": "string" }, "hold_ms": { "type": "integer", "description": "default 50" }, "gap_ms": { "type": "integer", "description": "default 50" }, "screenshot": shot }), &["text"]),
        t("key", "Press keys by position (host key names: KeyA, Digit1, Enter, Space, ShiftLeft, ControlLeft, AltLeft, F1, ArrowUp, Numpad5...). tap: press together, hold, release.",
          json!({ "keys": { "description": "key names: a list, or one string joined with +", "type": ["array", "string"], "items": { "type": "string" } },
                  "action": { "type": "string", "enum": ["tap", "down", "up"] }, "hold_ms": { "type": "integer", "description": "tap: held this long (default 80)" }, "screenshot": shot }), &["keys"]),
        t("pad", "Set a gamepad's buttons (up, down, left, right, a, b, b0-b7); with hold_ms they are released after that time.",
          json!({ "pad": { "type": "integer" }, "buttons": { "type": "array", "items": { "type": "string" } }, "hold_ms": { "type": "integer" }, "screenshot": shot }), &["buttons"]),
        t("media", "Media slots: list, status, insert (path; a read-only file goes in write-protected unless protect = false), eject (path: save there), save (path), play / stop / rewind / record (tapes), blank (a blank medium; a hard disk: size in MB, see the sizes in list), select (image number in a multi-image file), protect / unprotect (the current image's write-protect tab: the controller reports it and refuses writes; list and status show [protected]).",
          json!({ "action": { "type": "string" }, "slot": { "type": "string" }, "path": { "type": "string" }, "image": { "type": "integer" }, "size": { "type": "integer", "description": "blank: a new hard disk of this many MB" }, "protect": { "type": "boolean", "description": "insert: write-protect it (default: when the file is read-only)" } }), &["action"]),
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
        t("debug", "The target machine's debugger: status (default), on, off, break (stop now), resume, history (keep the recent program counters; value = false to stop). While it is on, breakpoints and stepping work and the processors take a slower instruction-at-a-time path; off, the machine runs at full speed again. Reports where every processor is and the breakpoints.",
          json!({ "action": { "type": "string", "enum": ["status", "on", "off", "break", "resume", "history"] }, "value": { "type": "boolean", "description": "history: on or off" }, "screenshot": shot }), &[]),
        t("registers", "One processor's registers (a flag register spelled out as letters, a dot for a bit that is clear), the top of its stack and the instruction at the program counter. set changes registers. Works whether or not the debugger is on.",
          json!({ "cpu": { "type": ["integer", "string"], "description": "processor index or its device name; default the first (a machine with a sub-CPU has more than one)" },
                  "set": { "type": "object", "description": "register name -> value, e.g. {\"PC\": \"8000h\", \"A\": 1}; the names are the ones shown (a Z80 also takes the 8-bit halves A, B, C, D, E, H and L)" },
                  "stack": { "type": "integer", "description": "how many words of stack to show (default 8)" },
                  "history": { "type": "integer", "description": "how many recently executed program counters to show (default 24; they are only collected after debug action = history)" } }), &[]),
        t("disassemble", "Disassemble a processor's own memory space without disturbing it. '>' marks the program counter, '*' an execute breakpoint.",
          json!({ "cpu": { "type": ["integer", "string"] }, "addr": { "type": ["integer", "string"], "description": "default: the program counter" },
                  "count": { "type": "integer", "description": "instructions (default 16)" }, "back": { "type": "integer", "description": "also show this many instructions before addr" } }), &[]),
        t("breakpoint", "Breakpoints: list (default), add, remove, clear, enable, disable. kind is exec (before an instruction), read or write (a memory access) or in / out (an I/O port); length makes it a range, value stops only on that byte, pass skips that many hits first, once removes it when it fires. Adding one switches the debugger on; the machine then stops inside run, step or the typing tools.",
          json!({ "action": { "type": "string", "enum": ["list", "add", "remove", "clear", "enable", "disable"] },
                  "kind": { "type": "string", "enum": ["exec", "read", "write", "in", "out"] }, "addr": { "type": ["integer", "string"] },
                  "length": { "type": "integer" }, "value": { "type": "integer", "description": "a byte, 0-255" }, "pass": { "type": "integer" }, "once": { "type": "boolean" },
                  "space": { "type": "string", "description": "memory or I/O space (default: the processor's own)" }, "cpu": { "type": ["integer", "string"] },
                  "id": { "type": "integer", "description": "remove / enable / disable: which breakpoint" } }), &[]),
        t("step", "Run one instruction (into), one instruction with a subroutine call run to its end (over), until the current subroutine returns (out), count instructions, or up to an address (to, with addr). Switches the debugger on. Emulated time moves while it runs, up to max_ms; it reports where it stopped with the registers.",
          json!({ "cpu": { "type": ["integer", "string"] }, "action": { "type": "string", "enum": ["into", "over", "out", "count", "to"] },
                  "count": { "type": "integer", "description": "action = count: how many instructions" }, "addr": { "type": ["integer", "string"], "description": "action = to: where to run to" },
                  "max_ms": { "type": "integer", "description": "give up after this much emulated time (default 1000)" }, "screenshot": shot }), &[]),
        t("state", "Snapshots of the whole machine: save, load, info, list (default). Without a path it goes to a named slot held in memory, which is the quick way to checkpoint before trying something; with a path it is a file (a bare name goes into the machine's STATE folder, .emustate added). Media images are not in a snapshot, only the drives' own state, so keep the same disk or tape in; the names it was taken with are reported when they differ.",
          json!({ "action": { "type": "string", "enum": ["save", "load", "info", "list"] }, "slot": { "type": "string", "description": "in-memory slot name (default \"default\")" },
                  "path": { "type": "string", "description": "a file instead of a slot" }, "screenshot": shot }), &[]),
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
                "instructions": "Retro PC emulator. list_machines, then start a machine (with media), run it for emulated milliseconds, type_text / key, and take screenshots. audio records the sound to a WAV file and tells its levels and frequencies. read_memory / io / devices inspect it. debug / breakpoint / step / registers / disassemble are a full target debugger, and state saves and reloads the whole machine. Emulated time only moves inside run, step, type_text, key and pad."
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
    let mut srv = Server { machines_dir, data: data_dir.map(DataLayout::new), m: None, current: String::new(), slots: HashMap::new(), keys_down: vec![], rec: None, last_wav: None };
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

// ====================================================================== tests

#[cfg(test)]
mod tests {
    use super::*;

    /// A Z80 with RAM everywhere and nothing else, written to a file because
    /// `start` takes a path (this is how a definition under development is used).
    const PLAIN: &str = r#"
[machine]
name = "mcp test"

[clock.cpu]
hz = 4000000

[[region]]
name = "ram"
size = 0x10000

[[space]]
name = "main"

[[map]]
space = "main"
range = [0x0000, 0xFFFF]
rw = "ram"

[[iospace]]
name = "io"

[[device]]
name = "cpu"
type = "z80"
clock = "cpu"
space = "main"
iospace = "io"
"#;

    /// ```text
    /// 0000  31 00 80   LD SP,8000h
    /// 0003  3E 05      LD A,05h
    /// 0005  CD 10 00   CALL 0010h
    /// 0008  32 00 40   LD (4000h),A
    /// 000B  C3 05 00   JP 0005h
    /// 0010  3C         INC A
    /// 0011  C9         RET
    /// ```
    const PROGRAM: &str = "31 00 80 3E 05 CD 10 00 32 00 40 C3 05 00";

    /// What a tool replied, or its error with ERROR in front of it.
    fn out(r: ToolResult) -> String {
        match r {
            Ok(v) => v.iter().filter_map(|c| c.get("text").and_then(|t| t.as_str())).collect::<Vec<_>>().join("\n"),
            Err(e) => format!("ERROR: {}", e),
        }
    }

    fn server() -> Server {
        Server { machines_dir: None, data: None, m: None, current: String::new(), slots: HashMap::new(), keys_down: vec![], rec: None, last_wav: None }
    }

    /// A server with the plain machine running and the program in its memory.
    /// `tag` keeps the tests, which run at the same time, off each other's file.
    fn plain(tag: &str) -> Server {
        let dir = std::env::temp_dir().join("emu-mcp-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("{}.toml", tag));
        std::fs::write(&file, PLAIN).unwrap();
        let mut srv = server();
        let r = out(srv.call("start", &json!({ "machine": file.to_string_lossy() })));
        assert!(r.contains("mcp test"), "{}", r);
        assert!(out(srv.call("write_memory", &json!({ "addr": 0, "bytes": PROGRAM }))).contains("wrote 14"));
        assert!(out(srv.call("write_memory", &json!({ "addr": 0x10, "bytes": "3C C9" }))).contains("wrote 2"));
        srv
    }

    #[test]
    fn numbers_come_in_every_notation() {
        assert_eq!(parse_num("1234"), Some(1234));
        assert_eq!(parse_num("0x4D2"), Some(1234));
        assert_eq!(parse_num("4D2h"), Some(1234));
        assert_eq!(parse_num("$4D2"), Some(1234));
        assert_eq!(parse_num("what"), None);
        assert_eq!(parse_bytes(&json!("3E 01 C9")).unwrap(), vec![0x3E, 0x01, 0xC9]);
        assert_eq!(parse_bytes(&json!([1, 2, 3])).unwrap(), vec![1, 2, 3]);
        assert!(parse_bytes(&json!("3E 1")).is_err());
    }

    /// A tool in the list that `call` does not know would be offered and then
    /// fail, which is the one mistake the schema cannot show.
    #[test]
    fn every_tool_in_the_list_is_one_the_server_answers() {
        let mut srv = server();
        let names: Vec<String> = tools().as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
        assert!(names.len() > 20, "{:?}", names);
        let mut unique = names.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), names.len(), "a tool is listed twice");
        for n in &names {
            let r = out(srv.call(n, &json!({})));
            assert!(!r.contains("unknown tool"), "{}: {}", n, r);
        }
    }

    /// The graphic characters of the PC-8001, PC-8801 and PC-98, from 80h and from E0h.
    const NEC: [&str; 2] = ["▁▂▃▄▅▆▇█▏▎▍▌▋▊▉┼┴┬┤├▔─│▕┌┐└┘╭╮╰╯", "═╞╪╡◢◣◥◤♠♥♦♣●○╱╲╳円年月日時分秒"];

    /// A character code as the machines have it: ASCII, half-width kana, and graphics.
    fn jis(v: u8) -> char {
        match v {
            0x20..=0x7E => v as char,
            0xA1..=0xDF => char::from_u32(0xFF61 + v as u32 - 0xA1).unwrap(),
            0x80..=0x9F => NEC[0].chars().nth(v as usize - 0x80).unwrap(),
            0xE0..=0xF7 => NEC[1].chars().nth(v as usize - 0xE0).unwrap(),
            _ => ' ',
        }
    }

    /// Katakana as the machines show them, and nothing for a kanji.
    fn half_width(s: &str) -> String {
        s.chars().map(|c| typing::half_width(c)).collect()
    }

    /// The PC-98 has no table of characters: kana, symbols and the kana key all come from
    /// the on-screen keyboard's legends. The compatible BIOS puts each key on the screen.
    #[test]
    fn type_text_finds_kana_and_symbols_on_the_keyboard() {
        let mut srv = server();
        srv.machines_dir = Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../machines"));
        let r = out(srv.call("start", &json!({ "machine": "pc9801vm2_compat" })));
        assert!(r.starts_with("started"), "{}", r);
        // STI; ES = A000h; DI = 0; loop: AH = 0; INT 18h; AH = 0; STOSW; JMP loop
        let mut disk = vec![0xFB, 0xB8, 0x00, 0xA0, 0x8E, 0xC0, 0x33, 0xFF, 0x32, 0xE4, 0xCD, 0x18, 0x32, 0xE4, 0xAB, 0xEB, 0xF7];
        disk.resize(77 * 2 * 8 * 1024, 0);
        srv.machine().unwrap().insert_media("fdd0", disk, "keys.hdm").unwrap();
        srv.call("run", &json!({ "ms": 9000 })).unwrap();
        let mut from = 0;
        let mut check = |srv: &mut Server, typed: &str, shown: &str, says: &str| {
            let r = out(srv.call("type_text", &json!({ "text": typed })));
            assert!(r.ends_with(says), "{}: {}", typed, r);
            srv.call("run", &json!({ "ms": 300 })).unwrap();
            let m = srv.machine().unwrap();
            let n = shown.chars().count() as u32;
            let s: String = (from..from + n).map(|i| jis(m.peek("main", 0xA0000 + i * 2).unwrap())).collect();
            assert_eq!(s, shown, "{}", typed);
            // and nothing after it
            assert_eq!(m.peek("main", 0xA0000 + (from + n) * 2), Some(0), "{}", typed);
            from += n;
        };
        check(&mut srv, "1#$%&@[]^-=+*;:,./<>()!?", "1#$%&@[]^-=+*;:,./<>()!?", "typed 24 characters");
        check(&mut srv, "{|}~_`\\a", "{|}~_`\\a", "typed 8 characters");
        check(&mut srv, "アガパヴッャュョを「」、。・ー", "ｱｶﾞﾊﾟｳﾞｯｬｭｮｦ｢｣､｡･ｰ", "typed 15 characters");
        check(&mut srv, "あガa1ｱｶﾞ#", "ｱｶﾞa1ｱｶﾞ#", "typed 8 characters");
        check(&mut srv, "x漢y▒", "xy", "typed 2 characters; skipped (this machine's keyboard cannot type them): \"漢▒\"");
        // every graphic character, also between others; ■ is █ here, ┏ is ┌, × is ╳
        let all = NEC.concat();
        check(&mut srv, &all, &all, "typed 56 characters");
        check(&mut srv, "ア♠b年 ■カ┏×#", "ｱ♠b年 █ｶ┌╳#", "typed 10 characters");
        assert_eq!(srv.machine().unwrap().keyboard_lamps() & 2, 0, "kana off again");
        // left on by the user: letters are letters, and kana are on again after them
        srv.call("key", &json!({ "keys": "KanaMode" })).unwrap();
        assert_eq!(srv.machine().unwrap().keyboard_lamps() & 2, 2);
        check(&mut srv, "z1ン", "z1ﾝ", "typed 3 characters");
        assert_eq!(srv.machine().unwrap().keyboard_lamps() & 2, 2, "kana still on");
        // SHIFT held by the user does not get into them
        srv.call("key", &json!({ "keys": "ShiftLeft", "action": "down" })).unwrap();
        check(&mut srv, "ツ;ァ", "ﾂ;ｧ", "typed 3 characters");
        // letters keep their case, with that SHIFT, without it, and with CAPS on
        check(&mut srv, "aBCdE1Fg Z@z", "aBCdE1Fg Z@z", "typed 12 characters");
        srv.call("key", &json!({ "keys": "ShiftLeft", "action": "up" })).unwrap();
        check(&mut srv, "aBCdE1Fg Z@z", "aBCdE1Fg Z@z", "typed 12 characters");
        srv.call("key", &json!({ "keys": "CapsLock" })).unwrap();
        assert_eq!(srv.machine().unwrap().keyboard_lamps() & 1, 1);
        check(&mut srv, "aBCdE1Fg Z@z", "aBCdE1Fg Z@z", "typed 12 characters");
        assert_eq!(srv.machine().unwrap().keyboard_lamps() & 1, 1, "CAPS still on");
    }

    /// BASIC gets just what type_text was given: capitals, small letters and the
    /// characters with SHIFT, none lost on the way, also while the user holds SHIFT or
    /// has CAPS on. Needs ROM/<machine>; machines without their ROMs are skipped.
    #[test]
    fn type_text_types_what_it_is_given() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        // the characters in the screen's memory; `step` 2: every other byte is one
        let shown = |srv: &mut Server, space: &str, step: usize| -> String {
            let m = srv.machine().unwrap();
            let v: Vec<u8> = match space {
                "vdp" => {
                    let vdp = m.devs[m.device_id("vdp").unwrap() as usize].borrow();
                    (0..0x4000).map(|a| vdp.query(&format!("vram:{:X}", a)).unwrap() as u8).collect()
                }
                _ => (0xE000u32..0x10000).step_by(step).map(|a| m.peek(space, a).unwrap()).collect(),
            };
            v.iter().map(|&v| jis(v)).collect()
        };
        let slow = json!({ "basic_mode": 0, "mem_wait": 1, "clock8m": 0 });
        for (file, rom, switches, boot_ms, enter, space, step) in [
            // V1S, the slowest V1S there is, V1H, V2 and N-BASIC
            ("pc8801fh", "PC-8801FH/n88.rom", json!({ "basic_mode": 0 }), 4000, true, "textdma", 1),
            ("pc8801fh", "PC-8801FH/n88.rom", slow, 4000, true, "textdma", 1),
            ("pc8801fh", "PC-8801FH/n88.rom", json!({ "basic_mode": 1 }), 4000, true, "textdma", 1),
            ("pc8801fh", "PC-8801FH/n88.rom", json!({ "basic_mode": 2 }), 4000, true, "textdma", 1),
            ("pc8801fh", "PC-8801FH/n88.rom", json!({ "basic_mode": 3 }), 4000, true, "textdma", 2),
            ("pc8001", "PC-8001/nbasic.rom", json!({}), 4000, false, "main", 2),
            ("pc8001mk2", "PC-8001mk2/nbasic.rom", json!({}), 4000, false, "main", 2),
            ("msx2", "MSX2/BIOS2.rom", json!({}), 20000, false, "vdp", 1),
        ] {
            if !root.join("ROM").join(rom).exists() {
                eprintln!("{} not found; skipping", rom);
                continue;
            }
            let mut srv = server();
            srv.machines_dir = Some(root.join("machines"));
            let what = format!("{} {}", file, switches);
            let r = out(srv.call("start", &json!({ "machine": file, "switches": switches })));
            assert!(r.starts_with("started"), "{}: {}", what, r);
            srv.call("run", &json!({ "ms": boot_ms })).unwrap();
            if enter {
                srv.call("type_text", &json!({ "text": "\n" })).unwrap();
                srv.call("run", &json!({ "ms": 2000 })).unwrap();
            }
            // the lines are short: N-BASIC in 40 columns has gaps between its rows
            let mut check = |t: &str, held: &str| {
                if !held.is_empty() {
                    srv.call("key", &json!({ "keys": held, "action": "down" })).unwrap();
                    srv.call("run", &json!({ "ms": 200 })).unwrap();
                }
                let r = out(srv.call("type_text", &json!({ "text": format!("?\"{}\"", t) })));
                assert_eq!(r.contains("skipped"), t.contains('漢'), "{}: {}", what, r);
                if !held.is_empty() {
                    srv.call("key", &json!({ "keys": held, "action": "up" })).unwrap();
                    srv.call("run", &json!({ "ms": 200 })).unwrap();
                }
                srv.call("type_text", &json!({ "text": "\n" })).unwrap();
                srv.call("run", &json!({ "ms": 800 })).unwrap();
                let s = shown(&mut srv, space, step);
                let t = &half_width(t);
                // printed: without the quotes it has in the line and BASIC's buffers
                assert!(s.match_indices(t).any(|(i, _)| !s[..i].ends_with('"')), "{}, holding {:?}: {}", what, held, s.split_whitespace().collect::<Vec<_>>().join(" "));
            };
            check("FILESfiles aAbB 1A2b", "");
            check("((==++A!!a**<<??", "");
            check("Caps XyZ=1", "CapsLock");
            check("Shift xYz-2", "ShiftLeft");
            check("アイウ aB ガパ ッャョ", "");
            check("「テスト」、。・ー#1", "");
            check("aア漢b", "");
            check("カナ Ab", "ShiftLeft");
            if file.starts_with("pc8") {
                check("ア♠ aB┌┐年1", "");
                check("●▅◢╳ b", "ShiftLeft");
            }
            if file.starts_with("pc88") {
                check("ab カナ 1", "KanaMode");
            }
        }
    }

    /// A path for a test's recording.
    fn wav(tag: &str) -> String {
        let dir = std::env::temp_dir().join("emu-mcp-tests");
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(format!("{}.wav", tag)).to_string_lossy().to_string()
    }

    /// The frames in a WAV file, by its header and by its size.
    fn wav_frames(path: &str) -> (u32, u32) {
        let b = std::fs::read(path).unwrap();
        (u32::from_le_bytes(b[40..44].try_into().unwrap()) / 4, (b.len() as u32 - 44) / 4)
    }

    /// The compatible PC-98 goes "pi po" at power on: 2 kHz, then 1 kHz, 70 ms each. The
    /// mixer keeps one second, so runs longer than that show that it is emptied in time.
    #[test]
    fn the_start_up_beep_is_recorded() {
        let mut srv = server();
        assert!(out(srv.call("start", &json!({ "machine": "pc9801vm2_compat" }))).starts_with("started"));
        let path = wav("pipo");
        let r = out(srv.call("audio", &json!({ "action": "start", "path": path })));
        assert!(r.contains("0.000 s, since t = 0.000 s"), "{}", r);
        assert!(out(srv.call("audio", &json!({ "action": "start", "path": path }))).starts_with("ERROR: already recording"));
        let r = out(srv.call("run", &json!({ "ms": 2500 })));
        assert!(r.contains("recording to") && r.contains("2.500 s"), "{}", r);
        // the typing and key tools are in it too: 50 + 50 ms, and 1 + 80 + 1 + 80
        srv.call("type_text", &json!({ "text": "\n" })).unwrap();
        srv.call("key", &json!({ "keys": "Enter" })).unwrap();
        // what is there so far can be looked at
        assert!(out(srv.call("audio", &json!({ "action": "analyze" }))).contains("2.762 s, 48000 Hz"));
        srv.call("run", &json!({ "ms": 1238 })).unwrap();
        let r = out(srv.call("audio", &json!({ "action": "stop", "interval_ms": 1000 })));
        assert!(r.contains("4.000 s, 48000 Hz, 16-bit stereo"), "{}", r);
        // (the mixer's first sample is the one at t = 0)
        assert_eq!(wav_frames(&path), (4 * 48000 + 1, 4 * 48000 + 1));
        let tones = |r: &str| -> Vec<f64> {
            let l = r.lines().skip_while(|l| !l.starts_with("strongest")).skip(1);
            l.map(|l| l.split_whitespace().next().unwrap().parse().unwrap()).collect()
        };
        let mut two = tones(&r)[..2].to_vec();
        two.sort_by(f64::total_cmp);
        assert!((two[0] - 1000.0).abs() < 5.0 && (two[1] - 2000.0).abs() < 5.0, "{}", r);
        // each half by itself, from the file; and silence after them.
        // (the BIOS sounds it 0.105 s after power on, when it has cleared the graphics VRAM)
        let mut part = |from: f64, to: f64| out(srv.call("audio", &json!({ "action": "analyze", "from": from, "to": to })));
        let (pi, po) = (part(0.115, 0.165), part(0.185, 0.235));
        assert!((tones(&pi)[0] - 2000.0).abs() < 10.0, "{}", pi);
        assert!((tones(&po)[0] - 1000.0).abs() < 10.0, "{}", po);
        assert!(part(1.0, 4.0).ends_with("silent all the way\n"));
        assert!(out(srv.call("audio", &json!({ "action": "stop" }))).starts_with("ERROR: not recording"));
    }

    /// Recording must not change what it records, and what ends it leaves a whole file.
    #[test]
    fn a_recording_leaves_the_machine_alone_and_ends_with_it() {
        let end = |record: Option<&str>| {
            let mut srv = plain(if record.is_some() { "rec" } else { "norec" });
            if let Some(p) = record {
                srv.call("audio", &json!({ "action": "start", "path": p })).unwrap();
            }
            srv.call("run", &json!({ "ms": 1234 })).unwrap();
            (out(srv.call("registers", &json!({}))), out(srv.call("info", &json!({}))), srv)
        };
        let path = wav("rebuild");
        let (with, without) = (end(Some(&path)), end(None));
        assert_eq!((with.0, with.1), (without.0, without.1));
        let mut srv = with.2;
        let r = out(srv.call("reset", &json!({ "rebuild": true })));
        assert!(r.contains("finished recording to") && r.contains("1.234 s"), "{}", r);
        assert_eq!(wav_frames(&path), (59233, 59233));
        assert!(out(srv.call("audio", &json!({}))).contains("not recording; the last one is"));
        // a breakpoint ends the run, and the sound with it
        srv.call("write_memory", &json!({ "addr": 0, "bytes": PROGRAM })).unwrap();
        srv.call("write_memory", &json!({ "addr": 0x10, "bytes": "3C C9" })).unwrap();
        srv.call("breakpoint", &json!({ "action": "add", "addr": "0010h" })).unwrap();
        srv.call("audio", &json!({ "action": "start", "path": path })).unwrap();
        let r = out(srv.call("run", &json!({ "ms": 5000 })));
        assert!(r.contains("breakpoint 1") && r.contains("0.000 s, since"), "{}", r);
        // and so does the server's end
        drop(srv);
        let (head, size) = wav_frames(&path);
        assert!(head == size && size < 48, "{} {}", head, size);
    }

    #[test]
    fn a_breakpoint_stops_the_machine_where_it_was_put() {
        let mut srv = plain("bp");
        let r = out(srv.call("breakpoint", &json!({ "action": "add", "kind": "exec", "addr": "0010h" })));
        assert!(r.contains("breakpoint 1 added") && r.contains("exec 0010 in main"), "{}", r);
        let r = out(srv.call("run", &json!({ "ms": 10 })));
        assert!(r.contains("breakpoint 1 (exec 0010)") && r.contains("PC=0010"), "{}", r);
        // stopped before the INC A, so A is still what the program loaded
        assert!(out(srv.call("registers", &json!({}))).contains("AF=05"));
        assert!(out(srv.call("breakpoint", &json!({ "action": "list" }))).contains("1 hit(s)"));
        // and it comes back out of the subroutine to the instruction after the call
        assert!(out(srv.call("step", &json!({ "action": "out" }))).contains("PC=0008"));
        let r = out(srv.call("breakpoint", &json!({ "action": "remove", "id": 1 })));
        assert!(r.contains("no breakpoints"), "{}", r);
        assert!(out(srv.call("breakpoint", &json!({ "action": "remove", "id": 1 }))).starts_with("ERROR: no breakpoint"));
    }

    #[test]
    fn a_breakpoint_can_wait_for_a_value_to_be_written() {
        let mut srv = plain("write");
        let r = out(srv.call("breakpoint", &json!({ "action": "add", "kind": "write", "addr": "4000h", "value": 9 })));
        assert!(r.contains("write 4000 = 09 in main"), "{}", r);
        let r = out(srv.call("run", &json!({ "ms": 10 })));
        assert!(r.contains("breakpoint 1 (write 4000 = 09)"), "{}", r);
        assert!(out(srv.call("read_memory", &json!({ "addr": "4000h", "length": 1 }))).contains("4000: 09"));
    }

    /// `OUT (n),A` puts A on the top half of the address bus, so the breakpoint
    /// has to see the port the machine decodes, not the whole sixteen bits.
    #[test]
    fn an_out_breakpoint_catches_the_port_the_instruction_names() {
        let mut srv = plain("io");
        // 0008: OUT (40h),A in place of the store
        srv.call("write_memory", &json!({ "addr": 8, "bytes": "D3 40 00" })).unwrap();
        let r = out(srv.call("breakpoint", &json!({ "action": "add", "kind": "out", "addr": "40h" })));
        assert!(r.contains("out 0040 in io"), "{}", r);
        assert!(out(srv.call("run", &json!({ "ms": 10 }))).contains("breakpoint 1 (out 0040"));
    }

    #[test]
    fn stepping_walks_the_program() {
        let mut srv = plain("step");
        for want in ["PC=0003", "PC=0005", "PC=0010"] {
            let r = out(srv.call("step", &json!({ "action": "into" })));
            assert!(r.contains(want), "wanted {}: {}", want, r);
        }
        // stepping over the call lands after it, with the subroutine's work done
        let mut srv = plain("over");
        srv.call("step", &json!({ "action": "count", "count": 2 })).unwrap();
        let r = out(srv.call("step", &json!({ "action": "over" })));
        assert!(r.contains("PC=0008") && r.contains("AF=06"), "{}", r);
        // and running to an address is a breakpoint that takes itself away
        let r = out(srv.call("step", &json!({ "action": "to", "addr": "0011h" })));
        assert!(r.contains("PC=0011"), "{}", r);
        assert!(out(srv.call("breakpoint", &json!({ "action": "list" }))).contains("no breakpoints"));
    }

    #[test]
    fn the_disassembly_marks_the_program_counter_and_breakpoints() {
        let mut srv = plain("dis");
        srv.call("breakpoint", &json!({ "action": "add", "kind": "exec", "addr": 5 })).unwrap();
        let r = out(srv.call("disassemble", &json!({ "count": 4 })));
        let rows: Vec<&str> = r.lines().collect();
        assert!(rows[0].starts_with(">  0000") && rows[0].contains("LD SP,8000h"), "{}", r);
        assert!(rows[2].starts_with(" * 0005") && rows[2].contains("CALL 0010h"), "{}", r);
        // the registers can be changed, and the disassembly follows
        srv.call("registers", &json!({ "set": { "PC": "0010h" } })).unwrap();
        assert!(out(srv.call("disassemble", &json!({ "count": 1 }))).contains("INC A"));
        assert!(out(srv.call("registers", &json!({ "set": { "nope": 1 } }))).starts_with("ERROR: no register 'nope'"));
    }

    #[test]
    fn a_snapshot_puts_the_machine_back() {
        let mut srv = plain("state");
        srv.call("run", &json!({ "ms": 1 })).unwrap();
        let before = out(srv.call("registers", &json!({ "stack": 2 })));
        assert!(out(srv.call("state", &json!({ "action": "save", "slot": "here" }))).contains("slot 'here'"));
        srv.call("run", &json!({ "ms": 5 })).unwrap();
        assert_ne!(before, out(srv.call("registers", &json!({ "stack": 2 }))), "the machine did not move in 5 ms");
        assert!(out(srv.call("state", &json!({ "action": "load", "slot": "here" }))).contains("loaded slot 'here'"));
        assert_eq!(before, out(srv.call("registers", &json!({ "stack": 2 }))));
        assert!(out(srv.call("state", &json!({ "action": "info", "slot": "here" }))).contains("mcp test"));
        assert!(out(srv.call("state", &json!({ "action": "list" }))).contains("slot here"));
        assert!(out(srv.call("state", &json!({ "action": "load", "slot": "elsewhere" }))).starts_with("ERROR: no slot"));
    }

    #[test]
    fn the_time_a_snapshot_was_taken_reads_as_a_date() {
        assert_eq!(utc(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(utc(1_000_000_000), "2001-09-09 01:46:40 UTC");
        assert_eq!(utc(1_767_225_600), "2026-01-01 00:00:00 UTC");
    }
}

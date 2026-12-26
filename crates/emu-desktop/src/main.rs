//! Desktop frontend (Windows / Linux / macOS): winit window, softbuffer blit, cpal audio.
//!
//! usage: emu <machine> [--fd0 disk.d88] [--fd1 disk.d88] [--protect fdd0] [--set name=value]...
//!        emu <machine.toml> --headless --seconds 5 --png shot.png [--type "text\n"]
//!
//!        emu <machine.toml> --scale smooth|sharp|integer  [--backend x11|wayland] (Linux)
//!
//! Keys are defined by the machine file ([[hotkey]]); dropping a disk image on the
//! window inserts it into the first media slot (Shift+drop: the second).
//!
//! On Windows this is a GUI program, so no console window opens with it; started
//! from a terminal it prints there (see `console`).
#![cfg_attr(windows, windows_subsystem = "windows")]

mod audio;
mod console;
mod filebrowser;
mod gui;
mod pads;
mod paths;
mod png;
#[cfg(windows)]
mod rawmouse;
mod serial;
mod settings;

use emu_modules::emu_core::{self, key_code, Machine, MS, SEC, US};
use std::path::{Path, PathBuf};
use std::time::Instant;

struct Args {
    machine: PathBuf,
    disks: Vec<(String, PathBuf)>,
    sets: Vec<(String, u32)>,
    headless: bool,
    seconds: f64,
    png: Option<PathBuf>,
    typed: Option<String>,
    trace_io: bool,
    dump: Vec<String>,
    peek: Vec<String>,
    wav: Option<PathBuf>,
    scale: Option<String>,
    backend: Option<String>,
    record: Vec<String>,
    signals: Vec<String>,
    saves: Vec<(String, PathBuf)>,
    /// --protect slot: write-protect what went into the slot
    protects: Vec<String>,
    /// --hold Key@start:end (seconds): hold a host key over a time window
    holds: Vec<(String, f64, f64)>,
    /// --pad state@start:end: gamepad 0 state (PAD_* bits) over a time window
    pads: Vec<(u32, f64, f64)>,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        machine: PathBuf::new(),
        disks: vec![],
        sets: vec![],
        headless: false,
        seconds: 5.0,
        png: None,
        typed: None,
        trace_io: false,
        dump: vec![],
        peek: vec![],
        wav: None,
        scale: None,
        backend: None,
        record: vec![],
        signals: vec![],
        saves: vec![],
        protects: vec![],
        holds: vec![],
        pads: vec![],
    };
    let mut it = std::env::args().skip(1);
    while let Some(s) = it.next() {
        let mut val = |n: &str| it.next().ok_or(format!("{} needs a value", n));
        match s.as_str() {
            "--version" | "-V" => {
                println!("emu {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            "--headless" => a.headless = true,
            "--seconds" => a.seconds = val("--seconds")?.parse().map_err(|_| "bad --seconds")?,
            "--png" => a.png = Some(val("--png")?.into()),
            "--type" => a.typed = Some(val("--type")?.replace("\\n", "\n")),
            "--trace-io" => a.trace_io = true,
            "--hold" | "--pad" => {
                let is_hold = s == "--hold";
                let v = val(s.as_str())?;
                let (what, when) = v.split_once('@').ok_or("expected X@start:end")?;
                let (t0, t1) = when.split_once(':').ok_or("expected X@start:end")?;
                let (t0, t1): (f64, f64) = (t0.parse().map_err(|_| "bad start")?, t1.parse().map_err(|_| "bad end")?);
                if is_hold {
                    key_code(what).ok_or_else(|| format!("unknown key {}", what))?;
                    a.holds.push((what.to_string(), t0, t1));
                } else {
                    let st = u32::from_str_radix(what.trim_start_matches("0x"), 16).map_err(|_| "pad state is hex")?;
                    a.pads.push((st, t0, t1));
                }
            }
            "--dump" => a.dump.push(val("--dump")?),
            "--peek" => a.peek.push(val("--peek")?),
            "--wav" => a.wav = Some(val("--wav")?.into()),
            "--scale" => a.scale = Some(val("--scale")?),
            "--backend" => a.backend = Some(val("--backend")?),
            "--set" => {
                let v = val("--set")?;
                let (k, x) = v.split_once('=').ok_or("--set name=value")?;
                let x = if let Some(h) = x.strip_prefix("0x") { u32::from_str_radix(h, 16) } else { x.parse() };
                a.sets.push((k.to_string(), x.map_err(|_| "bad --set value")?));
            }
            "--insert" => {
                let v = val("--insert")?;
                let (k, f) = v.split_once('=').ok_or("--insert slot=file")?;
                a.disks.push((k.to_string(), f.into()));
            }
            "--record" => a.record.push(val("--record")?),
            "--protect" => a.protects.push(val("--protect")?),
            "--signals" => a.signals.push(val("--signals")?),
            "--save" => {
                let v = val("--save")?;
                let (k, f) = v.split_once('=').ok_or("--save slot=file")?;
                a.saves.push((k.to_string(), f.into()));
            }
            s if s.starts_with("--fd") => {
                let slot = format!("fdd{}", &s[4..]);
                a.disks.push((slot, val(s)?.into()));
            }
            s if a.machine.as_os_str().is_empty() => a.machine = s.into(),
            s => return Err(format!("unknown argument {}", s)),
        }
    }
    if a.machine.as_os_str().is_empty() {
        // the GUI falls back to the last used machine
    }
    Ok(a)
}

/// Build a machine from a definition file or a stock machine (`builtin:<file>`).
/// Its user data folders (ROM/DISK/TAPE/SLOT) are created on the way, so that the
/// user knows where to put the ROM images even when they are still missing.
pub(crate) fn load_machine(path: &Path) -> Result<Machine, String> {
    if let (Some(d), Some(name)) = (paths::data_layout(), paths::machine_name(path)) {
        d.create(&name);
    }
    let (fs, file) = paths::HostFs::for_machine(path);
    emu_core::build(&file, &fs, &emu_modules::registry())
}

fn insert_disk(m: &mut Machine, slot: &str, path: &Path) -> Result<(), String> {
    let data = std::fs::read(path).map_err(|e| format!("{}: {}", path.display(), e))?;
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    m.insert_media(slot, data, &name)?;
    if read_only(path) {
        m.protect_all_images(slot)?;
    }
    Ok(())
}

/// A file that cannot be written: media from it go in write-protected.
pub(crate) fn read_only(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.permissions().readonly())
}

/// Map an ASCII character to host key codes (JIS layout) for --type.
pub(crate) fn char_keys(c: char) -> Option<Vec<&'static str>> {
    let shift = |k: &'static str| Some(vec!["ShiftLeft", k]);
    let plain = |k: &'static str| Some(vec![k]);
    match c {
        'a'..='z' | 'A'..='Z' => {
            let k: &'static str = emu_core::host::KEY_NAMES.iter().find(|n| **n == format!("Key{}", c.to_ascii_uppercase())).copied()?;
            plain(k)
        }
        '0'..='9' => plain(emu_core::host::KEY_NAMES.iter().find(|n| **n == format!("Digit{}", c)).copied()?),
        ' ' => plain("Space"),
        '\n' => plain("Enter"),
        '"' => shift("Digit2"),
        '!' => shift("Digit1"),
        '#' => shift("Digit3"),
        '$' => shift("Digit4"),
        '%' => shift("Digit5"),
        '&' => shift("Digit6"),
        '\'' => shift("Digit7"),
        '(' => shift("Digit8"),
        ')' => shift("Digit9"),
        '=' => shift("Minus"),
        '-' => plain("Minus"),
        '+' => shift("Semicolon"),
        ';' => plain("Semicolon"),
        '*' => shift("Quote"),
        ':' => plain("Quote"),
        ',' => plain("Comma"),
        '.' => plain("Period"),
        '/' => plain("Slash"),
        '?' => shift("Slash"),
        '<' => shift("Comma"),
        '>' => shift("Period"),
        _ => None,
    }
}

fn write_wav(path: &Path, rate: u32, s: &[f32]) -> Result<(), String> {
    let mut o = Vec::with_capacity(44 + s.len() * 2);
    let data_len = (s.len() * 2) as u32;
    o.extend_from_slice(b"RIFF");
    o.extend_from_slice(&(36 + data_len).to_le_bytes());
    o.extend_from_slice(b"WAVEfmt ");
    o.extend_from_slice(&16u32.to_le_bytes());
    o.extend_from_slice(&1u16.to_le_bytes());
    o.extend_from_slice(&2u16.to_le_bytes());
    o.extend_from_slice(&rate.to_le_bytes());
    o.extend_from_slice(&(rate * 4).to_le_bytes());
    o.extend_from_slice(&4u16.to_le_bytes());
    o.extend_from_slice(&16u16.to_le_bytes());
    o.extend_from_slice(b"data");
    o.extend_from_slice(&data_len.to_le_bytes());
    for v in s {
        o.extend_from_slice(&((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    std::fs::write(path, o).map_err(|e| e.to_string())
}

fn headless(mut m: Machine, a: &Args) -> Result<(), String> {
    m.w.trace_io = a.trace_io;
    // EMU_AUDIO_RATE / EMU_STEP_MS: reproduce a GUI's sound device rate and time slices
    let rate: f64 = std::env::var("EMU_AUDIO_RATE").ok().and_then(|v| v.parse().ok()).unwrap_or(48000.0);
    m.set_audio_rate(rate);
    let mut audio: Vec<f32> = vec![];
    let start = Instant::now();
    let total = (a.seconds * SEC as f64) as u64;
    let step = std::env::var("EMU_STEP_MS").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(10) * MS;
    let mut t = 0;
    let type_at = (3 * SEC).min(total / 2);
    let mut typed = false;
    let mut jitter: u64 = std::env::var("EMU_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    let mut held = vec![false; a.holds.len()];
    let mut pad_on = vec![false; a.pads.len()];
    while t < total {
        let now_s = t as f64 / SEC as f64;
        for (i, (k, s, e)) in a.holds.iter().enumerate() {
            let want = now_s >= *s && now_s < *e;
            if want != held[i] {
                held[i] = want;
                m.key_event(key_code(k).unwrap(), want);
            }
        }
        for (i, (st, s, e)) in a.pads.iter().enumerate() {
            let want = now_s >= *s && now_s < *e;
            if want != pad_on[i] {
                pad_on[i] = want;
                m.pad(0, if want { *st } else { 0 });
            }
        }
        if !typed && t >= type_at {
            if let Some(s) = &a.typed {
                typed = true;
                for c in s.chars() {
                    if c == '`' {
                        // pause marker: let the machine work for a second
                        m.run_for(SEC);
                        t += SEC;
                        let chunk = m.take_audio();
                        if a.wav.is_some() {
                            audio.extend(chunk);
                        }
                        continue;
                    }
                    if let Some(keys) = char_keys(c) {
                        // as a person types: Shift first, then the key, held for a while
                        // (N88-BASIC redraws the function key labels when Shift goes
                        // down, which takes over 100ms in V1S mode with its waits)
                        let (last, mods) = keys.split_last().unwrap();
                        for k in mods {
                            m.key_event(key_code(k).unwrap(), true);
                        }
                        if !mods.is_empty() {
                            m.run_for(150 * MS);
                        }
                        m.key_event(key_code(last).unwrap(), true);
                        m.run_for(80 * MS);
                        m.key_event(key_code(last).unwrap(), false);
                        for k in mods.iter().rev() {
                            m.key_event(key_code(k).unwrap(), false);
                        }
                        m.run_for(60 * MS);
                        t += if mods.is_empty() { 140 } else { 290 } * MS;
                        let chunk = m.take_audio();
                        if a.wav.is_some() {
                            audio.extend(chunk);
                        }
                    }
                }
            }
        }
        // EMU_STEP_JITTER=<max ms>: random slice lengths, as a busy GUI would give
        let step = match std::env::var("EMU_STEP_JITTER").ok().and_then(|v| v.parse::<u64>().ok()) {
            Some(max) => {
                jitter = jitter.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                ((jitter >> 33) % (max * 1000).max(1) + 1) * US
            }
            None => step,
        };
        m.run_for(step);
        t += step;
        let chunk = m.take_audio();
        if a.wav.is_some() {
            audio.extend(chunk);
        }
    }
    if let Some(p) = &a.wav {
        // also report loudness per second so sound can be checked without listening
        for (i, sec) in audio.chunks(96000).enumerate() {
            let rms = (sec.iter().map(|v| v * v).sum::<f32>() / sec.len().max(1) as f32).sqrt();
            println!("audio second {}: rms {:.4}", i, rms);
        }
        write_wav(p, 48000, &audio)?;
        println!("wrote {}", p.display());
    }
    let el = start.elapsed().as_secs_f64();
    println!("emulated {:.2}s in {:.2}s ({:.0}% speed)", a.seconds, el, a.seconds / el * 100.0);
    for d in &a.dump {
        println!("{}: {}", d, m.debug_state(d).unwrap_or_else(|| "?".into()));
    }
    for spec in &a.peek {
        // space:addr:len  (hex)
        let parts: Vec<&str> = spec.split(':').collect();
        if parts.len() == 3 {
            let sp = m.w.spaces.iter().position(|s| s.name == parts[0]);
            let addr = u32::from_str_radix(parts[1], 16).unwrap_or(0);
            let len = u32::from_str_radix(parts[2], 16).unwrap_or(16);
            if let Some(sp) = sp {
                for row in (0..len).step_by(16) {
                    let mut line = format!("{}:{:04X} ", parts[0], addr + row);
                    let mut asc = String::new();
                    for k in 0..16.min(len - row) {
                        let v = m.w.spaces[sp].peek(&m.w.mem, addr + row + k);
                        line.push_str(&format!("{:02X} ", v));
                        asc.push(if (0x20..0x7F).contains(&v) { v as char } else { '.' });
                    }
                    println!("{} {}", line, asc);
                }
            }
        }
    }
    for pat in &a.signals {
        let sg = &m.w.signals;
        for i in 0..sg.len() {
            let n = sg.name(i as u32);
            if n.contains(pat.as_str()) {
                println!("signal {} = {:#x}", n, sg.get(i as u32));
            }
        }
    }
    for (slot, path) in &a.saves {
        match m.save_media(slot) {
            Some(d) => {
                std::fs::write(path, &d).map_err(|e| e.to_string())?;
                println!("saved {} ({} bytes) to {}", slot, d.len(), path.display());
            }
            None => println!("{}: nothing to save", slot),
        }
    }
    for s in m.media_slots() {
        if let Some(st) = m.media_status(&s.name).filter(|x| x.loaded) {
            println!("media {}: {} {:?}", s.name, st.name, st.tape.map(|t| (t.state, (t.position_s * 10.0).round() / 10.0)));
        }
    }
    if let Some(p) = &a.png {
        let f = m.screen(0).ok_or("machine has no screen")?;
        std::fs::write(p, png::encode(f.width, f.height, &f.pixels)).map_err(|e| e.to_string())?;
        println!("wrote {} (frame {})", p.display(), f.seq);
    }
    Ok(())
}

// ------------------------------------------------------------------ GUI

/// Create the event loop, optionally forcing the Linux display backend.
pub(crate) fn make_event_loop(backend: Option<&str>) -> Result<winit::event_loop::EventLoop<()>, String> {
    let mut b = winit::event_loop::EventLoop::builder();
    #[cfg(windows)]
    {
        use winit::platform::windows::EventLoopBuilderExtWindows;
        b.with_msg_hook(rawmouse::hook);
    }
    match backend {
        None => {}
        #[cfg(all(unix, not(target_os = "macos")))]
        Some("x11") => {
            use winit::platform::x11::EventLoopBuilderExtX11;
            b.with_x11();
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        Some("wayland") => {
            use winit::platform::wayland::EventLoopBuilderExtWayland;
            b.with_wayland();
        }
        Some(other) => return Err(format!("unsupported --backend '{}' on this platform", other)),
    }
    b.build().map_err(|e| e.to_string())
}

fn main() {
    let has_console = console::attach();
    let mut a = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(2);
        }
    };
    // settings.toml: environment switches, and where the GUI's log goes
    {
        let s = settings::Settings::load();
        let log = if a.headless { Some("") } else { s.log_file.as_deref() };
        console::apply_settings(&s.env, log, has_console);
    }
    // no machine given: reopen the last one (GUI only)
    if a.machine.as_os_str().is_empty() {
        match settings::Settings::load().last_machine {
            Some(p) if !a.headless => a.machine = p.trim_start_matches(r"\\?\").into(),
            _ => {
                eprintln!("emu {}", env!("CARGO_PKG_VERSION"));
                eprintln!("usage: emu <machine.toml | pc8801fh | pc8001mk2 | mz700 ...> [--fd0 disk.d88] [--insert slot=file] [--headless ...] [--version]");
                std::process::exit(2);
            }
        }
    }
    a.machine = paths::resolve_machine_arg(&a.machine);
    let mut m = match load_machine(&a.machine) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("error: {}", e);
            if !a.headless {
                gui::startup_error(&a.machine, &e);
            }
            std::process::exit(1);
        }
    };
    for (k, v) in &a.sets {
        if let Err(e) = m.set_switch(k, *v) {
            eprintln!("{}", e);
        }
    }
    if !a.sets.is_empty() {
        m.reset();
    }
    if a.headless {
        for (slot, p) in &a.disks {
            if let Err(e) = insert_disk(&mut m, slot, p) {
                eprintln!("{}", e);
            }
        }
        for slot in &a.protects {
            if let Err(e) = m.protect_all_images(slot) {
                eprintln!("{}: {}", slot, e);
            }
        }
        for slot in &a.record {
            if let Err(e) = m.media_command(slot, emu_core::MediaCmd::Record) {
                eprintln!("{}: {}", slot, e);
            }
        }
        if let Err(e) = headless(m, &a) {
            eprintln!("error: {}", e);
            std::process::exit(1);
        }
        return;
    }
    let path = if a.machine.to_string_lossy().starts_with(paths::BUILTIN) { a.machine.clone() } else { a.machine.canonicalize().unwrap_or(a.machine.clone()) };
    let mut g = gui::Gui::new(m, path, a.disks.clone(), a.scale.as_deref().and_then(gui::Scale::parse));
    for slot in &a.protects {
        g.write_protect(slot);
    }
    if let Err(e) = gui::run(g, a.backend.as_deref()) {
        eprintln!("cannot open a window: {}", e);
        std::process::exit(1);
    }
}

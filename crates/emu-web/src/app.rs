//! The browser app: an eframe (WebGL) page with the same machine-driven menus as
//! the desktop. Files live in the browser (IndexedDB): ROMs the user added, and
//! every disk or tape inserted, which is written back there while it changes.

use crate::glue;
use crate::loader::{self, MachineRef, RomEntry, RomSrc};
use eframe::egui;
use emu_modules::emu_core::{key_code, Machine, MediaCmd, MediaKind, MediaStatus, TapeState};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use web_time::{Duration, Instant};

static JA: AtomicBool = AtomicBool::new(false);

fn t(ja: &'static str, en: &'static str) -> &'static str {
    if JA.load(Ordering::Relaxed) { ja } else { en }
}

fn ja_or<'a>(ja: &'a str, en: &'a str) -> &'a str {
    if JA.load(Ordering::Relaxed) && !ja.is_empty() { ja } else { en }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Speed {
    X1,
    X2,
    X4,
    Max,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Scale {
    Smooth,
    Sharp,
    Integer,
}

impl Scale {
    fn parse(s: &str) -> Option<Scale> {
        match s {
            "smooth" => Some(Scale::Smooth),
            "sharp" => Some(Scale::Sharp),
            "integer" => Some(Scale::Integer),
            _ => None,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Scale::Smooth => "smooth",
            Scale::Sharp => "sharp",
            Scale::Integer => "integer",
        }
    }
    fn next(self) -> Scale {
        match self {
            Scale::Smooth => Scale::Sharp,
            Scale::Sharp => Scale::Integer,
            Scale::Integer => Scale::Smooth,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum PadMode {
    Off,
    Joystick,
    Keys(usize),
}

impl PadMode {
    fn key(self) -> String {
        match self {
            PadMode::Off => "off".into(),
            PadMode::Joystick => "joystick".into(),
            PadMode::Keys(n) => format!("keys:{}", n),
        }
    }
}

/// What a file picker was opened for.
enum Purpose {
    Insert(String),
    Roms,
    MachineDef,
}

/// Results of asynchronous work, handled on the next frame.
enum Done {
    Machine(MachineRef, Result<Machine, String>, Vec<RomEntry>),
    Picked(Purpose, Vec<(String, Vec<u8>)>),
    LibraryFile(String, String, Option<Vec<u8>>),
    Library(Vec<String>),
    UserMachines(Vec<(String, Vec<u8>)>),
    RomsStored(usize),
    Note(String),
}

type Inbox = Rc<RefCell<Vec<Done>>>;

enum Action {
    Reset,
    LoadMachine(MachineRef),
    OpenMachineDef,
    InsertDialog(String),
    InsertLibrary(String, String),
    Eject(String),
    Save(String),
    Download(String),
    Media(String, MediaCmd),
    SetSwitch(String, u32),
    EditDip(String),
    Scale(Scale),
    Fullscreen,
    Speed(Speed),
    Pause(bool),
    CharInput(bool),
    Gamepad(PadMode),
    TapeTurbo(bool),
    AddRoms,
    DeleteRom(String),
    DeleteLibrary(String),
}

/// A media slot's file in browser storage.
#[derive(Clone)]
struct Stored {
    name: String,
    /// hash of what was last written to storage
    hash: u64,
    /// activity counter at the last check
    activity: u64,
}

fn fnv(d: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in d {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn media_key(machine: &str, name: &str) -> String {
    format!("media/{}/{}", machine, name)
}

fn ext_of(name: &str) -> String {
    name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default()
}

fn slot_label(slots: &[emu_modules::emu_core::machine::MediaSlot], slot: &str) -> String {
    let Some(s) = slots.iter().find(|s| s.name == slot) else { return slot.to_string() };
    let same: Vec<_> = slots.iter().filter(|x| x.info.kind == s.info.kind).collect();
    let n = same.iter().position(|x| x.name == slot).unwrap_or(0) + 1;
    let many = same.len() > 1;
    match s.info.kind {
        MediaKind::Floppy => format!("{}{}", t("ドライブ", "Drive "), n),
        MediaKind::Tape if !many => t("データレコーダ", "Data recorder").to_string(),
        MediaKind::Tape => format!("{} {}", t("テープ", "Tape"), n),
        MediaKind::Other => s.info.label.clone(),
    }
}

fn fmt_time(s: f64) -> String {
    let s = s.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

fn pad_state_text(s: u32) -> String {
    const NAMES: [&str; 12] = ["↑", "↓", "←", "→", "A", "B", "X", "Y", "L", "R", "Sel", "Start"];
    NAMES.iter().enumerate().filter(|(i, _)| s & (1 << i) != 0).map(|(_, n)| *n).collect::<Vec<_>>().join(" ")
}

fn spawn(f: impl std::future::Future<Output = ()> + 'static) {
    wasm_bindgen_futures::spawn_local(f);
}

pub struct WebApp {
    m: Option<Machine>,
    /// the definition shown (or being loaded)
    mref: MachineRef,
    loading: bool,
    load_error: Option<String>,
    roms: Vec<RomEntry>,
    inbox: Inbox,
    audio_rate: f64,
    last: Instant,
    speed: Speed,
    paused: bool,
    scale: Scale,
    tape_turbo: bool,
    tex: Option<egui::TextureHandle>,
    tex_seq: u64,
    tex_filter: Option<Scale>,
    leds: HashMap<String, (u64, Instant)>,
    stored: HashMap<String, Stored>,
    library: Vec<String>,
    user_machines: Vec<(String, Vec<u8>)>,
    autosave: Instant,
    dip: Option<(String, u32)>,
    about: bool,
    files_window: bool,
    message: Option<(String, Instant)>,
    char_input: bool,
    pad_mode: PadMode,
    /// browser pad index -> (joystick port, last state sent)
    pad_sent: HashMap<u32, (u32, u32)>,
    pads: Vec<glue::PadEv>,
    held: HashSet<String>,
    /// when each held key went down, and key events not applied yet
    down_at: HashMap<String, Instant>,
    key_queue: std::collections::VecDeque<glue::KeyEv>,
    /// a queued key press waits until then (a moment after the last release)
    key_gate: Instant,
    ctrl: bool,
    alt: bool,
    shift: bool,
    frames: u32,
    fps_t: Instant,
    fps: f32,
    actions: Vec<Action>,
}

impl WebApp {
    pub fn new(cc: &eframe::CreationContext<'_>, font: Option<Vec<u8>>) -> WebApp {
        if let Some(bytes) = font {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert("cjk".into(), Arc::new(egui::FontData::from_owned(bytes)));
            fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "cjk".into());
            fonts.families.entry(egui::FontFamily::Monospace).or_default().push("cjk".into());
            cc.egui_ctx.set_fonts(fonts);
            JA.store(true, Ordering::Relaxed);
        }
        cc.egui_ctx.set_theme(egui::Theme::Dark);
        let japanese_keyboard = glue::language().starts_with("ja");
        let char_input = match glue::pref_get("key_input").as_deref() {
            Some("char") => true,
            Some("position") => false,
            _ => !japanese_keyboard,
        };
        let rate = glue::audio_rate();
        let builtin = emu_modules::builtin_machines();
        let saved = glue::pref_get("machine");
        let mref = saved
            .as_deref()
            .and_then(|k| k.strip_prefix("builtin:"))
            .filter(|f| emu_modules::builtin_file(f).is_some())
            .map(|f| MachineRef::Builtin(f.to_string()))
            .or_else(|| builtin.iter().find(|(f, _)| *f == "pc8801fh.toml").or(builtin.first()).map(|(f, _)| MachineRef::Builtin(f.to_string())))
            .unwrap_or(MachineRef::Builtin(String::new()));
        let mut app = WebApp {
            m: None,
            mref: mref.clone(),
            loading: false,
            load_error: None,
            roms: vec![],
            inbox: Rc::new(RefCell::new(vec![])),
            audio_rate: if rate > 0.0 { rate } else { 48000.0 },
            last: Instant::now(),
            speed: Speed::X1,
            paused: false,
            scale: glue::pref_get("scale").as_deref().and_then(Scale::parse).unwrap_or(Scale::Smooth),
            tape_turbo: glue::pref_get("tape_turbo").as_deref() != Some("0"),
            tex: None,
            tex_seq: u64::MAX,
            tex_filter: None,
            leds: HashMap::new(),
            stored: HashMap::new(),
            library: vec![],
            user_machines: vec![],
            autosave: Instant::now(),
            dip: None,
            about: false,
            files_window: false,
            message: None,
            char_input,
            pad_mode: PadMode::Off,
            pad_sent: HashMap::new(),
            pads: vec![],
            held: HashSet::new(),
            down_at: HashMap::new(),
            key_queue: Default::default(),
            key_gate: Instant::now(),
            ctrl: false,
            alt: false,
            shift: false,
            frames: 0,
            fps_t: Instant::now(),
            fps: 0.0,
            actions: vec![],
        };
        // a saved user definition: load the list first, then that machine
        let inbox = app.inbox.clone();
        let want_user = saved.as_deref().and_then(|k| k.strip_prefix("user:")).map(|s| s.to_string());
        spawn(async move {
            let mut list = vec![];
            for k in glue::db_keys("machine/").await {
                if let Some(d) = glue::db_get(&k).await {
                    list.push((k["machine/".len()..].to_string(), d));
                }
            }
            let user = want_user.and_then(|w| list.iter().find(|(f, _)| *f == w).cloned());
            inbox.borrow_mut().push(Done::UserMachines(list));
            if let Some((f, d)) = user {
                let r = MachineRef::User(f, d);
                let (res, roms) = loader::build(&r).await;
                inbox.borrow_mut().push(Done::Machine(r, res, roms));
            }
        });
        if !matches!(saved.as_deref(), Some(k) if k.starts_with("user:")) {
            app.load(mref);
        } else {
            app.loading = true;
        }
        app
    }

    fn notify(&mut self, s: impl Into<String>) {
        let s = s.into();
        log::info!("{}", s);
        self.message = Some((s, Instant::now()));
    }

    fn machine_name(&self) -> String {
        match &self.m {
            Some(m) => m.info.name.clone(),
            None => self.mref.name().unwrap_or_default(),
        }
    }

    // ------------------------------------------------------------ machine

    fn load(&mut self, r: MachineRef) {
        self.loading = true;
        self.mref = r.clone();
        let inbox = self.inbox.clone();
        spawn(async move {
            let (res, roms) = loader::build(&r).await;
            inbox.borrow_mut().push(Done::Machine(r, res, roms));
        });
    }

    fn reload(&mut self) {
        let r = self.mref.clone();
        self.load(r);
    }

    fn machine_built(&mut self, r: MachineRef, res: Result<Machine, String>, roms: Vec<RomEntry>) {
        self.loading = false;
        self.roms = roms;
        self.mref = r.clone();
        match res {
            Ok(mut m) => {
                self.flush_media();
                self.release_input();
                m.set_audio_rate(self.audio_rate);
                let name = m.info.name.clone();
                if let Some(saved) = glue::pref_get(&format!("switches.{}", name)) {
                    for kv in saved.split(',') {
                        if let Some((k, v)) = kv.split_once('=') {
                            if let Ok(v) = v.parse() {
                                let _ = m.set_switch(k, v);
                            }
                        }
                    }
                    m.reset();
                }
                self.m = Some(m);
                self.pad_mode = self.saved_pad_mode();
                self.stored.clear();
                self.leds.clear();
                self.tex_seq = u64::MAX;
                self.load_error = None;
                self.last = Instant::now();
                glue::pref_set("machine", &r.key());
                self.refresh_library();
                self.notify(name);
            }
            Err(e) => {
                // keep running what was there before, if anything
                if self.m.as_ref().is_some_and(|m| Some(m.info.name.clone()) != r.name()) {
                    self.flush_media();
                    self.release_input();
                    self.m = None;
                }
                self.load_error = Some(e);
            }
        }
    }

    fn saved_pad_mode(&self) -> PadMode {
        let Some(m) = &self.m else { return PadMode::Off };
        let nkeys = m.gamepad_keys().len();
        let joy = m.joysticks() > 0;
        let parsed = match glue::pref_get(&format!("gamepad.{}", m.info.name)).as_deref() {
            Some("off") => Some(PadMode::Off),
            Some("joystick") if joy => Some(PadMode::Joystick),
            Some(s) => s.strip_prefix("keys:").and_then(|n| n.parse().ok()).filter(|n| *n < nkeys).map(PadMode::Keys),
            None => None,
        };
        parsed.unwrap_or(if joy {
            PadMode::Joystick
        } else if nkeys > 0 {
            PadMode::Keys(0)
        } else {
            PadMode::Off
        })
    }

    fn save_switch(&self, name: &str, v: u32) {
        let Some(m) = &self.m else { return };
        let key = format!("switches.{}", m.info.name);
        let mut map: Vec<(String, String)> = glue::pref_get(&key)
            .unwrap_or_default()
            .split(',')
            .filter_map(|kv| kv.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())))
            .filter(|(k, _)| k != name)
            .collect();
        map.push((name.to_string(), v.to_string()));
        glue::pref_set(&key, &map.iter().map(|(k, v)| format!("{}={}", k, v)).collect::<Vec<_>>().join(","));
    }

    fn refresh_library(&self) {
        let machine = self.machine_name();
        let inbox = self.inbox.clone();
        spawn(async move {
            let prefix = media_key(&machine, "");
            let mut v: Vec<String> = glue::db_keys(&prefix).await.into_iter().map(|k| k[prefix.len()..].to_string()).collect();
            v.sort_by_key(|s| s.to_lowercase());
            inbox.borrow_mut().push(Done::Library(v));
        });
    }

    // ------------------------------------------------------------ media

    fn insert_data(&mut self, slot: &str, name: &str, data: Vec<u8>, store: bool) {
        self.write_back(slot);
        let Some(m) = &mut self.m else { return };
        let machine = m.info.name.clone();
        match m.insert_media(slot, data.clone(), name) {
            Ok(()) => {
                let hash = fnv(&data);
                let activity = m.media_status(slot).map(|s| s.activity).unwrap_or(0);
                self.stored.insert(slot.to_string(), Stored { name: name.to_string(), hash, activity });
                if store {
                    let key = media_key(&machine, name);
                    let inbox = self.inbox.clone();
                    spawn(async move {
                        if let Err(e) = glue::db_put(&key, &data).await {
                            inbox.borrow_mut().push(Done::Note(e));
                        }
                    });
                    if !self.library.iter().any(|n| n == name) {
                        self.library.push(name.to_string());
                        self.library.sort_by_key(|s| s.to_lowercase());
                    }
                }
                self.notify(format!("{} ← {}", slot, name));
            }
            Err(e) => self.notify(format!("{}: {}", name, e)),
        }
    }

    /// Write the slot's contents to browser storage if they changed.
    fn write_back(&mut self, slot: &str) {
        let Some(m) = &self.m else { return };
        let Some(st) = m.media_status(slot) else { return };
        if !st.loaded || !st.modified {
            return;
        }
        let Some(data) = m.save_media(slot) else { return };
        let machine = m.info.name.clone();
        let ext = m.media_slots().into_iter().find(|s| s.name == slot).and_then(|s| s.info.extensions.first().cloned()).unwrap_or_default();
        let entry = self.stored.entry(slot.to_string()).or_insert_with(|| {
            let base = if st.name.is_empty() { format!("untitled-{}", js_sys::Date::now() as u64 / 1000) } else { st.name.clone() };
            let name = if ext_of(&base).is_empty() && !ext.is_empty() { format!("{}.{}", base, ext) } else { base };
            Stored { name, hash: 0, activity: 0 }
        });
        entry.activity = st.activity;
        let hash = fnv(&data);
        if hash == entry.hash {
            return;
        }
        entry.hash = hash;
        let name = entry.name.clone();
        if !self.library.contains(&name) {
            self.library.push(name.clone());
            self.library.sort_by_key(|s| s.to_lowercase());
        }
        let key = media_key(&machine, &name);
        let inbox = self.inbox.clone();
        spawn(async move {
            if let Err(e) = glue::db_put(&key, &data).await {
                inbox.borrow_mut().push(Done::Note(e));
            }
        });
    }

    fn flush_media(&mut self) {
        let slots: Vec<String> = self.m.as_ref().map(|m| m.media_slots().into_iter().map(|s| s.name).collect()).unwrap_or_default();
        for s in slots {
            self.write_back(&s);
        }
    }

    /// Every few seconds, store media that the machine wrote to; tell the page
    /// whether leaving it now would lose changes.
    fn autosave(&mut self) {
        let Some(m) = &self.m else { return };
        let mut unsaved = false;
        let mut due = vec![];
        for s in m.media_slots() {
            let Some(st) = m.media_status(&s.name) else { continue };
            if st.loaded && st.modified && self.stored.get(&s.name).is_none_or(|x| x.activity != st.activity) {
                unsaved = true;
                due.push(s.name);
            }
        }
        glue::set_unsaved(unsaved);
        if self.autosave.elapsed() < Duration::from_secs(3) {
            return;
        }
        self.autosave = Instant::now();
        for s in due {
            self.write_back(&s);
        }
    }

    fn file_dropped(&mut self, name: String, data: Vec<u8>) {
        let ext = ext_of(&name);
        if ext == "toml" {
            self.add_machine_def(name, data);
            return;
        }
        if self.roms.iter().any(|r| r.src == RomSrc::Missing && r.file.eq_ignore_ascii_case(&name)) {
            self.store_roms(vec![(name, data)]);
            return;
        }
        let Some(m) = &self.m else {
            // no machine yet: everything else must be ROMs for the one being set up
            self.store_roms(vec![(name, data)]);
            return;
        };
        let slots: Vec<_> = m.media_slots().into_iter().filter(|s| s.info.extensions.contains(&ext)).collect();
        let pick = if self.shift { slots.get(1).or(slots.first()) } else { slots.first() };
        match pick.map(|s| s.name.clone()) {
            Some(slot) => self.insert_data(&slot, &name, data, true),
            None => self.notify(format!("{}: {}", t("このマシンでは使えない形式です", "unsupported file type for this machine"), ext)),
        }
    }

    fn rom_machine(&self) -> String {
        self.roms.iter().find(|r| r.src == RomSrc::Missing).or(self.roms.first()).map(|r| r.machine.clone()).unwrap_or_else(|| self.machine_name())
    }

    fn store_roms(&mut self, files: Vec<(String, Vec<u8>)>) {
        if files.is_empty() {
            return;
        }
        let machine = self.rom_machine();
        let inbox = self.inbox.clone();
        spawn(async move {
            let n = files.len();
            for (name, data) in files {
                if let Err(e) = glue::db_put(&loader::rom_key(&machine, &name), &data).await {
                    inbox.borrow_mut().push(Done::Note(e));
                }
            }
            inbox.borrow_mut().push(Done::RomsStored(n));
        });
    }

    fn add_machine_def(&mut self, name: String, data: Vec<u8>) {
        if emu_modules::machine_name(&data).is_none() {
            self.notify(format!("{}: {}", name, t("マシン定義ではありません", "not a machine definition")));
            return;
        }
        let key = format!("machine/{}", name);
        let d2 = data.clone();
        spawn(async move {
            let _ = glue::db_put(&key, &d2).await;
        });
        self.user_machines.retain(|(f, _)| *f != name);
        self.user_machines.push((name.clone(), data.clone()));
        self.load(MachineRef::User(name, data));
    }

    // ------------------------------------------------------------ actions

    fn do_action(&mut self, a: Action) {
        match a {
            Action::Reset => {
                if let Some(m) = &mut self.m {
                    m.reset();
                }
            }
            Action::LoadMachine(r) => self.load(r),
            Action::OpenMachineDef => self.pick(Purpose::MachineDef, ".toml", false),
            Action::InsertDialog(slot) => {
                let exts = self.m.as_ref().and_then(|m| m.media_slots().into_iter().find(|s| s.name == slot)).map(|s| s.info.extensions).unwrap_or_default();
                let accept = exts.iter().map(|e| format!(".{}", e)).collect::<Vec<_>>().join(",");
                self.pick(Purpose::Insert(slot), &accept, false);
            }
            Action::InsertLibrary(slot, name) => {
                let key = media_key(&self.machine_name(), &name);
                let inbox = self.inbox.clone();
                spawn(async move {
                    let d = glue::db_get(&key).await;
                    inbox.borrow_mut().push(Done::LibraryFile(slot, name, d));
                });
            }
            Action::Eject(slot) => {
                self.write_back(&slot);
                if let Some(m) = &mut self.m {
                    m.eject_media(&slot);
                }
                self.stored.remove(&slot);
            }
            Action::Save(slot) => {
                self.write_back(&slot);
                if let Some(s) = self.stored.get(&slot) {
                    let n = s.name.clone();
                    self.notify(format!("{} → {}", slot, n));
                }
            }
            Action::Download(slot) => {
                let Some(m) = &self.m else { return };
                match m.save_media(&slot) {
                    Some(d) => {
                        let st = m.media_status(&slot).unwrap_or_default();
                        let ext = m.media_slots().into_iter().find(|s| s.name == slot).and_then(|s| s.info.extensions.first().cloned()).unwrap_or_default();
                        let name = self.stored.get(&slot).map(|s| s.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| {
                            if st.name.is_empty() { format!("untitled.{}", ext) } else { st.name.clone() }
                        });
                        glue::download(&name, &d);
                    }
                    None => self.notify(t("保存する内容がありません", "Nothing to save")),
                }
            }
            Action::Media(slot, cmd) => {
                let blank = cmd == MediaCmd::NewBlank;
                if let Some(m) = &mut self.m {
                    if let Err(e) = m.media_command(&slot, cmd) {
                        self.notify(e);
                    } else if blank {
                        self.stored.remove(&slot);
                    }
                }
            }
            Action::SetSwitch(name, v) => {
                let Some(m) = &mut self.m else { return };
                let reset = m.switches().iter().find(|s| s.name == name).is_some_and(|s| s.reset);
                if m.set_switch(&name, v).is_ok() {
                    if reset {
                        m.reset();
                    }
                    self.save_switch(&name, v);
                }
            }
            Action::EditDip(name) => {
                let v = self.m.as_ref().and_then(|m| m.switch_value(&name)).unwrap_or(0);
                self.dip = Some((name, v));
            }
            Action::Scale(s) => {
                self.scale = s;
                glue::pref_set("scale", s.name());
            }
            Action::Fullscreen => glue::toggle_fullscreen(),
            Action::Speed(s) => self.speed = s,
            Action::Pause(p) => {
                self.paused = p;
                self.last = Instant::now();
            }
            Action::CharInput(c) => {
                self.char_input = c;
                glue::pref_set("key_input", if c { "char" } else { "position" });
            }
            Action::Gamepad(mode) => {
                self.release_pads();
                self.pad_mode = mode;
                if let Some(m) = &self.m {
                    glue::pref_set(&format!("gamepad.{}", m.info.name), &mode.key());
                }
            }
            Action::TapeTurbo(on) => {
                self.tape_turbo = on;
                glue::pref_set("tape_turbo", if on { "1" } else { "0" });
            }
            Action::AddRoms => {
                self.pick(Purpose::Roms, "", true);
            }
            Action::DeleteRom(key) => {
                let inbox = self.inbox.clone();
                spawn(async move {
                    glue::db_delete(&key).await;
                    inbox.borrow_mut().push(Done::RomsStored(0));
                });
            }
            Action::DeleteLibrary(name) => {
                let key = media_key(&self.machine_name(), &name);
                self.library.retain(|n| *n != name);
                spawn(async move { glue::db_delete(&key).await });
            }
        }
    }

    fn pick(&mut self, purpose: Purpose, accept: &str, multiple: bool) {
        let inbox = self.inbox.clone();
        let accept = accept.to_string();
        spawn(async move {
            let files = glue::pick_files(&accept, multiple).await;
            inbox.borrow_mut().push(Done::Picked(purpose, files));
        });
    }

    fn handle(&mut self, d: Done) {
        match d {
            Done::Machine(r, res, roms) => self.machine_built(r, res, roms),
            Done::Picked(_, files) if files.is_empty() => {}
            Done::Picked(Purpose::Insert(slot), mut files) => {
                let (name, data) = files.remove(0);
                self.insert_data(&slot, &name, data, true);
            }
            Done::Picked(Purpose::Roms, files) => self.store_roms(files),
            Done::Picked(Purpose::MachineDef, mut files) => {
                let (name, data) = files.remove(0);
                self.add_machine_def(name, data);
            }
            Done::LibraryFile(slot, name, Some(d)) => self.insert_data(&slot, &name, d, false),
            Done::LibraryFile(_, name, None) => self.notify(format!("{}: {}", name, t("見つかりません", "not found"))),
            Done::Library(v) => self.library = v,
            Done::UserMachines(v) => self.user_machines = v,
            Done::RomsStored(n) => {
                if n > 0 {
                    self.notify(format!("{} {}", n, t("個の ROM をブラウザに保存しました", "ROM file(s) stored in the browser")));
                }
                self.reload();
            }
            Done::Note(s) => self.notify(s),
        }
    }

    // ------------------------------------------------------------ input

    fn release_input(&mut self) {
        let held: Vec<String> = self.held.drain().collect();
        self.down_at.clear();
        self.key_queue.clear();
        if let Some(m) = &mut self.m {
            for k in held {
                if let Some(c) = key_code(&k) {
                    m.key_event(c, false);
                }
            }
        }
        self.release_pads();
        self.ctrl = false;
        self.alt = false;
        self.shift = false;
    }

    fn hotkey(&mut self, key: &str) -> bool {
        let Some(m) = &mut self.m else { return false };
        let Some(h) = m.hotkeys().iter().find(|h| h.key == key).cloned() else { return false };
        match h.action.as_str() {
            "reset" => m.reset(),
            "toggle" => {
                if let Some(v) = m.switch_value(&h.switch) {
                    self.actions.push(Action::SetSwitch(h.switch.clone(), if v == 0 { 1 } else { 0 }));
                }
            }
            "cycle" => {
                if let Some(sw) = m.switches().iter().find(|s| s.name == h.switch) {
                    let cur = m.switch_value(&h.switch).unwrap_or(0);
                    let vals: Vec<u32> = sw.choices.iter().map(|c| c.1).collect();
                    if !vals.is_empty() {
                        let i = vals.iter().position(|v| *v == cur).map(|i| (i + 1) % vals.len()).unwrap_or(0);
                        self.actions.push(Action::SetSwitch(h.switch.clone(), vals[i]));
                    }
                }
            }
            "set" => self.actions.push(Action::SetSwitch(h.switch.clone(), h.value)),
            "filter" => self.actions.push(Action::Scale(self.scale.next())),
            "fullscreen" => self.actions.push(Action::Fullscreen),
            other => log::warn!("unknown hotkey action '{}'", other),
        }
        true
    }

    fn keys(&mut self) {
        // Key events are applied in order, and a key stays down for a minimum time:
        // a press and release within one frame (or a burst of them) would otherwise
        // be missed or merged by the machine's keyboard scan.
        const MIN_HOLD: Duration = Duration::from_millis(60);
        const GAP: Duration = Duration::from_millis(50);
        self.key_queue.extend(glue::take_keys());
        let now = Instant::now();
        while let Some(k) = self.key_queue.front() {
            if !k.down && k.code != "__blur" && self.down_at.get(&k.code).is_some_and(|t| now < *t + MIN_HOLD) {
                break;
            }
            if k.down && !k.repeat && now < self.key_gate {
                break;
            }
            let k = self.key_queue.pop_front().unwrap();
            if k.code == "__blur" {
                self.release_input();
                break;
            }
            if !k.repeat {
                if k.down {
                    self.down_at.insert(k.code.clone(), now);
                } else if self.down_at.remove(&k.code).is_some() {
                    self.key_gate = now + GAP;
                }
            }
            self.key(k);
        }
    }

    fn key(&mut self, k: glue::KeyEv) {
        match k.code.as_str() {
            "ShiftLeft" | "ShiftRight" => self.shift = k.down,
            "ControlLeft" | "ControlRight" => self.ctrl = k.down,
            "AltLeft" | "AltRight" => self.alt = k.down,
            _ => {}
        }
        if k.repeat {
            return;
        }
        if k.down && self.hotkey(&k.code) {
            return;
        }
        let Some(m) = &mut self.m else { return };
        if m.hotkeys().iter().any(|h| h.key == k.code) {
            return;
        }
        let Some(code) = key_code(&k.code) else { return };
        if k.down {
            self.held.insert(k.code.clone());
        } else {
            self.held.remove(&k.code);
        }
        if self.char_input && !self.ctrl && !self.alt {
            let mut it = k.key.chars();
            let ch = match (it.next(), it.next()) {
                (Some(c), None) if !c.is_control() => Some(c),
                _ => None,
            };
            m.char_event(code, if k.down { ch } else { None }, k.down);
        } else {
            m.key_event(code, k.down);
        }
    }

    fn send_pad(&mut self, port: u32, old: u32, new: u32) {
        use emu_modules::emu_core::host::PAD_BUTTONS;
        let Some(m) = &mut self.m else { return };
        match self.pad_mode {
            PadMode::Off => {}
            PadMode::Joystick => {
                if port < m.joysticks() {
                    m.pad(port, new);
                }
            }
            PadMode::Keys(n) => {
                let Some(g) = m.gamepad_keys().get(n).cloned() else { return };
                let mut keys: Vec<&str> = vec![&g.up, &g.down, &g.left, &g.right];
                keys.extend(g.buttons.iter().map(|s| s.as_str()).chain(std::iter::repeat("")).take(PAD_BUTTONS));
                for (bit, k) in keys.iter().enumerate() {
                    let b = 1u32 << bit;
                    if (old ^ new) & b == 0 || k.is_empty() {
                        continue;
                    }
                    if let Some(code) = key_code(k) {
                        m.key_event(code, new & b != 0);
                    }
                }
            }
        }
    }

    fn release_pads(&mut self) {
        let sent: Vec<(u32, u32)> = self.pad_sent.drain().map(|(_, v)| v).collect();
        for (port, s) in sent {
            if s != 0 {
                self.send_pad(port, s, 0);
            }
        }
    }

    /// Browser pads in the order the browser lists them: the first is joystick 1.
    fn poll_pads(&mut self) {
        self.pads = glue::poll_pads();
        let now: Vec<(u32, u32)> = self.pads.iter().map(|p| (p.index, p.state)).collect();
        // a pad that left, or moved to another position, lets go of what it held
        let stale: Vec<u32> = self
            .pad_sent
            .iter()
            .filter(|(i, (port, _))| now.iter().position(|(j, _)| j == *i) != Some(*port as usize))
            .map(|(i, _)| *i)
            .collect();
        for i in stale {
            if let Some((port, s)) = self.pad_sent.remove(&i) {
                if s != 0 {
                    self.send_pad(port, s, 0);
                }
            }
        }
        for (port, (idx, state)) in now.into_iter().enumerate() {
            let old = self.pad_sent.get(&idx).map(|v| v.1).unwrap_or(0);
            if old != state || !self.pad_sent.contains_key(&idx) {
                self.pad_sent.insert(idx, (port as u32, state));
                if old != state {
                    self.send_pad(port as u32, old, state);
                }
            }
        }
    }

    // ------------------------------------------------------------ emulation

    fn step(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last).min(Duration::from_millis(100));
        self.last = now;
        let Some(m) = &mut self.m else { return };
        if self.paused {
            return;
        }
        let ps = dt.as_nanos() as u64 * 1000;
        let turbo = self.tape_turbo && m.media_slots().iter().any(|s| m.media_status(&s.name).and_then(|st| st.tape).is_some_and(|t| t.moving));
        let speed = if turbo { Speed::Max } else { self.speed };
        match speed {
            Speed::X1 => m.run_for(ps),
            Speed::X2 => m.run_for(ps * 2),
            Speed::X4 => m.run_for(ps * 4),
            Speed::Max => {
                let budget = Instant::now() + Duration::from_millis(12);
                while Instant::now() < budget {
                    m.run_for(5 * emu_modules::emu_core::MS);
                }
                self.last = Instant::now();
            }
        }
        let samples = m.take_audio();
        if speed == Speed::X1 && glue::audio_running() {
            glue::audio_push(&samples);
        }
    }

    fn update_texture(&mut self, ctx: &egui::Context) {
        let Some(m) = &self.m else { return };
        let Some(f) = m.screen(0) else { return };
        if f.seq == self.tex_seq && self.tex_filter == Some(self.scale) && self.tex.is_some() {
            return;
        }
        let mut rgba = Vec::with_capacity(f.pixels.len() * 4);
        for p in &f.pixels {
            rgba.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8, 255]);
        }
        let img = egui::ColorImage::from_rgba_unmultiplied([f.width as usize, f.height as usize], &rgba);
        let opts = if self.scale == Scale::Smooth { egui::TextureOptions::LINEAR } else { egui::TextureOptions::NEAREST };
        match &mut self.tex {
            Some(tex) => tex.set(img, opts),
            None => self.tex = Some(ctx.load_texture("screen", img, opts)),
        }
        self.tex_seq = f.seq;
        self.tex_filter = Some(self.scale);
    }

    // ------------------------------------------------------------ UI

    fn ui(&mut self, ctx: &egui::Context) {
        self.update_texture(ctx);
        let mut acts: Vec<Action> = vec![];
        // dialogs taller than the window scroll instead of running off it
        let fit_h = (ctx.screen_rect().height() - 16.0).max(120.0);
        let slots = self.m.as_ref().map(|m| m.media_slots()).unwrap_or_default();
        let status: Vec<(String, MediaStatus)> =
            slots.iter().map(|s| (s.name.clone(), self.m.as_ref().and_then(|m| m.media_status(&s.name)).unwrap_or_default())).collect();

        egui::TopBottomPanel::top("menu").show(ctx, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                ui.menu_button(t("ファイル", "File"), |ui| {
                    ui.menu_button(t("マシン", "Machine"), |ui| {
                        for (f, name) in emu_modules::builtin_machines() {
                            let r = MachineRef::Builtin(f.to_string());
                            if ui.radio(self.mref == r, name).clicked() {
                                acts.push(Action::LoadMachine(r));
                            }
                        }
                        if !self.user_machines.is_empty() {
                            ui.separator();
                            for (f, d) in &self.user_machines {
                                let r = MachineRef::User(f.clone(), d.clone());
                                let name = emu_modules::machine_name(d).unwrap_or_else(|| f.clone());
                                if ui.radio(self.mref.key() == r.key(), name).on_hover_text(f).clicked() {
                                    acts.push(Action::LoadMachine(r));
                                }
                            }
                        }
                        ui.separator();
                        if ui.button(t("定義ファイルを開く…", "Open definition…")).clicked() {
                            acts.push(Action::OpenMachineDef);
                        }
                    });
                    if ui.button(t("リセット", "Reset")).clicked() {
                        acts.push(Action::Reset);
                    }
                    if ui.button(t("ROM とブラウザ内のファイル…", "ROMs and stored files…")).clicked() {
                        self.files_window = true;
                    }
                });
                for (kind, title) in [(MediaKind::Floppy, t("ディスク", "Disk")), (MediaKind::Tape, t("テープ", "Tape")), (MediaKind::Other, t("メディア", "Media"))] {
                    let these: Vec<_> = slots.iter().filter(|s| s.info.kind == kind).collect();
                    if these.is_empty() {
                        continue;
                    }
                    ui.menu_button(title, |ui| {
                        for s in these {
                            let st = status.iter().find(|x| x.0 == s.name).map(|x| x.1.clone()).unwrap_or_default();
                            let lbl = slot_label(&slots, &s.name);
                            let head = if st.loaded { format!("{}: {}", lbl, st.name) } else { format!("{}: {}", lbl, t("(空)", "(empty)")) };
                            ui.menu_button(head, |ui| self.media_menu(ui, &s.name, kind, &s.info.extensions, &st, &mut acts));
                        }
                    });
                }
                if let Some(m) = &self.m {
                    ui.menu_button(t("設定", "Settings"), |ui| {
                        let mut any_reset = false;
                        for sw in m.switches() {
                            let cur = m.switch_value(&sw.name).unwrap_or(0);
                            let base = ja_or(&sw.label_ja, &sw.label).to_string();
                            let label = if sw.reset {
                                any_reset = true;
                                format!("{} ※", base)
                            } else {
                                base
                            };
                            if sw.choices.is_empty() {
                                if ui.button(format!("{} = {:#04X}…", label, cur)).clicked() {
                                    acts.push(Action::EditDip(sw.name.clone()));
                                }
                            } else {
                                ui.menu_button(label, |ui| {
                                    for (k, (cl, cv)) in sw.choices.iter().enumerate() {
                                        let cl = ja_or(sw.choices_ja.get(k).map(|s| s.as_str()).unwrap_or(""), cl);
                                        if ui.radio(cur == *cv, cl).clicked() {
                                            acts.push(Action::SetSwitch(sw.name.clone(), *cv));
                                        }
                                    }
                                });
                            }
                        }
                        if any_reset {
                            ui.small(t("※ 変更するとリセットされます", "※ changing resets the machine"));
                        }
                        ui.separator();
                        ui.menu_button(t("速度", "Speed"), |ui| {
                            for (s, l) in [(Speed::X1, t("等速", "Normal")), (Speed::X2, "×2"), (Speed::X4, "×4"), (Speed::Max, t("最大", "Maximum"))] {
                                if ui.radio(self.speed == s, l).clicked() {
                                    acts.push(Action::Speed(s));
                                }
                            }
                        });
                        let mut p = self.paused;
                        if ui.checkbox(&mut p, t("一時停止", "Pause")).changed() {
                            acts.push(Action::Pause(p));
                        }
                        let mut tt = self.tape_turbo;
                        if ui.checkbox(&mut tt, t("テープ動作中は最高速で実行", "Full speed while a tape moves")).changed() {
                            acts.push(Action::TapeTurbo(tt));
                        }
                        ui.separator();
                        ui.menu_button(t("ゲームパッド", "Gamepad"), |ui| {
                            if self.pads.is_empty() {
                                ui.label(t("(ボタンを押すと認識されます)", "(press a button to connect)"));
                            }
                            for (i, p) in self.pads.iter().enumerate() {
                                let to = if self.pad_mode == PadMode::Joystick && (i as u32) < m.joysticks() {
                                    format!("{} {}", t("→ ジョイスティック", "→ joystick"), i + 1)
                                } else {
                                    String::new()
                                };
                                ui.label(format!("{} {}  [{}]", p.name, to, pad_state_text(p.state)));
                            }
                            ui.separator();
                            if m.joysticks() > 0 && ui.radio(self.pad_mode == PadMode::Joystick, t("ジョイスティックとして", "As joystick")).clicked() {
                                acts.push(Action::Gamepad(PadMode::Joystick));
                            }
                            for (i, g) in m.gamepad_keys().iter().enumerate() {
                                let label = format!("{}: {}", t("キーボード", "Keyboard"), ja_or(&g.label_ja, &g.label));
                                if ui.radio(self.pad_mode == PadMode::Keys(i), label).clicked() {
                                    acts.push(Action::Gamepad(PadMode::Keys(i)));
                                }
                            }
                            if ui.radio(self.pad_mode == PadMode::Off, t("使わない", "Off")).clicked() {
                                acts.push(Action::Gamepad(PadMode::Off));
                            }
                        });
                        ui.add_enabled_ui(m.has_char_input(), |ui| {
                            ui.menu_button(t("キー入力", "Keyboard input"), |ui| {
                                if ui.radio(self.char_input, t("文字 (ホストのキー配列どおり)", "Characters (host layout)")).clicked() {
                                    acts.push(Action::CharInput(true));
                                }
                                if ui.radio(!self.char_input, t("位置 (日本語キーボードの配置)", "Key positions (Japanese layout)")).clicked() {
                                    acts.push(Action::CharInput(false));
                                }
                            });
                        });
                    });
                }
                ui.menu_button(t("表示", "View"), |ui| {
                    for (s, l) in [(Scale::Smooth, t("なめらか", "Smooth")), (Scale::Sharp, t("くっきり", "Sharp")), (Scale::Integer, t("整数倍", "Integer"))] {
                        if ui.radio(self.scale == s, l).clicked() {
                            acts.push(Action::Scale(s));
                        }
                    }
                    ui.separator();
                    if ui.button(t("全画面", "Fullscreen")).clicked() {
                        acts.push(Action::Fullscreen);
                    }
                });
                ui.menu_button(t("ヘルプ", "Help"), |ui| {
                    if ui.button(t("キー割り当てとこのソフトについて", "Keys and about")).clicked() {
                        self.about = true;
                    }
                });
            });
        });

        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                let Some(m) = &self.m else {
                    ui.label(if self.loading { t("読み込み中…", "Loading…") } else { "" });
                    return;
                };
                ui.label(&m.info.name);
                if let Some((_, hz)) = m.cpus().first() {
                    ui.label(format!("{:.2}MHz", hz / 1e6));
                }
                ui.label(format!("{:.0}fps", self.fps));
                match (self.paused, self.speed) {
                    (true, _) => {
                        ui.colored_label(egui::Color32::YELLOW, t("一時停止", "Paused"));
                    }
                    (false, Speed::X1) => {}
                    (false, s) => {
                        ui.colored_label(egui::Color32::LIGHT_BLUE, format!("{:?}", s));
                    }
                }
                if !glue::audio_running() {
                    ui.separator();
                    ui.colored_label(egui::Color32::GRAY, t("🔇 クリックかキー入力で音が出ます", "🔇 click or press a key for sound"));
                }
                for (slot, st) in &status {
                    ui.separator();
                    let now = Instant::now();
                    let led = self.leds.entry(slot.clone()).or_insert((st.activity, now.checked_sub(Duration::from_secs(1)).unwrap_or(now)));
                    if led.0 != st.activity {
                        *led = (st.activity, now);
                    }
                    let lit = now.duration_since(led.1) < Duration::from_millis(150);
                    match &st.tape {
                        Some(tp) => {
                            let sym = match (tp.state, tp.moving) {
                                (TapeState::Recording, _) => "●",
                                (TapeState::Playing, true) => "▶",
                                (TapeState::Playing, false) => "▷",
                                _ => "■",
                            };
                            let col = if tp.moving { egui::Color32::LIGHT_GREEN } else { egui::Color32::GRAY };
                            ui.colored_label(col, sym);
                            ui.label(if st.loaded { format!("{} {}/{}", st.name, fmt_time(tp.position_s), fmt_time(tp.length_s)) } else { slot_label(&slots, slot) });
                        }
                        None => {
                            ui.colored_label(if lit { egui::Color32::from_rgb(255, 80, 60) } else { egui::Color32::from_gray(70) }, "●");
                            ui.label(if st.loaded { st.name.clone() } else { slot_label(&slots, slot) });
                        }
                    }
                }
                if let Some((msg, at)) = &self.message {
                    if at.elapsed() < Duration::from_secs(5) {
                        ui.separator();
                        ui.label(msg);
                    }
                }
            });
        });

        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(egui::Color32::BLACK)).show(ctx, |ui| {
            let avail = ui.available_rect_before_wrap();
            match (&self.tex, self.m.as_ref().and_then(|m| m.screen(0))) {
                (Some(tex), Some(f)) => {
                    let (fw, fh) = (f.width as f32, f.height as f32);
                    let aspect = if f.aspect > 0.0 { f.aspect } else { fw / fh };
                    let ppp = ctx.pixels_per_point();
                    let size = match self.scale {
                        Scale::Integer => {
                            let k = ((avail.width() * ppp / fw).min(avail.height() * ppp / fh)).floor().max(1.0);
                            egui::vec2(fw * k / ppp, fh * k / ppp)
                        }
                        _ => {
                            let (mut w, mut h) = (avail.width(), avail.width() / aspect);
                            if h > avail.height() {
                                h = avail.height();
                                w = h * aspect;
                            }
                            egui::vec2(w, h)
                        }
                    };
                    let rect = egui::Rect::from_center_size(avail.center(), size);
                    ui.painter().image(tex.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                }
                _ => {
                    ui.vertical_centered(|ui| {
                        ui.add_space(avail.height() * 0.25);
                        if self.loading {
                            ui.label(t("読み込み中…", "Loading…"));
                        } else if let Some(e) = &self.load_error {
                            ui.heading(self.mref.name().unwrap_or_default());
                            ui.label(e);
                            ui.add_space(8.0);
                            self.rom_help(ui, &mut acts);
                        }
                    });
                }
            }
        });

        // a definition that failed while another machine keeps running
        if let (Some(e), Some(_)) = (&self.load_error, &self.m) {
            let mut open = true;
            let e = e.clone();
            egui::Window::new(self.mref.name().unwrap_or_default()).open(&mut open).collapsible(false).max_height(fit_h).constrain(true).show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.label(e);
                    ui.add_space(8.0);
                    self.rom_help(ui, &mut acts);
                });
            });
            if !open {
                self.load_error = None;
            }
        }

        if let Some((name, mut v)) = self.dip.clone() {
            let label = self.m.as_ref().and_then(|m| m.switches().iter().find(|s| s.name == name).map(|s| ja_or(&s.label_ja, &s.label).to_string())).unwrap_or_default();
            let mut open = true;
            let mut done = false;
            egui::Window::new(label).open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    for bit in (0..8).rev() {
                        let mut on = v & (1 << bit) != 0;
                        if ui.checkbox(&mut on, format!("{}", bit)).changed() {
                            v ^= 1 << bit;
                        }
                    }
                });
                ui.label(format!("= {:#04X}", v));
                ui.horizontal(|ui| {
                    if ui.button("OK").clicked() {
                        acts.push(Action::SetSwitch(name.clone(), v));
                        done = true;
                    }
                    if ui.button(t("キャンセル", "Cancel")).clicked() {
                        done = true;
                    }
                });
            });
            self.dip = if done || !open { None } else { Some((name, v)) };
        }

        if self.about {
            let mut open = true;
            egui::Window::new(t("このソフトについて", "About")).open(&mut open).collapsible(false).max_height(fit_h).constrain(true).show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.strong(format!("emu {} (Web)", env!("CARGO_PKG_VERSION")));
                    ui.separator();
                    if let Some(m) = &self.m {
                        ui.label(format!("{} — {}", m.info.name, m.info.description));
                        ui.separator();
                        ui.label(t("このマシンのショートカット:", "Shortcuts of this machine:"));
                        for h in m.hotkeys() {
                            ui.label(format!("{}: {} {}", h.key, h.action, h.switch));
                        }
                        ui.separator();
                    }
                    ui.label(t(
                        "ファイルをページにドロップすると、メディアとして挿入されます (Shift で 2 台目)。",
                        "Drop a file on the page to insert it (Shift: second drive).",
                    ));
                    ui.label(t(
                        "入れたディスクやテープはブラウザ内に保存され、書き込みも自動で反映されます。",
                        "Inserted disks and tapes are kept in the browser, and writes are saved there automatically.",
                    ));
                    ui.label(t("日本語入力 (IME) はオフにしてください。", "Turn the input method (IME) off."));
                });
            });
            self.about = open;
        }

        if self.files_window {
            let mut open = true;
            egui::Window::new(t("ROM とブラウザ内のファイル", "ROMs and stored files")).open(&mut open).collapsible(false).max_height(fit_h).constrain(true).show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    self.rom_help(ui, &mut acts);
                    ui.separator();
                    ui.label(format!("{} ({})", t("保存したディスク・テープ", "Stored disks and tapes"), self.machine_name()));
                    if self.library.is_empty() {
                        ui.small(t("(なし)", "(none)"));
                    }
                    egui::ScrollArea::vertical().max_height(200.0).id_salt("lib").show(ui, |ui| {
                        for n in &self.library {
                            ui.horizontal(|ui| {
                                ui.label(n);
                                if ui.small_button(t("削除", "Delete")).clicked() {
                                    acts.push(Action::DeleteLibrary(n.clone()));
                                }
                            });
                        }
                    });
                });
            });
            self.files_window = open;
        }

        self.actions.extend(acts);
    }

    /// ROM list of the machine with where each came from, and how to add them.
    fn rom_help(&self, ui: &mut egui::Ui, acts: &mut Vec<Action>) {
        let machine = self.rom_machine();
        ui.label(format!("{} ({})", t("ROM", "ROMs"), machine));
        egui::Grid::new("roms").striped(true).show(ui, |ui| {
            for r in &self.roms {
                ui.label(&r.file);
                match r.src {
                    RomSrc::Browser => {
                        ui.label(t("ブラウザ内", "in the browser"));
                        if ui.small_button(t("削除", "Delete")).clicked() {
                            acts.push(Action::DeleteRom(loader::rom_key(&r.machine, &r.file)));
                        }
                    }
                    RomSrc::Server => {
                        ui.label(t("サーバー", "server"));
                        ui.label("");
                    }
                    RomSrc::Missing => {
                        ui.colored_label(egui::Color32::from_rgb(255, 140, 90), t("なし", "missing"));
                        ui.label("");
                    }
                }
                ui.end_row();
            }
        });
        if ui.button(t("ROM ファイルを追加…", "Add ROM files…")).clicked() {
            acts.push(Action::AddRoms);
        }
        ui.small(t(
            "ROM はこのブラウザの中だけに保存されます。ファイルをページにドロップしても追加できます。",
            "ROMs are stored only inside this browser. You can also drop the files on the page.",
        ));
        ui.small(format!("{} {}{}/ROM/", t("サーバーに置く場合:", "On the server:"), glue::data_base(), loader::machine_dir(&machine)));
    }

    fn media_menu(&self, ui: &mut egui::Ui, slot: &str, kind: MediaKind, exts: &[String], st: &MediaStatus, acts: &mut Vec<Action>) {
        let s = slot.to_string();
        if ui.button(t("開く…", "Open…")).clicked() {
            acts.push(Action::InsertDialog(s.clone()));
        }
        let lib: Vec<&String> = self.library.iter().filter(|n| exts.contains(&ext_of(n))).collect();
        ui.add_enabled_ui(!lib.is_empty(), |ui| {
            ui.menu_button(t("ブラウザ内のファイル", "Stored in the browser"), |ui| {
                egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    for n in lib {
                        if ui.button(n).clicked() {
                            acts.push(Action::InsertLibrary(s.clone(), n.clone()));
                        }
                    }
                });
            });
        });
        match kind {
            MediaKind::Tape => {
                if ui.button(t("新しいテープ (録音)", "New tape (record)")).clicked() {
                    if st.loaded {
                        acts.push(Action::Eject(s.clone()));
                    }
                    acts.push(Action::Media(s.clone(), MediaCmd::Record));
                }
                ui.separator();
                let tp = st.tape.clone().unwrap_or_default();
                ui.add_enabled_ui(st.loaded, |ui| {
                    if ui.radio(tp.state == TapeState::Playing, t("▶ 再生", "▶ Play")).clicked() {
                        acts.push(Action::Media(s.clone(), MediaCmd::Play));
                    }
                    if ui.radio(tp.state == TapeState::Stopped, t("■ 停止", "■ Stop")).clicked() {
                        acts.push(Action::Media(s.clone(), MediaCmd::Stop));
                    }
                    if ui.radio(tp.state == TapeState::Recording, t("● 録音", "● Record")).clicked() {
                        acts.push(Action::Media(s.clone(), MediaCmd::Record));
                    }
                    if ui.button(t("⏮ 巻き戻し", "⏮ Rewind")).clicked() {
                        acts.push(Action::Media(s.clone(), MediaCmd::Rewind));
                    }
                });
            }
            _ => {
                if ui.button(t("新しいブランクディスク", "New blank disk")).clicked() {
                    if st.loaded {
                        acts.push(Action::Eject(s.clone()));
                    }
                    acts.push(Action::Media(s.clone(), MediaCmd::NewBlank));
                }
                if st.images.len() > 1 {
                    ui.separator();
                    for (i, n) in st.images.iter().enumerate() {
                        if ui.radio(st.current_image == i, n).clicked() {
                            acts.push(Action::Media(s.clone(), MediaCmd::SelectImage(i)));
                        }
                    }
                }
                if st.loaded {
                    let mut wp = st.write_protected;
                    if ui.checkbox(&mut wp, t("書き込み禁止", "Write protect")).changed() {
                        acts.push(Action::Media(s.clone(), MediaCmd::WriteProtect(wp)));
                    }
                }
            }
        }
        ui.separator();
        ui.add_enabled_ui(st.loaded, |ui| {
            if ui.add_enabled(st.modified, egui::Button::new(t("ブラウザ内に保存", "Save in the browser"))).clicked() {
                acts.push(Action::Save(s.clone()));
            }
            if ui.button(t("ダウンロード", "Download")).clicked() {
                acts.push(Action::Download(s.clone()));
            }
            if ui.button(t("取り出し", "Eject")).clicked() {
                acts.push(Action::Eject(s.clone()));
            }
        });
    }
}

impl eframe::App for WebApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let done: Vec<Done> = self.inbox.borrow_mut().drain(..).collect();
        for d in done {
            self.handle(d);
        }
        let dropped: Vec<(String, Vec<u8>)> =
            ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| Some((f.name.clone(), f.bytes.as_ref()?.to_vec()))).collect());
        for (name, data) in dropped {
            self.file_dropped(name, data);
        }
        glue::set_capture(!ctx.wants_keyboard_input());
        self.keys();
        self.poll_pads();
        self.step();
        self.autosave();
        self.frames += 1;
        if self.fps_t.elapsed() >= Duration::from_secs(1) {
            self.fps = self.frames as f32 / self.fps_t.elapsed().as_secs_f32();
            self.frames = 0;
            self.fps_t = Instant::now();
        }
        self.ui(ctx);
        for a in std::mem::take(&mut self.actions) {
            self.do_action(a);
        }
        ctx.request_repaint();
    }
}

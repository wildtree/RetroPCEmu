//! The browser app: an eframe (WebGL) page with the same machine-driven toolbar and
//! panels as the desktop. Files live in the browser (IndexedDB): ROMs the user added, and
//! every disk or tape inserted, which is written back there while it changes.

use crate::glue;
use crate::loader::{self, MachineRef, RomEntry, RomSrc};
use crate::serial::{self, Link, State as LinkState};
use eframe::egui;
use emu_ui::{item, pick, pick_icon, sub, tool_button};
use emu_modules::emu_core::serial::SerialIn;
use emu_modules::emu_core::{key_code, Machine, MediaCmd, MediaKind, MediaStatus, StepAction, TapeState};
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

/// Toolbar panels: each a page of large buttons; the deeper ones lead back to their
/// parent.
#[derive(Clone, PartialEq, Debug)]
enum Panel {
    System,
    /// the keys to hold through a reset
    BootKeys,
    Machines,
    Media,
    Slot(String),
    /// files kept in the browser that fit a slot
    Stored(String),
    /// files the site offers for a slot (data/<machine>/DISK, TAPE, SLOT)
    Server(String),
    Settings,
    /// the switches of one group
    Group(String),
    /// a switch's choices, and the group whose page it was on
    Choice(String, Option<String>),
    Speed,
    Gamepad,
    KeyInput,
    /// where one of the machine's serial ports leads
    Serial(usize),
    /// what the machine's battery keeps, and clearing it
    Battery,
    Display,
    Help,
}

/// Has the site locked the settings of the machine just built?
async fn settings_locked(built: &Result<Machine, String>) -> bool {
    match built {
        Ok(m) => loader::settings_locked(&m.info.name).await,
        Err(_) => false,
    }
}

/// Open what a row of the switch list leads to (`page`: the group it was on).
fn switch_row(row: emu_ui::SwitchRow, page: Option<&String>, nav: &mut Option<Option<Panel>>, acts: &mut Vec<Action>) {
    match row {
        emu_ui::SwitchRow::Group(g) => *nav = Some(Some(Panel::Group(g))),
        emu_ui::SwitchRow::Choice(s) => *nav = Some(Some(Panel::Choice(s, page.cloned()))),
        emu_ui::SwitchRow::Bits(s) => {
            acts.push(Action::EditDip(s));
            *nav = Some(None);
        }
    }
}

impl Panel {
    fn parent(&self) -> Option<Panel> {
        match self {
            Panel::Machines | Panel::BootKeys => Some(Panel::System),
            Panel::Slot(_) => Some(Panel::Media),
            Panel::Stored(s) | Panel::Server(s) => Some(Panel::Slot(s.clone())),
            Panel::Choice(_, Some(g)) => Some(Panel::Group(g.clone())),
            Panel::Choice(_, None) | Panel::Group(_) | Panel::Speed | Panel::Gamepad | Panel::KeyInput | Panel::Serial(_) | Panel::Battery => Some(Panel::Settings),
            _ => None,
        }
    }
    /// The toolbar button this page belongs to.
    fn root(&self) -> Panel {
        let mut p = self.clone();
        while let Some(q) = p.parent() {
            p = q;
        }
        p
    }
}

/// What a file picker was opened for.
enum Purpose {
    Insert(String),
    /// a machine state snapshot to load
    State,
    Roms,
    /// ROMs that take the place of all the machine's ROMs in the browser
    ReplaceRoms,
    MachineDef,
}

/// Results of asynchronous work, handled on the next frame.
enum Done {
    /// (the last: the site has locked its settings)
    Machine(MachineRef, Result<Machine, String>, Vec<RomEntry>, bool),
    Picked(Purpose, Vec<(String, Vec<u8>)>),
    LibraryFile(String, String, Option<Vec<u8>>),
    Library(Vec<String>),
    /// the site's media for a machine, and what to put in at start
    ServerMedia(String, emu_modules::ServerMedia, Vec<ServerItem>),
    /// one of the site's images, picked for a slot
    ServerPick(ServerItem),
    UserMachines(Vec<(String, Vec<u8>)>),
    RomsStored(usize),
    /// a port of this computer picked for a machine's serial port
    SerialPicked(String, usize, Result<Option<String>, String>),
    Note(String),
}

type Inbox = Rc<RefCell<Vec<Done>>>;

enum Action {
    Reset,
    /// reset with this one of the machine's boot keys held
    ResetHolding(usize),
    LoadMachine(MachineRef),
    OpenMachineDef,
    InsertDialog(String),
    InsertLibrary(String, String),
    /// a file the site offers: slot, folder, name
    InsertServer(String, String, String),
    Eject(String),
    Save(String),
    Download(String),
    Media(String, MediaCmd),
    /// attach the slot's hard disk every time the machine starts, or no longer
    Attach(String, bool),
    SetSwitch(String, u32),
    /// forget what the machine's battery keeps, and reset
    ClearBattery,
    EditDip(String),
    Scale(Scale),
    Fullscreen,
    /// full screen without the toolbar and status bar (the menu key or a tap calls them up)
    FullscreenBare,
    /// back from either full screen to the window
    Windowed,
    Speed(Speed),
    Pause(bool),
    CharInput(bool),
    Gamepad(PadMode),
    TapeTurbo(bool),
    /// connect a serial port of the machine (its place, a port of this computer)
    Serial(usize, Option<String>),
    /// the same with a port to be picked in the browser's list
    SerialPick(usize),
    /// the other side's CTS, DSR and CD reach the machine, or not
    SerialLines(bool),
    UiScale(f32),
    SoftKeyboard(bool),
    /// where the on-screen keyboard goes (below the screen, or split at its sides)
    KbdPlace(emu_ui::KbdPlace),
    AddRoms,
    DeleteRom(String),
    /// Delete every ROM of the machine kept in the browser: asks first (false = cancel)
    DeleteAllRoms(bool),
    ConfirmDeleteAllRoms(bool),
    ReplaceRoms,
    DeleteLibrary(String),
    /// show or hide the debug window (which switches the debugger on and off)
    Debugger(bool),
    /// download a snapshot of the machine / load one from a file
    SaveState,
    LoadState,
}

/// A media slot's file in browser storage.
#[derive(Clone)]
struct Stored {
    name: String,
    /// hash of what was last written to storage
    hash: u64,
    /// activity counter at the last check
    activity: u64,
    /// the site's version this image comes from (its hash), kept with the copy
    base: Option<u64>,
}

/// One of the site's images for a slot, with what the browser holds of it.
struct ServerItem {
    slot: String,
    name: String,
    /// the copy in the browser, and the hash of the site's version it came from
    local: Option<Vec<u8>>,
    base: Option<u64>,
    /// the site's file now
    server: Option<Vec<u8>>,
    /// put in at start (the machine starts again with it)
    preset: bool,
}

/// Browser storage key of the hash of the site's version a copy comes from.
fn base_key(machine: &str, name: &str) -> String {
    format!("mediabase/{}/{}", machine, name)
}

/// The site's image `path` (FOLDER/file) for `slot`, and the browser's copy of it.
async fn server_item(machine: &str, slot: String, path: &str, preset: bool) -> ServerItem {
    let name = path.rsplit('/').next().unwrap_or(path).to_string();
    let local = glue::db_get(&media_key(machine, &name)).await;
    let base = glue::db_get(&base_key(machine, &name)).await.and_then(|b| b.get(..8).map(|x| u64::from_le_bytes(x.try_into().unwrap())));
    let server = glue::fetch_bytes(&loader::data_url(machine, path)).await;
    ServerItem { slot, name, local, base, server, preset }
}

fn fnv(d: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in d {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn to_hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{:02x}", b)).collect()
}

fn from_hex(s: &str) -> Option<Vec<u8>> {
    (s.is_ascii() && s.len() % 2 == 0).then_some(())?;
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()).collect()
}

fn media_key(machine: &str, name: &str) -> String {
    format!("media/{}/{}", machine, name)
}

/// The site's folder for a kind of slot.
fn server_folder(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Floppy | MediaKind::QuickDisk => "DISK",
        MediaKind::Tape => "TAPE",
        MediaKind::HardDisk => "HDD",
        MediaKind::Other => "SLOT",
    }
}

/// The machine's hard disks that stay attached: slot and file name, a line each.
fn attached_disks(machine: &str) -> Vec<(String, String)> {
    let list = glue::pref_get(&format!("attached.{}", machine)).unwrap_or_default();
    list.lines().filter_map(|l| l.split_once('\t')).map(|(s, n)| (s.to_string(), n.to_string())).collect()
}

/// Where the site has the hard disk `name` for `slot` (FOLDER/file).
fn site_disk(sm: &emu_modules::ServerMedia, slot: &str, name: &str) -> Option<String> {
    let preset = sm.insert.iter().find(|(s, p)| s == slot && p.rsplit('/').next() == Some(name));
    let folder = server_folder(MediaKind::HardDisk);
    preset.map(|(_, p)| p.clone()).or_else(|| sm.in_folder(folder).any(|n| n == name).then(|| format!("{}/{}", folder, name)))
}

/// Keep the hash of the site's version a browser copy comes from.
fn put_base(machine: &str, name: &str, h: u64) {
    let k = base_key(machine, name);
    spawn(async move {
        let _ = glue::db_put(&k, &h.to_le_bytes()).await;
    });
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
        MediaKind::QuickDisk if !many => t("クイックディスク", "Quick Disk").to_string(),
        MediaKind::QuickDisk => format!("{} {}", t("クイックディスク", "Quick Disk"), n),
        MediaKind::HardDisk => format!("{} {}", t("ハードディスク", "Hard disk"), n),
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
    /// the hard disks attached every time the machine starts (slot, file name)
    attached: Vec<(String, String)>,
    library: Vec<String>,
    /// the site's media for the current machine
    server: emu_modules::ServerMedia,
    /// `server` is known for the current machine (until then the locks hold)
    server_ready: bool,
    /// when that was asked for
    server_asked: Instant,
    /// the site's images that changed since the browser made its copy: which to use?
    update_ask: std::collections::VecDeque<ServerItem>,
    user_machines: Vec<(String, Vec<u8>)>,
    /// what the site offers (site.toml)
    site: emu_modules::SiteConfig,
    /// machine definitions kept on the site (path, contents)
    site_defs: Vec<(String, Vec<u8>)>,
    autosave: Instant,
    /// the battery-backed memory as it was last stored, and when it was last compared
    battery_saved: Vec<u8>,
    battery_check: Instant,
    /// where the machine's serial ports lead, by their place
    links: Vec<Option<Link>>,
    /// the machine sees the other side's CTS, DSR and CD (else they count as on)
    serial_lines: bool,
    dip: Option<(String, u32)>,
    about: bool,
    files_window: bool,
    /// the toolbar panel open, and where its button is
    panel: Option<Panel>,
    panel_x: f32,
    /// size of the interface (1.0, 1.25, 1.5)
    ui_scale: f32,
    message: Option<(String, Instant)>,
    /// a notice about the page itself (site.toml, the address), over the screen for a
    /// while: the images put in at the start take the status bar's place for notices
    start_note: Option<(String, Instant)>,
    char_input: bool,
    pad_mode: PadMode,
    /// browser pad index -> (joystick port, last state sent)
    pad_sent: HashMap<u32, (u32, u32)>,
    /// what the on-screen pad (the soft keyboard's gamepad page) last sent
    soft_pad: u32,
    /// the canvas holds the pointer lock: the mouse drives the machine's (a double
    /// click on the screen of a machine that has one; Esc, the menu key or Ctrl+F10 ends it)
    mouse_locked: bool,
    mouse_clicks: emu_ui::MouseClicks,
    /// its motion not sent yet (less than a pixel)
    mouse_d: (f64, f64),
    mouse_buttons: u32,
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
    /// the on-screen keyboard (for touch screens), shown or not
    /// the debug window: while it is open the machine's debugger is on
    dbg: emu_ui::Debugger,
    soft_kbd: emu_ui::SoftKeyboard,
    show_kbd: bool,
    /// where the on-screen keyboard goes: below the screen, or (a window wider
    /// than tall) split in two at the screen's sides
    kbd_place: emu_ui::KbdPlace,
    /// a phone or tablet: the soft keyboard shows itself while no hardware
    /// keyboard is there and hides when one is, and showing or hiding it by hand
    /// lasts only this visit
    touch: bool,
    /// a hardware keyboard is known to be there (the Android app says so, or a
    /// browser saw something typed on one)
    hw_kbd: bool,
    /// when the Android app was last asked about its keyboard
    kbd_poll: Instant,
    /// "Delete all ROMs" was pressed once: waiting for the confirmation
    confirm_delete_roms: bool,
    /// the keyboard for machines whose definition has none
    generic_kbd: emu_modules::emu_core::config::KeyboardLayout,
    /// no sound (the status bar's 🔊 / 🔇)
    muted: bool,
    /// the update notice was put off for this visit
    update_later: bool,
    /// full screen without bars (where the browser allows no full screen, as in the
    /// Android app, just the bars hidden); `overlay`: the bars are called up over the
    /// screen; `bare_seen`: the page has been seen in full screen since (leaving it ends the mode)
    bare: bool,
    overlay: bool,
    bare_seen: bool,
    /// the mouse resting at the top or bottom edge calls the hidden bars up
    hover: emu_ui::EdgeHover,
    /// a panel opened from the keyboard (Alt shortcut): put its first button in
    /// focus next frame, and place the panel under its toolbar button once drawn
    focus_panel: bool,
    panel_x_pending: bool,
    /// the open panel is worked from the keyboard (it had the focus, or a shortcut
    /// opened it): keys stay out of the machine until it closes, even between pages
    kbd_menu: bool,
    /// the focus fell on a panel's scroll area: one more Tab next frame
    tab_again: bool,
    /// the toolbar button chosen in the keyboard menu (while no panel is open)
    tool_sel: usize,
    /// the panel page drawn last frame (a page's first frame only sizes it, and
    /// its buttons cannot take the focus then)
    panel_drawn: Option<Panel>,
    /// the menu (or a text field) has the keyboard: keys do not reach the machine
    egui_keys: bool,
}

impl WebApp {
    pub fn new(cc: &eframe::CreationContext<'_>, font: Option<Vec<u8>>, site: Result<(emu_modules::SiteConfig, Vec<String>), String>, site_defs: Vec<(String, Vec<u8>)>) -> WebApp {
        let (site, site_note) = match site {
            Ok((s, notes)) => {
                notes.iter().for_each(|n| log::warn!("{}", n));
                (s, notes.into_iter().next())
            }
            // a site.toml that cannot be used: everything, with a notice
            Err(e) => {
                log::error!("{}", e);
                (emu_modules::SiteConfig::default(), Some(e))
            }
        };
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
        let menu = Self::menu_of(&site, &site_defs);
        // the last machine, if this site still offers it (a user definition only where
        // the site lets visitors open their own)
        let saved = glue::pref_get("machine").filter(|k| match k.split_once(':') {
            Some(("builtin", f)) => site.allows(f) && emu_modules::builtin_file(f).is_some(),
            Some(("site", _)) => menu.iter().any(|(r, _)| r.key() == *k),
            _ => site.open_definitions,
        });
        // the address (`?m=SlimeDungeon98`) goes first, among those the site offers
        let asked = glue::asked_machine();
        let found = asked.as_deref().and_then(|a| emu_modules::find_machine(menu.iter().map(|(r, n)| (r.file(), n.as_str())), a)).map(|i| menu[i].0.key());
        let asked_note = asked.filter(|_| found.is_none()).map(|a| format!("{}: {}", a, t("この機種はこのサイトにありません", "this site has no such machine")));
        let saved = found.or(saved);
        // the default: the site's first machine, or the PC-8801FH when it offers all
        let default = if site.machines.is_some() { menu.first() } else { menu.iter().find(|(r, _)| r.file() == "pc8801fh.toml").or(menu.first()) };
        let mref = saved
            .as_deref()
            .and_then(|k| menu.iter().find(|(r, _)| r.key() == k))
            .or(default)
            .map(|(r, _)| r.clone())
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
            attached: vec![],
            library: vec![],
            server: Default::default(),
            server_ready: false,
            server_asked: Instant::now(),
            update_ask: Default::default(),
            user_machines: vec![],
            site,
            site_defs,
            autosave: Instant::now(),
            battery_saved: vec![],
            battery_check: Instant::now(),
            links: vec![],
            serial_lines: false,
            dip: None,
            about: false,
            files_window: false,
            panel: None,
            panel_x: 0.0,
            ui_scale: glue::pref_get("ui_scale").and_then(|v| v.parse().ok()).filter(|z: &f32| (0.5..=3.0).contains(z)).unwrap_or(1.0),
            message: None,
            start_note: None,
            char_input,
            pad_mode: PadMode::Off,
            pad_sent: HashMap::new(),
            soft_pad: 0,
            mouse_locked: false,
            mouse_clicks: Default::default(),
            mouse_d: (0.0, 0.0),
            mouse_buttons: 0,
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
            dbg: Default::default(),
            soft_kbd: Default::default(),
            kbd_place: glue::pref_get("kbd_place").as_deref().and_then(emu_ui::KbdPlace::parse).unwrap_or_default(),
            show_kbd: if glue::touch_first() {
                glue::hardware_keyboard() != 1
            } else {
                glue::pref_get("soft_keyboard").as_deref() == Some("1")
            },
            touch: glue::touch_first(),
            hw_kbd: glue::hardware_keyboard() == 1,
            kbd_poll: Instant::now(),
            confirm_delete_roms: false,
            generic_kbd: emu_modules::generic_keyboard(),
            muted: glue::pref_get("muted").as_deref() == Some("1"),
            update_later: false,
            bare: false,
            overlay: false,
            bare_seen: false,
            hover: Default::default(),
            focus_panel: false,
            panel_x_pending: false,
            kbd_menu: false,
            tab_again: false,
            tool_sel: 0,
            panel_drawn: None,
            egui_keys: false,
        };
        glue::set_muted(app.muted);
        if let Some(n) = site_note.or(asked_note) {
            log::warn!("{}", n);
            app.start_note = Some((n, Instant::now()));
        }
        // a saved user definition: load the list first, then that machine
        let inbox = app.inbox.clone();
        let want_user = saved.as_deref().and_then(|k| k.strip_prefix("user:")).map(|s| s.to_string());
        let open_definitions = app.site.open_definitions;
        spawn(async move {
            let mut list = vec![];
            // where the site does not let visitors use their own definitions, the ones
            // stored earlier stay unused (and stored)
            let keys = if open_definitions { glue::db_keys("machine/").await } else { vec![] };
            for k in keys {
                if let Some(d) = glue::db_get(&k).await {
                    list.push((k["machine/".len()..].to_string(), d));
                }
            }
            let user = want_user.and_then(|w| list.iter().find(|(f, _)| *f == w).cloned());
            inbox.borrow_mut().push(Done::UserMachines(list));
            if let Some((f, d)) = user {
                let r = MachineRef::User(f, d);
                let (res, roms) = loader::build(&r).await;
                let locked = settings_locked(&res).await;
                inbox.borrow_mut().push(Done::Machine(r, res, roms, locked));
            }
        });
        if !matches!(saved.as_deref(), Some(k) if k.starts_with("user:")) {
            app.load(mref);
        } else {
            app.loading = true;
        }
        app
    }

    /// The machines the menu offers: (reference, name), in the site's order.
    fn menu_of(site: &emu_modules::SiteConfig, defs: &[(String, Vec<u8>)]) -> Vec<(MachineRef, String)> {
        match &site.machines {
            None => site.machines().into_iter().map(|(f, n)| (MachineRef::Builtin(f.to_string()), n)).collect(),
            Some(list) => list
                .iter()
                .filter_map(|e| {
                    if emu_modules::SiteConfig::is_stock(e) {
                        let n = emu_modules::machine_name(emu_modules::builtin_file(e)?)?;
                        Some((MachineRef::Builtin(e.clone()), n))
                    } else {
                        let (p, d) = defs.iter().find(|(p, _)| p == e)?;
                        Some((MachineRef::Site(p.clone(), d.clone()), emu_modules::machine_name(d)?))
                    }
                })
                .collect(),
        }
    }

    /// The pointer-locked mouse to the machine's.
    fn mouse(&mut self) {
        let locked = glue::mouse_locked();
        let (dx, dy, buttons) = glue::take_mouse();
        // whole pixels to the machine; the rest waits for the next frame (with the
        // page zoomed or the display scaled, a slow motion is less than one a frame)
        self.mouse_d.0 += dx;
        self.mouse_d.1 += dy;
        if locked != self.mouse_locked {
            self.mouse_locked = locked;
            self.mouse_d = (0.0, 0.0);
            if locked {
                self.notify(t("マウスをこの機種で使います (Esc かメニューキーで解放)", "The mouse now drives the machine (Esc or the menu key lets it go)"));
            }
        }
        let buttons = if locked { buttons } else { 0 };
        let (dx, dy) = (self.mouse_d.0.trunc(), self.mouse_d.1.trunc());
        self.mouse_d.0 -= dx;
        self.mouse_d.1 -= dy;
        if let Some(m) = &mut self.m {
            if dx != 0.0 || dy != 0.0 || buttons != self.mouse_buttons {
                m.mouse(dx as i32, dy as i32, buttons);
            }
        }
        self.mouse_buttons = buttons;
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
            let locked = settings_locked(&res).await;
            inbox.borrow_mut().push(Done::Machine(r, res, roms, locked));
        });
    }

    /// The visitor chose this machine: an address that asked for another follows, so
    /// that loading the page again does not bring that one back.
    fn change_machine(&mut self, r: MachineRef) {
        glue::set_asked_machine(&match &r {
            // (not one of the site's: it is found as the last one used)
            MachineRef::User(..) => String::new(),
            _ => r.name().unwrap_or_default(),
        });
        self.load(r);
    }

    fn reload(&mut self) {
        let r = self.mref.clone();
        self.load(r);
    }

    /// `locked`: the site has locked its settings.
    fn machine_built(&mut self, r: MachineRef, res: Result<Machine, String>, roms: Vec<RomEntry>, locked: bool) {
        self.loading = false;
        self.roms = roms;
        self.mref = r.clone();
        match res {
            Ok(mut m) => {
                self.flush_media();
                self.store_battery();
                self.release_input();
                m.set_audio_rate(self.audio_rate);
                let name = m.info.name.clone();
                if let Some(data) = glue::pref_get(&format!("battery.{}", name)).and_then(|s| from_hex(&s)) {
                    if let Err(e) = m.load_battery(&data) {
                        self.notify(e);
                    }
                }
                self.battery_saved = m.save_battery();
                // (what the visitor had set before the site locked the settings waits)
                if let Some(saved) = glue::pref_get(&format!("switches.{}", name)).filter(|_| !locked) {
                    let saved = saved.split(',').filter_map(|kv| kv.split_once('=').and_then(|(k, v)| Some((k.to_string(), v.parse().ok()?)))).collect();
                    let saved = m.upgrade_switches(&saved);
                    for (k, v) in &saved {
                        let _ = m.set_switch(k, *v);
                    }
                    glue::pref_set(&format!("switches.{}", name), &saved.iter().map(|(k, v)| format!("{}={}", k, v)).collect::<Vec<_>>().join(","));
                    m.reset();
                }
                glue::mouse_unlock();
                self.m = Some(m);
                self.links.clear();
                if !locked {
                    self.connect_serial();
                }
                self.soft_pad = 0;
                self.pad_mode = self.saved_pad_mode();
                self.stored.clear();
                self.attached = attached_disks(&name);
                self.leds.clear();
                self.tex_seq = u64::MAX;
                self.load_error = None;
                self.last = Instant::now();
                glue::pref_set("machine", &r.key());
                self.refresh_library();
                self.fetch_server_media(name.clone());
                self.notify(name);
            }
            Err(e) => {
                if let Some(n) = r.name() {
                    self.fetch_server_media(n);
                }
                // keep running what was there before, if anything
                if self.m.as_ref().is_some_and(|m| Some(m.info.name.clone()) != r.name()) {
                    self.flush_media();
                    self.store_battery();
                    self.release_input();
                    self.links.clear();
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

    /// Store what the machine's battery keeps in the browser, if it changed (as text
    /// in the page's preferences, which are written at once: the page may be closed
    /// at any moment).
    fn store_battery(&mut self) {
        self.battery_check = Instant::now();
        let Some(m) = &mut self.m else { return };
        if m.battery_items().is_empty() {
            return;
        }
        let data = m.save_battery();
        if data != self.battery_saved {
            glue::pref_set(&format!("battery.{}", m.info.name), &to_hex(&data));
            self.battery_saved = data;
        }
    }

    /// Connect a machine just built as it was the last time.
    fn connect_serial(&mut self) {
        // (the old links first: a port may be the same one)
        self.links.clear();
        let Some(m) = &self.m else { return };
        let saved = if glue::serial_support() == 1 { glue::pref_get(&format!("serial.{}", m.info.name)) } else { None }.unwrap_or_default();
        self.links = m.serial_ports().iter().map(|p| saved.split(',').filter_map(|kv| kv.split_once('=')).find(|(n, _)| *n == p.name).map(|(_, k)| Link::new(k))).collect();
        self.serial_lines = glue::pref_get(&format!("serial_lines.{}", m.info.name)).as_deref() == Some("1");
    }

    /// Serial port `i` leads to this port of the computer from now on.
    fn set_serial(&mut self, i: usize, key: Option<String>) {
        let Some(m) = &self.m else { return };
        if i >= self.links.len() {
            return;
        }
        self.links[i] = None; // let go of the old one first
        self.links[i] = key.map(|k| Link::new(&k));
        let all: Vec<String> = m.serial_ports().iter().zip(&self.links).filter_map(|(p, l)| Some(format!("{}={}", p.name, l.as_ref()?.key))).collect();
        glue::pref_set(&format!("serial.{}", m.info.name), &all.join(","));
    }

    /// Where serial port `i` leads and whether it is there, for the menu.
    fn serial_text(&self, i: usize) -> String {
        let Some(l) = self.links.get(i).and_then(|l| l.as_ref()) else { return t("接続なし", "not connected").into() };
        let how = match l.state() {
            LinkState::Opening => t("接続中…", "connecting…").to_string(),
            LinkState::Open if l.refused() => match self.m.as_ref().and_then(|m| m.serial_ports().get(i)) {
                Some(p) => format!("{} {}", p.format, t("には対応していないポートです", "is not possible on this port")),
                None => String::new(),
            },
            LinkState::Open => t("接続済み", "connected").to_string(),
            LinkState::Missing => t("見つかりません。挿してあれば、選び直してください", "not found: if it is plugged in, pick it again").to_string(),
            LinkState::Failed(e) => format!("{}: {}", t("開けません。ほかのソフトが使っているかもしれません", "cannot be opened: another program may be using it"), e),
        };
        format!("{} ({})", serial::shown(&l.key, JA.load(Ordering::Relaxed)), how)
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

    /// What the site offers for the machine (data/<machine>/media.toml, files.txt or
    /// the folders' listings), and the files to put in at start: a file of the same
    /// name kept in the browser takes the place of the site's. The hard disks the
    /// visitor keeps attached go in too, in place of the site's for the same slot.
    fn fetch_server_media(&mut self, machine: String) {
        self.server = Default::default();
        self.server_ready = false;
        self.server_asked = Instant::now();
        let inbox = self.inbox.clone();
        let mut kept = attached_disks(&machine);
        spawn(async move {
            let mut sm = match loader::media_config(&machine).await {
                Some(Ok(m)) => m,
                Some(Err(e)) => {
                    inbox.borrow_mut().push(Done::Note(e));
                    // a media.toml that cannot be read still keeps the machine locked
                    emu_modules::ServerMedia { lock_media: true, lock_roms: true, lock_download: true, lock_settings: true, ..Default::default() }
                }
                None => Default::default(),
            };
            if !sm.listed {
                match glue::fetch_text(&loader::data_url(&machine, "files.txt")).await.filter(|t| !t.trim_start().starts_with('<')) {
                    Some(t) => sm.add_list(&t),
                    None => {
                        for f in emu_modules::MEDIA_FOLDERS {
                            if let Some(h) = glue::fetch_text(&loader::data_url(&machine, &format!("{}/", f))).await {
                                for n in emu_modules::ServerMedia::listing_names(&h) {
                                    sm.files.push((f.to_string(), n));
                                }
                            }
                        }
                    }
                }
            }
            if sm.lock_media {
                kept.retain(|(slot, name)| site_disk(&sm, slot, name).is_some());
            }
            let mut pre = vec![];
            for (slot, path) in sm.insert.iter().filter(|(s, _)| !kept.iter().any(|(k, _)| k == s)) {
                pre.push(server_item(&machine, slot.clone(), path, true).await);
            }
            for (slot, name) in kept {
                pre.push(match site_disk(&sm, &slot, &name) {
                    Some(path) => server_item(&machine, slot, &path, true).await,
                    None => {
                        let local = glue::db_get(&media_key(&machine, &name)).await;
                        ServerItem { slot, name, local, base: None, server: None, preset: true }
                    }
                });
            }
            inbox.borrow_mut().push(Done::ServerMedia(machine, sm, pre));
        });
    }

    /// The machine waits for the images the site puts in at the start, so that it
    /// starts once, with them in (and not again when they come: its start-up beep would
    /// sound twice). A server that does not answer is not waited for for ever.
    fn starting(&self) -> bool {
        self.m.is_some() && !self.server_ready && self.server_asked.elapsed() < Duration::from_secs(30)
    }

    /// Only the site's images may be used (media.toml `lock_media`; also while it is
    /// being read).
    fn media_locked(&self) -> bool {
        !self.server_ready || self.server.lock_media
    }

    /// Images may not be downloaded (`lock_download`; also while media.toml is read).
    fn download_locked(&self) -> bool {
        !self.server_ready || self.server.lock_download
    }

    /// The machine's own settings are not to be changed (`lock_settings`).
    fn settings_locked(&self) -> bool {
        !self.server_ready || self.server.lock_settings
    }

    /// Only the site's ROMs may be used (`lock_roms`).
    fn roms_locked(&self) -> bool {
        !self.server_ready || self.server.lock_roms
    }

    /// A file kept in the browser that may go into a slot of this folder: any, or
    /// with the media locked, only one of the site's (a copy the machine wrote to).
    fn stored_ok(&self, folder: &str, name: &str) -> bool {
        !self.media_locked() || self.server.in_folder(folder).any(|n| n == name)
    }

    // ------------------------------------------------------------ media

    /// Is the slot's hard disk attached every time the machine starts?
    fn attached(&self, slot: &str) -> bool {
        self.attached.iter().any(|(s, _)| s == slot)
    }

    fn set_attached(&mut self, slot: &str, name: Option<&str>) {
        self.attached.retain(|(s, _)| s != slot);
        self.attached.extend(name.map(|n| (slot.to_string(), n.to_string())));
        let list = self.attached.iter().map(|(s, n)| format!("{}\t{}", s, n)).collect::<Vec<_>>().join("\n");
        glue::pref_set(&format!("attached.{}", self.machine_name()), &list);
    }

    fn insert_data(&mut self, slot: &str, name: &str, data: Vec<u8>, store: bool) {
        self.insert_from(slot, name, data, store, None);
    }

    /// Put one of the site's images in: the browser's copy, unless the site's file
    /// changed since it was made (then media.toml's `on_update` decides, or the
    /// visitor). Returns whether something went in now.
    fn take_server_item(&mut self, item: ServerItem) -> bool {
        let machine = self.machine_name();
        let (slot, name) = (item.slot.clone(), item.name.clone());
        match (item.local.as_ref(), item.server.as_ref()) {
            (None, None) => {
                self.notify(format!("{}: {}", name, t("見つかりません", "not found")));
                false
            }
            (None, Some(s)) => {
                let h = fnv(s);
                self.insert_from(&slot, &name, s.clone(), false, Some(h));
                true
            }
            // the site cannot be reached: the copy
            (Some(l), None) => {
                self.insert_from(&slot, &name, l.clone(), false, item.base);
                true
            }
            (Some(l), Some(s)) => {
                let h = fnv(s);
                match item.base {
                    // a copy from before versions were kept: this version from now on
                    None => {
                        put_base(&machine, &name, h);
                        self.insert_from(&slot, &name, l.clone(), false, Some(h));
                        true
                    }
                    Some(b) if b == h => {
                        self.insert_from(&slot, &name, l.clone(), false, Some(b));
                        true
                    }
                    Some(b) => match self.server.update_policy(&name) {
                        emu_modules::OnUpdate::Local => {
                            self.insert_from(&slot, &name, l.clone(), false, Some(b));
                            true
                        }
                        emu_modules::OnUpdate::Server => {
                            self.use_new_version(item);
                            true
                        }
                        emu_modules::OnUpdate::Ask => {
                            self.update_ask.push_back(item);
                            false
                        }
                    },
                }
            }
        }
    }

    /// The site's new file in place of the browser's copy (which is dropped).
    fn use_new_version(&mut self, item: ServerItem) {
        let Some(s) = item.server else { return };
        let machine = self.machine_name();
        let (k1, k2) = (media_key(&machine, &item.name), base_key(&machine, &item.name));
        spawn(async move {
            glue::db_delete(&k1).await;
            glue::db_delete(&k2).await;
        });
        self.library.retain(|n| *n != item.name);
        let h = fnv(&s);
        self.insert_from(&item.slot, &item.name, s, false, Some(h));
    }

    fn insert_from(&mut self, slot: &str, name: &str, data: Vec<u8>, store: bool, base: Option<u64>) {
        self.write_back(slot);
        let Some(m) = &mut self.m else { return };
        let machine = m.info.name.clone();
        match m.insert_media(slot, data.clone(), name) {
            Ok(()) => {
                let hash = fnv(&data);
                let activity = m.media_status(slot).map(|s| s.activity).unwrap_or(0);
                self.stored.insert(slot.to_string(), Stored { name: name.to_string(), hash, activity, base });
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
                // what takes the place of a hard disk kept attached is kept in turn
                if self.attached(slot) {
                    self.set_attached(slot, Some(name));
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
        // no name yet: made here (a new disk or tape). It gets one of its own, not
        // the drive's word for it ("(blank)"), which the next one would have too
        let entry = self.stored.entry(slot.to_string()).or_insert_with(|| {
            let base = format!("untitled-{}", js_sys::Date::now() as u64 / 1000);
            let mut names = (1..).map(|i| if i == 1 { format!("{}.{}", base, ext) } else { format!("{}-{}.{}", base, i, ext) });
            let name = names.find(|n| !self.library.contains(n)).unwrap_or_default();
            Stored { name, hash: 0, activity: 0, base: None }
        });
        entry.activity = st.activity;
        let hash = fnv(&data);
        // stored already, or from here on: not modified until the next write
        if let Some(m) = &mut self.m {
            m.media_saved(slot);
        }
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
        // a copy of one of the site's images keeps the version it comes from
        if let Some(b) = entry.base {
            put_base(&machine, &name, b);
        }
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
            if self.site.open_definitions {
                self.add_machine_def(name, data);
            } else {
                self.notify(format!("{}: {}", name, t("このサイトでは定義ファイルは使えません", "this site does not take definition files")));
            }
            return;
        }
        if self.roms.iter().any(|r| r.src == RomSrc::Missing && r.file.eq_ignore_ascii_case(&name)) || self.m.is_none() {
            // no machine yet: everything else must be ROMs for the one being set up
            if self.roms_locked() {
                self.notify(format!("{}: {}", name, t("このサイトでは ROM を追加できません", "this site does not take ROM files")));
            } else {
                self.store_roms(vec![(name, data)]);
            }
            return;
        }
        if self.media_locked() {
            self.notify(format!("{}: {}", name, t("このサイトではサーバーのイメージだけが使えます", "this site only takes its own images")));
            return;
        }
        let Some(m) = &self.m else { return };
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

    /// Delete every ROM of the machine kept in the browser, then store `files` (if any).
    fn replace_roms(&mut self, files: Vec<(String, Vec<u8>)>) {
        let prefix = format!("rom/{}/", self.rom_machine());
        let machine = self.rom_machine();
        let inbox = self.inbox.clone();
        spawn(async move {
            let old = glue::db_keys(&prefix).await;
            for k in &old {
                glue::db_delete(k).await;
            }
            let n = files.len();
            for (name, data) in files {
                if let Err(e) = glue::db_put(&loader::rom_key(&machine, &name), &data).await {
                    inbox.borrow_mut().push(Done::Note(e));
                }
            }
            if n == 0 {
                inbox.borrow_mut().push(Done::Note(format!("{} {}", old.len(), t("個の ROM をブラウザから削除しました", "ROM file(s) deleted from the browser"))));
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
        self.change_machine(MachineRef::User(name, data));
    }

    // ------------------------------------------------------------ actions

    fn do_action(&mut self, a: Action) {
        match a {
            Action::Reset => self.reset_machine(None),
            Action::ResetHolding(i) => self.reset_machine(Some(i)),
            Action::LoadMachine(r) => self.change_machine(r),
            Action::OpenMachineDef => self.pick(Purpose::MachineDef, ".toml", false),
            Action::InsertDialog(_) if self.media_locked() => {}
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
            Action::InsertServer(slot, folder, name) => {
                // the browser's copy if there is one (and the site's file has not changed)
                let machine = self.machine_name();
                let inbox = self.inbox.clone();
                spawn(async move {
                    let item = server_item(&machine, slot, &format!("{}/{}", folder, name), false).await;
                    inbox.borrow_mut().push(Done::ServerPick(item));
                });
            }
            Action::Eject(slot) => {
                self.write_back(&slot);
                if let Some(m) = &mut self.m {
                    m.eject_media(&slot);
                }
                self.stored.remove(&slot);
                if self.attached(&slot) {
                    self.set_attached(&slot, None);
                }
            }
            Action::Save(slot) => {
                self.write_back(&slot);
                if let Some(s) = self.stored.get(&slot) {
                    let n = s.name.clone();
                    self.notify(format!("{} → {}", slot, n));
                }
            }
            Action::Download(_) if self.download_locked() => {}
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
                let blank = matches!(cmd, MediaCmd::NewBlank | MediaCmd::NewHardDisk(_));
                if blank {
                    self.write_back(&slot);
                }
                if let Some(m) = &mut self.m {
                    if let Err(e) = m.media_command(&slot, cmd) {
                        self.notify(e);
                    } else if blank {
                        self.stored.remove(&slot);
                        if self.attached(&slot) {
                            self.do_action(Action::Attach(slot, true));
                        }
                    }
                }
            }
            Action::Attach(slot, on) => {
                // (a disk made just now goes to the browser's storage first, and gets its name)
                self.write_back(&slot);
                let name = self.stored.get(&slot).map(|s| s.name.clone());
                match name.filter(|_| on) {
                    Some(n) => self.set_attached(&slot, Some(&n)),
                    None => self.set_attached(&slot, None),
                }
            }
            Action::SetSwitch(..) | Action::ClearBattery | Action::EditDip(_) | Action::Serial(..) | Action::SerialPick(_) | Action::SerialLines(_) if self.settings_locked() => {}
            Action::SetSwitch(name, v) => {
                let Some(m) = &mut self.m else { return };
                let reset = m.switches().iter().find(|s| s.name == name).is_some_and(|s| s.reset);
                if m.set_switch(&name, v).is_ok() {
                    if reset {
                        self.reset_machine(None);
                    }
                    self.save_switch(&name, v);
                }
            }
            Action::ClearBattery => {
                let Some(m) = &mut self.m else { return };
                m.clear_battery();
                self.reset_machine(None);
                self.store_battery();
                self.notify(t("電池で保持する記憶を初期化しました", "Battery-backed memory cleared"));
            }
            Action::EditDip(name) => {
                let v = self.m.as_ref().and_then(|m| m.switch_value(&name)).unwrap_or(0);
                self.dip = Some((name, v));
            }
            Action::Scale(s) => {
                self.scale = s;
                glue::pref_set("scale", s.name());
            }
            Action::Fullscreen | Action::FullscreenBare | Action::Windowed => {
                // (where the browser allows no full screen, as in the Android app,
                // only the bars come and go)
                let bare = matches!(a, Action::FullscreenBare);
                glue::set_fullscreen(!matches!(a, Action::Windowed));
                if bare && !self.bare {
                    self.bare_seen = false;
                }
                self.bare = bare;
                self.overlay = false;
            }
            Action::Speed(s) => self.speed = s,
            Action::Pause(p) => {
                // while the debugger is on it is the one holding the machine
                if self.dbg.open {
                    if let Some(m) = &mut self.m {
                        if p {
                            m.debug_break();
                        } else {
                            m.debug_resume();
                        }
                    }
                }
                self.paused = p && !self.dbg.open;
                self.last = Instant::now();
            }
            Action::Debugger(on) => {
                // the site can keep the debug window shut (site.toml)
                self.dbg.open = on && self.site.debugger;
                if self.dbg.open {
                    self.paused = false;
                }
            }
            Action::SaveState => {
                let name = format!("{}.emustate", self.machine_name());
                match &mut self.m {
                    Some(m) => {
                        let data = m.save_state();
                        glue::download(&name, &data);
                    }
                    None => self.notify(t("マシンがありません", "no machine")),
                }
            }
            Action::LoadState => self.pick(Purpose::State, ".emustate", false),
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
            Action::UiScale(z) => {
                self.ui_scale = z;
                glue::pref_set("ui_scale", &z.to_string());
            }
            Action::SoftKeyboard(on) => {
                self.show_kbd = on;
                // a phone or tablet decides afresh every visit
                if !self.touch {
                    glue::pref_set("soft_keyboard", if on { "1" } else { "0" });
                }
                if !on {
                    let ev = self.soft_kbd.release_all();
                    self.soft_keys(ev);
                    self.send_soft_pad();
                }
            }
            Action::KbdPlace(p) => {
                self.kbd_place = p;
                glue::pref_set("kbd_place", p.name());
            }
            Action::Serial(i, key) => self.set_serial(i, key),
            Action::SerialPick(i) => {
                let machine = self.machine_name();
                let inbox = self.inbox.clone();
                spawn(async move {
                    let r = glue::serial_pick().await;
                    inbox.borrow_mut().push(Done::SerialPicked(machine, i, r));
                });
            }
            Action::SerialLines(on) => {
                self.serial_lines = on;
                glue::pref_set(&format!("serial_lines.{}", self.machine_name()), if on { "1" } else { "0" });
            }
            Action::AddRoms | Action::ReplaceRoms if self.roms_locked() => {}
            Action::AddRoms => {
                self.pick(Purpose::Roms, "", true);
            }
            Action::ConfirmDeleteAllRoms(on) => self.confirm_delete_roms = on,
            Action::DeleteAllRoms(yes) => {
                self.confirm_delete_roms = false;
                if yes {
                    self.replace_roms(vec![]);
                }
            }
            Action::ReplaceRoms => {
                self.confirm_delete_roms = false;
                self.pick(Purpose::ReplaceRoms, "", true);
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
                let bkey = base_key(&self.machine_name(), &name);
                self.library.retain(|n| *n != name);
                spawn(async move {
                    glue::db_delete(&key).await;
                    glue::db_delete(&bkey).await;
                });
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
            Done::Machine(r, res, roms, locked) => self.machine_built(r, res, roms, locked),
            Done::Picked(_, files) if files.is_empty() => {}
            Done::Picked(Purpose::Insert(slot), mut files) => {
                let (name, data) = files.remove(0);
                self.insert_data(&slot, &name, data, true);
            }
            Done::Picked(Purpose::State, mut files) => {
                let (name, data) = files.remove(0);
                match &mut self.m {
                    Some(m) => match m.load_state(&data) {
                        Ok(notes) => {
                            let mut msg = format!("{} ← {}", t("状態を読み込み", "state loaded"), name);
                            if !notes.is_empty() {
                                msg.push_str(" — ");
                                msg.push_str(&notes.join("; "));
                            }
                            self.notify(msg);
                        }
                        Err(e) => self.notify(format!("{}: {}", t("読み込めません", "cannot load"), e)),
                    },
                    None => self.notify(t("マシンがありません", "no machine")),
                }
            }
            Done::Picked(Purpose::Roms, files) => self.store_roms(files),
            // cancelled: keep the ROMs there are
            Done::Picked(Purpose::ReplaceRoms, files) if files.is_empty() => {}
            Done::Picked(Purpose::ReplaceRoms, files) => self.replace_roms(files),
            Done::Picked(Purpose::MachineDef, mut files) => {
                let (name, data) = files.remove(0);
                self.add_machine_def(name, data);
            }
            Done::LibraryFile(slot, name, Some(d)) => self.insert_data(&slot, &name, d, false),
            Done::LibraryFile(_, name, None) => self.notify(format!("{}: {}", name, t("見つかりません", "not found"))),
            Done::Library(v) => self.library = v,
            Done::ServerPick(item) => {
                self.take_server_item(item);
            }
            Done::ServerMedia(machine, sm, pre) => {
                if self.machine_name() == machine {
                    self.server = sm;
                    self.server_ready = true;
                    let mut any = false;
                    for item in pre {
                        any |= self.take_server_item(item);
                    }
                    // start again with them in
                    if any {
                        if let Some(m) = &mut self.m {
                            m.reset();
                        }
                    }
                }
            }
            Done::UserMachines(v) => self.user_machines = v,
            Done::RomsStored(n) => {
                if n > 0 {
                    self.notify(format!("{} {}", n, t("個の ROM をブラウザに保存しました", "ROM file(s) stored in the browser")));
                }
                self.reload();
            }
            // (another machine may run by now)
            Done::SerialPicked(machine, i, r) if machine == self.machine_name() => match r {
                Ok(None) => {}
                Ok(key) => self.set_serial(i, key),
                Err(e) => self.notify(format!("{}: {}", t("シリアルポートを使えません", "no serial port"), e)),
            },
            Done::SerialPicked(..) => {}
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
        let ev = self.soft_kbd.release_all();
        self.soft_keys(ev);
        self.send_soft_pad();
        self.ctrl = false;
        self.alt = false;
        self.shift = false;
    }

    fn hotkey(&mut self, key: &str) -> bool {
        let Some(m) = &mut self.m else { return false };
        let Some(h) = m.hotkeys().iter().find(|h| h.key == key).cloned() else { return false };
        match h.action.as_str() {
            "reset" => self.reset_machine(None),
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
            // (each turns its own full screen on and off)
            "fullscreen" => self.actions.push(if self.is_fullscreen() && !self.bare { Action::Windowed } else { Action::Fullscreen }),
            "fullscreen_bare" => self.actions.push(if self.bare { Action::Windowed } else { Action::FullscreenBare }),
            other => log::warn!("unknown hotkey action '{}'", other),
        }
        true
    }

    /// A hardware keyboard came or went: on a phone or tablet the soft keyboard
    /// goes the other way.
    fn hardware_keyboard_is(&mut self, there: bool) {
        if there == self.hw_kbd {
            return;
        }
        self.hw_kbd = there;
        if self.touch && self.show_kbd == there {
            self.actions.push(Action::SoftKeyboard(!there));
        }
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
            // Something typed on a hardware keyboard, where the host cannot say
            // whether there is one: a letter, a digit or the space bar (a pad or
            // a remote can send cursor keys and Enter, and the system's own
            // on-screen keyboard sends no key codes at all).
            let typed = k.code.starts_with("Key") || k.code.starts_with("Digit") || k.code.starts_with("Numpad") || k.code == "Space";
            if k.down && typed && !self.hw_kbd && glue::hardware_keyboard() == -1 {
                self.hardware_keyboard_is(true);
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
        let ctrl = k.ctrl || self.ctrl;
        if k.down && ctrl && k.code == "F9" && self.site.debugger {
            // show or hide the debug window
            let on = !self.dbg.open;
            self.actions.push(Action::Debugger(on));
            return;
        }
        if emu_ui::is_menu_key(&k.code, &k.key, ctrl) {
            if k.down && !k.repeat {
                // with the mouse captured, the menu key only lets it go
                if self.mouse_locked {
                    glue::mouse_unlock();
                } else {
                    self.menu_key();
                }
            }
            return;
        }
        // while the debug window is open these keys drive it (F5 run or break,
        // F10 over, F11 into, Shift+F11 out), and never reach the machine
        if self.dbg.open && !self.egui_keys {
            let stopped = self.m.as_ref().is_some_and(|m| m.debug_stopped());
            let step = match k.code.as_str() {
                "F10" if stopped => Some(StepAction::Over),
                "F11" if stopped => Some(if self.shift { StepAction::Out } else { StepAction::Into }),
                _ => None,
            };
            if let Some(a) = step {
                if k.down {
                    let cpu = self.dbg.cpu();
                    if let Some(m) = &mut self.m {
                        m.debug_step(cpu, a);
                    }
                    self.paused = false;
                }
                return;
            }
            if k.code == "F5" {
                if k.down && !k.repeat {
                    self.actions.push(Action::Pause(!stopped));
                }
                return;
            }
        }
        if k.repeat {
            return;
        }
        if (self.egui_keys || self.kbd_menu) && k.down {
            // the menu (or a text field) has the keyboard; releases still reach the
            // machine, so no key stays down there
            if self.kbd_menu && self.panel.is_none() {
                self.toolbar_key(&k.code);
            } else if k.code == "Escape" {
                self.menu_back();
            }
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

    /// Reset the machine: of its keys only those really held stay down (on the host's
    /// keyboard, a pad or, by a finger, the on-screen keyboard), and one of its boot
    /// keys when it is given.
    fn reset_machine(&mut self, boot: Option<usize>) {
        let Some(m) = &mut self.m else { return };
        // (a lock pressed again would change)
        let held: Vec<_> = self.held.iter().filter(|k| !matches!(k.as_str(), "CapsLock" | "KanaMode")).filter_map(|k| key_code(k)).collect();
        match boot {
            Some(i) => m.reset_with_boot_key(i, &held),
            None => m.reset_keys(&held),
        }
        let pad = self.host_pad_state() | self.soft_pad;
        if pad != 0 {
            self.deliver_pad(0, 0, pad);
        }
        self.soft_kbd.reset();
    }

    /// Key events from the on-screen keyboard: the machine's own keys, by position
    /// (whatever the key input setting), past the hotkeys.
    fn soft_keys(&mut self, events: Vec<(String, bool)>) {
        let Some(m) = &mut self.m else { return };
        for (k, down) in events {
            if let Some(code) = key_code(&k) {
                m.key_event(code, down);
            }
        }
    }

    /// What the browser pads hold of what the on-screen pad shares: joystick 1,
    /// or (a key assignment) the keys every pad is mapped to.
    fn host_pad_state(&self) -> u32 {
        match self.pad_mode {
            PadMode::Joystick => self.pad_sent.values().filter(|(p, _)| *p == 0).fold(0, |s, (_, v)| s | v),
            PadMode::Keys(_) => self.pad_sent.values().fold(0, |s, (_, v)| s | v),
            PadMode::Off => 0,
        }
    }

    /// A browser pad changed. Joystick 1, or a key assignment, is shared with the
    /// on-screen pad: what that holds stays held.
    fn send_pad(&mut self, port: u32, old: u32, new: u32) {
        let shared = match self.pad_mode {
            PadMode::Joystick => port == 0,
            PadMode::Keys(_) => true,
            PadMode::Off => false,
        };
        let s = if shared { self.soft_pad } else { 0 };
        self.deliver_pad(port, old | s, new | s);
    }

    /// The on-screen pad changed: it is joystick 1 (or the keys a pad is mapped
    /// to), together with a browser pad there.
    fn send_soft_pad(&mut self) {
        let new = self.soft_kbd.pad();
        let old = std::mem::replace(&mut self.soft_pad, new);
        if new != old {
            let h = self.host_pad_state();
            self.deliver_pad(0, h | old, h | new);
        }
    }

    fn deliver_pad(&mut self, port: u32, old: u32, new: u32) {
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
        // the on-screen pad too; a finger still on it is sent again next frame
        let s = std::mem::take(&mut self.soft_pad);
        if s != 0 {
            self.deliver_pad(0, s, 0);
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
        // (or for the visitor to say which version of one goes in)
        if self.paused || self.starting() || self.update_ask.iter().any(|i| i.preset) {
            return;
        }
        let Some(m) = &mut self.m else { return };
        // what came in at the serial ports goes to the machine
        for (i, l) in self.links.iter().enumerate() {
            let Some(l) = l else {
                m.serial_connect(i, false, Default::default());
                continue;
            };
            let with = if self.serial_lines { l.lines() } else { SerialIn::READY };
            m.serial_connect(i, l.state() == LinkState::Open, with);
            let data = l.receive(m.serial_room(i));
            m.serial_receive(i, &data);
        }
        let ps = dt.as_nanos() as u64 * 1000;
        let turbo = self.tape_turbo && m.media_slots().iter().any(|s| m.media_status(&s.name).and_then(|st| st.tape).is_some_and(|t| t.moving));
        let speed = if turbo { Speed::Max } else { self.speed };
        match speed {
            Speed::X1 | Speed::X2 | Speed::X4 => {
                // in small pieces: a host that cannot keep up shows the picture in between,
                // and what is left (up to the 0.1 s above) is for the next frames
                let times = match speed {
                    Speed::X2 => 2,
                    Speed::X4 => 4,
                    _ => 1,
                };
                let mut left = ps * times;
                while left > 0 {
                    let part = left.min(4 * emu_modules::emu_core::MS);
                    m.run_for(part);
                    left -= part;
                    if now.elapsed() >= Duration::from_millis(20) {
                        break;
                    }
                }
                self.last = now.checked_sub(Duration::from_nanos(left / times / 1000)).unwrap_or(now);
            }
            Speed::Max => {
                let budget = Instant::now() + Duration::from_millis(12);
                while Instant::now() < budget {
                    m.run_for(5 * emu_modules::emu_core::MS);
                }
                self.last = Instant::now();
            }
        }
        // what the machine sent, and how it set its ports up, goes out
        for (i, l) in self.links.iter_mut().enumerate() {
            let Some(l) = l else { continue };
            l.send(&m.serial_take(i));
            let p = &m.serial_ports()[i];
            l.setup(p.format, p.lines_out);
        }
        let samples = m.take_audio();
        if speed == Speed::X1 && !self.muted && glue::audio_running() {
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
        // the size of the whole interface (View panel; larger for small touch screens)
        emu_ui::apply_zoom(ctx, self.ui_scale);
        self.update_texture(ctx);
        let mut acts: Vec<Action> = vec![];
        // dialogs taller than the window scroll instead of running off it
        let fit_h = (ctx.screen_rect().height() - 16.0).max(120.0);
        let slots = self.m.as_ref().map(|m| m.media_slots()).unwrap_or_default();
        let status: Vec<(String, MediaStatus)> =
            slots.iter().map(|s| (s.name.clone(), self.m.as_ref().and_then(|m| m.media_status(&s.name)).unwrap_or_default())).collect();

        // ---- toolbar: large buttons that open panels of large buttons (finger-friendly)
        let mut toggle: Option<(Panel, f32)> = None;
        // full screen without bars: they show only when called up, over the screen
        if self.bare {
            if glue::is_fullscreen() {
                self.bare_seen = true;
            } else if self.bare_seen {
                (self.bare, self.overlay) = (false, false);
            }
        }
        // (called up by a tap, the mouse at an edge, the keyboard menu, or an open panel)
        if ctx.input(|i| i.pointer.any_pressed()) {
            // the mouse (or a finger) takes over from the keyboard menu
            self.kbd_menu = false;
        }
        let panel_open = self.panel.is_some();
        let hover = self.hover.update(ctx, self.bare && !self.overlay, panel_open);
        let (bars, over) = (!self.bare || self.overlay || hover || panel_open || self.kbd_menu, self.bare);
        let fs = self.is_fullscreen();
        let mut rects = vec![];
        let tsel = (self.kbd_menu && self.panel.is_none()).then_some(self.tool_sel);
        let bar = bars.then(|| emu_ui::bar(ctx, "toolbar", true, over, |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let w = emu_ui::tool_width(ui.available_width(), 8);
            let held = self.paused || self.m.as_ref().is_some_and(|m| m.debug_stopped());
            let (pause_icon, pause_label) = if held { ("▶", t("再開", "Resume")) } else { ("⏸", t("一時停止", "Pause")) };
            let size = emu_ui::label_size(ui, w, &[t("システム", "System"), t("メディア", "Media"), t("設定", "Settings"), t("表示", "View"), t("キー", "Keys"), t("一時停止", "Pause"), t("再開", "Resume"), t("全画面", "Full"), t("ウィンドウ", "Window"), t("ヘルプ", "Help")]);
            ui.horizontal(|ui| {
                let open = self.panel.as_ref().map(|p| p.root());
                for (i, (panel, icon, label)) in [
                    (Panel::System, "⚙", t("システム", "System")),
                    (Panel::Media, "💾", t("メディア", "Media")),
                    (Panel::Settings, "🔧", t("設定", "Settings")),
                    (Panel::Display, "🖥", t("表示", "View")),
                ]
                .into_iter()
                .enumerate()
                {
                    let r = tool_button(ui, w, icon, label, size, open.as_ref() == Some(&panel), tsel == Some(i));
                    if r.clicked() {
                        toggle = Some((panel.clone(), r.rect.left()));
                    }
                    if open.as_ref() == Some(&panel) && self.panel_x_pending {
                        self.panel_x = r.rect.left();
                        self.panel_x_pending = false;
                    }
                }
                // a machine played with the gamepad alone shows it as one
                let pad_only = self.m.as_ref().and_then(|m| m.keyboard()).is_some_and(|k| k.pad_only);
                let (kicon, klabel) = if pad_only { ("🎮", t("パッド", "Pad")) } else { ("⌨", t("キー", "Keys")) };
                if tool_button(ui, w, kicon, klabel, size, self.show_kbd, tsel == Some(4)).clicked() {
                    acts.push(Action::SoftKeyboard(!self.show_kbd));
                }
                if tool_button(ui, w, pause_icon, pause_label, size, held, tsel == Some(5)).clicked() {
                    acts.push(Action::Pause(!held));
                }
                // in full screen it takes you back to the window, and says so
                let (fs_icon, fs_label) = if fs { ("🗖", t("ウィンドウ", "Window")) } else { ("⛶", t("全画面", "Full")) };
                if tool_button(ui, w, fs_icon, fs_label, size, false, tsel == Some(6)).clicked() {
                    acts.push(self.fullscreen_button());
                }
                let r = tool_button(ui, w, "❓", t("ヘルプ", "Help"), size, open == Some(Panel::Help), tsel == Some(7));
                if r.clicked() {
                    toggle = Some((Panel::Help, r.rect.left()));
                }
                if open == Some(Panel::Help) && self.panel_x_pending {
                    self.panel_x = r.rect.left();
                    self.panel_x_pending = false;
                }
            });
        }));
        if let Some(b) = &bar {
            rects.push(b.response.rect);
        }
        // ---- a newer version is ready (installed page: its service worker found it)
        if !self.update_later {
            let v = glue::update_ready();
            if !v.is_empty() {
                egui::TopBottomPanel::top("update").show(ctx, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(format!("{} {} {}", t("新しいバージョン", "Version"), v, t("があります", "is out")));
                        if ui.button(t("更新して再読み込み", "Update and reload")).clicked() {
                            glue::apply_update();
                        }
                        if ui.button(t("あとで", "Later")).clicked() {
                            self.update_later = true;
                        }
                    });
                });
            }
        }
        if let Some((p, x)) = toggle {
            let same = self.panel.as_ref().is_some_and(|cur| cur.root() == p);
            self.panel = if same { None } else { Some(p) };
            self.panel_x = x;
        }
        if let (Some(p), Some(bar)) = (self.panel.clone(), &bar) {
            let mut nav: Option<Option<Panel>> = None;
            let shown = emu_ui::show_panel(ctx, bar.response.rect, self.panel_x, &format!("{:?}", p), |ui| {
                self.panel_ui(ui, &p, &slots, &status, &mut acts, &mut nav);
            });
            rects.push(shown.rect);
            self.panel_drawn = Some(p.clone());
            if let Some(n) = nav {
                // a new page from the keyboard: its first button takes the focus
                self.focus_panel |= self.kbd_menu && n.is_some();
                // (closed by a choice: back to the machine)
                self.kbd_menu &= n.is_some();
                self.panel = n;
            } else if shown.tapped_outside {
                self.panel = None;
            }
        }
        if self.panel.is_none() {
            self.focus_panel = false;
            self.panel_drawn = None;
        } else if ctx.wants_keyboard_input() {
            self.kbd_menu = true;
            self.tab_again = emu_ui::focus_off_button(ctx);
        }

        if bars {
            let st = emu_ui::bar(ctx, "status", false, over, |ui| {
                ui.horizontal(|ui| {
                    let tip = if self.muted { t("音を出す", "Sound on") } else { t("消音", "Mute") };
                    if emu_ui::mute_button(ui, self.muted, tip).clicked() {
                        self.muted = !self.muted;
                        glue::set_muted(self.muted);
                        glue::pref_set("muted", if self.muted { "1" } else { "0" });
                    }
                    let Some(m) = &self.m else {
                        ui.label(if self.loading { t("読み込み中…", "Loading…") } else { "" });
                        return;
                    };
                    ui.label(&m.info.name);
                    if let Some((_, hz)) = m.cpus().first() {
                        ui.label(format!("{:.2}MHz", hz / 1e6));
                    }
                    ui.label(format!("{:.0}fps", self.fps));
                    let stopped = m.debug_stopped();
                    match (self.paused || stopped, self.speed) {
                        (true, _) => {
                            let what = if stopped { emu_ui::stop_reason_text(m, JA.load(Ordering::Relaxed)) } else { t("一時停止", "Paused").to_string() };
                            ui.colored_label(egui::Color32::YELLOW, what);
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
                                ui.label(if st.loaded { format!("{}{}", if st.write_protected { "🔒" } else { "" }, st.name) } else { slot_label(&slots, slot) });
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
            rects.push(st.response.rect);
        } else if let Some((msg, at)) = self.message.as_ref().filter(|_| self.start_note.is_none()) {
            if at.elapsed() < Duration::from_secs(5) {
                emu_ui::toast(ctx, msg);
            }
        }
        if let Some((msg, at)) = &self.start_note {
            emu_ui::toast(ctx, msg);
            if at.elapsed() > Duration::from_secs(10) {
                self.start_note = None;
            }
        }

        // ---- on-screen keyboard: above the status bar (at most half the window),
        // or (a window wider than tall) split in two on each side of the screen
        if self.show_kbd {
            if let Some(m) = &self.m {
                let layout = m.keyboard().unwrap_or(&self.generic_kbd);
                let kbd = &mut self.soft_kbd;
                let ja = JA.load(Ordering::Relaxed);
                let frame = egui::Frame::NONE.fill(ctx.style().visuals.panel_fill).inner_margin(emu_ui::KBD_MARGIN);
                // the screen's shape: the machine's (its first screen), else 4:3
                let aspect = m.screen(0).map(|f| if f.aspect > 0.0 { f.aspect } else { f.width as f32 / f.height.max(1) as f32 }).unwrap_or(4.0 / 3.0);
                let max_h = ctx.screen_rect().height() * 0.5;
                let (layout, place) = emu_ui::fitting(layout, ctx.available_rect().size(), aspect, max_h, self.kbd_place);
                kbd.lamps = m.keyboard_lamps();
                let ev = match place {
                    emu_ui::Placement::Split(wl, wr) => {
                        // the right room first (the left one draws both halves, after it)
                        let side = |p: egui::SidePanel, w: f32| p.resizable(false).show_separator_line(false).exact_width(w).frame(frame);
                        let right = side(egui::SidePanel::right("soft_keyboard_right"), wr)
                            .show(ctx, |ui| {
                                let r = ui.max_rect();
                                ui.allocate_rect(r, egui::Sense::CLICK | egui::Sense::DRAG);
                                r
                            })
                            .inner;
                        side(egui::SidePanel::left("soft_keyboard_left"), wl)
                            .show(ctx, |ui| {
                                let r = ui.max_rect();
                                ui.allocate_rect(r, egui::Sense::CLICK | egui::Sense::DRAG);
                                kbd.show_split(ui, r, right, layout, &m.info.name, ja)
                            })
                            .inner
                    }
                    emu_ui::Placement::Below => {
                        egui::TopBottomPanel::bottom("soft_keyboard").frame(frame).show(ctx, |ui| kbd.show(ui, layout, &m.info.name, ja, max_h)).inner
                    }
                };
                if self.soft_kbd.take_touched() {
                    glue::haptic();
                }
                self.soft_keys(ev);
                self.send_soft_pad();
            }
        }

        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(egui::Color32::BLACK)).show(ctx, |ui| {
            let avail = ui.available_rect_before_wrap();
            // without bars, a tap (click) on the machine's screen (not the ROM page's
            // buttons) calls them up or puts them away; one that only closes a panel
            // does neither
            let showing = self.tex.is_some() && self.m.as_ref().and_then(|m| m.screen(0)).is_some();
            let mouse = self.m.as_ref().is_some_and(|m| m.has_mouse()) && !self.touch;
            if self.bare && showing && !panel_open && !mouse && !ctx.is_pointer_over_area() {
                if ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| avail.contains(p))) {
                    self.overlay = !self.overlay;
                    self.panel = None;
                }
            }
            match (&self.tex, self.m.as_ref().and_then(|m| m.screen(0))) {
                (Some(tex), Some(f)) if !self.starting() => {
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
                    // a double click on the screen of a machine with a mouse captures it (the
                    // browser still counts the click as the user's gesture next frame)
                    let free = mouse && !self.mouse_locked && !panel_open && !ctx.is_pointer_over_area();
                    match self.mouse_clicks.update(ctx, rect, free) {
                        Some(emu_ui::MouseClick::Capture) => glue::mouse_lock(),
                        Some(emu_ui::MouseClick::Hint) => self.notify(t("ダブルクリックでマウスを使えます", "Double-click to use the mouse in the machine")),
                        None => {}
                    }
                }
                _ => {
                    // scrolls when the ROM list does not fit (a phone held upright)
                    egui::ScrollArea::vertical().show(ui, |ui| ui.vertical_centered(|ui| {
                        ui.add_space(avail.height() * 0.25);
                        if self.loading || self.starting() {
                            ui.label(t("読み込み中…", "Loading…"));
                        } else if let Some(e) = &self.load_error {
                            ui.heading(self.mref.name().unwrap_or_default());
                            ui.label(e);
                            ui.add_space(8.0);
                            self.rom_help(ui, &mut acts, true);
                        }
                    }));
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
                    self.rom_help(ui, &mut acts, false);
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

        // a site image changed since the browser made its copy: which one?
        if let Some(item) = self.update_ask.front() {
            let mut choice = None;
            egui::Window::new(t("新しい版があります", "A new version")).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label(format!(
                    "{}\n{}",
                    item.name,
                    t(
                        "サーバーのイメージが更新されています。新しい版を使いますか？\n新しい版にすると、ブラウザ内の変更 (セーブなど) は失われます。",
                        "The site's image has changed. Use the new version?\nThe changes kept in the browser (saved games...) are lost then."
                    )
                ));
                ui.horizontal(|ui| {
                    if ui.button(t("新しい版を使う", "Use the new version")).clicked() {
                        choice = Some(true);
                    }
                    if ui.button(t("ブラウザ内のものを使う", "Keep the one in the browser")).clicked() {
                        choice = Some(false);
                    }
                });
            });
            if let Some(new) = choice {
                let item = self.update_ask.pop_front().unwrap();
                let preset = item.preset;
                if new {
                    self.use_new_version(item);
                } else if let (Some(l), Some(s)) = (item.local, item.server.as_ref()) {
                    // keep the copy; not asked again until the site's file changes again
                    let h = fnv(s);
                    put_base(&self.machine_name(), &item.name, h);
                    self.insert_from(&item.slot, &item.name, l, false, Some(h));
                }
                if preset {
                    if let Some(m) = &mut self.m {
                        m.reset();
                    }
                }
            }
        }

        // ---- the debug window (it switches the machine's debugger on and off)
        if let Some(m) = &mut self.m {
            for cmd in self.dbg.show(ctx, m, JA.load(Ordering::Relaxed)) {
                match cmd {
                    emu_ui::DebugCmd::Running => self.paused = false,
                    emu_ui::DebugCmd::Reset => acts.push(Action::Reset),
                    emu_ui::DebugCmd::SaveState => acts.push(Action::SaveState),
                    emu_ui::DebugCmd::LoadState => acts.push(Action::LoadState),
                }
            }
        }

        if self.about {
            let mut open = true;
            egui::Window::new(t("このソフトについて", "About")).open(&mut open).collapsible(false).max_height(fit_h).constrain(true).show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.strong(format!("emu {} (Web)", env!("CARGO_PKG_VERSION")));
                    ui.label(emu_ui::COPYRIGHT);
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
                    self.rom_help(ui, &mut acts, false);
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

        self.hover.set_rects(rects);
        self.actions.extend(acts);
    }

    /// In either full screen (or, on the web, with the bars hidden where the
    /// browser allows no full screen).
    fn is_fullscreen(&self) -> bool {
        self.bare || glue::is_fullscreen()
    }

    /// The toolbar's full screen button: back to the window from either full
    /// screen, otherwise into the one with bars.
    fn fullscreen_button(&self) -> Action {
        if self.is_fullscreen() { Action::Windowed } else { Action::Fullscreen }
    }

    /// No panel, dialog or ROM page is up for Tab to move about in: it is the
    /// machine's key (or, in the keyboard menu's toolbar, nobody's).
    fn machine_has_tab(&self) -> bool {
        self.m.is_some() && self.panel.is_none() && self.load_error.is_none() && self.dip.is_none() && self.update_ask.is_empty() && !self.about && !self.files_window
    }

    /// The menu key: start working the menu from the keyboard (a toolbar button
    /// chosen, or the open panel's first button in focus), or leave it.
    fn menu_key(&mut self) {
        if self.kbd_menu {
            self.kbd_menu = false;
            self.panel = None;
        } else {
            self.kbd_menu = true;
            self.focus_panel = self.panel.is_some();
        }
    }

    /// A key while the keyboard menu has a toolbar button chosen.
    fn toolbar_key(&mut self, code: &str) {
        match emu_ui::tool_key(code) {
            Some(emu_ui::ToolKey::Move(d)) => self.tool_sel = (self.tool_sel as isize + d).rem_euclid(emu_ui::TOOLS as isize) as usize,
            Some(k @ (emu_ui::ToolKey::Activate | emu_ui::ToolKey::Open)) => {
                if k == emu_ui::ToolKey::Open && (4..=6).contains(&self.tool_sel) {
                    return;
                }
                let panel = match self.tool_sel {
                    0 => Panel::System,
                    1 => Panel::Media,
                    2 => Panel::Settings,
                    3 => Panel::Display,
                    4 => return self.actions.push(Action::SoftKeyboard(!self.show_kbd)),
                    5 => return self.actions.push(Action::Pause(!self.paused)),
                    6 => return self.actions.push(self.fullscreen_button()),
                    _ => Panel::Help,
                };
                self.panel = Some(panel);
                self.focus_panel = true;
                self.panel_x_pending = true;
            }
            Some(emu_ui::ToolKey::Leave) => self.kbd_menu = false,
            None => {}
        }
    }

    /// Esc in the keyboard menu: back a page, from a panel's first page back to
    /// its toolbar button, and from there out of the menu.
    fn menu_back(&mut self) {
        match self.panel.clone() {
            Some(p) => match p.parent() {
                Some(up) => {
                    self.panel = Some(up);
                    self.focus_panel = true;
                }
                None => {
                    self.tool_sel = match p {
                        Panel::System => 0,
                        Panel::Media => 1,
                        Panel::Settings => 2,
                        Panel::Display => 3,
                        _ => 7,
                    };
                    self.panel = None;
                }
            },
            None => self.kbd_menu = false,
        }
    }

    /// ROM list of the machine with where each came from, and how to add them.
    /// `centered`: in a centred layout (the start screen), where a grid would be
    /// placed from the left edge.
    fn rom_help(&self, ui: &mut egui::Ui, acts: &mut Vec<Action>, centered: bool) {
        let machine = self.rom_machine();
        ui.label(format!("{} ({})", t("ROM", "ROMs"), machine));
        if !centered {
            self.rom_grid(ui, acts);
        } else {
            // indent by half the room the grid leaves, using its width from the last frame
            let id = ui.id().with("rom_grid_width");
            let last = ui.data(|d| d.get_temp::<f32>(id));
            let pad = ((ui.available_width() - last.unwrap_or(0.0)) / 2.0).max(0.0);
            let w = ui
                .horizontal(|ui| {
                    ui.add_space(pad);
                    ui.vertical(|ui| self.rom_grid(ui, acts)).response.rect.width()
                })
                .inner;
            if last.is_none_or(|l| (l - w).abs() > 0.5) {
                ui.data_mut(|d| d.insert_temp(id, w));
                ui.ctx().request_repaint();
            }
        }
        self.rom_buttons(ui, acts);
    }

    fn rom_grid(&self, ui: &mut egui::Ui, acts: &mut Vec<Action>) {
        egui::Grid::new("roms").striped(true).show(ui, |ui| {
            for r in &self.roms {
                ui.label(&r.file);
                match r.src {
                    RomSrc::Browser => {
                        ui.label(t("ブラウザ内", "in the browser"));
                        if ui.small_button("×").on_hover_text(t("削除", "Delete")).clicked() {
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
    }

    fn rom_buttons(&self, ui: &mut egui::Ui, acts: &mut Vec<Action>) {
        let machine = self.rom_machine();
        // one button per line: a row would not stay centred on the start screen
        if self.roms_locked() {
            ui.small(t("このサイトでは、サーバーにある ROM だけを使います。", "This site uses only the ROMs it provides."));
            return;
        }
        let stored = self.roms.iter().any(|r| r.src == RomSrc::Browser);
        if ui.button(t("ROM ファイルを追加…", "Add ROM files…")).clicked() {
            acts.push(Action::AddRoms);
        }
        if ui
            .add_enabled(stored, egui::Button::new(t("すべて入れ替え…", "Replace all…")))
            .on_hover_text(t("選んだファイルで、ブラウザ内のこの機種の ROM をすべて置き換えます", "Replace all of this machine's ROMs in the browser with the files you choose"))
            .clicked()
        {
            acts.push(Action::ReplaceRoms);
        }
        if self.confirm_delete_roms {
            ui.colored_label(egui::Color32::from_rgb(255, 140, 90), t("ブラウザ内のこの機種の ROM をすべて削除しますか？", "Delete all of this machine's ROMs in the browser?"));
            if ui.button(t("削除する", "Delete")).clicked() {
                acts.push(Action::DeleteAllRoms(true));
            }
            if ui.button(t("やめる", "Cancel")).clicked() {
                acts.push(Action::DeleteAllRoms(false));
            }
        } else if ui.add_enabled(stored, egui::Button::new(t("すべて削除", "Delete all"))).clicked() {
            acts.push(Action::ConfirmDeleteAllRoms(true));
        }
        ui.small(t(
            "ROM はこのブラウザの中だけに保存されます。ファイルをページにドロップしても追加できます。",
            "ROMs are stored only inside this browser. You can also drop the files on the page.",
        ));
        ui.small(format!("{} {}{}/ROM/", t("サーバーに置く場合:", "On the server:"), glue::data_base(), loader::machine_dir(&machine)));
    }

    /// One page of the toolbar panels. `nav` set: go to that page (`None` closes).
    fn panel_ui(
        &mut self,
        ui: &mut egui::Ui,
        p: &Panel,
        slots: &[emu_modules::emu_core::machine::MediaSlot],
        status: &[(String, MediaStatus)],
        acts: &mut Vec<Action>,
        nav: &mut Option<Option<Panel>>,
    ) {
        // the first row: "back" (on a sub page) and the page's name
        let parent = p.parent();
        let mut back = false;
        let mut title = |ui: &mut egui::Ui, text: &str| {
            back |= emu_ui::header(ui, parent.as_ref().map(|_| t("戻る", "Back")), text);
        };
        let none_yet = |ui: &mut egui::Ui, loading: bool| {
            ui.label(if loading { t("読み込み中…", "Loading…") } else { t("(マシンが動いていません)", "(no machine running)") });
        };
        match p {
            Panel::System => {
                title(ui, t("システム", "System"));
                if sub(ui, "🖳", t("機種の選択", "Machine")).clicked() {
                    *nav = Some(Some(Panel::Machines));
                }
                match emu_ui::reset_row(ui, self.m.as_ref(), JA.load(Ordering::Relaxed)) {
                    Some(emu_ui::ResetRow::Reset) => {
                        acts.push(Action::Reset);
                        *nav = Some(None);
                    }
                    Some(emu_ui::ResetRow::Keys) => *nav = Some(Some(Panel::BootKeys)),
                    None => {}
                }
                if self.site.debugger {
                    let dbg_on = self.dbg.open;
                    if pick_icon(ui, "🐞", dbg_on, t("デバッガ", "Debugger")).clicked() {
                        acts.push(Action::Debugger(!dbg_on));
                        *nav = Some(None);
                    }
                }
                ui.separator();
                if item(ui, "💾", t("状態を保存 (ダウンロード)", "Save state (download)")).clicked() {
                    acts.push(Action::SaveState);
                    *nav = Some(None);
                }
                if item(ui, "📂", t("状態を読み込み…", "Load state…")).clicked() {
                    acts.push(Action::LoadState);
                    *nav = Some(None);
                }
                ui.separator();
                if item(ui, "🗄", t("ROM とブラウザ内のファイル…", "ROMs and stored files…")).clicked() {
                    self.files_window = true;
                    *nav = Some(None);
                }
            }
            Panel::BootKeys => {
                title(ui, t("押しながらリセット", "Reset holding a key"));
                if let Some(i) = self.m.as_ref().and_then(|m| emu_ui::boot_key_rows(ui, m, JA.load(Ordering::Relaxed))) {
                    acts.push(Action::ResetHolding(i));
                    *nav = Some(None);
                }
            }
            Panel::Machines => {
                title(ui, t("機種の選択", "Machine"));
                for (r, name) in Self::menu_of(&self.site, &self.site_defs) {
                    if pick(ui, self.mref.key() == r.key(), &name).clicked() {
                        acts.push(Action::LoadMachine(r));
                        *nav = Some(None);
                    }
                }
                if self.site.open_definitions && !self.user_machines.is_empty() {
                    ui.separator();
                    for (f, d) in &self.user_machines {
                        let r = MachineRef::User(f.clone(), d.clone());
                        let name = emu_modules::machine_name(d).unwrap_or_else(|| f.clone());
                        if pick(ui, self.mref.key() == r.key(), &name).on_hover_text(f).clicked() {
                            acts.push(Action::LoadMachine(r));
                            *nav = Some(None);
                        }
                    }
                }
                if self.site.open_definitions {
                    ui.separator();
                    if item(ui, "📄", t("定義ファイルを開く…", "Open definition…")).clicked() {
                        acts.push(Action::OpenMachineDef);
                        *nav = Some(None);
                    }
                }
            }
            Panel::Media => {
                title(ui, t("メディア", "Media"));
                if self.m.is_none() {
                    none_yet(ui, self.loading);
                } else if slots.is_empty() {
                    ui.label(t("(このマシンにはありません)", "(this machine has none)"));
                }
                for sl in slots {
                    let st = status.iter().find(|x| x.0 == sl.name).map(|x| x.1.clone()).unwrap_or_default();
                    let what = if st.loaded { format!("{}{}{}{}", if self.attached(&sl.name) { "📌" } else { "" }, if st.write_protected { "🔒" } else { "" }, st.name, if st.modified { " *" } else { "" }) } else { t("(空)", "(empty)").to_string() };
                    if sub(ui, emu_ui::media_icon(sl.info.kind), &format!("{}: {}", slot_label(slots, &sl.name), what)).clicked() {
                        *nav = Some(Some(Panel::Slot(sl.name.clone())));
                    }
                }
            }
            Panel::Slot(name) => {
                // gone with a machine switch: back to the list
                let Some(sl) = slots.iter().find(|x| x.name == *name) else {
                    *nav = Some(Some(Panel::Media));
                    return;
                };
                let st = status.iter().find(|x| x.0 == *name).map(|x| x.1.clone()).unwrap_or_default();
                title(ui, &slot_label(slots, name));
                ui.label(if st.loaded {
                    format!("{}{}{}", st.name, if st.modified { t(" (変更あり)", " (modified)") } else { "" }, if st.write_protected { t(" (書き込み禁止)", " (write-protected)") } else { "" })
                } else {
                    t("(空)", "(empty)").to_string()
                });
                let s = name.clone();
                let folder = server_folder(sl.info.kind);
                let stored = self.library.iter().filter(|n| sl.info.extensions.contains(&ext_of(n)) && self.stored_ok(folder, n)).count();
                let served = self.server.in_folder(folder).filter(|n| sl.info.extensions.contains(&ext_of(n))).count();
                let locked = self.media_locked();
                ui.columns(2, |c| {
                    if c[0].add_enabled_ui(!locked, |ui| item(ui, "📂", t("開く…", "Open…"))).inner.clicked() {
                        acts.push(Action::InsertDialog(s.clone()));
                        *nav = Some(None);
                    }
                    if c[1].add_enabled_ui(stored > 0, |ui| sub(ui, "🗄", &format!("{} ({})", t("ブラウザ内", "Stored"), stored))).inner.clicked() {
                        *nav = Some(Some(Panel::Stored(s.clone())));
                    }
                });
                if served > 0 && sub(ui, "🌐", &format!("{} ({})", t("サーバー", "On the site"), served)).clicked() {
                    *nav = Some(Some(Panel::Server(s.clone())));
                }
                let rom = sl.info.kind == MediaKind::Other;
                if !rom {
                    ui.separator();
                }
                match sl.info.kind {
                    MediaKind::Tape => {
                        let tp = st.tape.clone().unwrap_or_default();
                        ui.add_enabled_ui(st.loaded, |ui| {
                            let row = [("▶", tp.state == TapeState::Playing), ("■", tp.state == TapeState::Stopped), ("●", tp.state == TapeState::Recording), ("⏮", false)];
                            if let Some(i) = emu_ui::button_row(ui, &row, 18.0) {
                                let cmd = [MediaCmd::Play, MediaCmd::Stop, MediaCmd::Record, MediaCmd::Rewind].into_iter().nth(i).unwrap_or(MediaCmd::Stop);
                                acts.push(Action::Media(s.clone(), cmd));
                            }
                        });
                        if item(ui, "🆕", t("新しいテープ (録音)", "New tape (record)")).clicked() {
                            if st.loaded {
                                acts.push(Action::Eject(s.clone()));
                            }
                            acts.push(Action::Media(s.clone(), MediaCmd::Record));
                        }
                    }
                    // a ROM cartridge or card: nothing to make, protect or save
                    MediaKind::Other => {}
                    MediaKind::HardDisk => {
                        for mb in self.m.as_ref().map(|m| m.media_blank_sizes(&s)).unwrap_or_default() {
                            if item(ui, "🆕", &format!("{} ({}MB)", t("新しいハードディスク", "New hard disk"), mb)).clicked() {
                                acts.push(Action::Media(s.clone(), MediaCmd::NewHardDisk(mb)));
                            }
                        }
                        let kept = self.attached.iter().find(|(k, _)| *k == s).map(|(_, n)| n);
                        if let Some(n) = kept.filter(|_| !st.loaded && self.server_ready) {
                            ui.label(format!("{}: {}", t("開けません", "Cannot open"), n));
                        }
                        // (with the media locked, only one of the site's comes back)
                        let ours = !locked || self.stored.get(&s).is_some_and(|x| site_disk(&self.server, &s, &x.name).is_some());
                        if (kept.is_some() || st.loaded && ours) && pick_icon(ui, "📌", kept.is_some(), t("接続したままにする", "Keep attached")).clicked() {
                            acts.push(Action::Attach(s.clone(), kept.is_none()));
                        }
                        if st.loaded && pick_icon(ui, "🔒", st.write_protected, t("書き込み禁止", "Write protect")).clicked() {
                            acts.push(Action::Media(s.clone(), MediaCmd::WriteProtect(!st.write_protected)));
                        }
                    }
                    _ => {
                        if item(ui, "🆕", t("新しいブランクディスク", "New blank disk")).clicked() {
                            if st.loaded {
                                acts.push(Action::Eject(s.clone()));
                            }
                            acts.push(Action::Media(s.clone(), MediaCmd::NewBlank));
                        }
                        if st.images.len() > 1 {
                            for (i, n) in st.images.iter().enumerate() {
                                if pick(ui, st.current_image == i, n).clicked() {
                                    acts.push(Action::Media(s.clone(), MediaCmd::SelectImage(i)));
                                }
                            }
                        }
                        if st.loaded && pick_icon(ui, "🔒", st.write_protected, t("書き込み禁止", "Write protect")).clicked() {
                            acts.push(Action::Media(s.clone(), MediaCmd::WriteProtect(!st.write_protected)));
                        }
                    }
                }
                ui.separator();
                ui.add_enabled_ui(st.loaded, |ui| {
                    if !rom {
                        ui.columns(2, |c| {
                            if c[0].add_enabled_ui(st.modified, |ui| item(ui, "💾", t("ブラウザ内に保存", "Save in browser"))).inner.clicked() {
                                acts.push(Action::Save(s.clone()));
                            }
                            if c[1].add_enabled_ui(!self.download_locked(), |ui| item(ui, "📥", t("ダウンロード", "Download"))).inner.clicked() {
                                acts.push(Action::Download(s.clone()));
                            }
                        });
                    }
                    if item(ui, "⏏", t("取り出し", "Eject")).clicked() {
                        acts.push(Action::Eject(s.clone()));
                    }
                });
            }
            Panel::Server(name) => {
                let Some(sl) = slots.iter().find(|x| x.name == *name) else {
                    *nav = Some(Some(Panel::Media));
                    return;
                };
                title(ui, &format!("{} — {}", slot_label(slots, name), t("サーバー", "on the site")));
                let folder = server_folder(sl.info.kind);
                for n in self.server.in_folder(folder).filter(|n| sl.info.extensions.contains(&ext_of(n))) {
                    // a file of the same name kept in the browser is the one used
                    let label = if self.library.iter().any(|l| l == n) { format!("{}  {}", n, t("(ブラウザ内)", "(stored)")) } else { n.to_string() };
                    if item(ui, "📄", &label).clicked() {
                        acts.push(Action::InsertServer(name.clone(), folder.to_string(), n.to_string()));
                        *nav = Some(None);
                    }
                }
            }
            Panel::Stored(name) => {
                let Some(sl) = slots.iter().find(|x| x.name == *name) else {
                    *nav = Some(Some(Panel::Media));
                    return;
                };
                title(ui, &format!("{} — {}", slot_label(slots, name), t("ブラウザ内", "stored")));
                let folder = server_folder(sl.info.kind);
                for n in self.library.iter().filter(|n| sl.info.extensions.contains(&ext_of(n)) && self.stored_ok(folder, n)) {
                    if item(ui, "📄", n).clicked() {
                        acts.push(Action::InsertLibrary(name.clone(), n.clone()));
                        *nav = Some(None);
                    }
                }
            }
            Panel::Settings => {
                title(ui, t("マシン設定", "Machine settings"));
                let Some(m) = &self.m else {
                    none_yet(ui, self.loading);
                    return;
                };
                let locked = self.settings_locked();
                if !locked {
                    if let Some(row) = emu_ui::switch_rows(ui, m, None, JA.load(Ordering::Relaxed)) {
                        switch_row(row, None, nav, acts);
                    }
                }
                if !locked && !m.battery_items().is_empty() && sub(ui, "🔋", t("電池で保持する記憶", "Battery-backed memory")).clicked() {
                    *nav = Some(Some(Panel::Battery));
                }
                if !locked {
                    ui.separator();
                }
                let speed = match self.speed {
                    Speed::X1 => t("等速", "Normal"),
                    Speed::X2 => "×2",
                    Speed::X4 => "×4",
                    Speed::Max => t("最大", "Maximum"),
                };
                if sub(ui, "⏩", &format!("{}: {}", t("速度", "Speed"), speed)).clicked() {
                    *nav = Some(Some(Panel::Speed));
                }
                let tape = slots.iter().any(|s| s.info.kind == MediaKind::Tape);
                if (tape || !locked) && pick_icon(ui, "📼", self.tape_turbo, t("テープ動作中は最高速", "Full speed while a tape moves")).clicked() {
                    acts.push(Action::TapeTurbo(!self.tape_turbo));
                }
                for (i, p) in m.serial_ports().iter().enumerate().filter(|_| !locked && glue::serial_support() >= 0) {
                    let to = self.links.get(i).and_then(|l| l.as_ref()).map_or(t("接続なし", "not connected").to_string(), |l| serial::shown(&l.key, JA.load(Ordering::Relaxed)));
                    if sub(ui, "🔌", &format!("{}: {}", ja_or(&p.label_ja, &p.label), to)).clicked() {
                        *nav = Some(Some(Panel::Serial(i)));
                    }
                }
                if sub(ui, "🎮", t("ゲームパッド", "Gamepad")).clicked() {
                    *nav = Some(Some(Panel::Gamepad));
                }
                if m.has_char_input() {
                    let now = if self.char_input { t("文字", "characters") } else { t("位置", "positions") };
                    if sub(ui, "⌨", &format!("{}: {}", t("キー入力", "Keyboard input"), now)).clicked() {
                        *nav = Some(Some(Panel::KeyInput));
                    }
                }
            }
            Panel::Serial(i) => {
                let Some(p) = self.m.as_ref().and_then(|m| m.serial_ports().get(*i)) else { return };
                title(ui, ja_or(&p.label_ja, &p.label));
                if glue::serial_support() != 1 {
                    ui.label(t(
                        "このブラウザ (またはこのページ) ではシリアルポートを使えません。https か localhost で開いたページを、Chrome や Edge などで使ってください",
                        "No serial ports in this browser, or on this page: it takes a page opened by https or from localhost, in Chrome or Edge for one",
                    ));
                } else {
                    let now = self.links.get(*i).and_then(|l| l.as_ref()).map(|l| l.key.clone());
                    ui.label(self.serial_text(*i));
                    if now.is_some() {
                        ui.small(format!("{}: {}", t("ソフトが設定した速度と形式", "Set by the software"), p.format));
                    }
                    ui.separator();
                    if pick(ui, now.is_none(), t("つながない", "Not connected")).clicked() {
                        acts.push(Action::Serial(*i, None));
                    }
                    let mut ports = glue::serial_ports();
                    // the one chosen stays listed while its adapter is out
                    ports.extend(now.iter().filter(|k| !ports.contains(k)).cloned().collect::<Vec<_>>());
                    for k in ports {
                        if pick(ui, now.as_ref() == Some(&k), &serial::shown(&k, JA.load(Ordering::Relaxed))).clicked() {
                            acts.push(Action::Serial(*i, Some(k)));
                        }
                    }
                    if item(ui, "🔌", t("ポートを選ぶ…", "Pick a port…")).clicked() {
                        acts.push(Action::SerialPick(*i));
                    }
                    ui.small(t("ブラウザがポートの一覧を出します。一度選んだポートは、次からここに並びます", "The browser lists the ports there are. One picked before is offered here"));
                    if now.is_some() {
                        ui.separator();
                        let on = self.serial_lines;
                        if pick_icon(ui, "↔", on, t("相手の制御線 (CTS / DSR / CD) に従う", "Obey the other side's CTS / DSR / CD")).on_hover_text(t("外すと、いつも送受信できるものとして扱います (3 線だけのケーブル向き)", "Off: they count as on all the time, for cables without them")).clicked() {
                            acts.push(Action::SerialLines(!on));
                        }
                    }
                }
            }
            Panel::Battery => {
                title(ui, t("電池で保持する記憶", "Battery-backed memory"));
                let Some(m) = &self.m else { return };
                for i in m.battery_items() {
                    ui.label(format!("• {}", ja_or(&i.label_ja, &i.label)));
                }
                ui.small(t(
                    "電源を切っても残る内容で、自動的に保存されます。初期化すると、電池を外したときと同じ状態から起動し直します (元には戻せません)",
                    "Kept while the machine is off, and saved by itself. Clearing it starts the machine over as after its battery was taken out (this cannot be undone)",
                ));
                ui.separator();
                if item(ui, "🗑", t("初期化してリセット", "Clear and reset")).clicked() {
                    acts.push(Action::ClearBattery);
                    *nav = Some(None);
                }
            }
            Panel::Group(g) => {
                let Some(m) = &self.m else { return };
                let Some(page) = m.switch_groups().iter().find(|x| x.name == *g) else { return };
                title(ui, ja_or(&page.label_ja, &page.label));
                if let Some(row) = emu_ui::switch_rows(ui, m, Some(g), JA.load(Ordering::Relaxed)) {
                    switch_row(row, Some(g), nav, acts);
                }
            }
            Panel::Choice(name, _) => {
                let Some(m) = &self.m else { return };
                let Some(sw) = m.switches().iter().find(|x| x.name == *name) else { return };
                let (label, reset) = (ja_or(&sw.label_ja, &sw.label).to_string(), sw.reset);
                let choices: Vec<(String, u32)> = sw
                    .choices
                    .iter()
                    .enumerate()
                    .map(|(k, (cl, cv))| (ja_or(sw.choices_ja.get(k).map(|s| s.as_str()).unwrap_or(""), cl).to_string(), *cv))
                    .collect();
                title(ui, &label);
                let cur = m.switch_value(name).unwrap_or(0);
                for (cl, cv) in choices {
                    if pick(ui, cur == cv, &cl).clicked() {
                        acts.push(Action::SetSwitch(name.clone(), cv));
                        *nav = Some(p.parent());
                    }
                }
                if reset {
                    ui.small(t("変更するとリセットされます", "Changing resets the machine"));
                }
            }
            Panel::Speed => {
                title(ui, t("速度", "Speed"));
                for (sp, l) in [(Speed::X1, t("等速", "Normal")), (Speed::X2, "×2"), (Speed::X4, "×4"), (Speed::Max, t("最大", "Maximum"))] {
                    if pick(ui, self.speed == sp, l).clicked() {
                        acts.push(Action::Speed(sp));
                        *nav = Some(Some(Panel::Settings));
                    }
                }
            }
            Panel::Gamepad => {
                title(ui, t("ゲームパッド", "Gamepad"));
                let Some(m) = &self.m else { return };
                if self.pads.is_empty() {
                    ui.label(t("(ボタンを押すと認識されます)", "(press a button to connect)"));
                }
                for (i, pd) in self.pads.iter().enumerate() {
                    let to = if self.pad_mode == PadMode::Joystick && (i as u32) < m.joysticks() {
                        format!("{} {}", t("→ ジョイスティック", "→ joystick"), i + 1)
                    } else {
                        String::new()
                    };
                    ui.label(format!("{} {}  [{}]", pd.name, to, pad_state_text(pd.state)));
                }
                ui.separator();
                if m.joysticks() > 0 && pick(ui, self.pad_mode == PadMode::Joystick, t("ジョイスティックとして", "As joystick")).clicked() {
                    acts.push(Action::Gamepad(PadMode::Joystick));
                }
                for (i, g) in m.gamepad_keys().iter().enumerate() {
                    let label = format!("{}: {}", t("キーボード", "Keyboard"), ja_or(&g.label_ja, &g.label));
                    if pick(ui, self.pad_mode == PadMode::Keys(i), &label).clicked() {
                        acts.push(Action::Gamepad(PadMode::Keys(i)));
                    }
                }
                if pick(ui, self.pad_mode == PadMode::Off, t("使わない", "Off")).clicked() {
                    acts.push(Action::Gamepad(PadMode::Off));
                }
            }
            Panel::KeyInput => {
                title(ui, t("キー入力", "Keyboard input"));
                if pick(ui, self.char_input, t("文字 (ホストのキー配列どおり)", "Characters (host layout)")).clicked() {
                    acts.push(Action::CharInput(true));
                    *nav = Some(Some(Panel::Settings));
                }
                if pick(ui, !self.char_input, t("位置 (日本語キーボードの配置)", "Key positions (Japanese layout)")).clicked() {
                    acts.push(Action::CharInput(false));
                    *nav = Some(Some(Panel::Settings));
                }
                ui.small(t("文字: US 配列でも刻印どおりの記号が入る / 位置: ゲーム向き", "Characters: symbols as printed on your keys / positions: best for games"));
            }
            Panel::Display => {
                title(ui, t("表示", "View"));
                for (sc, l) in [(Scale::Smooth, t("なめらか", "Smooth")), (Scale::Sharp, t("くっきり", "Sharp")), (Scale::Integer, t("整数倍", "Integer"))] {
                    if pick(ui, self.scale == sc, l).clicked() {
                        acts.push(Action::Scale(sc));
                    }
                }
                ui.separator();
                // the two modes this one can change to (window / full screen / without bars)
                let (on, bare) = (self.is_fullscreen(), self.bare);
                let mut modes = vec![];
                if on {
                    modes.push((t("ウィンドウモード", "Windowed"), Action::Windowed));
                }
                if !on || bare {
                    modes.push((if bare { t("全画面 (バーを表示する)", "Fullscreen with bars") } else { t("全画面", "Fullscreen") }, Action::Fullscreen));
                }
                if !bare {
                    modes.push((t("全画面 (バーを隠す)", "Fullscreen without bars"), Action::FullscreenBare));
                }
                for (label, act) in modes {
                    let icon = if matches!(act, Action::Windowed) { "🗖" } else { "⛶" };
                    if item(ui, icon, label).clicked() {
                        acts.push(act);
                        *nav = Some(None);
                    }
                }
                ui.small(t(
                    "バーを隠した全画面では、画面のタップ (クリック) か、マウスを上端・下端に止めるとバーが出ます。キーボードではメニューキーか Ctrl+F10",
                    "Without bars, a tap (click) on the screen or the mouse resting at the top or bottom edge calls them up; from the keyboard, the menu key or Ctrl+F10",
                ));
                ui.separator();
                ui.label(t("画面キーボードの位置", "On-screen keyboard"));
                let places = [(emu_ui::KbdPlace::Auto, t("自動", "Auto")), (emu_ui::KbdPlace::Below, t("下", "Below")), (emu_ui::KbdPlace::Split, t("左右", "Sides"))];
                let row: Vec<(&str, bool)> = places.iter().map(|(p, l)| (*l, self.kbd_place == *p)).collect();
                if let Some(i) = emu_ui::button_row(ui, &row, 16.0) {
                    acts.push(Action::KbdPlace(places[i].0));
                }
                ui.small(t(
                    "横長の画面では、キーボードを左右に分けて画面の両脇に置きます (自動: 画面が下置きより小さくならないとき)",
                    "In a window wider than tall, the keyboard splits in two on each side of the screen (Auto: when the screen is no smaller than with it below)",
                ));
                ui.separator();
                ui.label(t("操作画面の大きさ", "Interface size"));
                let row: Vec<(&str, bool)> = emu_ui::ZOOMS.iter().map(|(z, ja, en)| (t(ja, en), (self.ui_scale - z).abs() < 0.01)).collect();
                if let Some(i) = emu_ui::button_row(ui, &row, 16.0) {
                    acts.push(Action::UiScale(emu_ui::ZOOMS[i].0));
                }
            }
            Panel::Help => {
                title(ui, &format!("emu {} (Web)", env!("CARGO_PKG_VERSION")));
                if item(ui, "ℹ", t("キー割り当てとこのソフトについて", "Keys and about")).clicked() {
                    self.about = true;
                    *nav = Some(None);
                }
            }
        }
        if back && nav.is_none() {
            *nav = Some(parent);
        }
    }
}

impl eframe::App for WebApp {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        if self.machine_has_tab() {
            emu_ui::keep_tab_from_widgets(ctx, &mut raw.events);
        }
        if self.focus_panel && self.panel.is_some() && self.panel == self.panel_drawn {
            self.focus_panel = false;
            // a Tab with nothing in focus gives it to the panel's first button (the
            // toolbar's buttons take no focus)
            ctx.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
            self.tab_again = true;
        }
        if std::mem::take(&mut self.tab_again) {
            raw.events.push(egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() });
        }
    }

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
        self.egui_keys = ctx.wants_keyboard_input();
        glue::set_capture(!self.egui_keys);
        // the Android app knows when a keyboard is plugged in or taken away
        if self.touch && self.kbd_poll.elapsed() >= Duration::from_secs(1) {
            self.kbd_poll = Instant::now();
            match glue::hardware_keyboard() {
                1 => self.hardware_keyboard_is(true),
                0 => self.hardware_keyboard_is(false),
                _ => {}
            }
        }
        self.keys();
        self.poll_pads();
        self.mouse();
        self.step();
        self.autosave();
        if self.battery_check.elapsed() >= Duration::from_secs(1) {
            self.store_battery();
        }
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

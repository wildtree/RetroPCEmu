//! Desktop GUI: winit window + OpenGL (glutin/glow) + egui menus.
//!
//! Everything shown is generated from what the loaded machine reports: its media slots
//! (disk drives, tape decks), its switches (BASIC mode, clock, DIP switches) and its
//! hotkeys. The frontend has no knowledge of any particular machine.

use crate::audio::{self, AudioBuf};
use crate::filebrowser::{BrowserLabels, BrowserResult, FileBrowser};
use crate::serial::{Link, State as LinkState, Target};
use crate::settings::Settings;
use emu_modules::emu_core::serial::SerialIn;
use emu_modules::emu_core::{key_code, KeyCode, Machine, MediaCmd, MediaKind, MediaStatus, StepAction, TapeState};
use glutin::config::{ConfigTemplateBuilder, GlConfig};
use glutin::context::{ContextApi, ContextAttributesBuilder, NotCurrentGlContext, PossiblyCurrentContext};
use glutin::display::{GetGlDisplay, GlDisplay};
use glutin::surface::{GlSurface, Surface, SwapInterval, WindowSurface};
use glutin_winit::{DisplayBuilder, GlWindow};
use std::collections::{HashMap, VecDeque};
use std::io::ErrorKind;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::PhysicalKey;
use winit::window::CursorGrabMode;
use winit::raw_window_handle::HasWindowHandle;
use winit::window::{Fullscreen, Window, WindowId};

// ------------------------------------------------------------------ language

static JA: AtomicBool = AtomicBool::new(false);

/// Japanese text when a Japanese font is available, English otherwise.
fn t(ja: &'static str, en: &'static str) -> &'static str {
    if JA.load(Ordering::Relaxed) { ja } else { en }
}

fn install_fonts(ctx: &egui::Context) {
    let mut candidates: Vec<PathBuf> = vec![];
    #[cfg(windows)]
    for f in ["YuGothM.ttc", "meiryo.ttc", "msgothic.ttc"] {
        candidates.push(PathBuf::from(r"C:\Windows\Fonts").join(f));
    }
    #[cfg(target_os = "macos")]
    candidates.push(PathBuf::from("/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc"));
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        for f in [
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/fonts-japanese-gothic.ttf",
            "/usr/share/fonts/opentype/ipafont-gothic/ipag.ttf",
            "/usr/share/fonts/truetype/takao-gothic/TakaoGothic.ttf",
            "/usr/share/fonts/truetype/vlgothic/VL-Gothic-Regular.ttf",
        ] {
            candidates.push(PathBuf::from(f));
        }
    }
    for p in candidates {
        if let Ok(bytes) = std::fs::read(&p) {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert("cjk".into(), Arc::new(egui::FontData::from_owned(bytes)));
            // primary for proportional text so Latin and kana share one baseline;
            // fallback for monospace
            fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "cjk".into());
            fonts.families.entry(egui::FontFamily::Monospace).or_default().push("cjk".into());
            ctx.set_fonts(fonts);
            JA.store(true, Ordering::Relaxed);
            return;
        }
    }
}

// ------------------------------------------------------------------ types

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Scale {
    Smooth,
    Sharp,
    Integer,
}

impl Scale {
    pub fn parse(s: &str) -> Option<Scale> {
        match s {
            "smooth" | "bilinear" => Some(Scale::Smooth),
            "sharp" | "nearest" => Some(Scale::Sharp),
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
enum Speed {
    X1,
    X2,
    X4,
    Max,
}

enum Purpose {
    OpenMachine,
    Insert(String),
    SaveAs(String),
    SaveState,
    LoadState,
}

enum Action {
    Reset,
    /// reset with this one of the machine's boot keys held
    ResetHolding(usize),
    Quit,
    OpenMachineDialog,
    LoadMachine(PathBuf),
    InsertDialog(String),
    Insert(String, PathBuf),
    Eject(String),
    Save(String),
    SaveAsDialog(String),
    SaveAs(String, PathBuf),
    /// do what waits in `unsaved`, dropping the changes
    Discard,
    Media(String, MediaCmd),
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
    WindowSize(u32),
    Speed(Speed),
    Pause(bool),
    CharInput(bool),
    Gamepad(PadMode),
    RescanPads,
    TapeTurbo(bool),
    /// where this serial port of the machine leads now (None: unplugged)
    Serial(usize, Option<Target>),
    /// a serial port's CTS, DSR and CD reach the machine, or not
    SerialLines(bool),
    /// a TCP connection stops at the machine's XOFF, or not
    SerialXon(bool),
    UiScale(f32),
    SoftKeyboard(bool),
    /// a new tape (MediaCmd::Record), blank disk (NewBlank) or hard disk
    /// (NewHardDisk) in place of what is in the slot, named in the machine's
    /// TAPE / DISK / HDD folder
    NewMedia(String, MediaCmd),
    /// attach the slot's hard disk at every start, or no longer
    Attach(String, bool),
    /// show or hide the debug window (which switches the debugger on and off)
    Debugger(bool),
    SaveStateDialog,
    SaveState(PathBuf),
    LoadStateDialog,
    LoadState(PathBuf),
}

/// Key presses for EMU_TYPE: each character pressed for 60ms, 120ms apart, from 3s;
/// ` pauses for a second. The last key of each character carries the character, as
/// the host keyboard's text does.
fn auto_key_script(text: &str) -> Vec<(f64, &'static str, bool, Option<char>)> {
    let mut t = 3.0;
    let mut out = vec![];
    for c in text.chars() {
        if c == '`' {
            t += 1.0;
            continue;
        }
        if let Some(keys) = crate::char_keys(c) {
            let text = if c == '\n' { None } else { Some(c) };
            for (i, k) in keys.iter().enumerate() {
                out.push((t, *k, true, if i + 1 == keys.len() { text } else { None }));
            }
            for k in keys.iter().rev() {
                out.push((t + 0.06, *k, false, None));
            }
            t += 0.12;
        }
    }
    out
}

/// Match a poll of the host pads against the known ones. Returns the updated pads
/// and the state changes to send as (joystick port, old state, new state).
///
/// In joystick mode a pad gets the next free joystick port once it is used: a
/// button, or a direction that differs from its resting state (the state it was
/// first seen in). So the pad the player actually uses becomes joystick 1 whatever
/// its host number, and host devices that only look like pads (sensors, stuck
/// axes) never take a port.
fn route_pads(mut known: Vec<PadSlot>, now: Vec<crate::pads::PadInfo>, mode: PadMode, ports: u32) -> (Vec<PadSlot>, Vec<(Option<u32>, u32, u32)>) {
    use emu_modules::emu_core::host::PAD_B0;
    let dirs = PAD_B0 - 1;
    let mut sends = vec![];
    // pads that went away: release what they held
    known.retain(|p| {
        let here = now.iter().any(|n| n.id == p.id);
        if !here && p.sent != 0 {
            sends.push((p.port, p.sent, 0));
        }
        here
    });
    let mut slots: Vec<PadSlot> = vec![];
    for info in now {
        let mut slot = match known.iter().position(|p| p.id == info.id) {
            Some(i) => known.swap_remove(i),
            None => PadSlot { id: info.id.clone(), name: info.name.clone(), rest: info.state, port: None, sent: 0, cur: 0 },
        };
        let s = info.state;
        slot.cur = s;
        if mode == PadMode::Joystick && slot.port.is_none() {
            let used = s & !dirs != 0 || (s != slot.rest && s & dirs != 0);
            if used {
                let taken: Vec<u32> = slots.iter().chain(known.iter()).filter_map(|p| p.port).collect();
                slot.port = (0..ports).find(|n| !taken.contains(n));
            }
        }
        if (slot.port.is_some() || mode != PadMode::Joystick) && s != slot.sent {
            sends.push((slot.port, slot.sent, s));
            slot.sent = s;
        }
        slots.push(slot);
    }
    (slots, sends)
}

#[cfg(test)]
mod pad_tests {
    use super::*;
    use crate::pads::PadInfo;
    use emu_modules::emu_core::host::{PAD_B0, PAD_RIGHT, PAD_UP};

    fn pad(id: &str, state: u32) -> PadInfo {
        PadInfo { id: id.into(), name: id.into(), state }
    }

    #[test]
    fn the_pad_in_use_becomes_joystick_1() {
        // pad "a" is a sensor resting with a direction held; "b" is the real pad
        let (s, out) = route_pads(vec![], vec![pad("a", PAD_UP), pad("b", 0)], PadMode::Joystick, 2);
        assert!(out.is_empty());
        let (s, out) = route_pads(s, vec![pad("a", PAD_UP), pad("b", PAD_RIGHT)], PadMode::Joystick, 2);
        assert_eq!(out, vec![(Some(0), 0, PAD_RIGHT)]);
        // the sensor never takes a port; a button on it would
        let (s, out) = route_pads(s, vec![pad("a", PAD_UP), pad("b", 0)], PadMode::Joystick, 2);
        assert_eq!(out, vec![(Some(0), PAD_RIGHT, 0)]);
        let (_, out) = route_pads(s, vec![pad("a", PAD_UP | PAD_B0), pad("b", 0)], PadMode::Joystick, 2);
        assert_eq!(out, vec![(Some(1), 0, PAD_UP | PAD_B0)]);
    }

    #[test]
    fn unplugging_releases_and_frees_the_port() {
        let (s, _) = route_pads(vec![], vec![pad("a", 0)], PadMode::Joystick, 1);
        let (s, out) = route_pads(s, vec![pad("a", PAD_B0)], PadMode::Joystick, 1);
        assert_eq!(out, vec![(Some(0), 0, PAD_B0)]);
        let (s, out) = route_pads(s, vec![], PadMode::Joystick, 1);
        assert_eq!(out, vec![(Some(0), PAD_B0, 0)]);
        let (s, _) = route_pads(s, vec![pad("c", 0)], PadMode::Joystick, 1);
        let (_, out) = route_pads(s, vec![pad("c", PAD_UP)], PadMode::Joystick, 1);
        assert_eq!(out, vec![(Some(0), 0, PAD_UP)]);
    }

    #[test]
    fn key_mode_takes_every_pad() {
        let (s, _) = route_pads(vec![], vec![pad("a", 0), pad("b", 0)], PadMode::Keys(0), 1);
        let (_, out) = route_pads(s, vec![pad("a", 0), pad("b", PAD_UP)], PadMode::Keys(0), 1);
        assert_eq!(out, vec![(None, 0, PAD_UP)]);
    }
}

/// A connected host pad.
struct PadSlot {
    id: String,
    name: String,
    /// state when first seen (a stuck axis is not "being used")
    rest: u32,
    /// joystick port it drives in joystick mode
    port: Option<u32>,
    /// last state sent to the machine
    sent: u32,
    /// state in the latest poll (shown in the menu)
    cur: u32,
}

/// A pad state as text for the menu: directions and pressed buttons.
fn pad_state_text(s: u32) -> String {
    const NAMES: [&str; 12] = ["↑", "↓", "←", "→", "A", "B", "X", "Y", "L", "R", "Select", "Start"];
    let v: Vec<&str> = NAMES.iter().enumerate().filter(|(i, _)| s & (1 << i) != 0).map(|(_, n)| *n).collect();
    if v.is_empty() { "-".into() } else { v.join(" ") }
}

/// What host gamepads drive.
#[derive(Clone, Copy, PartialEq, Debug)]
enum PadMode {
    Off,
    Joystick,
    /// the n-th `[[gamepad]]` key assignment of the definition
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
    Settings,
    /// the switches of one group
    Group(String),
    /// a switch's choices, and the group whose page it was on
    Choice(String, Option<String>),
    Speed,
    Gamepad,
    KeyInput,
    /// where a serial port leads
    Serial(usize),
    /// what the machine's battery keeps, and clearing it
    Battery,
    Display,
    Help,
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

use emu_ui::{item, pick, pick_icon, sub, tool_button, TOOL_H};

struct Gl {
    window: Rc<Window>,
    surface: Surface<WindowSurface>,
    context: PossiblyCurrentContext,
    gl: Arc<glow::Context>,
    egui: egui_glow::EguiGlow,
}

pub struct Gui {
    m: Machine,
    machine_path: PathBuf,
    gl: Option<Gl>,
    settings: Settings,
    audio: AudioBuf,
    audio_rate: f64,
    _out: Option<audio::Output>,
    last: Instant,
    next_frame: Instant,
    speed: Speed,
    paused: bool,
    scale: Scale,
    tex: Option<egui::TextureHandle>,
    tex_seq: u64,
    tex_filter: Option<Scale>,
    media_paths: HashMap<String, PathBuf>,
    backed_up: Vec<PathBuf>,
    leds: HashMap<String, (u64, Instant)>,
    browser: FileBrowser,
    purpose: Option<Purpose>,
    dip: Option<(String, u32)>,
    /// the toolbar panel that is open, and where it opens (x)
    panel: Option<Panel>,
    panel_x: f32,
    about: bool,
    /// full screen without bars; `overlay`: the bars are called up over the screen;
    /// `bare_seen`: the window has been seen in full screen since (leaving it ends the mode)
    bare: bool,
    overlay: bool,
    bare_seen: bool,
    /// the window is in full screen (as of the last redraw: while egui draws,
    /// the window is taken out of `gl`, so it cannot be asked then)
    fullscreen_now: bool,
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
    /// What was asked for (quit, another machine, another disk) while these slots'
    /// changes could not be written to their files: it waits for the user's word.
    unsaved: Option<(Action, Vec<String>)>,
    /// the battery-backed memory as it is in its file, and when it was last compared
    battery_saved: Vec<u8>,
    battery_check: Instant,
    message: Option<(String, Instant)>,
    actions: Vec<Action>,
    /// the debug window (registers, breakpoints, disassembly, memory, watches):
    /// while it is open the machine's debugger is on
    dbg: emu_ui::Debugger,
    /// the on-screen keyboard (shown when settings.soft_keyboard), and the one for
    /// machines whose definition has none
    soft_kbd: emu_ui::SoftKeyboard,
    /// keys of the host's keyboard the machine has down
    host_keys: Vec<KeyCode>,
    /// what each serial port of the machine leads to
    links: Vec<Option<Link>>,
    /// the addresses being typed on the serial port's page: to call, to listen on
    serial_edit: [String; 2],
    generic_kbd: emu_modules::emu_core::config::KeyboardLayout,
    shift: bool,
    alt: bool,
    /// character input mode (host layout characters → [chars] of the keymap)
    char_input: bool,
    pads: crate::pads::Pads,
    /// connected host pads, in the order the host lists them
    pad_slots: Vec<PadSlot>,
    /// what the on-screen pad (the soft keyboard's gamepad page) last sent
    soft_pad: u32,
    pad_mode: PadMode,
    ctrl: bool,
    snapshot: bool,
    /// EMU_AUTOSNAP=<seconds>: save one window snapshot after that long (diagnostics)
    autosnap: Option<Instant>,
    /// EMU_AUTOQUIT=<seconds>: quit as the menu's Quit does (for testing shutdown)
    autoquit: Option<Instant>,
    /// EMU_TYPE=<text>: key presses to replay from 3s on (` = one second pause), as
    /// (seconds after start, key, down); for testing the GUI path
    auto_keys: Vec<(f64, &'static str, bool, Option<char>)>,
    /// EMU_FAKEPAD=<hex>@<from>:<to>,...: a scripted extra gamepad (PAD_* bits)
    fake_pad: Vec<(u32, f64, f64)>,
    /// EMU_DEBUG_DEVICE=<name>: print that device's state once a second
    debug_device: Option<(String, Instant)>,
    frames: u32,
    fps_t: Instant,
    start: Instant,
    /// last check of the audio output stream
    audio_check: Instant,
    fps: f32,
    /// the host mouse drives the machine's mouse (a double click on the screen of a
    /// machine that has one; the menu key, Ctrl+F10 or losing the focus lets it go): the
    /// motion not sent yet, and the buttons. `grab_req`: capture (true) or let go,
    /// done where the window is at hand
    mouse_grab: bool,
    grab_req: Option<bool>,
    mouse_clicks: emu_ui::MouseClicks,
    mouse_d: (f64, f64),
    mouse_buttons: u32,
    quit: bool,
}

/// Open a folder in the system's file manager.
fn open_folder(d: &Path) {
    let _ = std::fs::create_dir_all(d);
    #[cfg(windows)]
    let cmd = "explorer";
    #[cfg(target_os = "macos")]
    let cmd = "open";
    #[cfg(all(unix, not(target_os = "macos")))]
    let cmd = "xdg-open";
    let _ = std::process::Command::new(cmd).arg(d).spawn();
}

/// Error text for a machine that failed to build; missing ROMs get a hint.
fn load_error_text(machine: &Path, e: &str) -> String {
    let name = crate::paths::machine_name(machine).unwrap_or_else(|| machine.display().to_string());
    if e.contains("ROM '") {
        let dir = crate::paths::data_layout().map(|d| d.rom_dir(&name).display().to_string()).unwrap_or_default();
        format!(
            "{}: {}
{}
{}",
            name,
            t("ROM ファイルがありません。", "ROM image missing."),
            e,
            if JA.load(Ordering::Relaxed) { format!("ROM ファイルを {} に置いてください。", dir) } else { format!("Put the ROM images in {}.", dir) }
        )
    } else {
        format!("{}: {}", name, e)
    }
}

/// The machine given at startup could not be built: tell the user in a dialog
/// (the console may not be visible) and open the ROM folder when ROMs are missing.
pub fn startup_error(machine: &Path, e: &str) {
    // no egui font yet: decide the language from the system locale
    let ja = std::env::var("LANG").map(|l| l.starts_with("ja")).unwrap_or(cfg!(windows) && is_japanese_windows());
    JA.store(ja, Ordering::Relaxed);
    let text = load_error_text(machine, e);
    #[cfg(any(windows, target_os = "macos"))]
    {
        rfd::MessageDialog::new().set_title("emu").set_description(&text).set_level(rfd::MessageLevel::Error).show();
    }
    if e.contains("ROM '") {
        if let (Some(d), Some(name)) = (crate::paths::data_layout(), crate::paths::machine_name(machine)) {
            open_folder(&d.rom_dir(&name));
        }
    }
    let _ = text;
}

#[cfg(windows)]
fn is_japanese_windows() -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    // primary language id 0x11 = Japanese
    unsafe { GetUserDefaultUILanguage() & 0x3FF == 0x11 }
}
#[cfg(not(windows))]
fn is_japanese_windows() -> bool {
    false
}

/// The host keyboard is a Japanese (JIS) one: then key positions already match the
/// emulated Japanese keyboards and position input is the natural default.
fn host_layout_is_japanese() -> bool {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetKeyboardLayout(thread: u32) -> isize;
        }
        // low word = input language; primary language 0x11 = Japanese
        unsafe { GetKeyboardLayout(0) as usize & 0x3FF == 0x11 }
    }
    #[cfg(not(windows))]
    {
        // X11/Wayland do not tell us cheaply; use the locale as a hint
        std::env::var("LANG").is_ok_and(|l| l.starts_with("ja"))
    }
}

fn kind_key(k: MediaKind) -> &'static str {
    match k {
        MediaKind::Floppy => "floppy",
        MediaKind::Tape => "tape",
        MediaKind::QuickDisk => "quickdisk",
        MediaKind::HardDisk => "harddisk",
        MediaKind::Other => "other",
    }
}

/// Path without the Windows verbatim prefix (\\?\) that canonicalize() adds.
fn clean_path(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy().to_string();
    match s.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => p,
    }
}

/// The path from the root: it holds wherever the emulator is started from.
fn full_path(p: &Path) -> PathBuf {
    clean_path(std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()))
}

fn ja_or<'a>(ja: &'a str, en: &'a str) -> &'a str {
    if JA.load(Ordering::Relaxed) && !ja.is_empty() { ja } else { en }
}

/// Display name of a media slot: localized by kind and position.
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

impl Gui {
    pub fn new(m: Machine, machine_path: PathBuf, initial_media: Vec<(String, PathBuf)>, scale: Option<Scale>) -> Gui {
        let settings = Settings::load();
        let char_input = match settings.key_input.as_deref() {
            Some("char") => true,
            Some("position") => false,
            _ => !host_layout_is_japanese(),
        };
        let audio: AudioBuf = Arc::new(Mutex::new(VecDeque::new()));
        let out = audio::start(audio.clone());
        let rate = out.as_ref().map(|o| o.rate).unwrap_or(48000.0);
        let scale = scale.or_else(|| settings.scale.as_deref().and_then(Scale::parse)).unwrap_or(Scale::Smooth);
        let machine_path = clean_path(machine_path);
        let serial_edit = [settings.serial_connect.clone().unwrap_or_default(), settings.serial_listen.clone().unwrap_or_else(|| "127.0.0.1:2323".into())];
        let mut g = Gui {
            links: vec![],
            serial_edit,
            m,
            machine_path,
            gl: None,
            settings,
            audio,
            audio_rate: rate,
            _out: out,
            last: Instant::now(),
            next_frame: Instant::now(),
            speed: Speed::X1,
            paused: false,
            scale,
            tex: None,
            tex_seq: u64::MAX,
            tex_filter: None,
            media_paths: HashMap::new(),
            backed_up: vec![],
            leds: HashMap::new(),
            browser: FileBrowser::default(),
            purpose: None,
            dip: None,
            // EMU_PANEL=<name>: open a toolbar panel at start (screenshots, testing)
            panel: std::env::var("EMU_PANEL").ok().and_then(|v| match v.as_str() {
                "system" => Some(Panel::System),
                "machines" => Some(Panel::Machines),
                "boot_keys" => Some(Panel::BootKeys),
                "media" => Some(Panel::Media),
                "settings" => Some(Panel::Settings),
                "speed" => Some(Panel::Speed),
                "gamepad" => Some(Panel::Gamepad),
                "keys" => Some(Panel::KeyInput),
                "serial" => Some(Panel::Serial(0)),
                "battery" => Some(Panel::Battery),
                "display" => Some(Panel::Display),
                "help" => Some(Panel::Help),
                v => v.strip_prefix("slot:").map(|s| Panel::Slot(s.into())).or_else(|| v.strip_prefix("group:").map(|s| Panel::Group(s.into()))).or_else(|| v.strip_prefix("switch:").map(|s| Panel::Choice(s.into(), None))),
            }),
            panel_x: 0.0,
            about: false,
            bare: false,
            overlay: false,
            bare_seen: false,
            fullscreen_now: false,
            hover: Default::default(),
            focus_panel: false,
            panel_x_pending: false,
            kbd_menu: false,
            tab_again: false,
            tool_sel: 0,
            panel_drawn: None,
            unsaved: None,
            battery_saved: vec![],
            battery_check: Instant::now(),
            message: None,
            actions: vec![],
            // EMU_DEBUGGER=1: open the debug window at start (for a look at it
            // without clicking, and for anyone who always wants it)
            dbg: emu_ui::Debugger::new(std::env::var_os("EMU_DEBUGGER").is_some_and(|v| v != "0")),
            soft_kbd: Default::default(),
            host_keys: vec![],
            generic_kbd: emu_modules::generic_keyboard(),
            shift: false,
            alt: false,
            char_input,
            pads: crate::pads::Pads::new(),
            pad_slots: vec![],
            soft_pad: 0,
            pad_mode: PadMode::Off,
            ctrl: false,
            snapshot: false,
            auto_keys: std::env::var("EMU_TYPE").map(|s| auto_key_script(&s.replace("\\n", "\n"))).unwrap_or_default(),
            debug_device: std::env::var("EMU_DEBUG_DEVICE").ok().map(|d| (d, Instant::now())),
            fake_pad: std::env::var("EMU_FAKEPAD")
                .map(|s| {
                    s.split(',')
                        .filter_map(|e| {
                            let (v, w) = e.split_once('@')?;
                            let (a, b) = w.split_once(':')?;
                            Some((u32::from_str_radix(v.trim_start_matches("0x"), 16).ok()?, a.parse().ok()?, b.parse().ok()?))
                        })
                        .collect()
                })
                .unwrap_or_default(),
            autoquit: std::env::var("EMU_AUTOQUIT").ok().and_then(|v| v.parse::<f64>().ok()).map(|s| Instant::now() + Duration::from_secs_f64(s)),
            autosnap: std::env::var("EMU_AUTOSNAP").ok().and_then(|v| v.parse::<f64>().ok()).map(|s| Instant::now() + Duration::from_secs_f64(s)),
            frames: 0,
            fps_t: Instant::now(),
            start: Instant::now(),
            audio_check: Instant::now(),
            fps: 0.0,
            mouse_grab: false,
            grab_req: None,
            mouse_clicks: Default::default(),
            mouse_d: (0.0, 0.0),
            mouse_buttons: 0,
            quit: false,
        };
        g.m.set_audio_rate(rate);
        g.load_battery();
        g.apply_saved_switches();
        g.pad_mode = g.saved_pad_mode();
        for (slot, p) in &initial_media {
            g.insert(slot, p);
        }
        g.attach_kept(&initial_media);
        g.plug_serial();
        g
    }

    /// Write-protect what is in the slot, every image of it (`--protect`).
    pub fn write_protect(&mut self, slot: &str) {
        if let Err(e) = self.m.protect_all_images(slot) {
            self.notify(format!("{}: {}", slot, e));
        }
    }

    /// Capture the host mouse for the machine, or let it go.
    fn set_mouse_grab(&mut self, on: bool, window: &winit::window::Window) {
        if on == self.mouse_grab {
            return;
        }
        if on {
            // Windows can confine the cursor but not lock it; the raw motion is the same
            if window.set_cursor_grab(CursorGrabMode::Locked).or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined)).is_err() {
                self.notify(t("マウスを取り込めませんでした", "Could not capture the mouse"));
                return;
            }
            window.set_cursor_visible(false);
            self.notify(t("マウスをこの機種で使います (メニューキーか Ctrl+F10 で解放)", "The mouse now drives the machine (the menu key or Ctrl+F10 lets it go)"));
        } else {
            let _ = window.set_cursor_grab(CursorGrabMode::None);
            window.set_cursor_visible(true);
            if self.mouse_buttons != 0 {
                self.mouse_buttons = 0;
                self.m.mouse(0, 0, 0);
            }
        }
        self.mouse_grab = on;
        self.mouse_d = (0.0, 0.0);
    }

    /// The host mouse's motion so far (whole pixels) and its buttons to the machine.
    fn send_mouse(&mut self) {
        let (dx, dy) = (self.mouse_d.0.trunc(), self.mouse_d.1.trunc());
        self.mouse_d.0 -= dx;
        self.mouse_d.1 -= dy;
        self.m.mouse(dx as i32, dy as i32, self.mouse_buttons);
    }

    fn notify(&mut self, s: impl Into<String>) {
        let s = s.into();
        eprintln!("{}", s);
        self.message = Some((s, Instant::now()));
    }

    // ------------------------------------------------------------ machine / media actions

    /// Gamepad mode for the current machine: saved choice, else joystick when the
    /// machine has one, else its first key assignment.
    fn saved_pad_mode(&mut self) -> PadMode {
        let saved = self.settings.machine(&self.machine_path).gamepad.clone();
        let nkeys = self.m.gamepad_keys().len();
        let joy = self.m.joysticks() > 0;
        let parsed = match saved.as_deref() {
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

    /// Release whatever the pads are holding and forget the joystick ports they had
    /// (before a mode or machine change).
    fn release_pads(&mut self) {
        let slots = std::mem::take(&mut self.pad_slots);
        for p in &slots {
            if p.sent != 0 {
                self.send_pad(p.port, p.sent, 0);
            }
        }
        // the pads stay known (with their resting state); only the ports are cleared
        self.pad_slots = slots.into_iter().map(|p| PadSlot { port: None, sent: 0, ..p }).collect();
        // the on-screen pad too; a finger still on it is sent again next frame
        let s = std::mem::take(&mut self.soft_pad);
        if s != 0 {
            self.deliver_pad(Some(0), s, 0);
        }
    }

    /// What the host pads hold of what the on-screen pad shares: joystick 1, or
    /// (a key assignment) the keys every pad is mapped to.
    fn host_pad_state(&self) -> u32 {
        match self.pad_mode {
            PadMode::Joystick => self.pad_slots.iter().filter(|p| p.port == Some(0)).fold(0, |s, p| s | p.sent),
            PadMode::Keys(_) => self.pad_slots.iter().fold(0, |s, p| s | p.sent),
            PadMode::Off => 0,
        }
    }

    /// A host pad changed. Joystick 1, or a key assignment, is shared with the
    /// on-screen pad: what that holds stays held.
    fn send_pad(&mut self, port: Option<u32>, old: u32, new: u32) {
        let shared = match self.pad_mode {
            PadMode::Joystick => port == Some(0),
            PadMode::Keys(_) => true,
            PadMode::Off => false,
        };
        let s = if shared { self.soft_pad } else { 0 };
        self.deliver_pad(port, old | s, new | s);
    }

    /// The on-screen pad changed: it is joystick 1 (or the keys a pad is mapped
    /// to), together with a host pad there.
    fn send_soft_pad(&mut self) {
        let new = self.soft_kbd.pad();
        let old = std::mem::replace(&mut self.soft_pad, new);
        if new != old {
            let h = self.host_pad_state();
            self.deliver_pad(Some(0), h | old, h | new);
        }
    }

    fn deliver_pad(&mut self, port: Option<u32>, old: u32, new: u32) {
        use emu_modules::emu_core::host::PAD_BUTTONS;
        match self.pad_mode {
            PadMode::Off => {}
            PadMode::Joystick => {
                if let Some(port) = port {
                    self.m.pad(port, new);
                }
            }
            PadMode::Keys(n) => {
                let Some(g) = self.m.gamepad_keys().get(n).cloned() else { return };
                let mut keys: Vec<&str> = vec![&g.up, &g.down, &g.left, &g.right];
                keys.extend(g.buttons.iter().map(|s| s.as_str()).chain(std::iter::repeat("")).take(PAD_BUTTONS));
                for (bit, k) in keys.iter().enumerate() {
                    let m = 1u32 << bit;
                    if (old ^ new) & m == 0 || k.is_empty() {
                        continue;
                    }
                    if let Some(code) = key_code(k) {
                        self.m.key_event(code, new & m != 0);
                    }
                }
            }
        }
    }

    fn poll_pads(&mut self) {
        let mut now = self.pads.poll();
        if !self.fake_pad.is_empty() {
            let t = self.start.elapsed().as_secs_f64();
            let state = self.fake_pad.iter().filter(|(_, a, b)| t >= *a && t < *b).fold(0, |s, (v, _, _)| s | v);
            now.push(crate::pads::PadInfo { id: "fake".into(), name: "EMU_FAKEPAD".into(), state });
        }
        let slots = std::mem::take(&mut self.pad_slots);
        let (slots, sends) = route_pads(slots, now, self.pad_mode, self.m.joysticks());
        self.pad_slots = slots;
        for (port, old, new) in sends {
            // EMU_PAD_LOG=1: print what the pads send (to diagnose a pad that does nothing)
            if std::env::var_os("EMU_PAD_LOG").is_some() {
                eprintln!("pad -> {:?} {:?}: {:03X} [{}]", self.pad_mode, port.map(|n| n + 1), new, pad_state_text(new));
            }
            self.send_pad(port, old, new);
        }
    }

    fn apply_saved_switches(&mut self) {
        let entry = self.settings.machine(&self.machine_path);
        if entry.switches.is_empty() {
            return;
        }
        let saved = self.m.upgrade_switches(&entry.switches);
        entry.switches = saved.clone();
        for (k, v) in saved {
            let _ = self.m.set_switch(&k, v);
        }
        self.m.reset();
    }

    /// Is the slot's hard disk attached at every start? With the slot empty: is
    /// there one that should be (its file could not be read)?
    fn attached(&self, slot: &str) -> bool {
        let Some(kept) = self.attached_path(slot) else { return false };
        match self.media_paths.get(slot) {
            Some(p) => full_path(p) == kept,
            None => !self.m.media_status(slot).is_some_and(|s| s.loaded),
        }
    }

    fn attached_path(&self, slot: &str) -> Option<PathBuf> {
        let m = self.settings.machines.get(&self.machine_path.to_string_lossy().to_string())?;
        m.attached.get(slot).map(PathBuf::from)
    }

    /// Attach the slot's hard disk at every start from now on, or no longer (it
    /// stays in the slot either way).
    fn set_attached(&mut self, slot: &str, on: bool) {
        if on {
            let Some(p) = self.media_paths.get(slot).cloned() else {
                self.notify(t("先に「別名で保存」で保存してください", "Use Save As first"));
                return;
            };
            // a new disk is in no file until something is written to it
            if !p.exists() && !self.write_back(slot) {
                return;
            }
            let file = full_path(&p).to_string_lossy().to_string();
            self.settings.machine(&self.machine_path).attached.insert(slot.to_string(), file);
        } else {
            self.settings.machine(&self.machine_path).attached.remove(slot);
        }
        self.settings.save();
    }

    /// Put in the hard disks that stay attached, before the machine starts; not in the
    /// slots of `given`, the images of the command line. One that cannot be read stays
    /// in the settings: its drive may only be missing today.
    fn attach_kept(&mut self, given: &[(String, PathBuf)]) {
        let kept = self.settings.machine(&self.machine_path).attached.clone();
        for s in self.m.media_slots() {
            let Some(file) = kept.get(&s.name) else { continue };
            if !given.iter().any(|(g, _)| *g == s.name) {
                self.insert(&s.name, Path::new(file));
            }
        }
        self.note_missing_disks();
    }

    /// Say which of the hard disks to keep attached could not be opened.
    fn note_missing_disks(&mut self) {
        let slots = self.m.media_slots().into_iter().map(|s| s.name);
        let missing: Vec<String> = slots.filter(|s| self.attached(s) && !self.media_paths.contains_key(s)).filter_map(|s| Some(self.attached_path(&s)?.display().to_string())).collect();
        if !missing.is_empty() {
            self.notify(format!("{}: {}", t("接続したままにするハードディスクを開けません", "cannot open the hard disk to keep attached"), missing.join(", ")));
        }
    }

    /// Put an image into a slot; false (and a message) when it does not go in.
    fn insert(&mut self, slot: &str, path: &Path) -> bool {
        // write back whatever was in the slot before reading the file: it may be the same one
        if !self.saved_or_ask(vec![slot.to_string()], || Action::Insert(slot.to_string(), path.to_path_buf())) {
            return false;
        }
        match std::fs::read(path) {
            Ok(data) => {
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                match self.m.insert_media(slot, data, &name) {
                    Ok(()) => {
                        self.media_paths.insert(slot.to_string(), path.to_path_buf());
                        let kind = self.m.media_slots().into_iter().find(|s| s.name == slot).map(|s| kind_key(s.info.kind)).unwrap_or("other");
                        self.settings.machine(&self.machine_path).add_recent(kind, path);
                        // a read-only file goes in write-protected: what is written could not be kept
                        let locked = crate::read_only(path) && self.m.protect_all_images(slot).is_ok();
                        self.notify(format!("{} ← {}{}", slot, name, if locked { t(" (読み取り専用: 書き込み禁止)", " (read-only: write-protected)") } else { "" }));
                        return true;
                    }
                    Err(e) => self.notify(format!("{}: {}", name, e)),
                }
            }
            Err(e) => self.notify(format!("{}: {}", path.display(), e)),
        }
        false
    }

    /// The name shown for the slot's media: the file it is saved to, when the
    /// device has no name for it (a new tape or blank disk).
    fn shown_name(&self, slot: &str, st: &MediaStatus) -> String {
        match self.media_paths.get(slot).and_then(|p| p.file_name()) {
            Some(f) if st.name.is_empty() || st.name == "(blank)" || st.name == "(new tape)" => f.to_string_lossy().to_string(),
            _ => st.name.clone(),
        }
    }

    /// This machine's user data folder (ROM / DISK / TAPE / SLOT).
    fn data_dir(&self) -> Option<PathBuf> {
        Some(crate::paths::data_layout()?.machine_dir(&self.m.info.name))
    }

    /// Path the slot's contents can be written back to without changing format.
    fn write_back_path(&self, slot: &str) -> Option<PathBuf> {
        let p = self.media_paths.get(slot)?;
        let info = self.m.media_slots().into_iter().find(|s| s.name == slot)?.info;
        let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        match info.kind {
            // the drive saves in the image's own format (D88 or raw, HDI / NHD ...)
            MediaKind::Floppy | MediaKind::QuickDisk | MediaKind::HardDisk => Some(p.clone()),
            _ => (info.extensions.first() == Some(&ext)).then(|| p.clone()),
        }
    }

    /// Write modified media back to its file. Returns false if it could not be saved.
    fn write_back(&mut self, slot: &str) -> bool {
        let Some(st) = self.m.media_status(slot) else { return true };
        if !st.loaded || !st.modified {
            return true;
        }
        // a write-protected disk is not written to its file (what it held before
        // the tab went on was saved then); in a file of several disks the others
        // may have changed, and the protected one's bytes are the same anyway
        if st.write_protected && st.images.len() <= 1 {
            return true;
        }
        let Some(path) = self.write_back_path(slot) else {
            return false;
        };
        // keep the original file once per session before overwriting it
        if !self.backed_up.contains(&path) {
            let mut bak = path.clone().into_os_string();
            bak.push(".bak");
            if std::fs::copy(&path, &bak).is_ok() {
                self.backed_up.push(path.clone());
            }
        }
        let new_file = !path.exists();
        match self.m.save_media(slot).map(|d| std::fs::write(&path, d)) {
            Some(Ok(())) => {
                self.m.media_saved(slot);
                // a new tape or blank disk, written for the first time: offer it again
                if new_file {
                    if let Some(info) = self.slot_info(slot) {
                        self.settings.machine(&self.machine_path).add_recent(kind_key(info.kind), &path);
                    }
                }
                self.notify(format!("{} → {}", slot, path.display()));
                true
            }
            Some(Err(e)) => {
                self.notify(format!("{}: {}", path.display(), e));
                false
            }
            None => true,
        }
    }

    /// Write the slots' changes to their files before `next` takes them away. If some
    /// cannot be saved, false: the user is asked first, and `next` is done after that.
    fn saved_or_ask(&mut self, slots: Vec<String>, next: impl FnOnce() -> Action) -> bool {
        let failed: Vec<String> = slots.into_iter().filter(|s| !self.write_back(s)).collect();
        if failed.is_empty() {
            return true;
        }
        self.unsaved = Some((next(), failed));
        if self.mouse_grab {
            self.grab_req = Some(false); // the question needs the pointer
        }
        false
    }

    fn all_slots(&self) -> Vec<String> {
        self.m.media_slots().into_iter().map(|s| s.name).collect()
    }

    /// Key events from the on-screen keyboard: the machine's own keys, by position
    /// (whatever the key input setting), past the hotkeys.
    /// Sound off or on (remembered). The machine keeps making it, so turning it
    /// back on changes nothing else; what is queued is dropped at once.
    fn set_muted(&mut self, on: bool) {
        self.settings.muted = Some(on);
        self.settings.save();
        if on {
            self.audio.lock().unwrap_or_else(|p| p.into_inner()).clear();
        }
    }

    /// Reset the machine: of its keys only those really held stay down (on the host's
    /// keyboard, a pad or, by a finger, the on-screen keyboard), and one of its boot
    /// keys when it is given.
    fn reset_machine(&mut self, boot: Option<usize>) {
        match boot {
            Some(i) => self.m.reset_with_boot_key(i, &self.host_keys),
            None => self.m.reset_keys(&self.host_keys),
        }
        let pad = self.host_pad_state() | self.soft_pad;
        if pad != 0 {
            self.deliver_pad(Some(0), 0, pad);
        }
        self.soft_kbd.reset();
    }

    fn soft_keys(&mut self, events: Vec<(String, bool)>) {
        for (k, down) in events {
            if let Some(code) = key_code(&k) {
                self.m.key_event(code, down);
            }
        }
    }

    fn load_machine(&mut self, path: PathBuf) {
        let built = crate::load_machine(&path);
        match built {
            Ok(m) => {
                if !self.saved_or_ask(self.all_slots(), || Action::LoadMachine(path.clone())) {
                    return;
                }
                self.unsaved = None;
                self.store_battery();
                self.release_pads();
                let _ = self.soft_kbd.release_all();
                if self.mouse_grab {
                    self.grab_req = Some(false);
                }
                self.m = m;
                self.machine_path = if path.is_file() { clean_path(path.canonicalize().unwrap_or(path)) } else { path };
                self.media_paths.clear();
                self.leds.clear();
                self.m.set_audio_rate(self.audio_rate);
                self.load_battery();
                self.apply_saved_switches();
                self.pad_mode = self.saved_pad_mode();
                self.settings.last_machine = Some(self.machine_path.to_string_lossy().to_string());
                self.settings.save();
                self.tex_seq = u64::MAX;
                let name = self.m.info.name.clone();
                self.notify(name);
                self.attach_kept(&[]);
                self.plug_serial();
            }
            Err(e) => self.notify(load_error_text(&path, &e)),
        }
    }

    /// Connect a machine's serial ports as its settings say.
    fn plug_serial(&mut self) {
        // (the old links first: a port may be the same one)
        self.links.clear();
        let saved = self.settings.machine(&self.machine_path).serial.clone();
        self.links = self.m.serial_ports().iter().map(|p| saved.get(&p.name).and_then(|s| Target::parse(s)).map(Link::new)).collect();
        for l in self.links.iter().flatten() {
            match &l.target {
                Target::Connect(a) => self.serial_edit[0] = a.clone(),
                Target::Listen(a) => self.serial_edit[1] = a.clone(),
                Target::Com(_) => {}
            }
        }
    }

    /// This machine's `serial_lines` and `serial_xon`.
    fn serial_options(&self) -> (bool, bool) {
        self.settings.machines.get(self.machine_path.to_string_lossy().as_ref()).map_or((false, false), |s| (s.serial_lines, s.serial_xon))
    }

    /// What came in at the serial ports goes to the machine.
    fn serial_in(&mut self) {
        if self.links.is_empty() {
            return;
        }
        let (lines, xon) = self.serial_options();
        for (i, l) in self.links.iter_mut().enumerate() {
            let Some(l) = l else {
                self.m.serial_connect(i, false, Default::default());
                continue;
            };
            let with = if lines { l.lines() } else { SerialIn::READY };
            self.m.serial_connect(i, l.state() == LinkState::Open, with);
            self.m.serial_xon_xoff(i, xon && !l.target.is_com());
            let data = l.receive(self.m.serial_room(i));
            self.m.serial_receive(i, &data);
        }
    }

    /// What the machine sent, and how it set its ports up, goes out.
    fn serial_out(&mut self) {
        for (i, l) in self.links.iter_mut().enumerate() {
            let Some(l) = l else { continue };
            l.send(self.m.serial_take(i));
            let p = &self.m.serial_ports()[i];
            l.setup(p.format, p.lines_out);
        }
    }

    /// Where serial port `i` leads and whether it is there, for the menu.
    fn serial_text(&self, i: usize) -> String {
        let Some(l) = self.links.get(i).and_then(|l| l.as_ref()) else { return t("接続なし", "not connected").into() };
        let to = l.target.shown();
        let how = match l.state() {
            LinkState::Opening => t("接続中…", "connecting…").to_string(),
            LinkState::Waiting => t("相手を待っています", "waiting for a caller").to_string(),
            LinkState::Open => match l.refused() {
                Some(f) => format!("{} {}", f, t("には対応していないポートです", "is not possible on this port")),
                None => t("接続済み", "connected").to_string(),
            },
            LinkState::Failed(ErrorKind::NotFound, _) if l.target.is_com() => t("見つかりません", "not found").to_string(),
            LinkState::Failed(ErrorKind::PermissionDenied, _) if l.target.is_com() => {
                if cfg!(target_os = "linux") {
                    t("使う権限がありません。dialout グループに入ってください", "no permission: join the dialout group").to_string()
                } else {
                    t("ほかのソフトが使っています", "in use by another program").to_string()
                }
            }
            LinkState::Failed(ErrorKind::ResourceBusy, _) if l.target.is_com() => t("ほかのソフトが使っています", "in use by another program").to_string(),
            LinkState::Failed(ErrorKind::ConnectionAborted | ErrorKind::ConnectionReset, _) => t("切断されました。接続し直しています…", "cut off; calling again…").to_string(),
            LinkState::Failed(ErrorKind::AddrInUse, _) => t("このポート番号は使用中です", "this port number is in use").to_string(),
            LinkState::Failed(ErrorKind::ConnectionRefused | ErrorKind::TimedOut, _) => t("相手が応答しません", "no answer").to_string(),
            LinkState::Failed(_, e) => e,
        };
        format!("{} ({})", to, how)
    }

    /// Give a machine just built what its battery kept (`<data>/<machine>/battery.dat`).
    fn load_battery(&mut self) {
        self.battery_saved.clear();
        if self.m.battery_items().is_empty() {
            return;
        }
        if let Some(p) = crate::paths::data_layout().map(|d| d.battery_file(&self.m.info.name)) {
            if let Ok(data) = std::fs::read(&p) {
                if let Err(e) = self.m.load_battery(&data) {
                    // put aside, as the next change writes the file anew
                    let _ = std::fs::rename(&p, p.with_extension("bad"));
                    eprintln!("{}: {}", p.display(), e);
                    self.notify(format!("{}: {}", p.display(), e));
                }
            }
        }
        self.battery_saved = self.m.save_battery();
    }

    /// Store what the machine's battery keeps, if it changed.
    fn store_battery(&mut self) {
        self.battery_check = Instant::now();
        if self.m.battery_items().is_empty() {
            return;
        }
        let data = self.m.save_battery();
        if data == self.battery_saved {
            return;
        }
        let Some(p) = crate::paths::data_layout().map(|d| d.battery_file(&self.m.info.name)) else { return };
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        // by way of another file, so that a crash cannot leave half of it
        let tmp = p.with_extension("tmp");
        if let Err(e) = std::fs::write(&tmp, &data).and_then(|_| std::fs::rename(&tmp, &p)) {
            self.notify(format!("{}: {}", p.display(), e));
        }
        self.battery_saved = data;
    }

    fn pick_file(&mut self, purpose: Purpose, title: &str, exts: Vec<String>, save: bool, default_name: String) {
        let start = match &purpose {
            Purpose::OpenMachine => {
                if self.machine_path.is_file() { self.machine_path.parent().map(|p| p.to_path_buf()) } else { crate::paths::user_machines_dir() }
            }
            Purpose::SaveState | Purpose::LoadState => self.state_dir(),
            Purpose::Insert(s) | Purpose::SaveAs(s) => self.media_paths.get(s).and_then(|p| p.parent().map(|p| p.to_path_buf())).or_else(|| {
                // the machine's DISK / TAPE / SLOT folder
                let kind = self.m.media_slots().into_iter().find(|x| x.name == *s)?.info.kind;
                let d = crate::paths::data_layout()?.media_dir(&self.m.info.name, kind);
                d.is_dir().then_some(d)
            }),
        };
        // EMU_FILE_BROWSER=1: the in-window browser instead of the system dialog (testing)
        #[cfg(any(windows, target_os = "macos"))]
        if std::env::var_os("EMU_FILE_BROWSER").is_none() {
            let mut d = rfd::FileDialog::new().set_title(title);
            if !exts.is_empty() {
                d = d.add_filter(exts.join("/"), &exts);
            }
            if let Some(s) = &start {
                d = d.set_directory(s);
            }
            if !default_name.is_empty() {
                d = d.set_file_name(&default_name);
            }
            let r = if save { d.save_file() } else { d.pick_file() };
            self.last = Instant::now();
            if let Some(p) = r {
                self.file_chosen(purpose, p);
            }
            return;
        }
        self.browser.start(title, start.as_deref(), &exts, save, &default_name);
        self.purpose = Some(purpose);
    }

    fn file_chosen(&mut self, purpose: Purpose, p: PathBuf) {
        match purpose {
            Purpose::OpenMachine => self.actions.push(Action::LoadMachine(p)),
            Purpose::Insert(s) => self.actions.push(Action::Insert(s, p)),
            Purpose::SaveAs(s) => self.actions.push(Action::SaveAs(s, p)),
            Purpose::SaveState => self.actions.push(Action::SaveState(p)),
            Purpose::LoadState => self.actions.push(Action::LoadState(p)),
        }
    }

    /// The machine's STATE folder, made if it is not there yet.
    fn state_dir(&self) -> Option<PathBuf> {
        let d = crate::paths::data_layout()?.state_dir(&self.m.info.name);
        std::fs::create_dir_all(&d).ok()?;
        Some(d)
    }

    /// A file name not taken yet for a new image in the slot, in the machine's
    /// folder for that kind of media (TAPE/new-20261129-143000.mzt).
    fn new_media_path(&self, slot: &str) -> Option<PathBuf> {
        let info = self.slot_info(slot)?;
        let ext = info.extensions.first()?.clone();
        let dir = crate::paths::data_layout()?.media_dir(&self.m.info.name, info.kind);
        std::fs::create_dir_all(&dir).ok()?;
        let base = format!("new-{}", crate::console::utc_stamp());
        (1..100).map(|i| dir.join(if i == 1 { format!("{}.{}", base, ext) } else { format!("{}-{}.{}", base, i, ext) })).find(|p| !p.exists())
    }

    fn slot_info(&self, slot: &str) -> Option<emu_modules::emu_core::MediaInfo> {
        self.m.media_slots().into_iter().find(|s| s.name == slot).map(|s| s.info)
    }

    /// Write a snapshot of the machine to `p`.
    fn save_state(&mut self, p: &Path) {
        let data = self.m.save_state();
        match std::fs::write(p, data) {
            Ok(()) => self.notify(format!("{} → {}", t("状態を保存", "state saved"), p.display())),
            Err(e) => self.notify(format!("{}: {}", p.display(), e)),
        }
    }

    /// Put the machine back into a snapshot's state.
    fn load_state(&mut self, p: &Path) {
        let data = match std::fs::read(p) {
            Ok(d) => d,
            Err(e) => {
                self.notify(format!("{}: {}", p.display(), e));
                return;
            }
        };
        match self.m.load_state(&data) {
            Ok(notes) => {
                let mut msg = format!("{} ← {}", t("状態を読み込み", "state loaded"), p.display());
                if !notes.is_empty() {
                    msg.push_str(" — ");
                    msg.push_str(&notes.join("; "));
                }
                self.notify(msg);
                self.audio.lock().map(|mut b| b.clear()).ok();
            }
            Err(e) => self.notify(format!("{}: {}", t("読み込めません", "cannot load"), e)),
        }
    }

    fn do_action(&mut self, a: Action) {
        match a {
            Action::Reset => self.reset_machine(None),
            Action::ResetHolding(i) => self.reset_machine(Some(i)),
            Action::Debugger(on) => {
                self.dbg.open = on;
                if on {
                    self.paused = false;
                }
            }
            Action::SaveStateDialog => {
                let name = format!("{}-{}.emustate", crate::paths::machine_name(&self.machine_path).unwrap_or_else(|| "state".into()), crate::console::utc_stamp());
                self.pick_file(Purpose::SaveState, t("状態を保存", "Save state"), vec!["emustate".into()], true, name)
            }
            Action::SaveState(p) => self.save_state(&p),
            Action::LoadStateDialog => self.pick_file(Purpose::LoadState, t("状態を読み込み", "Load state"), vec!["emustate".into()], false, String::new()),
            Action::LoadState(p) => self.load_state(&p),
            Action::Quit => self.request_quit(),
            Action::OpenMachineDialog => {
                self.pick_file(Purpose::OpenMachine, t("マシン定義を開く", "Open machine definition"), vec!["toml".into()], false, String::new())
            }
            Action::LoadMachine(p) => self.load_machine(p),
            Action::InsertDialog(slot) => {
                let info = self.slot_info(&slot).unwrap_or_default();
                let title = format!("{} — {}", slot_label(&self.m.media_slots(), &slot), t("開く", "Open"));
                self.pick_file(Purpose::Insert(slot), &title, info.extensions, false, String::new());
            }
            // (a hard disk that takes the place of one kept attached is kept in turn:
            // so with a new disk and "Save as" below; ejecting it ends that)
            Action::Insert(slot, p) => {
                let keep = self.attached(&slot);
                if self.insert(&slot, &p) && keep {
                    self.set_attached(&slot, true);
                }
            }
            Action::Attach(slot, on) => self.set_attached(&slot, on),
            Action::Eject(slot) => {
                if !self.saved_or_ask(vec![slot.clone()], || Action::Eject(slot.clone())) {
                    return;
                }
                if self.attached(&slot) {
                    self.set_attached(&slot, false);
                }
                self.m.eject_media(&slot);
                self.media_paths.remove(&slot);
            }
            Action::Save(slot) => {
                if !self.write_back(&slot) {
                    self.actions.push(Action::SaveAsDialog(slot));
                }
            }
            Action::SaveAsDialog(slot) => {
                let info = self.slot_info(&slot).unwrap_or_default();
                let ext = info.extensions.first().cloned().unwrap_or_default();
                let base = self.media_paths.get(&slot).and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "untitled".into());
                let title = format!("{} — {}", slot_label(&self.m.media_slots(), &slot), t("名前を付けて保存", "Save as"));
                self.pick_file(Purpose::SaveAs(slot), &title, vec![ext.clone()], true, format!("{}.{}", base, ext));
            }
            Action::SaveAs(slot, p) => match self.m.save_media(&slot) {
                Some(d) => match std::fs::write(&p, d) {
                    Ok(()) => {
                        let keep = self.attached(&slot);
                        self.media_paths.insert(slot.clone(), p.clone());
                        if keep {
                            self.set_attached(&slot, true);
                        }
                        self.m.media_saved(&slot);
                        // a disk goes in again under its new name; a tape stays where it is
                        if let Ok(data) = std::fs::read(&p) {
                            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                            let keep_tape = self.slot_info(&slot).is_some_and(|i| i.kind == MediaKind::Tape);
                            if !keep_tape {
                                let _ = self.m.insert_media(&slot, data, &name);
                            }
                        }
                        let kind = self.slot_info(&slot).map(|i| kind_key(i.kind)).unwrap_or("other");
                        self.settings.machine(&self.machine_path).add_recent(kind, &p);
                        self.notify(format!("{} → {}", slot, p.display()));
                        // on with what waited for this (or the question again, for another slot)
                        if self.unsaved.as_ref().is_some_and(|(_, slots)| slots.contains(&slot)) {
                            if let Some((next, _)) = self.unsaved.take() {
                                self.actions.push(next);
                            }
                        }
                    }
                    Err(e) => self.notify(format!("{}: {}", p.display(), e)),
                },
                None => self.notify(t("保存する内容がありません", "Nothing to save")),
            },
            Action::Discard => {
                if let Some((next, slots)) = self.unsaved.take() {
                    for s in &slots {
                        self.m.media_saved(s);
                    }
                    self.do_action(next);
                }
            }
            Action::Media(slot, cmd) => {
                // changes made before the tab goes on are saved first: a protected
                // disk is not written back afterwards
                if cmd == MediaCmd::WriteProtect(true) && !self.write_back(&slot) {
                    self.notify(t("変更が保存されていません。「名前を付けて保存」してから書き込み禁止にしてください", "Unsaved changes: use Save As before write-protecting"));
                    return;
                }
                if let Err(e) = self.m.media_command(&slot, cmd) {
                    self.notify(e);
                }
            }
            Action::NewMedia(slot, cmd) => {
                let keep = self.attached(&slot);
                if self.m.media_status(&slot).is_some_and(|s| s.loaded) {
                    if !self.saved_or_ask(vec![slot.clone()], || Action::NewMedia(slot.clone(), cmd.clone())) {
                        return;
                    }
                    self.m.eject_media(&slot);
                    self.media_paths.remove(&slot);
                }
                if let Err(e) = self.m.media_command(&slot, cmd) {
                    self.notify(e);
                    return;
                }
                // named at once, so what gets written is saved like any image: on
                // eject, when another one goes in, on a machine change and at exit
                match self.new_media_path(&slot) {
                    Some(p) => {
                        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                        self.media_paths.insert(slot.clone(), p);
                        self.notify(format!("{} ← {} ({})", slot, name, t("書き込むと保存されます", "saved once written")));
                        if keep {
                            self.set_attached(&slot, true);
                        }
                    }
                    None => self.notify(t("保存先のフォルダがありません。「名前を付けて保存」で保存してください", "No folder to save it in: use Save As")),
                }
            }
            Action::SetSwitch(name, v) => {
                let reset = self.m.switches().iter().find(|s| s.name == name).is_some_and(|s| s.reset);
                if self.m.set_switch(&name, v).is_ok() {
                    self.settings.machine(&self.machine_path).switches.insert(name.clone(), v);
                    if reset {
                        self.reset_machine(None);
                    }
                }
            }
            Action::ClearBattery => {
                self.m.clear_battery();
                self.store_battery();
                self.reset_machine(None);
                self.notify(t("電池で保持する記憶を初期化しました", "Battery-backed memory cleared"));
            }
            Action::EditDip(name) => {
                let v = self.m.switch_value(&name).unwrap_or(0);
                self.dip = Some((name, v));
            }
            Action::Scale(s) => {
                self.scale = s;
                self.settings.scale = Some(s.name().into());
            }
            Action::Fullscreen | Action::FullscreenBare | Action::Windowed => {
                if let Some(gl) = &self.gl {
                    let w = &gl.window;
                    let on = w.fullscreen().is_some();
                    if matches!(a, Action::Windowed) {
                        if on {
                            w.set_fullscreen(None);
                        }
                        self.bare = false;
                    } else {
                        if !on {
                            w.set_fullscreen(Some(Fullscreen::Borderless(None)));
                        }
                        let bare = matches!(a, Action::FullscreenBare);
                        if bare && !self.bare {
                            self.bare_seen = false;
                        }
                        self.bare = bare;
                    }
                    self.overlay = false;
                }
            }
            Action::WindowSize(k) => {
                if let (Some(gl), Some(f)) = (&self.gl, self.m.screen(0)) {
                    let w = f.width as f32;
                    let h = w / if f.aspect > 0.0 { f.aspect } else { 4.0 / 3.0 };
                    let k = k as f32 * if w < 400.0 { 2.0 } else { 1.0 };
                    let z = self.settings.ui_scale.unwrap_or(1.0);
                    let _ = gl.window.request_inner_size(winit::dpi::LogicalSize::new(w * k, h * k + (TOOL_H + 40.0) * z));
                }
            }
            Action::Speed(s) => self.speed = s,
            Action::RescanPads => {
                self.release_pads();
                self.pad_slots.clear();
                self.pads.rescan();
            }
            Action::Gamepad(mode) => {
                self.release_pads();
                self.pad_mode = mode;
                self.settings.machine(&self.machine_path).gamepad = Some(mode.key());
                self.settings.save();
            }
            Action::UiScale(z) => {
                self.settings.ui_scale = Some(z);
                self.settings.save();
            }
            Action::SoftKeyboard(on) => {
                self.settings.soft_keyboard = Some(on);
                self.settings.save();
                if !on {
                    let ev = self.soft_kbd.release_all();
                    self.soft_keys(ev);
                    self.send_soft_pad();
                }
            }
            Action::Serial(i, to) => {
                let Some(name) = self.m.serial_ports().get(i).map(|p| p.name.clone()) else { return };
                match &to {
                    Some(Target::Connect(a)) => self.settings.serial_connect = Some(a.clone()),
                    Some(Target::Listen(a)) => self.settings.serial_listen = Some(a.clone()),
                    _ => {}
                }
                let path = self.machine_path.clone();
                let s = &mut self.settings.machine(&path).serial;
                match &to {
                    Some(t) => s.insert(name, t.to_string()),
                    None => s.remove(&name),
                };
                self.settings.save();
                self.links[i] = None; // let go of the old one first
                self.links[i] = to.map(Link::new);
            }
            Action::SerialLines(on) => {
                let path = self.machine_path.clone();
                self.settings.machine(&path).serial_lines = on;
                self.settings.save();
            }
            Action::SerialXon(on) => {
                let path = self.machine_path.clone();
                self.settings.machine(&path).serial_xon = on;
                self.settings.save();
            }
            Action::TapeTurbo(on) => {
                self.settings.tape_turbo = Some(on);
                self.settings.save();
            }
            Action::CharInput(c) => {
                self.char_input = c;
                self.settings.key_input = Some(if c { "char" } else { "position" }.into());
                self.settings.save();
            }
            Action::Pause(p) => {
                // while the debugger is on it is the one that holds the machine, so
                // the pause button becomes its Run / Break
                if self.dbg.open {
                    if p {
                        self.m.debug_break();
                    } else {
                        self.m.debug_resume();
                    }
                }
                self.paused = p && !self.dbg.open;
                self.last = Instant::now();
            }
        }
    }

    fn request_quit(&mut self) {
        if self.saved_or_ask(self.all_slots(), || Action::Quit) {
            self.quit = true;
        }
    }

    fn shutdown(&mut self) {
        for s in self.m.media_slots() {
            self.write_back(&s.name);
        }
        self.store_battery();
        if let Some(gl) = &self.gl {
            let sz = gl.window.inner_size();
            let sf = gl.window.scale_factor();
            self.settings.window = Some([(sz.width as f64 / sf) as u32, (sz.height as f64 / sf) as u32]);
        }
        self.settings.last_machine = Some(self.machine_path.to_string_lossy().to_string());
        self.settings.save();
    }

    // ------------------------------------------------------------ emulation

    /// Reopen the sound output when the device stream failed or stalled (ALSA
    /// underrun, device switched or unplugged, sleep/resume); retry when none opened.
    fn supervise_audio(&mut self) {
        if self.audio_check.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.audio_check = Instant::now();
        let restart = match &self._out {
            Some(o) => !o.healthy(),
            None => cfg!(feature = "audio") && self.start.elapsed().as_secs() % 5 == 0,
        };
        if !restart {
            return;
        }
        let had = self._out.is_some();
        self._out = None; // close the old stream first
        if let Ok(mut b) = self.audio.lock() {
            b.clear();
        }
        self._out = audio::start(self.audio.clone());
        if let Some(o) = &self._out {
            if o.rate != self.audio_rate {
                self.audio_rate = o.rate;
                self.m.set_audio_rate(o.rate);
            }
            if had {
                eprintln!("audio output reopened");
                self.notify(t("音声出力を再接続しました", "Sound output reconnected"));
            }
        }
    }

    fn step(&mut self) {
        self.poll_pads();
        if self.mouse_grab && (self.mouse_d.0.abs() >= 1.0 || self.mouse_d.1.abs() >= 1.0) {
            self.send_mouse();
        }
        if !self.auto_keys.is_empty() {
            let t = self.start.elapsed().as_secs_f64();
            while self.auto_keys.first().is_some_and(|k| k.0 <= t) {
                let (_, k, down, ch) = self.auto_keys.remove(0);
                if let Some(code) = key_code(k) {
                    // the same path as the host keyboard (character input or key positions)
                    if self.char_input {
                        self.m.char_event(code, if down { ch } else { None }, down);
                    } else {
                        self.m.key_event(code, down);
                    }
                }
            }
        }
        if let Some((dev, next)) = &mut self.debug_device {
            if Instant::now() >= *next {
                *next = Instant::now() + Duration::from_secs(1);
                eprintln!("{:.1}s {}: {}", self.start.elapsed().as_secs_f64(), dev, self.m.debug_state(dev).unwrap_or_else(|| "(no such device)".into()));
            }
        }
        self.supervise_audio();
        if self.battery_check.elapsed() >= Duration::from_secs(1) {
            self.store_battery();
        }
        let now = Instant::now();
        let dt = now.duration_since(self.last).min(Duration::from_millis(100));
        self.last = now;
        if self.paused {
            return;
        }
        let ps = dt.as_nanos() as u64 * 1000;
        // a moving tape: run at full speed until it stops (loading takes seconds, not minutes)
        let turbo = self.settings.tape_turbo.unwrap_or(true)
            && self.m.media_slots().iter().any(|s| self.m.media_status(&s.name).and_then(|st| st.tape).is_some_and(|t| t.moving));
        let speed = if turbo { Speed::Max } else { self.speed };
        self.serial_in();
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
                    self.m.run_for(part);
                    left -= part;
                    if now.elapsed() >= Duration::from_millis(20) {
                        break;
                    }
                }
                self.last = now.checked_sub(Duration::from_nanos(left / times / 1000)).unwrap_or(now);
            }
            Speed::Max => {
                let budget = Instant::now() + Duration::from_millis(14);
                while Instant::now() < budget {
                    self.m.run_for(5 * emu_modules::emu_core::MS);
                }
                self.last = Instant::now();
            }
        }
        self.serial_out();
        let samples = self.m.take_audio();
        // EMU_AUDIO_DUMP=<file>: append what the machine produced (f32 stereo) and a
        // per-step log line to <file>.log, to diagnose sound problems without listening
        if let Some(p) = std::env::var_os("EMU_AUDIO_DUMP") {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
                let bytes: Vec<u8> = samples.iter().flat_map(|v| v.to_le_bytes()).collect();
                let _ = f.write_all(&bytes);
            }
            let mut lp = std::path::PathBuf::from(&p);
            lp.set_extension("log");
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(lp) {
                let q = self.audio.lock().map(|b| b.len()).unwrap_or(0);
                let _ = writeln!(f, "{:?} dt={:.1}ms samples={} queue={} speed={:?}", self.start.elapsed(), dt.as_secs_f64() * 1000.0, samples.len(), q, speed);
            }
        }
        if self._out.is_none() || speed != Speed::X1 || self.settings.muted.unwrap_or(false) {
            return;
        }
        let mut b = self.audio.lock().unwrap_or_else(|p| p.into_inner());
        b.extend(samples);
        let max = (self.audio_rate * 0.15) as usize * 2;
        if b.len() > max {
            let d = b.len() - max;
            b.drain(..d);
        }
    }

    fn hotkey(&mut self, key: &str) -> bool {
        let Some(h) = self.m.hotkeys().iter().find(|h| h.key == key).cloned() else { return false };
        match h.action.as_str() {
            "reset" => self.reset_machine(None),
            "toggle" => {
                if let Some(v) = self.m.switch_value(&h.switch) {
                    self.actions.push(Action::SetSwitch(h.switch.clone(), if v == 0 { 1 } else { 0 }));
                }
            }
            "cycle" => {
                if let Some(sw) = self.m.switches().iter().find(|s| s.name == h.switch) {
                    let cur = self.m.switch_value(&h.switch).unwrap_or(0);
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
            other => eprintln!("unknown hotkey action '{}'", other),
        }
        true
    }

    fn dropped(&mut self, path: PathBuf) {
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if ext == "toml" {
            self.actions.push(Action::LoadMachine(path));
            return;
        }
        let slots: Vec<_> = self.m.media_slots().into_iter().filter(|s| s.info.extensions.contains(&ext)).collect();
        let pick = if self.shift { slots.get(1).or(slots.first()) } else { slots.first() };
        match pick {
            Some(s) => self.actions.push(Action::Insert(s.name.clone(), path)),
            None => self.notify(format!("{}: {}", t("このマシンでは使えない形式です", "unsupported file type for this machine"), ext)),
        }
    }

    // ------------------------------------------------------------ UI

    fn update_texture(&mut self, ctx: &egui::Context) {
        let Some(f) = self.m.screen(0) else { return };
        let filter_changed = self.tex_filter != Some(self.scale);
        if f.seq == self.tex_seq && !filter_changed && self.tex.is_some() {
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

    fn ui(&mut self, ctx: &egui::Context) {
        // the size of the whole interface (Display panel; larger for small touch screens)
        emu_ui::apply_zoom(ctx, self.settings.ui_scale.unwrap_or(1.0));
        self.update_texture(ctx);
        let slots = self.m.media_slots();
        let status: Vec<(String, MediaStatus)> = slots.iter().map(|s| (s.name.clone(), self.m.media_status(&s.name).unwrap_or_default())).collect();
        let mut acts: Vec<Action> = vec![];
        // dialogs taller than the window scroll instead of running off it
        let fit_h = (ctx.screen_rect().height() - 16.0).max(120.0);

        // ---- toolbar: large buttons that open panels of large buttons (finger-friendly)
        let mut toggle: Option<(Panel, f32)> = None;
        // full screen without bars: they show only when called up, over the screen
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
            let held = self.paused || self.m.debug_stopped();
            let (pause_icon, pause_label) = if held { ("▶", t("再開", "Resume")) } else { ("⏸", t("一時停止", "Pause")) };
            let size = emu_ui::label_size(ui, w, &[t("システム", "System"), t("メディア", "Media"), t("設定", "Settings"), t("表示", "View"), t("キー", "Keys"), t("一時停止", "Pause"), t("再開", "Resume"), t("全画面", "Full"), t("ウィンドウ", "Window"), t("ヘルプ", "Help")]);
            ui.horizontal(|ui| {
                for (i, (panel, icon, label)) in [
                    (Panel::System, "⚙", t("システム", "System")),
                    (Panel::Media, "💾", t("メディア", "Media")),
                    (Panel::Settings, "🔧", t("設定", "Settings")),
                    (Panel::Display, "🖥", t("表示", "View")),
                ]
                .into_iter()
                .enumerate()
                {
                    let on = self.panel.as_ref().is_some_and(|p| p.root() == panel);
                    let r = tool_button(ui, w, icon, label, size, on, tsel == Some(i));
                    if r.clicked() {
                        toggle = Some((panel, r.rect.left()));
                    }
                    if on && self.panel_x_pending {
                        self.panel_x = r.rect.left();
                        self.panel_x_pending = false;
                    }
                }
                let kbd_on = self.settings.soft_keyboard.unwrap_or(false);
                // a machine played with the gamepad alone shows it as one
                let pad_only = self.m.keyboard().is_some_and(|k| k.pad_only);
                let (kicon, klabel) = if pad_only { ("🎮", t("パッド", "Pad")) } else { ("⌨", t("キー", "Keys")) };
                if tool_button(ui, w, kicon, klabel, size, kbd_on, tsel == Some(4)).clicked() {
                    acts.push(Action::SoftKeyboard(!kbd_on));
                }
                if tool_button(ui, w, pause_icon, pause_label, size, held, tsel == Some(5)).clicked() {
                    acts.push(Action::Pause(!held));
                }
                // in full screen it takes you back to the window, and says so
                let (fs_icon, fs_label) = if fs { ("🗖", t("ウィンドウ", "Window")) } else { ("⛶", t("全画面", "Full")) };
                if tool_button(ui, w, fs_icon, fs_label, size, false, tsel == Some(6)).clicked() {
                    acts.push(self.fullscreen_button());
                }
                let r = tool_button(ui, w, "❓", t("ヘルプ", "Help"), size, self.panel == Some(Panel::Help), tsel == Some(7));
                if r.clicked() {
                    toggle = Some((Panel::Help, r.rect.left()));
                }
                if self.panel == Some(Panel::Help) && self.panel_x_pending {
                    self.panel_x = r.rect.left();
                    self.panel_x_pending = false;
                }
            });
        }));
        if let Some(b) = &bar {
            rects.push(b.response.rect);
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

        // ---- status bar
        if bars {
            let st = emu_ui::bar(ctx, "status", false, over, |ui| {
                ui.horizontal(|ui| {
                    let muted = self.settings.muted.unwrap_or(false);
                    if emu_ui::mute_button(ui, muted, if muted { t("音を出す", "Sound on") } else { t("消音", "Mute") }).clicked() {
                        self.set_muted(!muted);
                    }
                    ui.label(&self.m.info.name);
                    if let Some((_, hz)) = self.m.cpus().first() {
                        ui.label(format!("{:.2}MHz", hz / 1e6));
                    }
                    ui.label(format!("{:.0}fps", self.fps));
                    match (self.paused || self.m.debug_stopped(), self.speed) {
                        (true, _) => {
                            let what = if self.m.debug_stopped() {
                                emu_ui::stop_reason_text(&self.m, JA.load(Ordering::Relaxed))
                            } else {
                                t("一時停止", "Paused").to_string()
                            };
                            ui.colored_label(egui::Color32::YELLOW, what);
                        }
                        (false, Speed::X1) => {}
                        (false, s) => {
                            ui.colored_label(egui::Color32::LIGHT_BLUE, format!("{:?}", s));
                        }
                    }
                    for (slot, st) in &status {
                        ui.separator();
                        let now = Instant::now();
                        let led = self.leds.entry(slot.clone()).or_insert((st.activity, now - Duration::from_secs(1)));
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
                                ui.label(if st.loaded { format!("{} {}/{}", self.shown_name(slot, st), fmt_time(tp.position_s), fmt_time(tp.length_s)) } else { slot_label(&slots, slot) });
                            }
                            None => {
                                ui.colored_label(if lit { egui::Color32::from_rgb(255, 80, 60) } else { egui::Color32::from_gray(70) }, "●");
                                ui.label(if st.loaded { format!("{}{}", if st.write_protected { "🔒" } else { "" }, self.shown_name(slot, st)) } else { slot_label(&slots, slot) });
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
        } else if let Some((msg, at)) = &self.message {
            if at.elapsed() < Duration::from_secs(5) {
                emu_ui::toast(ctx, msg);
            }
        }

        // ---- the machine's screen
        // ---- on-screen keyboard, above the status bar (at most half the window)
        if self.settings.soft_keyboard.unwrap_or(false) {
            let layout = self.m.keyboard().unwrap_or(&self.generic_kbd);
            let max_h = ctx.screen_rect().height() * 0.5;
            let (layout, _) = emu_ui::fitting(layout, ctx.available_rect().size(), 4.0 / 3.0, max_h, emu_ui::KbdPlace::Below);
            let kbd = &mut self.soft_kbd;
            kbd.lamps = self.m.keyboard_lamps();
            let (name, ja) = (&self.m.info.name, JA.load(Ordering::Relaxed));
            let ev = egui::TopBottomPanel::bottom("soft_keyboard")
                .frame(egui::Frame::NONE.fill(ctx.style().visuals.panel_fill).inner_margin(2.0))
                .show(ctx, |ui| kbd.show(ui, layout, name, ja, max_h))
                .inner;
            self.soft_keys(ev);
            self.send_soft_pad();
        }

        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(egui::Color32::BLACK)).show(ctx, |ui| {
            let avail = ui.available_rect_before_wrap();
            // without bars, a tap (click) on the screen calls them up or puts them
            // away; one that only closes a panel does neither
            let mouse = self.m.has_mouse();
            if self.mouse_grab {
                ctx.set_cursor_icon(egui::CursorIcon::None);
            }
            if self.bare && !panel_open && !mouse && !ctx.is_pointer_over_area() {
                if ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| avail.contains(p))) {
                    self.overlay = !self.overlay;
                    self.panel = None;
                }
            }
            if let (Some(tex), Some(f)) = (&self.tex, self.m.screen(0)) {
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
                // a double click on the screen of a machine with a mouse captures the host's
                let free = mouse && !self.mouse_grab && !panel_open && !ctx.is_pointer_over_area();
                match self.mouse_clicks.update(ctx, rect, free) {
                    Some(emu_ui::MouseClick::Capture) => self.grab_req = Some(true),
                    Some(emu_ui::MouseClick::Hint) => self.notify(t("ダブルクリックでマウスを使えます", "Double-click to use the mouse in the machine")),
                    None => {}
                }
            }
        });

        // ---- the debug window (it switches the machine's debugger on and off)
        for cmd in self.dbg.show(ctx, &mut self.m, JA.load(Ordering::Relaxed)) {
            match cmd {
                emu_ui::DebugCmd::Running => self.paused = false,
                emu_ui::DebugCmd::Reset => acts.push(Action::Reset),
                emu_ui::DebugCmd::SaveState => acts.push(Action::SaveStateDialog),
                emu_ui::DebugCmd::LoadState => acts.push(Action::LoadStateDialog),
            }
        }

        // ---- dialogs
        if let Some((name, mut v)) = self.dip.clone() {
            let label = self.m.switches().iter().find(|s| s.name == name).map(|s| ja_or(&s.label_ja, &s.label).to_string()).unwrap_or_default();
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
                    ui.strong(format!("emu {}", env!("CARGO_PKG_VERSION")));
                    ui.label(emu_ui::COPYRIGHT);
                    ui.separator();
                    ui.label(format!("{} — {}", self.m.info.name, self.m.info.description));
                    ui.label(self.machine_path.to_string_lossy());
                    ui.separator();
                    ui.label(t("このマシンのショートカット:", "Shortcuts of this machine:"));
                    for h in self.m.hotkeys() {
                        ui.label(format!("{}: {} {}", h.key, h.action, h.switch));
                    }
                    ui.separator();
                    ui.label(t(
                        "ファイルをウィンドウにドロップするとメディアとして挿入されます (Shift で 2 台目)。",
                        "Drop a file on the window to insert it (Shift: second drive).",
                    ));
                    if let Some(p) = Settings::path() {
                        ui.small(format!("{}: {}", t("設定ファイル", "Settings"), p.display()));
                    }
                    if let Some(d) = self.data_dir() {
                        ui.small(format!("{}: {}", t("ROM・ディスク置き場", "ROM / disk folder"), d.display()));
                    }
                    if let Some(l) = crate::console::LOG_FILE.get() {
                        ui.small(format!("{}: {}", t("ログ", "Log"), l.display()));
                    }
                });
            });
            self.about = open;
        }
        if self.unsaved.is_some() && !self.browser.open {
            self.ask_unsaved(ctx, &mut acts);
        }
        let labels = BrowserLabels { up: t("上へ", "Up"), file_name: t("ファイル名", "File name"), open: t("開く", "Open"), save: t("保存", "Save"), cancel: t("キャンセル", "Cancel") };
        match self.browser.show(ctx, &labels) {
            BrowserResult::Chosen(p) => {
                if let Some(pu) = self.purpose.take() {
                    self.file_chosen(pu, p);
                }
            }
            BrowserResult::Cancel => self.purpose = None,
            BrowserResult::None => {}
        }
        self.hover.set_rects(rects);
        self.actions.extend(acts);
    }

    /// The changes that could not be saved, and what to do about them.
    fn ask_unsaved(&mut self, ctx: &egui::Context, acts: &mut Vec<Action>) {
        let Some((next, slots)) = &self.unsaved else { return };
        let all = self.m.media_slots();
        let left: Vec<(String, String)> = slots
            .iter()
            .filter_map(|s| {
                let st = self.m.media_status(s).filter(|st| st.loaded && st.modified)?;
                Some((s.clone(), format!("{}: {}", slot_label(&all, s), self.shown_name(s, &st))))
            })
            .collect();
        let go_on = if matches!(next, Action::Quit) { t("保存せずに終了", "Quit without saving") } else { t("保存せずに続ける", "Go on without saving") };
        let mut cancel = left.is_empty(); // saved in the meantime by other means
        if !cancel {
            egui::Window::new(t("変更を保存できません", "Changes not saved")).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO).show(ctx, |ui| {
                ui.label(t("次のメディアへの書き込みを、元のファイルに保存できませんでした。", "What was written to these media could not be saved in their files."));
                for (slot, name) in left {
                    ui.horizontal(|ui| {
                        ui.label(name);
                        if ui.button(t("別名で保存", "Save as")).clicked() {
                            acts.push(Action::SaveAsDialog(slot));
                        }
                    });
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button(go_on).clicked() {
                        acts.push(Action::Discard);
                    }
                    if ui.button(t("キャンセル", "Cancel")).clicked() {
                        cancel = true;
                    }
                });
            });
        }
        if cancel {
            self.unsaved = None;
        }
    }

    /// In either full screen (or, on the web, with the bars hidden where the
    /// browser allows no full screen).
    fn is_fullscreen(&self) -> bool {
        self.fullscreen_now
    }

    /// The toolbar's full screen button: back to the window from either full
    /// screen, otherwise into the one with bars.
    fn fullscreen_button(&self) -> Action {
        if self.is_fullscreen() { Action::Windowed } else { Action::Fullscreen }
    }

    /// No panel or dialog is up for Tab to move about in: it is the machine's key
    /// (or, in the keyboard menu's toolbar, nobody's).
    fn machine_has_tab(&self) -> bool {
        self.panel.is_none() && self.dip.is_none() && !self.about && self.unsaved.is_none() && !self.browser.open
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
                    4 => return self.actions.push(Action::SoftKeyboard(!self.settings.soft_keyboard.unwrap_or(false))),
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

    /// One toolbar panel. `nav`: Some(None) closes it, Some(Some(p)) opens another.
    fn panel_ui(
        &mut self,
        ui: &mut egui::Ui,
        p: &Panel,
        slots: &[emu_modules::emu_core::machine::MediaSlot],
        status: &[(String, MediaStatus)],
        acts: &mut Vec<Action>,
        nav: &mut Option<Option<Panel>>,
    ) {
        // the first row: "back" (on a sub page) and the page's name, side by side to save height
        let parent = p.parent();
        let mut back = false;
        let mut title = |ui: &mut egui::Ui, text: &str| {
            back |= emu_ui::header(ui, parent.as_ref().map(|_| t("戻る", "Back")), text);
        };
        match p {
            Panel::System => {
                title(ui, t("システム", "System"));
                if sub(ui, "🖳", t("機種の選択", "Machine")).clicked() {
                    *nav = Some(Some(Panel::Machines));
                }
                match emu_ui::reset_row(ui, Some(&self.m), JA.load(Ordering::Relaxed)) {
                    Some(emu_ui::ResetRow::Reset) => {
                        acts.push(Action::Reset);
                        *nav = Some(None);
                    }
                    Some(emu_ui::ResetRow::Keys) => *nav = Some(Some(Panel::BootKeys)),
                    None => {}
                }
                if item(ui, "📄", t("定義ファイルを開く…", "Open definition…")).clicked() {
                    acts.push(Action::OpenMachineDialog);
                    *nav = Some(None);
                }
                let dbg_on = self.dbg.open;
                if pick_icon(ui, "🐞", dbg_on, t("デバッガ", "Debugger")).clicked() {
                    acts.push(Action::Debugger(!dbg_on));
                    *nav = Some(None);
                }
                ui.separator();
                if item(ui, "💾", t("状態を保存…", "Save state…")).clicked() {
                    acts.push(Action::SaveStateDialog);
                    *nav = Some(None);
                }
                if item(ui, "📂", t("状態を読み込み…", "Load state…")).clicked() {
                    acts.push(Action::LoadStateDialog);
                    *nav = Some(None);
                }
                ui.separator();
                if item(ui, "📁", t("ROM・ディスク置き場を開く", "Open ROM / disk folder")).clicked() {
                    if let Some(d) = self.data_dir() {
                        open_folder(&d);
                    }
                    *nav = Some(None);
                }
                ui.separator();
                if item(ui, "🚪", t("終了", "Quit")).clicked() {
                    acts.push(Action::Quit);
                    *nav = Some(None);
                }
            }
            Panel::BootKeys => {
                title(ui, t("押しながらリセット", "Reset holding a key"));
                if let Some(i) = emu_ui::boot_key_rows(ui, &self.m, JA.load(Ordering::Relaxed)) {
                    acts.push(Action::ResetHolding(i));
                    *nav = Some(None);
                }
            }
            Panel::Machines => {
                title(ui, t("機種の選択", "Machine"));
                for (name, mp) in crate::paths::list_machines(&self.machine_path) {
                    let cur = mp == self.machine_path || (mp.is_file() && mp.canonicalize().ok() == self.machine_path.canonicalize().ok());
                    if pick(ui, cur, &name).clicked() {
                        acts.push(Action::LoadMachine(mp));
                        *nav = Some(None);
                    }
                }
            }
            Panel::Media => {
                title(ui, t("メディア", "Media"));
                if slots.is_empty() {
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
                if item(ui, "📂", t("開く…", "Open…")).clicked() {
                    acts.push(Action::InsertDialog(s.clone()));
                    *nav = Some(None);
                }
                let kind = sl.info.kind;
                let recent = self.settings.machines.get(&self.machine_path.to_string_lossy().to_string()).and_then(|m| m.recent.get(kind_key(kind))).cloned().unwrap_or_default();
                if !recent.is_empty() {
                    ui.label(t("最近使ったファイル", "Recent"));
                    for r in recent.iter().take(5) {
                        let fname = Path::new(r).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(r.clone());
                        if item(ui, "📄", &fname).on_hover_text(r).clicked() {
                            acts.push(Action::Insert(s.clone(), PathBuf::from(r)));
                            *nav = Some(None);
                        }
                    }
                }
                let rom = kind == MediaKind::Other;
                if !rom {
                    ui.separator();
                }
                match kind {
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
                            acts.push(Action::NewMedia(s.clone(), MediaCmd::Record));
                        }
                    }
                    // a ROM cartridge or card: nothing to make, protect or save
                    MediaKind::Other => {}
                    MediaKind::HardDisk => {
                        for mb in self.m.media_blank_sizes(&s) {
                            if item(ui, "🆕", &format!("{} ({}MB)", t("新しいハードディスク", "New hard disk"), mb)).clicked() {
                                acts.push(Action::NewMedia(s.clone(), MediaCmd::NewHardDisk(mb)));
                            }
                        }
                        let kept = self.attached(&s);
                        if let Some(p) = self.attached_path(&s).filter(|_| kept && !st.loaded) {
                            ui.label(format!("{}: {}", t("開けません", "Cannot open"), p.display()));
                        }
                        if (st.loaded || kept) && pick_icon(ui, "📌", kept, t("接続したままにする", "Keep attached")).on_hover_text(t("次に起動したときや、この機種に戻したときも接続します", "Attached again at the next start, and on coming back to this machine")).clicked() {
                            acts.push(Action::Attach(s.clone(), !kept));
                        }
                        if st.loaded && pick_icon(ui, "🔒", st.write_protected, t("書き込み禁止", "Write protect")).clicked() {
                            acts.push(Action::Media(s.clone(), MediaCmd::WriteProtect(!st.write_protected)));
                        }
                    }
                    _ => {
                        if item(ui, "🆕", t("新しいブランクディスク", "New blank disk")).clicked() {
                            acts.push(Action::NewMedia(s.clone(), MediaCmd::NewBlank));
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
                            if c[0].add_enabled_ui(st.modified, |ui| item(ui, "💾", t("上書き保存", "Save"))).inner.clicked() {
                                acts.push(Action::Save(s.clone()));
                            }
                            if item(&mut c[1], "📥", t("別名で保存…", "Save as…")).clicked() {
                                acts.push(Action::SaveAsDialog(s.clone()));
                                *nav = Some(None);
                            }
                        });
                    }
                    if item(ui, "⏏", t("取り出し", "Eject")).clicked() {
                        acts.push(Action::Eject(s.clone()));
                    }
                });
            }
            Panel::Settings => {
                title(ui, t("マシン設定", "Machine settings"));
                if let Some(row) = emu_ui::switch_rows(ui, &self.m, None, JA.load(Ordering::Relaxed)) {
                    switch_row(row, None, nav, acts);
                }
                if !self.m.battery_items().is_empty() && sub(ui, "🔋", t("電池で保持する記憶", "Battery-backed memory")).clicked() {
                    *nav = Some(Some(Panel::Battery));
                }
                ui.separator();
                let speed = match self.speed {
                    Speed::X1 => t("等速", "Normal"),
                    Speed::X2 => "×2",
                    Speed::X4 => "×4",
                    Speed::Max => t("最大", "Maximum"),
                };
                if sub(ui, "⏩", &format!("{}: {}", t("速度", "Speed"), speed)).clicked() {
                    *nav = Some(Some(Panel::Speed));
                }
                let tt = self.settings.tape_turbo.unwrap_or(true);
                if pick_icon(ui, "📼", tt, t("テープ動作中は最高速", "Full speed while a tape moves")).clicked() {
                    acts.push(Action::TapeTurbo(!tt));
                }
                for (i, p) in self.m.serial_ports().iter().enumerate() {
                    let to = self.links.get(i).and_then(|l| l.as_ref()).map_or(t("接続なし", "not connected").to_string(), |l| l.target.shown());
                    if sub(ui, "🔌", &format!("{}: {}", ja_or(&p.label_ja, &p.label), to)).clicked() {
                        *nav = Some(Some(Panel::Serial(i)));
                    }
                }
                if sub(ui, "🎮", t("ゲームパッド", "Gamepad")).clicked() {
                    *nav = Some(Some(Panel::Gamepad));
                }
                if self.m.has_char_input() {
                    let now = if self.char_input { t("文字", "characters") } else { t("位置", "positions") };
                    if sub(ui, "⌨", &format!("{}: {}", t("キー入力", "Keyboard input"), now)).clicked() {
                        *nav = Some(Some(Panel::KeyInput));
                    }
                }
            }
            Panel::Serial(i) => {
                let Some(p) = self.m.serial_ports().get(*i) else { return };
                title(ui, ja_or(&p.label_ja, &p.label));
                let now = self.links.get(*i).and_then(|l| l.as_ref()).map(|l| l.target.clone());
                ui.label(self.serial_text(*i));
                if now.is_some() {
                    ui.small(format!("{}: {}", t("ソフトが設定した速度と形式", "Set by the software"), p.format));
                }
                ui.separator();
                if pick(ui, now.is_none(), t("つながない", "Not connected")).clicked() {
                    acts.push(Action::Serial(*i, None));
                }
                if crate::serial::HAS_COM {
                    let mut ports = crate::serial::com_ports();
                    // the one chosen stays listed while its adapter is out
                    if let Some(Target::Com(c)) = &now {
                        if !ports.contains(c) {
                            ports.push(c.clone());
                        }
                    }
                    if ports.is_empty() {
                        ui.small(t("(この PC にシリアルポートはありません)", "(this computer has no serial port)"));
                    }
                    for c in ports {
                        let to = Target::Com(c.clone());
                        if pick(ui, now.as_ref() == Some(&to), &c).clicked() {
                            acts.push(Action::Serial(*i, Some(to)));
                        }
                    }
                }
                let (calls, listens) = (matches!(now, Some(Target::Connect(_))), matches!(now, Some(Target::Listen(_))));
                for (k, on, label, hint) in [
                    (0, calls, t("TCP で接続する", "Connect by TCP"), "host:port"),
                    (1, listens, t("TCP で待ち受ける", "Listen on TCP"), "address:port"),
                ] {
                    let to = if k == 0 { Target::connect(&self.serial_edit[0]) } else { Target::listen(&self.serial_edit[1]) };
                    if ui.add_enabled_ui(to.is_some(), |ui| pick(ui, on, label)).inner.clicked() {
                        acts.push(Action::Serial(*i, to.clone()));
                    }
                    let r = ui.add(egui::TextEdit::singleline(&mut self.serial_edit[k]).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).hint_text(hint));
                    if r.lost_focus() && to.is_some() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        acts.push(Action::Serial(*i, to));
                    }
                }
                ui.small(t("待ち受けは 127.0.0.1 ならこの PC の中だけ、0.0.0.0 ならほかの PC からも接続できます", "Listening on 127.0.0.1 is for this computer alone; on 0.0.0.0 others can call too"));
                let (on, xon) = self.serial_options();
                if calls || listens {
                    ui.separator();
                    if pick_icon(ui, "↔", xon, t("XOFF / XON で受信を止める", "Stop at the machine's XOFF")).on_hover_text(t("画面への表示が追いつかずに文字が欠けるときに選びます (13h と 11h は相手に届かなくなります)", "For text that arrives faster than the machine shows it (13h and 11h no longer reach the other side)")).clicked() {
                        acts.push(Action::SerialXon(!xon));
                    }
                }
                if now.is_some_and(|n| n.is_com()) {
                    ui.separator();
                    if pick_icon(ui, "↔", on, t("相手の制御線 (CTS / DSR / CD) に従う", "Obey the other side's CTS / DSR / CD")).on_hover_text(t("外すと、いつも送受信できるものとして扱います (3 線だけのケーブル向き)", "Off: they count as on all the time, for cables without them")).clicked() {
                        acts.push(Action::SerialLines(!on));
                    }
                }
            }
            Panel::Battery => {
                title(ui, t("電池で保持する記憶", "Battery-backed memory"));
                for i in self.m.battery_items() {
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
                let Some(page) = self.m.switch_groups().iter().find(|x| x.name == *g) else { return };
                title(ui, ja_or(&page.label_ja, &page.label));
                if let Some(row) = emu_ui::switch_rows(ui, &self.m, Some(g), JA.load(Ordering::Relaxed)) {
                    switch_row(row, Some(g), nav, acts);
                }
            }
            Panel::Choice(name, _) => {
                let Some(sw) = self.m.switches().iter().find(|x| x.name == *name) else { return };
                let (label, reset) = (ja_or(&sw.label_ja, &sw.label).to_string(), sw.reset);
                let choices: Vec<(String, u32)> = sw
                    .choices
                    .iter()
                    .enumerate()
                    .map(|(k, (cl, cv))| (ja_or(sw.choices_ja.get(k).map(|s| s.as_str()).unwrap_or(""), cl).to_string(), *cv))
                    .collect();
                title(ui, &label);
                let cur = self.m.switch_value(name).unwrap_or(0);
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
                if self.pad_slots.is_empty() {
                    ui.label(t("(接続されていません)", "(none connected)"));
                }
                for pd in &self.pad_slots {
                    let to = match (self.pad_mode, pd.port) {
                        (PadMode::Joystick, Some(n)) => format!("{} {}", t("→ ジョイスティック", "→ joystick"), n + 1),
                        (PadMode::Joystick, None) => t("(ボタンを押すと割り当て)", "(press a button to assign)").to_string(),
                        _ => String::new(),
                    };
                    ui.label(format!("{} {}  [{}]", pd.name, to, pad_state_text(pd.cur)));
                }
                ui.separator();
                if self.m.joysticks() > 0 && pick(ui, self.pad_mode == PadMode::Joystick, t("ジョイスティックとして", "As joystick")).clicked() {
                    acts.push(Action::Gamepad(PadMode::Joystick));
                }
                for (i, g) in self.m.gamepad_keys().iter().enumerate() {
                    let label = format!("{}: {}", t("キーボード", "Keyboard"), ja_or(&g.label_ja, &g.label));
                    if pick(ui, self.pad_mode == PadMode::Keys(i), &label).clicked() {
                        acts.push(Action::Gamepad(PadMode::Keys(i)));
                    }
                }
                if pick(ui, self.pad_mode == PadMode::Off, t("使わない", "Off")).clicked() {
                    acts.push(Action::Gamepad(PadMode::Off));
                }
                ui.separator();
                if item(ui, "🔍", t("ゲームパッドを探し直す", "Re-scan gamepads")).clicked() {
                    acts.push(Action::RescanPads);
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
                if let Some(i) = emu_ui::button_row(ui, &[("×1", false), ("×2", false), ("×3", false)], 16.0) {
                    acts.push(Action::WindowSize(i as u32 + 1));
                }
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
                ui.label(t("操作画面の大きさ", "Interface size"));
                let zoom = self.settings.ui_scale.unwrap_or(1.0);
                let row: Vec<(&str, bool)> = emu_ui::ZOOMS.iter().map(|(z, ja, en)| (t(ja, en), (zoom - z).abs() < 0.01)).collect();
                if let Some(i) = emu_ui::button_row(ui, &row, 16.0) {
                    acts.push(Action::UiScale(emu_ui::ZOOMS[i].0));
                }
            }
            Panel::Help => {
                title(ui, &format!("emu {}", env!("CARGO_PKG_VERSION")));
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

    // ------------------------------------------------------------ window / GL

    fn create_window(&mut self, el: &ActiveEventLoop) -> Result<(), String> {
        let size = self.settings.window.unwrap_or([960, 760]);
        // the program's icon (packaging/icons, made by tools/make_icons.py)
        let icon = winit::window::Icon::from_rgba(include_bytes!("../../../packaging/icons/emu-64.rgba").to_vec(), 64, 64).ok();
        #[allow(unused_mut)]
        let mut attrs = Window::default_attributes()
            .with_title("emu")
            .with_window_icon(icon)
            .with_inner_size(winit::dpi::LogicalSize::new(size[0], size[1]));
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            // matches emu.desktop, so Wayland compositors and X11 docks show its icon
            attrs = winit::platform::wayland::WindowAttributesExtWayland::with_name(attrs, "emu", "emu");
            attrs = winit::platform::x11::WindowAttributesExtX11::with_name(attrs, "emu", "emu");
        }
        let template = ConfigTemplateBuilder::new().prefer_hardware_accelerated(None);
        let (window, config) = DisplayBuilder::new()
            .with_window_attributes(Some(attrs))
            .build(el, template, |configs| configs.reduce(|a, b| if b.num_samples() < a.num_samples() { b } else { a }).unwrap())
            .map_err(|e| e.to_string())?;
        let window = Rc::new(window.ok_or("no window")?);
        let raw = window.window_handle().ok().map(|h| h.as_raw());
        let display = config.display();
        let ctx_attrs = ContextAttributesBuilder::new().build(raw);
        let gles_attrs = ContextAttributesBuilder::new().with_context_api(ContextApi::Gles(None)).build(raw);
        let not_current = unsafe { display.create_context(&config, &ctx_attrs).or_else(|_| display.create_context(&config, &gles_attrs)) }.map_err(|e| e.to_string())?;
        let surf_attrs = window.build_surface_attributes(Default::default()).map_err(|e| e.to_string())?;
        let surface = unsafe { display.create_window_surface(&config, &surf_attrs) }.map_err(|e| e.to_string())?;
        let context = not_current.make_current(&surface).map_err(|e| e.to_string())?;
        let _ = surface.set_swap_interval(&context, SwapInterval::Wait(NonZeroU32::MIN));
        let gl = Arc::new(unsafe {
            glow::Context::from_loader_function(|s| {
                let s = std::ffi::CString::new(s).unwrap();
                display.get_proc_address(&s)
            })
        });
        let egui = egui_glow::EguiGlow::new(el, gl.clone(), None, None, true);
        install_fonts(&egui.egui_ctx);
        self.gl = Some(Gl { window, surface, context, gl, egui });
        self.note_missing_disks(); // again: only now is the language known
        Ok(())
    }

    fn redraw(&mut self) {
        let Some(mut gl) = self.gl.take() else { return };
        let window = gl.window.clone();
        self.fullscreen_now = window.fullscreen().is_some();
        if self.bare {
            match window.fullscreen() {
                Some(_) => self.bare_seen = true,
                None if self.bare_seen => (self.bare, self.overlay) = (false, false),
                None => {}
            }
        }
        if self.machine_has_tab() {
            emu_ui::keep_tab_from_widgets(&gl.egui.egui_ctx, &mut gl.egui.egui_winit.egui_input_mut().events);
        }
        if self.focus_panel && self.panel.is_some() && self.panel == self.panel_drawn {
            self.focus_panel = false;
            // a Tab with nothing in focus gives it to the panel's first button (the
            // toolbar's buttons take no focus)
            gl.egui.egui_ctx.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
            self.tab_again = true;
        }
        if std::mem::take(&mut self.tab_again) {
            let tab = egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
            gl.egui.egui_winit.egui_input_mut().events.push(tab);
        }
        gl.egui.run(&window, |ctx| self.ui(ctx));
        unsafe {
            use glow::HasContext;
            gl.gl.clear_color(0.0, 0.0, 0.0, 1.0);
            gl.gl.clear(glow::COLOR_BUFFER_BIT);
        }
        gl.egui.paint(&window);
        if self.snapshot {
            self.snapshot = false;
            save_window_snapshot(&gl.gl, window.inner_size());
        }
        let _ = gl.surface.swap_buffers(&gl.context);
        let title = format!("{} — emu {}", self.m.info.name, env!("CARGO_PKG_VERSION"));
        if window.title() != title {
            window.set_title(&title);
        }
        self.gl = Some(gl);
        for a in std::mem::take(&mut self.actions) {
            self.do_action(a);
        }
        self.frames += 1;
        if self.fps_t.elapsed() >= Duration::from_secs(1) {
            self.fps = self.frames as f32 / self.fps_t.elapsed().as_secs_f32();
            self.frames = 0;
            self.fps_t = Instant::now();
        }
    }
}

impl ApplicationHandler for Gui {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gl.is_none() {
            if let Err(e) = self.create_window(el) {
                eprintln!("cannot create an OpenGL window: {}", e);
                el.exit();
            }
            self.last = Instant::now();
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, ev: WindowEvent) {
        let Some(gl) = &mut self.gl else { return };
        let window = gl.window.clone();
        // redraws are paced by about_to_wait (60Hz) so hosts without vsync don't spin;
        // while the machine has the mouse, the pointer is not egui's
        let pointer = matches!(ev, WindowEvent::MouseInput { .. } | WindowEvent::CursorMoved { .. } | WindowEvent::MouseWheel { .. } | WindowEvent::CursorEntered { .. } | WindowEvent::CursorLeft { .. });
        if !(self.mouse_grab && pointer) {
            let _ = gl.egui.on_window_event(&window, &ev);
        }
        let egui_typing = gl.egui.egui_ctx.wants_keyboard_input();
        match ev {
            WindowEvent::CloseRequested => self.request_quit(),
            WindowEvent::Resized(sz) => {
                if let (Some(w), Some(h)) = (NonZeroU32::new(sz.width), NonZeroU32::new(sz.height)) {
                    if let Some(gl) = &self.gl {
                        gl.surface.resize(&gl.context, w, h);
                    }
                }
            }
            WindowEvent::RedrawRequested => self.redraw(),
            WindowEvent::DroppedFile(p) => self.dropped(p),
            WindowEvent::MouseInput { state, button, .. } if self.mouse_grab => {
                let bit = match button {
                    MouseButton::Left => emu_modules::emu_core::host::MOUSE_LEFT,
                    MouseButton::Right => emu_modules::emu_core::host::MOUSE_RIGHT,
                    MouseButton::Middle => emu_modules::emu_core::host::MOUSE_MIDDLE,
                    _ => 0,
                };
                if state == ElementState::Pressed {
                    self.mouse_buttons |= bit;
                } else {
                    self.mouse_buttons &= !bit;
                }
                self.send_mouse();
            }
            WindowEvent::Focused(f) => {
                if !f {
                    self.set_mouse_grab(false, &window);
                    // (the releases come of themselves; one that does not is forgotten)
                    self.host_keys.clear();
                    let ev = self.soft_kbd.release_all();
                    self.soft_keys(ev);
                    self.send_soft_pad();
                }
                // some host gamepad APIs deliver input only to the window in front
                if std::env::var_os("EMU_PAD_LOG").is_some() {
                    eprintln!("pads: window {}", if f { "focused" } else { "lost focus" });
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(code) = event.physical_key else { return };
                let name = format!("{:?}", code);
                let down = event.state == ElementState::Pressed;
                if name == "ShiftLeft" || name == "ShiftRight" {
                    self.shift = down;
                }
                if name == "ControlLeft" || name == "ControlRight" {
                    self.ctrl = down;
                }
                if name == "AltLeft" || name == "AltRight" {
                    self.alt = down;
                }
                if down && self.ctrl && name == "F12" {
                    // window snapshot for bug reports
                    self.snapshot = true;
                    window.request_redraw();
                    return;
                }
                if down && self.ctrl && name == "F9" {
                    // show or hide the debug window
                    let on = !self.dbg.open;
                    self.actions.push(Action::Debugger(on));
                    return;
                }
                if emu_ui::is_menu_key(&name, "", self.ctrl) {
                    if down && !event.repeat {
                        // with the mouse captured, the menu key only lets it go
                        if self.mouse_grab {
                            self.set_mouse_grab(false, &window);
                        } else {
                            self.menu_key();
                        }
                    }
                    return;
                }
                // while the debug window is open these keys drive it (F5 run or
                // break, F10 over, F11 into, Shift+F11 out). A stopped machine has
                // no use for them, and they must not pile up in its keyboard.
                if self.dbg.open && !egui_typing {
                    let stopped = self.m.debug_stopped();
                    let step = match name.as_str() {
                        "F10" if stopped => Some(StepAction::Over),
                        "F11" if stopped => Some(if self.shift { StepAction::Out } else { StepAction::Into }),
                        _ => None,
                    };
                    if let Some(a) = step {
                        if down {
                            self.m.debug_step(self.dbg.cpu(), a);
                            self.paused = false;
                        }
                        return;
                    }
                    if name == "F5" {
                        if down && !event.repeat {
                            self.actions.push(Action::Pause(!stopped));
                        }
                        return;
                    }
                }
                if event.repeat {
                    return;
                }
                if egui_typing || self.kbd_menu {
                    // the menu (or a text field) has the keyboard; releases still reach
                    // the machine, so no key stays down there
                    if down {
                        if self.kbd_menu && self.panel.is_none() {
                            self.toolbar_key(&name);
                        } else if name == "Escape" {
                            self.menu_back();
                        }
                        return;
                    }
                }
                if down && self.hotkey(&name) {
                    return;
                }
                if self.m.hotkeys().iter().any(|h| h.key == name) {
                    return;
                }
                if let Some(k) = key_code(&name) {
                    self.host_keys.retain(|&h| h != k);
                    // (a lock pressed again would change)
                    if down && !matches!(name.as_str(), "CapsLock" | "KanaMode") {
                        self.host_keys.push(k);
                    }
                    if self.char_input && !self.ctrl && !self.alt {
                        // the character the host layout produced; on release the
                        // keyboard remembers what this key typed
                        let ch = event.text.as_ref().and_then(|s| {
                            let mut it = s.chars();
                            match (it.next(), it.next()) {
                                (Some(c), None) if !c.is_control() => Some(c),
                                _ => None,
                            }
                        });
                        self.m.char_event(k, if down { ch } else { None }, down);
                    } else {
                        self.m.key_event(k, down);
                    }
                }
            }
            _ => {}
        }
        if let Some(on) = self.grab_req.take() {
            self.set_mouse_grab(on, &window);
        }
        if self.quit {
            self.shutdown();
            el.exit();
        }
    }

    fn device_event(&mut self, _el: &ActiveEventLoop, _id: DeviceId, ev: DeviceEvent) {
        // raw motion: it keeps coming with the cursor held at the window's edge
        if let DeviceEvent::MouseMotion { delta } = ev {
            // on Windows winit takes a remote pointer's positions for motion: our own reading
            #[cfg(windows)]
            let delta = {
                let _ = delta;
                crate::rawmouse::take()
            };
            if self.mouse_grab {
                self.mouse_d.0 += delta.0;
                self.mouse_d.1 += delta.1;
            }
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.quit {
            self.shutdown();
            el.exit();
            return;
        }
        let now = Instant::now();
        if self.autoquit.is_some_and(|t| now >= t) {
            self.autoquit = None;
            self.request_quit();
        }
        if self.autosnap.is_some_and(|t| now >= t) {
            self.autosnap = None;
            self.snapshot = true;
        }
        if now >= self.next_frame {
            self.step();
            self.next_frame = now + Duration::from_micros(16_000);
            if let Some(gl) = &self.gl {
                gl.window.request_redraw();
            }
        }
        el.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
    }

    fn exiting(&mut self, _el: &ActiveEventLoop) {
        // Tear the window down while the event loop (and its Wayland/X11 connection)
        // still exists: egui's clipboard worker releases Wayland objects when it is
        // dropped, which crashes once the connection has been closed.
        if let Some(mut gl) = self.gl.take() {
            gl.egui.destroy();
            let Gl { window, surface, context, gl, egui } = gl;
            drop(egui);
            drop(gl);
            drop(surface);
            drop(context);
            drop(window);
        }
    }
}

/// Save the current framebuffer (menus included) as a PNG next to the settings file.
fn save_window_snapshot(gl: &glow::Context, size: winit::dpi::PhysicalSize<u32>) {
    use glow::HasContext;
    let (w, h) = (size.width as usize, size.height as usize);
    let mut buf = vec![0u8; w * h * 4];
    unsafe {
        gl.read_pixels(0, 0, w as i32, h as i32, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut buf)));
    }
    let mut px = vec![0u32; w * h];
    for y in 0..h {
        for x in 0..w {
            let o = ((h - 1 - y) * w + x) * 4;
            px[y * w + x] = (buf[o] as u32) << 16 | (buf[o + 1] as u32) << 8 | buf[o + 2] as u32;
        }
    }
    let dir = Settings::path().and_then(|p| p.parent().map(|d| d.to_path_buf())).unwrap_or_default();
    let name = format!("snapshot-{}.png", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0));
    let path = dir.join(name);
    let _ = std::fs::create_dir_all(&dir);
    match std::fs::write(&path, crate::png::encode(w as u32, h as u32, &px)) {
        Ok(()) => eprintln!("snapshot: {}", path.display()),
        Err(e) => eprintln!("snapshot failed: {}", e),
    }
}

/// Run the GUI until the window is closed.
pub fn run(gui: Gui, backend: Option<&str>) -> Result<(), String> {
    let el = crate::make_event_loop(backend)?;
    let mut gui = gui;
    el.run_app(&mut gui).map_err(|e| e.to_string())
}

#[allow(dead_code)]
fn _assert_event_loop_type(_: EventLoop<()>) {}

#[cfg(test)]
mod panel_tests {
    use super::*;

    /// Held by the tests that save the settings: the file is one for all of them.
    static SETTINGS_FILE: Mutex<()> = Mutex::new(());

    /// A GUI on the stock PC-8801FH (skipped without its ROMs), settings kept apart.
    pub(super) fn gui() -> Option<Gui> {
        let dir = std::env::temp_dir().join(format!("emu-panel-test-{}", std::process::id()));
        // SAFETY: the tests of this module set the same values
        unsafe {
            std::env::set_var("EMU_CONFIG_DIR", &dir);
            std::env::set_var("EMU_DATA_DIR", dir.join("data"));
        }
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../machines/pc8801fh.toml");
        let m = crate::load_machine(&path).ok()?;
        Some(Gui::new(m, path, vec![], None))
    }

    pub(super) fn frame(g: &mut Gui, ctx: &egui::Context, events: Vec<egui::Event>) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 480.0))),
            events,
            ..Default::default()
        };
        ctx.run(input, |ctx| g.ui(ctx))
    }

    /// Where a text containing `want` is drawn.
    pub(super) fn find(out: &egui::FullOutput, want: &str) -> Option<egui::Pos2> {
        fn walk(s: &egui::Shape, want: &str) -> Option<egui::Pos2> {
            match s {
                egui::Shape::Text(t) if t.galley.text().contains(want) => Some(t.galley.rect.translate(t.pos.to_vec2()).center()),
                egui::Shape::Vec(v) => v.iter().find_map(|x| walk(x, want)),
                _ => None,
            }
        }
        out.shapes.iter().find_map(|c| walk(&c.shape, want))
    }

    /// Is the text `want` drawn and not clipped away (scrolled out of a panel)?
    pub(super) fn visible(out: &egui::FullOutput, want: &str) -> bool {
        fn walk(s: &egui::Shape, clip: egui::Rect, want: &str) -> bool {
            match s {
                egui::Shape::Text(t) if t.galley.text().contains(want) => clip.contains_rect(t.galley.rect.translate(t.pos.to_vec2())),
                egui::Shape::Vec(v) => v.iter().any(|x| walk(x, clip, want)),
                _ => false,
            }
        }
        out.shapes.iter().any(|c| walk(&c.shape, c.clip_rect, want))
    }

    /// Tap the text `want` like a finger or a mouse would.
    pub(super) fn tap(g: &mut Gui, ctx: &egui::Context, want: &str) {
        let out = frame(g, ctx, vec![]);
        let pos = find(&out, want).unwrap_or_else(|| panic!("'{}' is not on screen (panel {:?})", want, g.panel));
        tap_at(g, ctx, pos);
    }

    /// Tap the point `pos`.
    pub(super) fn tap_at(g: &mut Gui, ctx: &egui::Context, pos: egui::Pos2) {
        let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(g, ctx, vec![egui::Event::PointerMoved(pos)]);
        frame(g, ctx, vec![button(true)]);
        frame(g, ctx, vec![button(false)]);
        frame(g, ctx, vec![]);
    }

    #[test]
    fn panels_lead_to_their_pages() {
        let Some(mut g) = gui() else { return };
        let ctx = egui::Context::default();
        frame(&mut g, &ctx, vec![]);
        tap(&mut g, &ctx, "Media");
        assert_eq!(g.panel, Some(Panel::Media));
        tap(&mut g, &ctx, "Data recorder:");
        assert!(matches!(g.panel, Some(Panel::Slot(_))), "media slot did not open: {:?}", g.panel);
        // a taller page than the one before shows in full when the window has room
        let out = frame(&mut g, &ctx, vec![]);
        assert!(visible(&out, "Eject"), "the slot panel is cut short");
        tap(&mut g, &ctx, "Back");
        assert_eq!(g.panel, Some(Panel::Media));
        tap(&mut g, &ctx, "Settings");
        assert_eq!(g.panel, Some(Panel::Settings));
        tap(&mut g, &ctx, "CPU clock:");
        assert!(matches!(g.panel, Some(Panel::Choice(..))), "switch choices did not open: {:?}", g.panel);
        tap(&mut g, &ctx, "System");
        assert_eq!(g.panel, Some(Panel::System));
        tap(&mut g, &ctx, "Machine");
        assert_eq!(g.panel, Some(Panel::Machines));
    }

    #[test]
    fn tab_leaves_the_keyboard_to_the_machine() {
        let Some(mut g) = gui() else { return };
        let ctx = egui::Context::default();
        let tab = |shift| egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers { shift, ..Default::default() } };
        frame(&mut g, &ctx, vec![]);
        // the bars and the on-screen keyboard take no focus, even from a raw Tab
        for keys in [false, true] {
            g.settings.soft_keyboard = Some(keys);
            for shift in [false, true] {
                frame(&mut g, &ctx, vec![tab(shift)]);
                frame(&mut g, &ctx, vec![]);
                assert!(!ctx.wants_keyboard_input(), "on-screen keyboard {}, shift {}: Tab took the keyboard", keys, shift);
            }
        }
        g.settings.soft_keyboard = Some(false);
        // the debug window's widgets do: Tab is kept from them while the machine has it
        g.dbg.open = true;
        frame(&mut g, &ctx, vec![]);
        frame(&mut g, &ctx, vec![]);
        assert!(g.machine_has_tab());
        let mut events = vec![tab(false)];
        emu_ui::keep_tab_from_widgets(&ctx, &mut events);
        assert!(events.is_empty());
        frame(&mut g, &ctx, vec![tab(false)]);
        frame(&mut g, &ctx, vec![]);
        assert!(ctx.wants_keyboard_input(), "nothing to keep Tab from");
        let mut events = vec![tab(false)];
        emu_ui::keep_tab_from_widgets(&ctx, &mut events);
        assert_eq!(events.len(), 1, "a widget in focus keeps its Tab");
        g.dbg.open = false;
        // an open panel is worked with Tab
        g.panel = Some(Panel::System);
        assert!(!g.machine_has_tab());
        frame(&mut g, &ctx, vec![]);
        frame(&mut g, &ctx, vec![]);
        frame(&mut g, &ctx, vec![tab(false)]);
        frame(&mut g, &ctx, vec![]);
        assert!(ctx.wants_keyboard_input() && g.kbd_menu);
    }

    /// The serial port's page: a TCP port to listen on, a caller, bytes both ways, kept
    /// for the next start, and unplugged again.
    #[test]
    fn a_serial_port_is_plugged_in_from_its_page() {
        let _alone = SETTINGS_FILE.lock().unwrap_or_else(|p| p.into_inner());
        let Some(mut g) = gui() else { return };
        let ctx = egui::Context::default();
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        g.machine_path = clean_path(g.machine_path.canonicalize().unwrap());
        frame(&mut g, &ctx, vec![]);
        g.panel = Some(Panel::Serial(0));
        g.serial_edit[1] = "nowhere".into();
        frame(&mut g, &ctx, vec![]);
        tap(&mut g, &ctx, "Listen on TCP");
        assert!(g.actions.is_empty() && g.links[0].is_none(), "not an address");
        g.serial_edit[1] = port.to_string();
        tap(&mut g, &ctx, "Listen on TCP");
        run_actions(&mut g);
        let to = format!("listen:127.0.0.1:{}", port);
        assert_eq!(g.settings.machine(&g.machine_path.clone()).serial.get("rs232c"), Some(&to));
        // the UART on RS-232C, 9600 baud 8N1
        for (p, v) in [(0x6F, 7), (0x30, 0x20), (0x21, 0), (0x21, 0), (0x21, 0), (0x21, 0x40), (0x21, 0x4E), (0x21, 0x37)] {
            g.m.io_write("main_io", p, v).unwrap();
        }
        let mut c = None;
        let end = Instant::now() + Duration::from_secs(10);
        let mut got = None;
        while got.is_none() {
            assert!(Instant::now() < end, "nothing came in: {}", g.serial_text(0));
            c = c.or_else(|| {
                use std::io::Write;
                let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).ok()?;
                c.write_all(b"K").ok()?;
                Some(c)
            });
            std::thread::sleep(Duration::from_millis(5));
            g.serial_in();
            g.m.run_for(5 * emu_modules::emu_core::MS);
            g.serial_out();
            if g.m.io_read("main_io", 0x21).unwrap() & 2 != 0 {
                got = g.m.io_read("main_io", 0x20);
            }
        }
        assert_eq!(got, Some(b'K'));
        let out = frame(&mut g, &ctx, vec![]);
        assert!(find(&out, "connected").is_some() && find(&out, "9600 8N1").is_some());
        // the next start finds it plugged in, and no other machine does
        let path = g.machine_path.clone();
        g.load_machine(path.clone());
        assert_eq!(g.links[0].as_ref().map(|l| l.target.to_string()), Some(to));
        g.panel = Some(Panel::Serial(0));
        tap(&mut g, &ctx, "Not connected");
        run_actions(&mut g);
        assert!(g.links[0].is_none() && g.settings.machine(&path).serial.is_empty());
    }

    /// Reset with a key held: chosen on a page behind the reset's row.
    #[test]
    fn a_reset_can_hold_a_key() {
        let Some(mut g) = gui() else { return };
        let ctx = egui::Context::default();
        frame(&mut g, &ctx, vec![]);
        tap(&mut g, &ctx, "System");
        tap(&mut g, &ctx, "Holding");
        assert_eq!(g.panel, Some(Panel::BootKeys));
        tap(&mut g, &ctx, "STOP: keep the program");
        assert_eq!(g.panel, None);
        assert!(matches!(g.actions[..], [Action::ResetHolding(0)]), "one reset, holding STOP");
        for a in std::mem::take(&mut g.actions) {
            g.do_action(a);
        }
        // STOP: port 9, bit 0
        assert_eq!(g.m.io_read("main_io", 9).map(|v| v & 1), Some(0));
        g.m.run_for(3000 * 1_000_000_000);
        assert_eq!(g.m.io_read("main_io", 9).map(|v| v & 1), Some(1));
    }

    #[test]
    fn a_group_of_switches_has_its_page() {
        let _alone = SETTINGS_FILE.lock().unwrap_or_else(|p| p.into_inner());
        let Some(mut g) = gui() else { return };
        let ctx = egui::Context::default();
        g.panel = Some(Panel::Settings);
        frame(&mut g, &ctx, vec![]);
        let out = frame(&mut g, &ctx, vec![]);
        assert!(!visible(&out, "Lines per screen"), "listed on its page alone");
        // further down than this small window shows
        let wheel = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -200.0), modifiers: Default::default() };
        frame(&mut g, &ctx, vec![egui::Event::PointerMoved(egui::pos2(100.0, 300.0)), wheel]);
        for _ in 0..60 {
            frame(&mut g, &ctx, vec![]);
        }
        tap(&mut g, &ctx, "Start-up settings");
        let page = Some(Panel::Group("setup".into()));
        assert_eq!(g.panel, page);
        tap(&mut g, &ctx, "Lines per screen");
        assert_eq!(g.panel, Some(Panel::Choice("text_lines".into(), Some("setup".into()))));
        assert_eq!(g.panel.as_ref().unwrap().root(), Panel::Settings);
        tap(&mut g, &ctx, "25");
        assert_eq!(g.panel, page, "back to the page it was on");
        for a in std::mem::take(&mut g.actions) {
            g.do_action(a);
        }
        assert_eq!(g.m.switch_value("text_lines"), Some(0));
        tap(&mut g, &ctx, "Back");
        assert_eq!(g.panel, Some(Panel::Settings));

        // settings saved while they were two DIP switch numbers
        let path = clean_path(g.machine_path.canonicalize().unwrap());
        g.settings.machine(&path).switches = [("dipsw2".to_string(), 0x38)].into();
        g.load_machine(path.clone());
        assert_eq!((g.m.switch_value("rs_parity"), g.m.switch_value("rs_duplex")), (Some(0), Some(1)));
        let saved = &g.settings.machine(&path).switches;
        assert!(saved.contains_key("rs_parity") && !saved.contains_key("dipsw2"));
    }

    #[test]
    fn battery_memory_survives_a_change_of_machine_until_cleared() {
        let _alone = SETTINGS_FILE.lock().unwrap_or_else(|p| p.into_inner());
        let Some(mut g) = gui() else { return };
        let ctx = egui::Context::default();
        let fm7 = PathBuf::from("builtin:fm7_compat.toml");
        // the clock chip's RAM: block 2, register 5
        let ram = |g: &mut Gui, v: Option<u8>| {
            for (port, v) in [(0xFD60, 0x0D), (0xFD61, 0x0A), (0xFD60, 5)].into_iter().chain(v.map(|v| (0xFD61, v))) {
                g.m.io_write("main_io", port, v);
            }
            g.m.io_read("main_io", 0xFD61).unwrap() & 15
        };
        g.load_machine(fm7.clone());
        let file = crate::paths::data_layout().unwrap().battery_file(&g.m.info.name);
        ram(&mut g, Some(9));
        assert!(!file.exists());
        g.load_machine(PathBuf::from("builtin:pc9801vm2_compat.toml"));
        assert!(file.is_file(), "stored on the way out");
        g.load_machine(fm7.clone());
        assert_eq!(ram(&mut g, None), 9);

        g.panel = Some(Panel::Settings);
        frame(&mut g, &ctx, vec![]);
        frame(&mut g, &ctx, vec![]);
        tap(&mut g, &ctx, "Battery-backed memory");
        assert_eq!(g.panel, Some(Panel::Battery));
        tap(&mut g, &ctx, "Clear and reset");
        for a in std::mem::take(&mut g.actions) {
            g.do_action(a);
        }
        assert_eq!(ram(&mut g, None), 0);
        g.load_machine(fm7);
        assert_eq!(ram(&mut g, None), 0, "cleared in the file too");

        // a file that cannot be read is put aside, not written over
        std::fs::write(&file, b"rubbish").unwrap();
        g.load_battery();
        assert_eq!(std::fs::read(file.with_extension("bad")).unwrap(), b"rubbish");
        let _ = std::fs::remove_file(file.with_extension("bad"));
    }

    /// The gamepad's use is chosen for each machine, and still is at the next start.
    #[test]
    fn the_gamepad_setting_survives_a_restart() {
        let _alone = SETTINGS_FILE.lock().unwrap_or_else(|p| p.into_inner());
        let _ = gui(); // (the settings folder)
        let path = PathBuf::from("builtin:fm7_compat.toml");
        let start = || Gui::new(crate::load_machine(&path).unwrap(), path.clone(), vec![], None);
        let mut g = start();
        assert!(g.pad_mode != PadMode::Off);
        g.do_action(Action::Gamepad(PadMode::Off));
        g.settings.save();
        let mut g = start();
        assert!(g.pad_mode == PadMode::Off, "forgotten");
        g.settings.machine(&path).gamepad = None;
        g.settings.save();
    }

    /// "Keep attached": the hard disk is there again when the emulator starts and when
    /// the machine comes back, follows what takes its place, and ends with an eject.
    #[test]
    fn a_hard_disk_kept_attached_comes_back() {
        let _alone = SETTINGS_FILE.lock().unwrap_or_else(|p| p.into_inner());
        let _ = gui(); // (the settings folder)
        let ctx = egui::Context::default();
        let dir = std::env::temp_dir().join(format!("emu-keep-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = clean_path(dir.canonicalize().unwrap()); // (as `main` does)
        // (a path of its own: the settings of the other tests are apart)
        let path = dir.join("keep_test.toml");
        std::fs::copy(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../machines/pc9801vm2_compat.toml"), &path).unwrap();
        let start = |old: Option<Gui>, given: Vec<(String, PathBuf)>| {
            if let Some(mut g) = old {
                g.shutdown();
                g.settings.save();
            }
            Gui::new(crate::load_machine(&path).unwrap(), path.clone(), given, None)
        };
        let pump = |g: &mut Gui| {
            for a in std::mem::take(&mut g.actions) {
                g.do_action(a);
            }
        };
        let loaded = |g: &Gui, slot: &str| g.m.media_status(slot).is_some_and(|s| s.loaded);

        let mut g = start(None, vec![]);
        let slot = g.m.media_slots().into_iter().find(|s| s.info.kind == MediaKind::HardDisk).unwrap().name;
        let mb = g.m.media_blank_sizes(&slot)[0];
        g.do_action(Action::NewMedia(slot.clone(), MediaCmd::NewHardDisk(mb)));
        let first = g.media_paths[&slot].clone();
        assert!(!first.exists() && !g.attached(&slot));
        g.panel = Some(Panel::Slot(slot.clone()));
        frame(&mut g, &ctx, vec![]);
        frame(&mut g, &ctx, vec![]);
        tap(&mut g, &ctx, "Keep attached");
        pump(&mut g);
        assert!(g.attached(&slot) && first.is_file(), "a new disk is written at once");

        // a start, a reset, another machine and back
        let mut g = start(Some(g), vec![]);
        assert!(loaded(&g, &slot) && g.attached(&slot));
        g.do_action(Action::Reset);
        assert!(loaded(&g, &slot));
        g.load_machine(PathBuf::from("builtin:fm7_compat.toml"));
        assert!(!g.attached(&slot));
        g.load_machine(path.clone());
        assert!(loaded(&g, &slot) && g.attached(&slot));

        // another image in its place is the one kept, and so is a new one
        let second = dir.join("second.hdi");
        std::fs::copy(&first, &second).unwrap();
        g.do_action(Action::Insert(slot.clone(), second.clone()));
        let mut g = start(Some(g), vec![]);
        assert_eq!(g.media_paths[&slot], second);
        g.do_action(Action::NewMedia(slot.clone(), MediaCmd::NewHardDisk(mb)));
        let third = g.media_paths[&slot].clone();
        assert!(third.is_file() && third != second);

        // the command line's image is for this once, ejected or not
        let mut g = start(Some(g), vec![(slot.clone(), second.clone())]);
        assert!(g.media_paths[&slot] == second && !g.attached(&slot));
        g.do_action(Action::Eject(slot.clone()));
        let g = start(Some(g), vec![]);
        assert_eq!(g.media_paths[&slot], third);

        // a file that is missing is waited for, and can be given up
        let away = third.with_extension("away");
        std::fs::rename(&third, &away).unwrap();
        let g = start(Some(g), vec![]);
        assert!(!loaded(&g, &slot) && g.attached(&slot));
        assert!(g.message.as_ref().unwrap().0.contains("cannot open"));
        std::fs::rename(&away, &third).unwrap();
        let mut g = start(Some(g), vec![]);
        assert!(loaded(&g, &slot));

        // unticked it stays in for now; ejected it does not come back
        g.do_action(Action::Attach(slot.clone(), false));
        assert!(loaded(&g, &slot) && !g.attached(&slot));
        g.do_action(Action::Attach(slot.clone(), true));
        g.do_action(Action::Eject(slot.clone()));
        let g = start(Some(g), vec![]);
        assert!(!loaded(&g, &slot) && !g.attached(&slot));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A ROM slot's page opens and ejects: a blank disk, the write protect tab and
    /// saving are a disk's.
    #[test]
    fn a_rom_slot_offers_no_blank_disk() {
        let _ = gui(); // (the settings folder)
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../machines/fm7_compat.toml");
        let mut g = Gui::new(crate::load_machine(&path).unwrap(), path, vec![], None);
        let ctx = egui::Context::default();
        g.m.insert_media("cart", vec![1, 2, 3], "CARD.rom").unwrap();
        for (slot, disk) in [("cart", false), ("fdd0", true)] {
            g.panel = Some(Panel::Slot(slot.into()));
            frame(&mut g, &ctx, vec![]); // the page's first frame only measures it
            let out = frame(&mut g, &ctx, vec![]);
            for s in ["New blank disk", "Save as"] {
                assert_eq!(find(&out, s).is_some(), disk, "{}: {}", slot, s);
            }
            assert!(find(&out, "Write protect").is_none(), "{}", slot);
            assert!(find(&out, "Open").is_some() && find(&out, "Eject").is_some(), "{}", slot);
        }
    }

    /// The slot page's Save writes the file and takes "(modified)" away, and
    /// another Save has nothing to write.
    #[test]
    fn save_clears_the_modified_mark() {
        let Some(mut g) = gui() else { return };
        let ctx = egui::Context::default();
        let path = std::env::temp_dir().join(format!("emu-save-test-{}.d88", std::process::id()));
        let _ = std::fs::remove_file(&path);
        // a new disk counts as modified: it is in no file yet
        g.m.media_command("fdd0", MediaCmd::NewBlank).unwrap();
        g.media_paths.insert("fdd0".into(), path.clone());
        frame(&mut g, &ctx, vec![]);
        g.panel = Some(Panel::Slot("fdd0".into()));
        frame(&mut g, &ctx, vec![]); // the page's first frame only measures it
        let out = frame(&mut g, &ctx, vec![]);
        assert!(find(&out, "(modified)").is_some());
        tap(&mut g, &ctx, "Save");
        for a in std::mem::take(&mut g.actions) {
            g.do_action(a);
        }
        let written = std::fs::read(&path);
        let _ = std::fs::remove_file(&path);
        assert_eq!(written.ok(), g.m.save_media("fdd0"));
        let out = frame(&mut g, &ctx, vec![]);
        assert!(find(&out, "(modified)").is_none(), "still marked after Save");
        assert!(g.write_back("fdd0") && !path.exists(), "saved again with nothing changed");
    }

    /// What the buttons and dialogs asked for, until nothing more comes of it.
    fn run_actions(g: &mut Gui) {
        while !g.actions.is_empty() {
            for a in std::mem::take(&mut g.actions) {
                g.do_action(a);
            }
        }
    }

    /// Changes that cannot be written to their file are not lost without a word:
    /// quitting, another machine, another disk and ejecting all wait for an answer.
    #[test]
    fn changes_that_cannot_be_saved_are_asked_about() {
        let _one = SETTINGS_FILE.lock().unwrap_or_else(|p| p.into_inner());
        let Some(mut g) = gui() else { return };
        let ctx = egui::Context::default();
        let dir = std::env::temp_dir().join(format!("emu-unsaved-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // a new disk (modified: in no file yet) whose folder is gone
        let lose = |g: &mut Gui| {
            g.m.media_command("fdd0", MediaCmd::NewBlank).unwrap();
            g.media_paths.insert("fdd0".into(), dir.join("gone").join("a.d88"));
        };
        let modified = |g: &Gui| g.m.media_status("fdd0").is_some_and(|s| s.loaded && s.modified);
        lose(&mut g);
        let blank = g.m.save_media("fdd0").unwrap();
        let other = dir.join("other.d88");
        std::fs::write(&other, &blank).unwrap();
        let (machine, fm7) = (g.machine_path.clone(), PathBuf::from("builtin:fm7_compat.toml"));

        // each of them asks, and Cancel leaves everything as it was
        for a in [Action::Quit, Action::LoadMachine(fm7.clone()), Action::Insert("fdd0".into(), other.clone()), Action::Eject("fdd0".into()), Action::NewMedia("fdd0".into(), MediaCmd::NewBlank)] {
            g.do_action(a);
            assert!(g.unsaved.is_some() && !g.quit && g.machine_path == machine && modified(&g));
            frame(&mut g, &ctx, vec![]); // the window's first frame only measures it
            assert!(find(&frame(&mut g, &ctx, vec![]), "Changes not saved").is_some());
            tap(&mut g, &ctx, "Cancel");
            run_actions(&mut g);
            assert!(g.unsaved.is_none() && !g.quit && g.machine_path == machine && modified(&g));
        }

        // closing the window twice is no answer
        g.request_quit();
        g.request_quit();
        assert!(!g.quit);
        // saved under another name, it goes on by itself
        let kept = dir.join("kept.d88");
        g.do_action(Action::SaveAs("fdd0".into(), kept.clone()));
        run_actions(&mut g);
        assert!(g.quit && g.unsaved.is_none());
        assert_eq!(std::fs::read(&kept).unwrap(), blank);

        // or it goes on without: the disk asked for is in, the old one's file never made
        g.quit = false;
        lose(&mut g);
        g.do_action(Action::Insert("fdd0".into(), other.clone()));
        frame(&mut g, &ctx, vec![]);
        frame(&mut g, &ctx, vec![]);
        tap(&mut g, &ctx, "Go on without saving");
        run_actions(&mut g);
        assert!(g.unsaved.is_none() && !modified(&g) && g.media_paths["fdd0"] == other);
        assert!(!dir.join("gone").exists());

        // another machine, too
        lose(&mut g);
        g.do_action(Action::LoadMachine(fm7.clone()));
        g.do_action(Action::Discard);
        assert!(g.unsaved.is_none() && g.machine_path == fm7);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Opening the file that is in the drive already keeps what was written to it.
    #[test]
    fn the_same_file_opened_again_has_the_changes() {
        let _one = SETTINGS_FILE.lock().unwrap_or_else(|p| p.into_inner());
        let Some(mut g) = gui() else { return };
        let path = std::env::temp_dir().join(format!("emu-again-test-{}.d88", std::process::id()));
        g.m.media_command("fdd0", MediaCmd::NewBlank).unwrap();
        let new = g.m.save_media("fdd0").unwrap();
        // the file holds an older disk than the drive
        let mut old = new.clone();
        old[0] = b'O';
        std::fs::write(&path, &old).unwrap();
        g.media_paths.insert("fdd0".into(), path.clone());
        assert!(g.insert("fdd0", &path));
        let now = (std::fs::read(&path).unwrap(), g.m.save_media("fdd0").unwrap());
        for p in [path.clone(), path.with_extension("d88.bak")] {
            let _ = std::fs::remove_file(p);
        }
        assert!(now.0 == new && now.1 == new, "the old contents came back");
    }
}

#[cfg(test)]
mod debugger_tests {
    use super::panel_tests::{find, frame, gui, tap, tap_at, visible};

    /// Tap one of the debug window's run controls (icons: no text to find).
    fn tap_control(g: &mut Gui, ctx: &egui::Context, name: &str) {
        frame(g, ctx, vec![]);
        let r = g.dbg.control(name).unwrap_or_else(|| panic!("no '{}' control in the debug window", name));
        tap_at(g, ctx, r.center());
    }
    use super::*;

    /// Carry out the actions the interface queued (the real loop does this in `redraw`).
    fn pump(g: &mut Gui) {
        for a in std::mem::take(&mut g.actions) {
            g.do_action(a);
        }
    }

    /// Open the debug window from the System panel.
    fn open_debugger(g: &mut Gui, ctx: &egui::Context) {
        frame(g, ctx, vec![]);
        tap(g, ctx, "System");
        tap(g, ctx, "Debugger");
        pump(g);
        frame(g, ctx, vec![]);
    }

    #[test]
    fn the_debug_window_opens_and_stops_the_machine() {
        let Some(mut g) = gui() else { return };
        let ctx = egui::Context::default();
        // the machine runs with the window closed
        g.m.run_for(10 * emu_modules::emu_core::MS);
        assert!(!g.m.debug_active());

        open_debugger(&mut g, &ctx);
        assert!(g.dbg.open);
        assert!(g.m.debug_active(), "opening the window switches the debugger on");
        assert!(g.m.debug_stopped(), "and stops the machine");

        let out = frame(&mut g, &ctx, vec![]);
        for want in ["Debugger", "PC", "SP", "AF", "Disassembly", "Memory", "Watch"] {
            assert!(find(&out, want).is_some(), "'{}' is not in the debug window", want);
        }
        for name in ["run", "break", "reset", "step_into", "step_over", "step_out", "save_state", "load_state"] {
            assert!(g.dbg.control(name).is_some(), "no '{}' control in the debug window", name);
        }
        // a stopped machine does not move on, however long the frontend runs it
        let (c0, t0) = (g.m.cpu_cycles("maincpu").unwrap(), g.m.now());
        for _ in 0..5 {
            g.step();
        }
        assert_eq!((g.m.cpu_cycles("maincpu").unwrap(), g.m.now()), (c0, t0));

        // closing it lets the machine go again (through the same action the
        // System panel's entry pushes; a tap would find the window's own title first)
        g.do_action(Action::Debugger(false));
        frame(&mut g, &ctx, vec![]);
        assert!(!g.dbg.open);
        assert!(!g.m.debug_active());
        assert!(!g.m.debug_stopped());
    }

    #[test]
    fn the_step_button_runs_one_instruction() {
        let Some(mut g) = gui() else { return };
        let ctx = egui::Context::default();
        g.m.run_for(100 * emu_modules::emu_core::MS);
        open_debugger(&mut g, &ctx);
        let pc = g.m.cpu_view(0).unwrap().pc;
        let len = g.m.disasm(0, pc, 1)[0].len;
        tap_control(&mut g, &ctx, "step_into");
        pump(&mut g);
        // the step is carried out by the frontend's own frame loop
        for _ in 0..20 {
            if g.m.debug_stopped() {
                break;
            }
            g.step();
        }
        assert!(g.m.debug_stopped(), "the step did not finish");
        let now = g.m.cpu_view(0).unwrap().pc;
        assert_ne!(now, pc, "the program counter did not move");
        // a plain instruction lands on the next one; a jump goes where it says
        let i = g.m.disasm(0, pc, 1).remove(0);
        if i.kind == emu_modules::emu_core::InsnKind::Normal {
            assert_eq!(now, pc.wrapping_add(len) & 0xFFFF, "after {}", i.text);
        }
    }

    #[test]
    fn the_pages_show_what_they_promise() {
        let Some(mut g) = gui() else { return };
        let ctx = egui::Context::default();
        g.m.run_for(100 * emu_modules::emu_core::MS);
        open_debugger(&mut g, &ctx);

        // the disassembly follows the program counter
        let pc = g.m.cpu_view(0).unwrap().pc;
        let out = frame(&mut g, &ctx, vec![]);
        assert!(visible(&out, &format!("{:04X}", pc)), "the disassembly does not show the PC");

        tap(&mut g, &ctx, "Memory");
        let out = frame(&mut g, &ctx, vec![]);
        assert!(find(&out, "0000 ").is_some(), "no hex dump");
        assert!(find(&out, "ram+").is_some() || find(&out, "r/w").is_some(), "the view does not say what the address is");

        tap(&mut g, &ctx, "Breakpoints");
        let out = frame(&mut g, &ctx, vec![]);
        assert!(find(&out, "New breakpoint").is_some());

        tap(&mut g, &ctx, "Devices");
        let out = frame(&mut g, &ctx, vec![]);
        // the parts that are not processors, the disk unit's 8255 among them
        assert!(find(&out, "crtc").is_some() || find(&out, "keyboard").is_some(), "no device list");
    }

    #[test]
    fn clicking_the_margin_sets_a_breakpoint_and_the_machine_stops_at_it() {
        let Some(mut g) = gui() else { return };
        let ctx = egui::Context::default();
        g.m.run_for(100 * emu_modules::emu_core::MS);
        open_debugger(&mut g, &ctx);
        // a breakpoint on the instruction after the one it stopped at
        let pc = g.m.cpu_view(0).unwrap().pc;
        let next = g.m.disasm(0, pc, 2)[1].addr;
        g.m.debug_mut().add_bp(emu_modules::emu_core::Bp::exec(next));
        tap_control(&mut g, &ctx, "run");
        pump(&mut g);
        for _ in 0..50 {
            if g.m.debug_stopped() {
                break;
            }
            g.step();
        }
        assert!(g.m.debug_stopped(), "the breakpoint was never reached");
        assert_eq!(g.m.cpu_view(0).unwrap().pc, next);
        let out = frame(&mut g, &ctx, vec![]);
        assert!(find(&out, "breakpoint").is_some(), "the window does not say why it stopped");
    }

    #[test]
    fn the_window_asks_the_frontend_for_the_state_files() {
        let Some(mut g) = gui() else { return };
        let ctx = egui::Context::default();
        open_debugger(&mut g, &ctx);
        tap_control(&mut g, &ctx, "save_state");
        assert!(matches!(g.actions.first(), Some(Action::SaveStateDialog)), "{:?}", g.actions.len());
        g.actions.clear();
        tap_control(&mut g, &ctx, "load_state");
        assert!(matches!(g.actions.first(), Some(Action::LoadStateDialog)));
    }

    #[test]
    fn a_state_file_round_trips_through_the_frontend() {
        let Some(mut g) = gui() else { return };
        let dir = std::env::temp_dir().join(format!("emu-state-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.emustate");
        g.m.run_for(300 * emu_modules::emu_core::MS);
        g.do_action(Action::SaveState(path.clone()));
        assert!(path.is_file(), "no state file was written");
        let cycles = g.m.cpu_cycles("maincpu").unwrap();
        g.m.run_for(300 * emu_modules::emu_core::MS);
        assert_ne!(g.m.cpu_cycles("maincpu").unwrap(), cycles);
        g.do_action(Action::LoadState(path.clone()));
        assert_eq!(g.m.cpu_cycles("maincpu").unwrap(), cycles, "the machine did not come back");
        let _ = std::fs::remove_file(&path);
    }
}

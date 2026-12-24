//! Sharp X1 parts: the sub CPU (keyboard, cassette deck, clock; its 80C49 program is
//! not available, so it is emulated at the level of its protocol), the screen (HD46505
//! CRTC, text with attributes, PCG, 640x200 graphics, palette and priority), and the
//! kanji ROM interface; for the X1turbo the screen's turbo / Z registers and the EMM.
//!
//! The screen's registers, the CG / PCG access and the sub CPU's commands follow
//! the X1/X1turbo technical book (X1-Techknow, BNN 1987), which documents them.
//! Where it is silent the Common Source Code Project's X1 (GPL, Takeda Toshiya;
//! the pseudo sub CPU and the display) and MAME's x1 driver are the reference.

use emu_core::host::{key_code, Layer, OPAQUE};
use emu_core::io::IO_HOOK;
use emu_core::memory::RegionId;
use emu_core::{BuildCtx, ClockId, Ctx, DevId, Device, KeyCode, MediaCmd, MediaInfo, MediaKind, MediaStatus, SigId, StateIo, TapeState, TapeStatus, Time, MS, SEC, US};
use std::collections::{HashMap, VecDeque};

// ====================================================================== x1_sub

const EV_PROC: u32 = 0;
const EV_OUT: u32 = 1;
const EV_REPEAT: u32 = 2;
const EV_TAPE: u32 = 3;
const EV_WIND: u32 = 4;

const DECK_EJECT: u8 = 0;
const DECK_STOP: u8 = 1;
const DECK_PLAY: u8 = 2;
const DECK_FF: u8 = 3;
const DECK_REW: u8 = 4;
const DECK_APSS_F: u8 = 5;
const DECK_APSS_R: u8 = 6;
const DECK_REC: u8 = 0x0A;

/// What a host key is on the X1 keyboard.
#[derive(Clone, Copy, PartialEq, Debug)]
enum XKey {
    /// a key with a character (its unshifted code on the JIS keyboard, letters upper case)
    Char(u8),
    /// a key whose code is fixed (RETURN, cursor keys...): (its code, with SHIFT)
    Fixed(u8, u8),
    /// ten-key pad: code with the TEN flag
    Ten(u8),
    /// function key n (0-4)
    Func(u8),
    Shift,
    Ctrl,
    Graph,
    Kana,
    Caps,
    Break,
}

/// Graphic characters for GRAPH and a key (by unshifted code), as the Common Source
/// Code Project's X1 has them; `ten`: a key of the ten-key pad. SHIFT changes nothing.
fn graph_of(code: u8, ten: bool) -> Option<u8> {
    #[rustfmt::skip]
    const LETTERS: [u8; 26] = [
        0x7F,0x84,0x82,0xEA,0xE2,0xEB,0xEC,0xED,0xE7,0xEE,0xEF,0x8E,0x86,
        0x85,0xF0,0x8D,0xE0,0xE3,0xE9,0xE4,0xE6,0x83,0xE1,0x81,0xE5,0x80];
    const TEN: [u8; 10] = [0x8F, 0x99, 0x92, 0x98, 0x95, 0x96, 0x94, 0x9A, 0x93, 0x97];
    Some(match (code, ten) {
        (b'0'..=b'9', true) => TEN[(code - b'0') as usize],
        (b'*', true) => 0x9B,
        (b'+', true) => 0x9D,
        (b'-', true) => 0x9C,
        (b'.', true) => 0x91,
        (b'/', true) => 0x9E,
        (b'=', true) => 0x90,
        (b'0', _) => 0xFA,
        (b'1'..=b'9', _) => code - b'1' + 0xF1,
        (b'A'..=b'Z', _) => LETTERS[(code - b'A') as usize],
        (b'-', _) => 0x8C,
        (b'^', _) => 0x8B,
        (b'\\', _) => 0xFB,
        (b'@', _) => 0x8A,
        (b'[', _) => 0xFC,
        (b';', _) => 0x89,
        (b':', _) => 0xFD,
        (b']', _) => 0xE8,
        (b',', _) => 0x87,
        (b'.', _) => 0x88,
        (b'/', _) => 0xFE,
        (b'_', _) => 0xFF,
        _ => return None,
    })
}

/// Kana for keys (by unshifted code): (kana, kana with SHIFT).
fn kana_of(code: u8, shift: bool) -> Option<u8> {
    #[rustfmt::skip]
    let t: &[(u8, u8, u8)] = &[
        (0x2C,0xC8,0xA4),(0x2D,0xCE,0),(0x2E,0xD9,0xA1),(0x2F,0xD2,0xA5),(0x30,0xDC,0xA6),(0x31,0xC7,0),(0x32,0xCC,0),
        (0x33,0xB1,0xA7),(0x34,0xB3,0xA9),(0x35,0xB4,0xAA),(0x36,0xB5,0xAB),(0x37,0xD4,0xAC),(0x38,0xD5,0xAD),(0x39,0xD6,0xAE),
        (0x3A,0xB9,0),(0x3B,0xDA,0),(0x40,0xDE,0),(0x41,0xC1,0),(0x42,0xBA,0),(0x43,0xBF,0),(0x44,0xBC,0),(0x45,0xB2,0xA8),
        (0x46,0xCA,0),(0x47,0xB7,0),(0x48,0xB8,0),(0x49,0xC6,0),(0x4A,0xCF,0),(0x4B,0xC9,0),(0x4C,0xD8,0),(0x4D,0xD3,0),
        (0x4E,0xD0,0),(0x4F,0xD7,0),(0x50,0xBE,0),(0x51,0xC0,0),(0x52,0xBD,0),(0x53,0xC4,0),(0x54,0xB6,0),(0x55,0xC5,0),
        (0x56,0xCB,0),(0x57,0xC3,0),(0x58,0xBB,0),(0x59,0xDD,0),(0x5A,0xC2,0xAF),(0x5B,0xDF,0xA2),(0x5C,0xB0,0),(0x5D,0xD1,0xA3),
        (0x5E,0xCD,0),(0x5F,0xDB,0),
    ];
    let e = t.iter().find(|e| e.0 == code)?;
    let k = if shift && e.2 != 0 { e.2 } else { e.1 };
    Some(k)
}

/// Kana of the X1turbo keyboard's B mode (the 50-on layout; the CSCP's tables), by
/// unshifted code: (kana, kana with SHIFT).
fn kana_b_of(code: u8, shift: bool) -> Option<u8> {
    #[rustfmt::skip]
    let t: &[(u8, u8, u8)] = &[
        (0x30,0xC9,0),(0x31,0xB1,0xA7),(0x32,0xB2,0xA8),(0x33,0xB3,0xA9),(0x34,0xB4,0xAA),(0x35,0xB5,0xAB),(0x36,0xC5,0),
        (0x37,0xC6,0),(0x38,0xC7,0),(0x39,0xC8,0),
        (0x41,0xBB,0),(0x42,0xC4,0),(0x43,0xC2,0xAF),(0x44,0xBD,0),(0x45,0xB8,0),(0x46,0xBE,0),(0x47,0xBF,0),(0x48,0xCF,0),
        (0x49,0xCC,0),(0x4A,0xD0,0),(0x4B,0xD1,0),(0x4C,0xD2,0),(0x4D,0xD5,0xAD),(0x4E,0xD4,0xAC),(0x4F,0xCD,0),(0x50,0xCE,0),
        (0x51,0xB6,0),(0x52,0xB9,0),(0x53,0xBC,0),(0x54,0xBA,0),(0x55,0xCB,0),(0x56,0xC3,0),(0x57,0xB7,0),(0x58,0xC1,0),
        (0x59,0xCA,0),(0x5A,0xC0,0),
        (0x3A,0xDE,0xB0),(0x3B,0xD3,0),(0x2C,0xD6,0xAE),(0x2D,0xD7,0),(0x2E,0xDC,0xA4),(0x2F,0xA6,0xA1),(0x40,0xDA,0),
        (0x5B,0xDB,0xA2),(0x5C,0xD9,0x20),(0x5D,0xDF,0xA3),(0x5E,0xD8,0),(0x5F,0xDD,0xA5),
    ];
    let e = t.iter().find(|e| e.0 == code)?;
    let k = if shift && e.2 != 0 { e.2 } else { e.1 };
    Some(k)
}

fn host_keys() -> HashMap<KeyCode, XKey> {
    let mut m = HashMap::new();
    let mut put = |name: &str, k: XKey| {
        if let Some(c) = key_code(name) {
            m.insert(c, k);
        }
    };
    for (i, ch) in ('A'..='Z').enumerate() {
        put(&format!("Key{}", ch), XKey::Char(0x41 + i as u8));
    }
    for d in 0..10u8 {
        put(&format!("Digit{}", d), XKey::Char(0x30 + d));
        put(&format!("Numpad{}", d), XKey::Ten(0x30 + d));
    }
    for (n, c) in [
        ("Minus", 0x2D),
        ("Equal", 0x5E),
        ("IntlYen", 0x5C),
        ("BracketLeft", 0x40),
        ("BracketRight", 0x5B),
        ("Backslash", 0x5D),
        ("Semicolon", 0x3B),
        ("Quote", 0x3A),
        ("Comma", 0x2C),
        ("Period", 0x2E),
        ("Slash", 0x2F),
        ("IntlRo", 0x5F),
        ("Space", 0x20),
    ] {
        put(n, XKey::Char(c));
    }
    for (n, c) in [
        ("Enter", 0x0D),
        ("Backspace", 0x08),
        ("Insert", 0x12),
        ("Tab", 0x09),
        ("Escape", 0x1B),
        ("ArrowRight", 0x1C),
        ("ArrowLeft", 0x1D),
        ("ArrowUp", 0x1E),
        ("ArrowDown", 0x1F),
        ("End", 0x0C),
        ("PageUp", 0xEC),
        ("PageDown", 0xEB),
        ("Help", 0xE2),
        ("PrintScreen", 0xE1),
        ("Convert", 0xE8),
    ] {
        put(n, XKey::Fixed(c, c));
    }
    // the keys INS/DEL and CLR/HOME
    put("Delete", XKey::Fixed(0x08, 0x12));
    put("Home", XKey::Fixed(0x0B, 0x0C));
    for (n, c) in [
        ("NumpadEnter", 0x0D),
        ("NumpadMultiply", 0x2A),
        ("NumpadAdd", 0x2B),
        ("NumpadComma", 0x2C),
        ("NumpadSubtract", 0x2D),
        ("NumpadDecimal", 0x2E),
        ("NumpadDivide", 0x2F),
        ("NumpadEqual", 0x3D),
    ] {
        put(n, XKey::Ten(c));
    }
    for i in 0..5u8 {
        put(&format!("F{}", i + 1), XKey::Func(i));
    }
    for n in ["ShiftLeft", "ShiftRight"] {
        put(n, XKey::Shift);
    }
    for n in ["ControlLeft", "ControlRight"] {
        put(n, XKey::Ctrl);
    }
    put("AltLeft", XKey::Graph);
    put("AltRight", XKey::Kana);
    put("KanaMode", XKey::Kana);
    put("CapsLock", XKey::Caps);
    put("Pause", XKey::Break);
    put("F10", XKey::Break);
    m
}

/// Sharp X1 sub CPU (80C49) at port 1900h, after the CSCP's pseudo sub CPU: commands
/// D0h-D7h timer set (6 bytes), D8h-DFh timer read, E3h game keys, E4h key interrupt
/// vector, E6h key data (flags, code), E7h/E8h TV control, E9h deck control, EAh deck
/// state, EBh tape sensor, ECh/EDh date set/read, EEh/EFh time set/read.
///
/// regs:    0 = data port (1900h-19FFh)
/// inputs:  cmt_out (8255 PC0: the signal written to tape)
/// outputs: int (key interrupt, vector from E4h, given on the acknowledge), obf
///          (PB5: 1 = nothing to read), ibf (PB6: 1 = a byte not yet taken), brk (PB0:
///          0 while BREAK is held), ear (PB1: the tape signal)
/// media:   "tape": .tap (X1 tape images: a 4-byte sample rate then one bit per
///          sample, MSB first; or the same after a "TAPE" header). Recording writes
///          the first kind at 48kHz.
///
/// params:  keymap (file, see machines/x1_keymap.toml; default: the same table built in),
///          turbo (the X1turbo's sub CPU: E3h answers only in the keyboard's B mode,
///          E6h gives the modifiers as they are now)
/// inputs:  mode_b (turbo: 1 = the keyboard's B mode: game keys, the 50-on kana layout)
///
/// Keys: the X1's JIS keyboard by position; ALT = GRAPH, right ALT / KANA key = カナ,
/// F1-F5, PAUSE / F10 = BREAK. In character input mode the host's characters are
/// typed as they are.
pub struct X1Sub {
    id: DevId,
    int: SigId,
    obf_out: SigId,
    ibf_out: SigId,
    brk_out: SigId,
    ear_out: SigId,
    cmt_out: SigId,
    // ---- protocol
    inbuf: u8,
    ibf: bool,
    outbuf: u8,
    obf: bool,
    cmd: u8,
    params: Vec<u8>,
    want: usize,
    resp: VecDeque<u8>,
    // ---- keyboard
    keys: HashMap<KeyCode, XKey>,
    turbo: bool,
    mode_b: SigId,
    vector: u8,
    intr: bool,
    fifo: VecDeque<u16>,
    keydata: [u8; 2],
    shift: bool,
    ctrl: bool,
    graph: bool,
    kana: bool,
    caps: bool,
    held: Vec<KeyCode>,
    /// codes of host keys typed as characters, by key
    char_held: Vec<(KeyCode, u8)>,
    repeat: Option<(KeyCode, u16)>,
    brk: bool,
    // ---- timers, TV, clock
    timers: [[u8; 6]; 8],
    tv: u8,
    rtc_offset: i64,
    // ---- cassette
    tape: Vec<u8>,
    tape_rate: u32,
    tape_name: String,
    tape_loaded: bool,
    tape_modified: bool,
    /// the erase-protect tab is broken off (EBh, and recording is refused)
    tape_protect: bool,
    deck: u8,
    eot: bool,
    /// sample position when the tape last started or stopped, and when
    pos: u64,
    moved_at: Time,
    rec_level: bool,
}

/// CMT commands that take a parameter byte (cmd -> count).
fn param_len(cmd: u8) -> usize {
    match cmd {
        0xD0..=0xD7 => 6,
        0xE4 | 0xE7 | 0xE9 => 1,
        0xEC | 0xEE => 3,
        _ => 0,
    }
}

fn bcd(v: u32) -> u8 {
    (((v / 10) % 10) << 4 | (v % 10)) as u8
}

fn from_bcd(v: u8) -> i64 {
    ((v >> 4) as i64) * 10 + (v & 15) as i64
}

/// Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + if m <= 2 { 1 } else { 0 }, m, d)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Local time (seconds since 1970 in the host's time zone).
fn host_seconds() -> i64 {
    crate::upd1990::host_unix_time() + crate::upd1990::host_utc_offset()
}

/// A keymap file: `[keys]` host key -> { char | fixed | ten | func = n } (`fixed`
/// may have a `shift = n` beside it, its code with SHIFT) or a modifier name.
fn load_keymap(bc: &BuildCtx, path: &str) -> Result<HashMap<KeyCode, XKey>, String> {
    let text = String::from_utf8(bc.load_file(path)?).map_err(|_| format!("{}: not UTF-8", path))?;
    let t: toml::Table = toml::from_str(&text).map_err(|e| format!("{}: {}", path, e))?;
    let keys = t.get("keys").and_then(|v| v.as_table()).ok_or_else(|| format!("{}: missing [keys]", path))?;
    let mut m = HashMap::new();
    for (name, v) in keys {
        let code = key_code(name).ok_or_else(|| format!("{}: unknown host key '{}'", path, name))?;
        let bad = || format!("{}: '{}': expected {{ char | fixed | ten | func = n }} or a modifier", path, name);
        let k = match v {
            toml::Value::String(s) => match s.as_str() {
                "shift" => XKey::Shift,
                "ctrl" => XKey::Ctrl,
                "graph" => XKey::Graph,
                "kana" => XKey::Kana,
                "caps" => XKey::Caps,
                "break" => XKey::Break,
                _ => return Err(bad()),
            },
            toml::Value::Table(t) => {
                let (kind, n) = t.iter().find(|(k, _)| *k != "shift").ok_or_else(bad)?;
                let n = n.as_integer().ok_or_else(bad)? as u8;
                let shift = match t.get("shift") {
                    Some(v) if kind == "fixed" => v.as_integer().ok_or_else(bad)? as u8,
                    Some(_) => return Err(bad()),
                    None => n,
                };
                match kind.as_str() {
                    "char" => XKey::Char(n),
                    "fixed" => XKey::Fixed(n, shift),
                    "ten" => XKey::Ten(n),
                    "func" if (1..=5).contains(&n) => XKey::Func(n - 1),
                    _ => return Err(bad()),
                }
            }
            _ => return Err(bad()),
        };
        m.insert(code, k);
    }
    Ok(m)
}

impl X1Sub {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        bc.w.char_input = true;
        let keys = match bc.str("keymap").map(|s| s.to_string()) {
            Some(p) => load_keymap(bc, &p)?,
            None => host_keys(),
        };
        Ok(X1Sub {
            id: bc.id,
            int: bc.output("int"),
            obf_out: bc.output("obf"),
            ibf_out: bc.output("ibf"),
            brk_out: bc.output("brk"),
            ear_out: bc.output("ear"),
            cmt_out: bc.input_listen("cmt_out", 0, 0),
            inbuf: 0,
            ibf: false,
            outbuf: 0,
            obf: true,
            cmd: 0,
            params: vec![],
            want: 0,
            resp: VecDeque::new(),
            keys,
            turbo: bc.bool("turbo", false),
            mode_b: bc.input("mode_b", 0),
            vector: 0,
            intr: false,
            fifo: VecDeque::new(),
            keydata: [0xFF, 0x00],
            shift: false,
            ctrl: false,
            graph: false,
            kana: false,
            caps: false,
            held: vec![],
            char_held: vec![],
            repeat: None,
            brk: false,
            timers: [[0; 6]; 8],
            tv: 0,
            rtc_offset: 0,
            tape: vec![],
            tape_rate: 48000,
            tape_name: String::new(),
            tape_loaded: false,
            tape_modified: false,
            tape_protect: false,
            deck: DECK_EJECT,
            eot: false,
            pos: 0,
            moved_at: 0,
            rec_level: false,
        })
    }

    fn lines(&self, ctx: &mut Ctx) {
        ctx.set_signal(self.obf_out, self.obf as u32);
        ctx.set_signal(self.ibf_out, self.ibf as u32);
        ctx.set_signal(self.int, self.intr as u32);
    }

    /// Modifier flags, active low: b4 GRAPH, b3 CAPS, b2 KANA, b1 SHIFT, b0 CTRL;
    /// b5 REP, b6 KIN, b7 TEN stay high here.
    fn flags(&self) -> u8 {
        let on = (self.ctrl as u8) | (self.shift as u8) << 1 | (self.kana as u8) << 2 | (self.caps as u8) << 3 | (self.graph as u8) << 4;
        0xE0 | (!on & 0x1F)
    }

    /// The code a character key gives with the current modifiers (0: none).
    fn translate(&self, base: u8, ctx: &Ctx) -> u8 {
        if self.kana {
            let k = if self.turbo && ctx.signal(self.mode_b) != 0 { kana_b_of(base, self.shift) } else { kana_of(base, self.shift) };
            if let Some(k) = k {
                return k;
            }
        }
        if self.graphic() {
            return graph_of(base, false).unwrap_or(0);
        }
        let letter = (0x41..=0x5A).contains(&base);
        if self.ctrl && (0x40..=0x5F).contains(&base) {
            return base - 0x40;
        }
        let mut c = if self.shift {
            match base {
                0x30 => 0x30,
                0x2C..=0x3B => base ^ 0x10,
                0x40 | 0x5B..=0x5F => base + 0x20,
                _ => base,
            }
        } else if letter {
            base + 0x20
        } else {
            base
        };
        if self.caps && letter {
            c ^= 0x20;
        }
        c
    }

    /// GRAPH counts: the kana lock and CTRL come before it.
    fn graphic(&self) -> bool {
        self.graph && !self.kana && !self.ctrl
    }

    fn push_key(&mut self, entry: u16, ctx: &mut Ctx) {
        if self.fifo.len() < 64 {
            self.fifo.push_back(entry);
        }
        self.check_key_irq(ctx);
    }

    /// A key code goes into the queue (with its flags); `repeatable` keys repeat.
    fn key_down(&mut self, key: KeyCode, code: u8, ten: bool, repeatable: bool, ctx: &mut Ctx) {
        let mut f = self.flags() & !0x40;
        if ten {
            f &= !0x80;
        }
        let entry = f as u16 | (code as u16) << 8;
        self.push_key(entry, ctx);
        ctx.cancel(self.id, EV_REPEAT);
        self.repeat = None;
        if repeatable {
            self.repeat = Some((key, entry & !0x20));
            ctx.schedule_in(self.id, EV_REPEAT, 557 * MS);
        }
    }

    fn key_up(&mut self, key: KeyCode, ctx: &mut Ctx) {
        if self.repeat.is_some_and(|r| r.0 == key) {
            self.repeat = None;
            ctx.cancel(self.id, EV_REPEAT);
        }
        self.push_key(0x00FF, ctx);
    }

    /// Raise the key interrupt when a key waits, a vector is set and nothing else is
    /// being read: the vector comes on the acknowledge, then the key data (E6h).
    fn check_key_irq(&mut self, ctx: &mut Ctx) {
        if !self.fifo.is_empty() && self.vector != 0 && !self.intr && self.resp.is_empty() && self.obf && !ctx.is_scheduled(self.id, EV_OUT) {
            self.outbuf = self.vector;
            self.intr = true;
            self.run_e6();
            self.lines(ctx);
        }
    }

    fn run_e6(&mut self) {
        if self.vector == 0 {
            while let Some(e) = self.fifo.pop_front() {
                self.keydata = [e as u8, (e >> 8) as u8];
            }
        } else if let Some(e) = self.fifo.pop_front() {
            self.keydata = [e as u8, (e >> 8) as u8];
        }
        if self.turbo {
            // the turbo reports the modifiers as they are now
            self.keydata[0] = (self.keydata[0] & !0x1F) | (self.flags() & 0x1F);
        }
        self.resp.extend(self.keydata);
    }

    fn game_keys(&self) -> [u8; 3] {
        let down = |n: &str| key_code(n).is_some_and(|k| self.held.contains(&k));
        let bits = |names: [&str; 8]| names.iter().enumerate().fold(0u8, |a, (i, n)| if down(n) { a | 0x80 >> i } else { a });
        [
            bits(["KeyQ", "KeyW", "KeyE", "KeyA", "KeyD", "KeyZ", "KeyX", "KeyC"]),
            bits(["Numpad7", "Numpad4", "Numpad1", "Numpad8", "Numpad2", "Numpad9", "Numpad6", "Numpad3"]),
            bits(["Escape", "NumpadDivide", "NumpadSubtract", "NumpadAdd", "NumpadMultiply", "Tab", "Space", "Enter"]),
        ]
    }

    fn now_secs(&self) -> i64 {
        host_seconds() + self.rtc_offset
    }

    fn execute(&mut self, ctx: &mut Ctx) {
        let p = std::mem::take(&mut self.params);
        match self.cmd {
            0xD0..=0xD7 => {
                let n = (self.cmd - 0xD0) as usize;
                self.timers[n].copy_from_slice(&p[..6]);
            }
            0xD8..=0xDF => {
                let n = (self.cmd - 0xD8) as usize;
                self.resp.extend(self.timers[n]);
            }
            // game keys: on the turbo only in the keyboard's B mode
            0xE3 if self.turbo && ctx.signal(self.mode_b) == 0 => self.resp.extend([0, 0, 0]),
            0xE3 => self.resp.extend(self.game_keys()),
            0xE4 => {
                self.vector = p[0];
                // queued keys are taken now
                self.intr = false;
                while let Some(e) = self.fifo.pop_front() {
                    self.keydata = [e as u8, (e >> 8) as u8];
                }
            }
            0xE6 => self.run_e6(),
            0xE7 => self.tv = p[0],
            0xE8 => self.resp.push_back(self.tv),
            0xE9 => self.deck_command(p[0], ctx),
            0xEA => self.resp.push_back(self.deck),
            0xEB => {
                let v = (!self.eot) as u8 | (self.tape_loaded as u8) << 1 | ((self.tape_loaded && !self.tape_protect) as u8) << 2;
                self.resp.push_back(v);
            }
            0xEC => {
                // date: year (BCD), month << 4 | weekday, day (BCD)
                let t = self.now_secs();
                let (sod, days) = (t.rem_euclid(86400), t.div_euclid(86400));
                let (y, m, d) = civil(days);
                let year = from_bcd(p[0]);
                let ny = if year < 80 { 2000 + year } else { 1900 + year };
                let nm = ((p[1] >> 4) as u32).clamp(1, 12);
                let nd = if p[2] == 0 { d } else { from_bcd(p[2]).clamp(1, 31) as u32 };
                let _ = (y, m);
                let target = days_from_civil(ny, nm, nd) * 86400 + sod;
                self.rtc_offset += target - t;
            }
            0xED => {
                let t = self.now_secs();
                let days = t.div_euclid(86400);
                let (y, m, d) = civil(days);
                let wday = ((days + 4).rem_euclid(7)) as u8;
                self.resp.extend([bcd((y % 100) as u32), (m as u8) << 4 | wday, bcd(d)]);
            }
            0xEE => {
                let t = self.now_secs();
                let days = t.div_euclid(86400);
                let target = days * 86400 + from_bcd(p[0]) * 3600 + from_bcd(p[1] & 0x7F) * 60 + from_bcd(p[2] & 0x7F);
                self.rtc_offset += target - t;
            }
            0xEF => {
                let s = self.now_secs().rem_euclid(86400) as u32;
                self.resp.extend([bcd(s / 3600), bcd(s / 60 % 60), bcd(s % 60)]);
            }
            _ => {}
        }
    }

    /// Move the next response byte to the port after a short while.
    fn pump(&mut self, ctx: &mut Ctx) {
        if self.obf && !self.resp.is_empty() && !ctx.is_scheduled(self.id, EV_OUT) {
            ctx.schedule_in(self.id, EV_OUT, 40 * US);
        }
    }

    // ---- cassette

    fn samples_per(&self) -> f64 {
        self.tape_rate.max(1) as f64 / SEC as f64
    }

    fn moving(&self) -> bool {
        matches!(self.deck, DECK_PLAY | DECK_REC)
    }

    /// The tape position (samples) now.
    fn position(&self, ctx: &Ctx) -> u64 {
        if self.moving() {
            self.pos + ((ctx.now() - self.moved_at) as f64 * self.samples_per()) as u64
        } else {
            self.pos
        }
    }

    fn total(&self) -> u64 {
        self.tape.len() as u64 * 8
    }

    fn bit(&self, i: u64) -> bool {
        self.tape.get((i / 8) as usize).is_some_and(|b| b & (0x80 >> (i % 8)) != 0)
    }

    fn set_bit(&mut self, i: u64, v: bool) {
        let at = (i / 8) as usize;
        if at >= self.tape.len() {
            self.tape.resize(at + 1, 0);
        }
        let m = 0x80 >> (i % 8);
        if v {
            self.tape[at] |= m;
        } else {
            self.tape[at] &= !m;
        }
    }

    /// Stop the tape where it is now.
    fn halt(&mut self, ctx: &mut Ctx) {
        if self.deck == DECK_REC {
            self.record_until(ctx);
        }
        self.pos = self.position(ctx).min(self.total());
        self.moved_at = ctx.now();
        ctx.cancel(self.id, EV_TAPE);
    }

    /// Recording: write the current level up to now.
    fn record_until(&mut self, ctx: &Ctx) {
        let to = self.position(ctx);
        let lvl = self.rec_level;
        for i in self.pos..to {
            self.set_bit(i, lvl);
        }
        self.pos = to;
        self.moved_at = ctx.now();
        self.tape_modified = true;
    }

    /// Playing: output the level at the position and wait for the next change.
    fn play_step(&mut self, ctx: &mut Ctx) {
        ctx.cancel(self.id, EV_TAPE);
        let p = self.position(ctx);
        let total = self.total();
        if p >= total {
            self.eot = true;
            ctx.set_signal(self.ear_out, 0);
            return;
        }
        let lvl = self.bit(p);
        ctx.set_signal(self.ear_out, lvl as u32);
        // the next sample with the other level
        let mut i = p + 1;
        while i < total {
            let b = self.tape[(i / 8) as usize];
            if i % 8 == 0 && ((lvl && b == 0xFF) || (!lvl && b == 0)) {
                i += 8;
                continue;
            }
            if self.bit(i) != lvl {
                break;
            }
            i += 1;
        }
        let dt = ((i - p) as f64 / self.samples_per()) as u64;
        ctx.schedule_in(self.id, EV_TAPE, dt.max(1));
    }

    /// A gap of at least half a second with no change, after (or before) the position.
    fn find_gap(&self, from: u64, forward: bool) -> u64 {
        let gap = self.tape_rate as u64 / 2;
        let total = self.total();
        let mut i = from;
        let mut run = 0u64;
        let mut last = self.bit(i.min(total.saturating_sub(1)));
        loop {
            if forward {
                if i + 1 >= total {
                    return total;
                }
                i += 1;
            } else {
                if i == 0 {
                    return 0;
                }
                i -= 1;
            }
            let b = self.bit(i);
            if b == last {
                run += 1;
                if run >= gap {
                    return i;
                }
            } else {
                run = 0;
                last = b;
            }
        }
    }

    fn deck_command(&mut self, c: u8, ctx: &mut Ctx) {
        if c == self.deck {
            return;
        }
        self.halt(ctx);
        ctx.cancel(self.id, EV_WIND);
        if !self.tape_loaded {
            self.deck = DECK_EJECT;
            return;
        }
        match c {
            DECK_EJECT | DECK_STOP => self.deck = DECK_STOP,
            DECK_PLAY => {
                self.deck = DECK_PLAY;
                self.eot = self.pos >= self.total();
                self.moved_at = ctx.now();
                self.play_step(ctx);
            }
            DECK_REC => {
                self.deck = DECK_REC;
                self.eot = false;
                self.moved_at = ctx.now();
                self.rec_level = ctx.signal(self.cmt_out) & 1 != 0;
            }
            DECK_FF | DECK_REW | DECK_APSS_F | DECK_APSS_R => {
                self.deck = c;
                // winding takes a moment; then the deck stops there
                ctx.schedule_in(self.id, EV_WIND, 300 * MS);
            }
            _ => self.deck = DECK_STOP,
        }
        if self.deck != DECK_PLAY {
            ctx.set_signal(self.ear_out, 0);
        }
    }

    fn tap_image(&self) -> Vec<u8> {
        let mut out = self.tape_rate.to_le_bytes().to_vec();
        out.extend_from_slice(&self.tape);
        out
    }
}

impl Device for X1Sub {
    fn reset(&mut self, ctx: &mut Ctx) {
        for t in [EV_PROC, EV_OUT, EV_REPEAT] {
            ctx.cancel(self.id, t);
        }
        self.ibf = false;
        self.obf = true;
        self.cmd = 0;
        self.want = 0;
        self.params.clear();
        self.resp.clear();
        self.vector = 0;
        self.intr = false;
        self.fifo.clear();
        self.keydata = [0xFF, 0x00];
        self.repeat = None;
        self.timers = [[0; 6]; 8];
        self.brk = false;
        ctx.set_signal(self.brk_out, 1);
        self.lines(ctx);
    }
    fn io_regs(&self) -> u32 {
        1
    }
    fn io_read(&mut self, _reg: u32, ctx: &mut Ctx) -> u8 {
        let v = self.outbuf;
        self.obf = true;
        self.intr = false;
        self.lines(ctx);
        self.pump(ctx);
        if self.resp.is_empty() {
            self.check_key_irq(ctx);
        }
        v
    }
    fn io_write(&mut self, _reg: u32, v: u8, ctx: &mut Ctx) {
        self.inbuf = v;
        self.ibf = true;
        self.lines(ctx);
        ctx.cancel(self.id, EV_PROC);
        ctx.schedule_in(self.id, EV_PROC, 40 * US);
    }
    fn int_ack(&mut self, ctx: &mut Ctx) -> u8 {
        // the vector is on the port: taking it is a read
        self.io_read(0, ctx)
    }
    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        match tag {
            EV_PROC => {
                if !self.ibf {
                    return;
                }
                self.ibf = false;
                let v = self.inbuf;
                if self.want > 0 {
                    self.params.push(v);
                    self.want -= 1;
                    if self.want == 0 {
                        self.execute(ctx);
                    }
                } else {
                    self.cmd = v;
                    self.resp.clear();
                    self.params.clear();
                    self.want = param_len(v);
                    if self.want == 0 {
                        self.execute(ctx);
                    }
                }
                self.lines(ctx);
                self.pump(ctx);
            }
            EV_OUT => {
                if self.obf {
                    if let Some(b) = self.resp.pop_front() {
                        self.outbuf = b;
                        self.obf = false;
                        self.lines(ctx);
                    }
                }
            }
            EV_REPEAT => {
                if let Some((_, e)) = self.repeat {
                    self.push_key(e, ctx);
                    ctx.schedule_in(self.id, EV_REPEAT, 61 * MS);
                }
            }
            EV_TAPE => {
                if self.deck == DECK_PLAY {
                    self.play_step(ctx);
                }
            }
            EV_WIND => {
                let p = self.pos;
                self.pos = match self.deck {
                    DECK_FF => self.total(),
                    DECK_REW => 0,
                    DECK_APSS_F => self.find_gap(p, true),
                    _ => self.find_gap(p, false),
                };
                self.eot = self.pos >= self.total();
                self.deck = DECK_STOP;
            }
            _ => {}
        }
    }
    fn on_signal(&mut self, _input: u32, value: u32, ctx: &mut Ctx) {
        if self.deck == DECK_REC {
            self.record_until(ctx);
        }
        self.rec_level = value & 1 != 0;
    }
    fn release_keys(&mut self) {
        self.held.clear();
        self.char_held.clear();
        self.shift = false;
        self.ctrl = false;
        self.graph = false;
    }

    fn key_event(&mut self, key: KeyCode, down: bool, ctx: &mut Ctx) -> bool {
        let Some(&k) = self.keys.get(&key) else { return false };
        if down {
            if !self.held.contains(&key) {
                self.held.push(key);
            }
        } else {
            self.held.retain(|h| *h != key);
        }
        match k {
            XKey::Shift | XKey::Ctrl | XKey::Graph => {
                let v = match k {
                    XKey::Shift => &mut self.shift,
                    XKey::Ctrl => &mut self.ctrl,
                    _ => &mut self.graph,
                };
                // both SHIFT keys: held while either is
                *v = down || self.held.iter().any(|h| self.keys.get(h) == Some(&k));
                self.push_key(self.flags() as u16, ctx);
            }
            XKey::Kana | XKey::Caps => {
                if down {
                    if k == XKey::Kana {
                        self.kana = !self.kana;
                    } else {
                        self.caps = !self.caps;
                    }
                    self.push_key(self.flags() as u16, ctx);
                }
            }
            XKey::Break => {
                self.brk = down;
                ctx.set_signal(self.brk_out, (!down) as u32);
                if down {
                    self.key_down(key, 0x03, false, false, ctx);
                } else {
                    self.key_up(key, ctx);
                }
            }
            _ if !down => self.key_up(key, ctx),
            XKey::Char(base) => {
                let c = self.translate(base, ctx);
                if c != 0 || !self.graphic() {
                    self.key_down(key, c, false, true, ctx);
                }
            }
            XKey::Fixed(c, s) => self.key_down(key, if self.shift { s } else { c }, false, true, ctx),
            XKey::Ten(c) => {
                let g = if self.graphic() { graph_of(c, true) } else { Some(c) };
                if let Some(c) = g {
                    self.key_down(key, c, true, true, ctx);
                }
            }
            XKey::Func(n) => {
                let c = 0x71 + n + if self.shift { 5 } else { 0 };
                self.key_down(key, c, true, false, ctx);
            }
        }
        true
    }
    fn char_event(&mut self, key: KeyCode, ch: Option<char>, down: bool, ctx: &mut Ctx) -> bool {
        if down {
            // the sub CPU sends codes: type the host's character, unless the X1's own
            // modifiers make something else of the key
            let Some(c) = ch.filter(|c| (' '..='~').contains(c)) else { return false };
            if self.kana || self.ctrl || self.graph {
                return false;
            }
            let c = match c {
                '\\' => 0x5C,
                c => c as u8,
            };
            if !self.held.contains(&key) {
                self.held.push(key);
            }
            self.char_held.push((key, c));
            self.key_down(key, c, false, true, ctx);
            true
        } else if let Some(i) = self.char_held.iter().position(|(k, _)| *k == key) {
            self.char_held.swap_remove(i);
            self.held.retain(|h| *h != key);
            self.key_up(key, ctx);
            true
        } else {
            false
        }
    }

    // ---- cassette
    fn media_slots(&self) -> Vec<String> {
        vec!["tape".into()]
    }
    fn media_info(&self, _slot: usize) -> MediaInfo {
        MediaInfo { kind: MediaKind::Tape, label: "Cassette".into(), extensions: vec!["tap".into()] }
    }
    fn media_insert(&mut self, _slot: usize, data: Vec<u8>, name: &str, ctx: &mut Ctx) -> Result<(), String> {
        if data.len() < 5 {
            return Err("not an X1 tape image".into());
        }
        let (rate, body) = if &data[..4] == b"TAPE" {
            if data.len() < 0x28 || data[0x1B] != 0x01 {
                return Err("unsupported TAPE header".into());
            }
            (u32::from_le_bytes([data[0x1C], data[0x1D], data[0x1E], data[0x1F]]), &data[0x28..])
        } else {
            (u32::from_le_bytes([data[0], data[1], data[2], data[3]]), &data[4..])
        };
        if !(4000..=200_000).contains(&rate) {
            return Err(format!("not an X1 tape image (sample rate {})", rate));
        }
        self.halt(ctx);
        self.tape = body.to_vec();
        self.tape_rate = rate;
        self.tape_name = name.to_string();
        self.tape_loaded = true;
        self.tape_modified = false;
        self.pos = 0;
        self.eot = false;
        self.deck = DECK_STOP;
        Ok(())
    }
    fn media_eject(&mut self, slot: usize, ctx: &mut Ctx) -> Option<Vec<u8>> {
        self.halt(ctx);
        let out = if self.tape_modified { self.media_save(slot) } else { None };
        self.tape.clear();
        self.tape_name.clear();
        self.tape_loaded = false;
        self.tape_modified = false;
        self.deck = DECK_EJECT;
        self.pos = 0;
        out
    }
    fn media_saved(&mut self, _slot: usize) {
        self.tape_modified = false;
    }
    fn media_save(&self, _slot: usize) -> Option<Vec<u8>> {
        if self.tape_loaded { Some(self.tap_image()) } else { None }
    }
    fn media_status(&self, _slot: usize) -> MediaStatus {
        let secs = |n: u64| n as f64 / self.tape_rate.max(1) as f64;
        MediaStatus {
            loaded: self.tape_loaded,
            name: self.tape_name.clone(),
            modified: self.tape_modified,
            write_protected: self.tape_protect,
            tape: Some(TapeStatus {
                state: match self.deck {
                    DECK_REC => TapeState::Recording,
                    DECK_PLAY => TapeState::Playing,
                    _ => TapeState::Stopped,
                },
                moving: self.moving() && !self.eot,
                position_s: secs(self.pos),
                length_s: secs(self.total()),
            }),
            ..Default::default()
        }
    }
    fn media_command(&mut self, _slot: usize, cmd: MediaCmd, ctx: &mut Ctx) -> Result<(), String> {
        match cmd {
            MediaCmd::Rewind => {
                self.halt(ctx);
                self.pos = 0;
                self.eot = false;
                if self.deck == DECK_PLAY {
                    self.play_step(ctx);
                }
            }
            // the computer runs the deck itself (sub CPU commands)
            MediaCmd::Play | MediaCmd::Stop => {}
            MediaCmd::WriteProtect(on) => self.tape_protect = on,
            MediaCmd::Record | MediaCmd::NewBlank => {
                if !self.tape_loaded || cmd == MediaCmd::NewBlank {
                    self.halt(ctx);
                    self.tape.clear();
                    self.tape_rate = 48000;
                    self.tape_name.clear();
                    self.tape_loaded = true;
                    self.tape_modified = false;
                    self.pos = 0;
                    self.deck = DECK_STOP;
                }
            }
            _ => return Err("not supported by a cassette deck".into()),
        }
        Ok(())
    }
    fn debug_state(&self) -> String {
        format!(
            "cmd={:02X} want={} resp={} obf={} ibf={} vec={:02X} intr={} fifo={} deck={:X} pos={}/{} eot={}",
            self.cmd,
            self.want,
            self.resp.len(),
            self.obf,
            self.ibf,
            self.vector,
            self.intr,
            self.fifo.len(),
            self.deck,
            self.pos,
            self.total(),
            self.eot
        )
    }

    /// The protocol, keyboard and deck state. The tape image itself is not part
    /// of a snapshot (it is the medium, not the machine), but where the head
    /// stands on it is.
    /// The clock runs on when the computer is off (the offset from the host's).
    fn battery(&mut self, s: &mut StateIo) {
        s.f(&mut self.rtc_offset);
    }
    fn battery_label(&self) -> [&'static str; 2] {
        ["Clock", "時計"]
    }

    fn query(&self, key: &str) -> Option<i64> {
        // the locked keys: CAPS, カナ
        (key == "lamps").then_some(self.caps as i64 | (self.kana as i64) << 1)
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.inbuf);
        s.f(&mut self.ibf);
        s.f(&mut self.outbuf);
        s.f(&mut self.obf);
        s.f(&mut self.cmd);
        s.f(&mut self.params);
        s.f(&mut self.want);
        s.f(&mut self.resp);
        s.f(&mut self.vector);
        s.f(&mut self.intr);
        s.f(&mut self.fifo);
        s.f(&mut self.keydata);
        s.f(&mut self.shift);
        s.f(&mut self.ctrl);
        s.f(&mut self.graph);
        s.f(&mut self.kana);
        s.f(&mut self.caps);
        s.f(&mut self.brk);
        s.f(&mut self.timers);
        s.f(&mut self.tv);
        s.f(&mut self.rtc_offset);
        s.f(&mut self.deck);
        s.f(&mut self.eot);
        s.f(&mut self.tape_protect);
        s.f(&mut self.pos);
        s.f(&mut self.moved_at);
        s.f(&mut self.rec_level);
    }
}

// ====================================================================== x1_video

const EV_FRAME: u32 = 0;
const EV_DISP_END: u32 = 1;
const EV_VS_START: u32 = 2;
const EV_VS_END: u32 = 3;

/// Digital RGB for colour 0-7 (bit 0 blue, 1 red, 2 green).
fn rgb8(c: u32) -> u32 {
    OPAQUE | if c & 2 != 0 { 0xFF0000 } else { 0 } | if c & 4 != 0 { 0x00FF00 } else { 0 } | if c & 1 != 0 { 0x0000FF } else { 0 }
}

/// Sharp X1 screen: the HD46505 CRTC (1800h address / 1801h data), text and
/// attribute VRAM (3000h / 2000h, 2KB each), the PCG (1500h-17FFh: blue, red, green
/// planes, reached at the character the beam is on, 1400h: the CG ROM there), the
/// graphic VRAM (4000h-FFFFh: blue, red, green 16KB planes), the palette (1000h,
/// 1100h, 1200h: for graphic colour n, bit n of each gives that gun) and the priority
/// register (1300h: bit n = 1 puts graphic colour n over the text). Draws 640x400
/// (each line twice).
///
/// regs:    the I/O address (bind 1000h-18FFh and 2000h-FFFFh with `reg` = base;
///          turbo: also 1FB0h-1FEFh);
///          IO_HOOK | address: the simultaneous graphics write (see `dam`)
/// params:  font (the 2KB CG ROM)
///          turbo = true (X1turbo), after the CSCP's X1turbo:
///            * a frame of more than 400 rasters (24kHz, set in the CRTC) is drawn
///              one raster a line (400 lines), otherwise each raster twice
///            * 1FD0h, the screen control port (write only): bit 0 high resolution
///              (400 lines; the dot clock is 1.5 times as fast), bit 1 = 0 in high
///              resolution: 400 dots, even rasters from graphic page 0 and odd ones
///              from page 1 (1: 200 dots, each raster twice); bit 2 the 12 (10) row
///              text modes, which with bit 0 also choose the 16-raster font
///              (`ank16`) and graphics in 16 bands of 1KB; bit 3 the graphic page
///              shown; bit 4 the page the CPU reaches at 4000h-FFFFh (two 48KB
///              pages; `gvram_pages = 1` for a model without the second); bit 5 the
///              high-speed CG / PCG access mode (see `pcg_target`), where the CPU
///              waits for the blank (`cpu`, `clock`); bit 6 the font the high-speed
///              mode reaches in the CG ROM (0: 8x8, 1: 8x16); bit 7 the underline
///              (20 / 10 row) modes: no graphics
///            * 1FE0h: black clip (bit 3 + bits 2-0: that text colour is black;
///              bit 4 / 5: graphic colour 0 / 1 is black)
///            * 3800h-3FFFh kanji VRAM: bit 7 the cell is kanji (bits 4-0 and the text
///              byte: the kanji ROM code, `kanji` = FNT1616.X1), bit 6 its right half,
///              bit 5 underline (in KSEN mode, in graphic colour 1); with the PCG
///              attribute, bit 7 or 4 makes two PCG characters one 16-line glyph
///          z = true (X1turbo Z): 1FB0h (bit 7: the analog palette), 1FB8h-1FBFh
///            text palette (--GGRRBB), 1FC0h-1FC5h (kept; 1FC5h bit 7 lets
///            1000h-12FFh reach the 4096-colour table: index = (address & FFh) << 4 |
///            data >> 4, address bits 9-8 the gun (blue, red, green), data bits 3-0
///            its level). With the analog palette on, graphic colour (b, r, g) shows
///            table entry g*F00h + r*0F0h + b*00Fh (the 8-colour modes; the 64- and
///            4096-colour modes are not drawn)
/// inputs:  pc (8255 port C output: bit 6 = 1 the 40-column dot clock, bit 5 going
///          1 -> 0 starts the simultaneous write mode)
/// outputs: vdisp (1 while lines are displayed), vsync, dam (1 while every I/O write
///          goes to the graphic VRAM: 0000h-3FFFh all planes, 4000h- red and green,
///          8000h- blue and green, C000h- blue and red; any I/O read ends it)
pub struct X1Video {
    id: DevId,
    font: RegionId,
    pc: SigId,
    vdisp: SigId,
    vsync: SigId,
    dam_out: SigId,
    text: Vec<u8>,
    attr: Vec<u8>,
    pcg: Vec<u8>,
    gv: Vec<u8>,
    crtc: [u8; 18],
    crtc_addr: usize,
    pal: [u8; 3],
    pri: u8,
    dam: bool,
    pc_last: u32,
    frame_start: Time,
    line_time: Time,
    frames: u64,
    turbo: bool,
    z: bool,
    kanji: Option<RegionId>,
    ank16: Option<RegionId>,
    /// kanji VRAM (turbo)
    kv: Vec<u8>,
    pages: usize,
    /// 1FD0h, 1FE0h, 1FC0h-1FC5h, 1FB0h, 1FB8h-1FBFh
    scrn: u8,
    blackclip: u8,
    zregs: [u8; 6],
    zpal: u8,
    txt_pal: [u8; 8],
    /// 4096-colour table: (blue, red, green) levels 0-15
    pal4096: Vec<[u8; 3]>,
    /// the CPU held in the high-speed PCG mode, and its clock
    cpu: Option<(DevId, ClockId)>,
}

impl X1Video {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let turbo = bc.bool("turbo", false) || bc.bool("z", false);
        let pages = if turbo { bc.int("gvram_pages", 2).clamp(1, 2) as usize } else { 1 };
        let cpu = match bc.device("cpu")? {
            Some(d) => Some((d, bc.clock()?)),
            None => None,
        };
        Ok(X1Video {
            cpu,
            turbo,
            z: bc.bool("z", false),
            kanji: bc.region_opt("kanji")?,
            ank16: bc.region_opt("ank16")?,
            kv: vec![0; 0x800],
            pages,
            scrn: 0,
            blackclip: 0,
            zregs: [0; 6],
            zpal: 0,
            txt_pal: [0; 8],
            pal4096: vec![[0; 3]; 4096],
            id: bc.id,
            font: bc.region("font")?,
            pc: bc.input_listen("pc", 0, 0),
            vdisp: bc.output("vdisp"),
            vsync: bc.output("vsync"),
            dam_out: bc.output("dam"),
            text: vec![0x20; 0x800],
            attr: vec![7; 0x800],
            pcg: vec![0; 0x1800],
            gv: vec![0; 0xC000 * pages],
            crtc: [0x6F, 0x50, 0x59, 0x38, 0x1F, 0x06, 0x19, 0x1C, 0, 0x07, 0, 0, 0, 0, 0, 0, 0, 0],
            crtc_addr: 0,
            pal: [0xAA, 0xCC, 0xF0],
            pri: 0,
            dam: false,
            pc_last: 0,
            frame_start: 0,
            line_time: 63 * US,
            frames: 0,
        })
    }

    fn rasters(&self) -> u32 {
        (self.crtc[9] as u32 & 0x1F) + 1
    }
    fn cols(&self) -> u32 {
        (self.crtc[1] as u32).clamp(1, 80)
    }
    fn start(&self) -> u32 {
        ((self.crtc[12] as u32 & 0x3F) << 8) | self.crtc[13] as u32
    }

    /// High resolution (turbo): a frame of more than 400 rasters, one per line.
    fn hireso(&self) -> bool {
        let total = ((self.crtc[4] as u32 & 0x7F) + 1) * self.rasters() + (self.crtc[5] as u32 & 0x1F);
        self.turbo && total > 400
    }
    /// 1FD0h bits 2 / 0: 16-raster characters
    fn font16(&self) -> bool {
        self.turbo && self.scrn & 5 != 0
    }
    /// Where the CPU's / the display's graphic page starts.
    fn cpu_page(&self) -> usize {
        if self.pages == 2 && self.scrn & 0x10 != 0 {
            0xC000
        } else {
            0
        }
    }
    fn disp_page(&self) -> usize {
        if self.pages == 2 && self.scrn & 0x08 != 0 {
            0xC000
        } else {
            0
        }
    }
    fn analog(&self) -> bool {
        self.z && self.zpal & 0x80 != 0
    }

    /// Line time and the frame's lines: (total, displayed, vsync start, vsync lines).
    fn timing(&mut self, ctx: &Ctx) -> (u32, u32, u32, u32) {
        let wide = ctx.signal(self.pc) & 0x40 != 0;
        // 24kHz (turbo): the dot clock is 1.5 times as fast
        let div = match (self.turbo && self.scrn & 1 != 0, wide) {
            (false, true) => 48.0,
            (false, false) => 24.0,
            (true, true) => 32.0,
            (true, false) => 16.0,
        };
        let char_clock = 42_954_545.0 / div;
        let chars = (self.crtc[0] as f64 + 1.0).max(16.0);
        self.line_time = (chars / char_clock * SEC as f64) as Time;
        let r = self.rasters();
        let total = ((self.crtc[4] as u32 & 0x7F) + 1) * r + (self.crtc[5] as u32 & 0x1F);
        let total = total.clamp(64, 1024);
        let disp = ((self.crtc[6] as u32 & 0x7F) * r).min(total);
        let vs = ((self.crtc[7] as u32 & 0x7F) * r).min(total - 1);
        let vlen = match self.crtc[3] >> 4 {
            0 => 16,
            n => n as u32,
        };
        (total, disp, vs, vlen)
    }

    fn start_frame(&mut self, ctx: &mut Ctx) {
        let (total, disp, vs, vlen) = self.timing(ctx);
        let lt = self.line_time;
        self.frame_start = ctx.now();
        ctx.set_signal(self.vdisp, (disp > 0) as u32);
        for t in [EV_DISP_END, EV_VS_START, EV_VS_END] {
            ctx.cancel(self.id, t);
        }
        ctx.schedule_in(self.id, EV_DISP_END, lt * disp.max(1) as u64);
        ctx.schedule_in(self.id, EV_VS_START, lt * vs as u64);
        ctx.schedule_in(self.id, EV_VS_END, lt * (vs + vlen).min(total - 1) as u64);
        ctx.schedule_in(self.id, EV_FRAME, lt * total as u64);
        self.frames += 1;
    }

    /// The character (code, line) the beam is on now (PCG / CG ROM accesses).
    fn beam_cell(&self, ctx: &Ctx) -> (usize, usize) {
        let t = ctx.now().saturating_sub(self.frame_start);
        let lt = self.line_time.max(1);
        let line = (t / lt) as u32;
        let htotal = self.crtc[0] as u64 + 1;
        let h = ((t % lt) * htotal / lt) as u32;
        let r = self.rasters();
        let addr = ((self.start() + h + self.cols() * (line / r)) & 0x7FF) as usize;
        let mut code = self.text[addr] as usize;
        let mut l = line % r;
        if self.turbo {
            // a kanji cell: its two PCG characters by raster; 16-raster characters
            if self.kv[addr] & 0x80 != 0 {
                code = (code & 0xFE) | (l as usize & 1);
            }
            if self.font16() {
                l >>= 1;
            }
        }
        (code, (l & 7) as usize)
    }

    /// The high-speed PCG mode (turbo, 1FD0h bit 5).
    fn fast_pcg(&self) -> bool {
        self.turbo && self.scrn & 0x20 != 0
    }

    /// The text cell the high-speed mode reaches. When the blank arrives the
    /// hardware swings all three text V-RAM addresses to their last byte (text
    /// 37FFh, kanji text 3FFFh, attribute 27FFh), so the three bytes there are
    /// what says which font and which character the access is for.
    const FAST_CELL: usize = 0x7FF;

    /// The PCG character and line an access to `port` (15xxh-17xxh) reaches.
    fn pcg_target(&self, port: u32, ctx: &mut Ctx) -> (usize, usize) {
        if self.fast_pcg() {
            self.wait_blank(ctx);
            let a = Self::FAST_CELL;
            let port = port as usize;
            if self.kv[a] & 0x90 != 0 {
                // 外字: one glyph out of two PCG characters, sixteen lines. Bit 3
                // of the address picks the half and bits 2-0 the line in it.
                ((self.text[a] as usize & 0xFE) | (port >> 3 & 1), port & 7)
            } else {
                // a character: bit 0 of the address is not wired, so the same
                // line answers at an even address and the odd one after it
                (self.text[a] as usize, port >> 1 & 7)
            }
        } else {
            self.beam_cell(ctx)
        }
    }

    /// A read of the CG ROM window (14xxh).
    fn cg_read(&self, port: u32, ctx: &mut Ctx) -> u8 {
        if !self.fast_pcg() {
            let (code, line) = self.beam_cell(ctx);
            return ctx.w.mem.region(self.font).get(code * 8 + line).copied().unwrap_or(0xFF);
        }
        self.wait_blank(ctx);
        let a = Self::FAST_CELL;
        let (code, kv) = (self.text[a] as usize, self.kv[a]);
        let row = port as usize & 15;
        let mem = &ctx.w.mem;
        if kv & 0x80 != 0 {
            match x1t_kanji_locate((kv as u16 & 0x1F) << 8 | code as u16) {
                (true, off) => self.ank16.and_then(|r| mem.region(r).get(off + row).copied()).unwrap_or(0),
                (false, usize::MAX) => 0,
                (false, off) => self.kanji.and_then(|r| mem.region(r).get(off + row * 2 + (kv >> 6 & 1) as usize).copied()).unwrap_or(0),
            }
        } else if self.scrn & 0x40 != 0 {
            self.ank16.and_then(|r| mem.region(r).get(code * 16 + row).copied()).unwrap_or(0)
        } else {
            mem.region(self.font).get(code * 8 + ((port as usize >> 1) & 7)).copied().unwrap_or(0)
        }
    }

    /// Hold the CPU until the beam leaves the displayed part of the line.
    fn wait_blank(&self, ctx: &mut Ctx) {
        let Some((cpu, clock)) = self.cpu else { return };
        let t = ctx.now().saturating_sub(self.frame_start);
        let lt = self.line_time.max(1);
        let line = (t / lt) as u32;
        if line >= (self.crtc[6] as u32 & 0x7F) * self.rasters() {
            return;
        }
        let disp_end = lt * self.cols() as u64 / (self.crtc[0] as u64 + 1);
        let pos = t % lt;
        if pos < disp_end {
            let cycles = ctx.clock_freq(clock).time_to_cycles_ceil(disp_end - pos);
            ctx.stall_cpu(cpu, cycles);
        }
    }

    fn gv_write(&mut self, port: u32, v: u8) {
        let a = (port & 0x3FFF) as usize + self.cpu_page();
        let planes: &[usize] = match port >> 14 {
            0 => &[0, 1, 2],
            1 => &[1, 2],
            2 => &[0, 2],
            _ => &[0, 1],
        };
        for p in planes {
            self.gv[p * 0x4000 + a] = v;
        }
    }

    /// A write to 1000h-12FFh in the analog palette mode (Z).
    fn pal4096_write(&mut self, reg: u32, v: u8) {
        let mut i = ((reg as usize & 0xFF) << 4) | (v as usize >> 4);
        // 1FB0h bit 4 clear: the 64-colour table (2 bits a gun, mirrored)
        if self.zpal & 0x10 == 0 {
            i &= 0xCCC;
            i |= i >> 2;
        }
        let gun = (reg as usize >> 8) & 3;
        if gun < 3 {
            self.pal4096[i][gun] = v & 15;
        }
    }

    /// Text colour k (0-7) as RGB.
    fn text_rgb(&self, k: usize) -> u32 {
        if self.analog() {
            let v = self.txt_pal[k] as u32;
            let x = |n: u32| (n & 3) * 85;
            OPAQUE | x(v >> 2) << 16 | x(v >> 4) << 8 | x(v)
        } else {
            rgb8(k as u32)
        }
    }

    /// Graphic colour (bit 0 blue, 1 red, 2 green) as RGB.
    fn graphic_rgb(&self, k: usize) -> u32 {
        if self.analog() {
            let i = if k & 4 != 0 { 0xF00 } else { 0 } | if k & 2 != 0 { 0x0F0 } else { 0 } | if k & 1 != 0 { 0x00F } else { 0 };
            let [b, r, g] = self.pal4096[i];
            OPAQUE | (r as u32 * 17) << 16 | (g as u32 * 17) << 8 | (b as u32 * 17)
        } else {
            let b = (self.pal[0] >> k) & 1;
            let rr = (self.pal[1] >> k) & 1;
            let g = (self.pal[2] >> k) & 1;
            rgb8((b | rr << 1 | g << 2) as u32)
        }
    }

    fn set_dam(&mut self, on: bool, ctx: &mut Ctx) {
        self.dam = on;
        ctx.set_signal(self.dam_out, on as u32);
    }
}

impl Device for X1Video {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.scrn = 0;
        self.blackclip = 0;
        self.zpal = 0;
        self.zregs = [0; 6];
        self.set_dam(false, ctx);
        self.pc_last = ctx.signal(self.pc);
        ctx.cancel(self.id, EV_FRAME);
        self.start_frame(ctx);
    }
    fn io_regs(&self) -> u32 {
        0x10000
    }
    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        if reg & IO_HOOK != 0 {
            self.set_dam(false, ctx);
            return 0xFF;
        }
        match reg {
            0x1400..=0x14FF => self.cg_read(reg, ctx),
            0x1500..=0x17FF => {
                let (code, line) = self.pcg_target(reg, ctx);
                self.pcg[((reg as usize >> 8) - 0x15) * 0x800 + code * 8 + line]
            }
            0x2000..=0x2FFF => self.attr[reg as usize & 0x7FF],
            0x3800..=0x3FFF if self.turbo => self.kv[reg as usize & 0x7FF],
            0x3000..=0x3FFF => self.text[reg as usize & 0x7FF],
            0x4000..=0xFFFF => self.gv[reg as usize - 0x4000 + self.cpu_page()],
            0x1FB0 if self.z => self.zpal,
            0x1FB8..=0x1FBF if self.z => self.txt_pal[reg as usize & 7],
            0x1FC0..=0x1FC5 if self.z => self.zregs[reg as usize - 0x1FC0],
            0x1FE0 if self.turbo => self.blackclip,
            _ => 0xFF,
        }
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        if reg & IO_HOOK != 0 {
            self.gv_write(reg & 0xFFFF, v);
            return;
        }
        match reg {
            0x1000..=0x12FF if self.analog() && self.zregs[5] & 0x80 != 0 => self.pal4096_write(reg, v),
            0x1000..=0x12FF => self.pal[(reg as usize >> 8) - 0x10] = v,
            0x1FB0 if self.z => self.zpal = v,
            0x1FB8..=0x1FBF if self.z => self.txt_pal[reg as usize & 7] = v,
            0x1FC0..=0x1FC5 if self.z => self.zregs[reg as usize - 0x1FC0] = v,
            0x1FD0..=0x1FDF if self.turbo => self.scrn = v,
            0x1FE0 if self.turbo => self.blackclip = v,
            0x3800..=0x3FFF if self.turbo => self.kv[reg as usize & 0x7FF] = v,
            0x1300..=0x13FF => self.pri = v,
            0x1500..=0x17FF => {
                let (code, line) = self.pcg_target(reg, ctx);
                self.pcg[((reg as usize >> 8) - 0x15) * 0x800 + code * 8 + line] = v;
            }
            0x1800..=0x18FF => {
                if reg & 1 == 0 {
                    self.crtc_addr = (v & 31) as usize;
                } else if self.crtc_addr < 18 {
                    self.crtc[self.crtc_addr] = v;
                }
            }
            0x2000..=0x2FFF => self.attr[reg as usize & 0x7FF] = v,
            0x3000..=0x3FFF => self.text[reg as usize & 0x7FF] = v,
            0x4000..=0xFFFF => {
                let p = self.cpu_page();
                self.gv[reg as usize - 0x4000 + p] = v;
            }
            _ => {}
        }
    }
    fn on_signal(&mut self, _input: u32, value: u32, ctx: &mut Ctx) {
        // port C bit 5 going low: the simultaneous write mode
        if self.pc_last & 0x20 != 0 && value & 0x20 == 0 {
            self.set_dam(true, ctx);
        }
        self.pc_last = value;
    }
    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        match tag {
            EV_FRAME => self.start_frame(ctx),
            EV_DISP_END => ctx.set_signal(self.vdisp, 0),
            EV_VS_START => ctx.set_signal(self.vsync, 1),
            EV_VS_END => ctx.set_signal(self.vsync, 0),
            _ => {}
        }
    }
    fn render(&mut self, ctx: &mut Ctx, out: &mut Layer) {
        out.resize(640, 400);
        out.clear(OPAQUE);
        let font = ctx.w.mem.region(self.font);
        let kanji = self.kanji.map(|r| ctx.w.mem.region(r));
        let ank16 = self.ank16.map(|r| ctx.w.mem.region(r));
        let cols = self.cols() as usize;
        let rows = (self.crtc[6] as usize & 0x7F).max(1);
        let r = self.rasters() as usize;
        let start = self.start() as usize;
        let cw = if cols <= 40 { 16 } else { 8 };
        let blink_off = (self.frames / 32) % 2 == 1;
        let turbo = self.turbo;
        // high resolution: one raster per output line; otherwise each is drawn twice
        let hireso = self.hireso();
        let (lines, rep) = if hireso { (400, 1) } else { (200, 2) };
        let scrn = self.scrn as usize;
        let font16 = self.font16();
        // KSEN: rasters from 16 (8) blank, 18 (9) the underline, no graphics
        let ksen = turbo && scrn & 0x80 != 0;
        let (ul_start, ul_raster) = if font16 { (16, 18) } else { (8, 9) };
        let clip = turbo && self.blackclip & 8 != 0;
        let gcol: [u32; 8] = std::array::from_fn(|k| {
            let black = turbo && ((k == 0 && self.blackclip & 0x10 != 0) || (k == 1 && self.blackclip & 0x20 != 0));
            if black {
                OPAQUE
            } else {
                self.graphic_rgb(k)
            }
        });
        let tcol: [u32; 8] = std::array::from_fn(|k| if clip && k == (self.blackclip & 7) as usize { OPAQUE } else { self.text_rgb(k) });
        // second half of double-height characters, per column
        let mut lower = vec![false; cols];
        for row in 0..rows {
            let y0 = row * r;
            if y0 >= lines {
                break;
            }
            let mut skip = false;
            let mut next_lower = vec![false; cols];
            for col in 0..cols {
                if skip {
                    skip = false;
                    continue;
                }
                let cell = (start + row * cols + col) & 0x7FF;
                let code = self.text[cell] as usize;
                let at = self.attr[cell];
                let kv = if turbo { self.kv[cell] } else { 0 };
                let wide = at & 0x80 != 0 && col + 1 < cols;
                let tall = at & 0x40 != 0 && kv & 0x80 == 0;
                if tall {
                    next_lower[col] = !lower[col];
                }
                let colour = (at & 7) as u32;
                let span = if wide { 2 } else { 1 };
                // turbo: the glyph's height, and how far the raster address is
                // shifted to reach its rows. The mode's rasters a row (8, 16 or 32,
                // from 1FD0h bits 0 and 2) against the height gives the shift; -1
                // is a 16-line glyph in an 8-raster row, which the hardware cannot
                // show properly either.
                let pcg = at & 0x20 != 0;
                let gaiji = turbo && pcg && kv & 0x90 != 0;
                let is_kanji = turbo && !pcg && kv & 0x80 != 0;
                let big_ank = turbo && !pcg && !is_kanji && font16;
                let h = if gaiji || is_kanji || big_ank { 16 } else { 8 };
                // the mode's rasters a row (8, 16 or 32) against the glyph's height
                let shift: i32 = match (scrn & 5, h) {
                    (0, 8) => 0,
                    (0, _) => -1,
                    (5, 8) => 2,
                    (5, _) => 1,
                    (_, 8) => 1,
                    (_, _) => 0,
                };
                let kanji_at = if is_kanji { x1t_kanji_locate((kv as u16 & 0x1F) << 8 | code as u16) } else { (false, usize::MAX) };
                for yi in 0..r {
                    let y = y0 + yi;
                    if y >= lines {
                        break;
                    }
                    let raster = if tall { yi / 2 + if lower[col] { r / 2 } else { 0 } } else { yi };
                    let underline = ksen && yi == ul_raster && kv & 0x20 != 0;
                    let (tb, tr, tg) = if !turbo {
                        // the X1: 8 rows, the rest of a taller cell blank
                        if raster >= 8 {
                            (0, 0, 0)
                        } else if pcg {
                            let i = code * 8 + raster;
                            (self.pcg[i], self.pcg[0x800 + i], self.pcg[0x1000 + i])
                        } else {
                            let b = font.get(code * 8 + raster).copied().unwrap_or(0);
                            (b, b, b)
                        }
                    } else if ksen && yi >= ul_start {
                        (0, 0, 0)
                    } else {
                        let line = match shift {
                            2 => raster >> 2,
                            1 => raster >> 1,
                            -1 => raster << 1 | if tall { yi & 1 } else { 0 },
                            _ => raster,
                        } % h;
                        if gaiji {
                            // two PCG characters stacked: the even code is the top
                            // eight lines and the odd one the bottom eight
                            let i = ((code & 0xFE) | (line >> 3)) * 8 + (line & 7);
                            (self.pcg[i], self.pcg[0x800 + i], self.pcg[0x1000 + i])
                        } else if pcg {
                            let i = code * 8 + line;
                            (self.pcg[i], self.pcg[0x800 + i], self.pcg[0x1000 + i])
                        } else {
                            let b = if is_kanji {
                                match kanji_at {
                                    (true, off) => ank16.and_then(|a| a.get(off + line).copied()).unwrap_or(0),
                                    (false, usize::MAX) => 0,
                                    (false, off) => kanji.and_then(|k| k.get(off + line * 2 + (kv >> 6 & 1) as usize).copied()).unwrap_or(0),
                                }
                            } else if big_ank {
                                ank16.and_then(|a| a.get(code * 16 + line).copied()).unwrap_or(0)
                            } else {
                                font.get(code * 8 + line).copied().unwrap_or(0)
                            };
                            (b, b, b)
                        }
                    };
                    // graphics: 8 bands of 2KB (16 of 1KB with 1FD0h bit 2) by raster;
                    // in high resolution two rasters a band, and without 1FD0h bit 1
                    // even ones from page 0 and odd ones from page 1
                    let ll = if hireso { yi >> 1 } else { yi };
                    let page = if self.pages < 2 {
                        0
                    } else if hireso && scrn & 2 == 0 {
                        (yi & 1) * 0xC000
                    } else {
                        self.disp_page()
                    };
                    let band = if turbo && scrn & 4 != 0 { 0x400 * (ll & 15) } else { 0x800 * (ll & 7) };
                    for k in 0..span {
                        let gcell = (start + row * cols + col + k) & 0x7FF;
                        let ga = page + ((band | gcell) & 0x3FFF);
                        let (gb, gr, gg) = if ksen { (0, 0, 0) } else { (self.gv[ga], self.gv[0x4000 + ga], self.gv[0x8000 + ga]) };
                        for xi in 0..8 {
                            // text pixel (a wide character spreads its 8 dots over 2 cells)
                            let tx = if wide { (k * 8 + xi) / 2 } else { xi };
                            let m = 0x80 >> tx;
                            let mut tp = ((tb & m != 0) as u32) | ((tr & m != 0) as u32) << 1 | ((tg & m != 0) as u32) << 2;
                            if at & 0x08 != 0 {
                                tp ^= 7;
                            }
                            tp &= colour;
                            if at & 0x10 != 0 && blink_off {
                                tp = 0;
                            }
                            let gm = 0x80 >> xi;
                            let mut gp = ((gb & gm != 0) as u32) | ((gr & gm != 0) as u32) << 1 | ((gg & gm != 0) as u32) << 2;
                            if underline {
                                // the underline shows graphic colour 1
                                tp = 0;
                                gp = 1;
                            }
                            let c = if tp != 0 && self.pri & (1 << gp) == 0 { tcol[tp as usize] } else { gcol[gp as usize] };
                            let x = ((col + k) * 8 + xi) * cw / 8;
                            if x + cw / 8 > 640 {
                                continue;
                            }
                            for dy in 0..rep {
                                for dx in 0..cw / 8 {
                                    out.pixels[(y * rep + dy) * 640 + x + dx] = c;
                                }
                            }
                        }
                    }
                }
                if wide {
                    skip = true;
                }
            }
            lower = next_lower;
        }
    }
    fn query(&self, key: &str) -> Option<i64> {
        match key {
            "cols" => Some(self.cols() as i64),
            "pri" => Some(self.pri as i64),
            _ => {
                let a = key.strip_prefix("crtc")?.parse::<usize>().ok()?;
                self.crtc.get(a).map(|v| *v as i64)
            }
        }
    }
    fn debug_state(&self) -> String {
        format!("crtc={:02X?} pal={:02X?} pri={:02X} dam={}", self.crtc, self.pal, self.pri, self.dam)
    }

    fn state(&mut self, s: &mut StateIo) {
        s.slice(&mut self.text);
        s.slice(&mut self.attr);
        s.slice(&mut self.pcg);
        s.slice(&mut self.gv);
        s.slice(&mut self.kv);
        s.f(&mut self.crtc);
        s.f(&mut self.crtc_addr);
        s.f(&mut self.pal);
        s.f(&mut self.pri);
        s.f(&mut self.dam);
        s.f(&mut self.pc_last);
        s.f(&mut self.frame_start);
        s.f(&mut self.line_time);
        s.f(&mut self.frames);
        s.f(&mut self.scrn);
        s.f(&mut self.blackclip);
        s.f(&mut self.zregs);
        s.f(&mut self.zpal);
        s.f(&mut self.txt_pal);
        s.slice(&mut self.pal4096);
    }
}

// ====================================================================== x1_kanji

/// The X1's kanji ROM interface at 0E80h-0E82h (after the CSCP): write 0E80h / 0E81h
/// the address low / high byte, 0E82h latches it; then reads of 0E80h / 0E81h give
/// the left / right byte of the glyph's rows in turn. With the high address byte 0,
/// reading 0E80h converts a JIS row (written to 0E80h) into its ROM address.
///
/// regs:    0-2 = 0E80h-0E82h
/// params:  kanji (FNT1616.X1: 16x16 glyphs in shift-JIS order, rows of left byte,
///          right byte), ank (optional FNT0816.X1: 8x16 characters)
pub struct X1Kanji {
    kanji: RegionId,
    ank: Option<RegionId>,
    kaddr: u16,
    /// glyph: (in the ANK ROM, byte offset)
    glyph: (bool, usize),
    kofs: usize,
    kflag: u8,
}

fn jis2adr(jis: u16) -> u32 {
    let (jh, jl) = ((jis >> 8) as u32, (jis & 0xFF) as u32);
    let mut adr = if jh > 0x28 { 0x4000 + jh.wrapping_sub(0x30).wrapping_mul(0x600) } else { 0x0100 + jh.wrapping_sub(0x21).wrapping_mul(0x600) };
    if jl >= 0x20 {
        adr = adr.wrapping_add((jl - 0x20) * 0x10);
    }
    adr
}

/// Internal address -> JIS (the inverse of `jis2adr`).
fn adr2jis(adr: u32) -> u16 {
    let (jh, rem) = if adr >= 0x4000 { (0x30 + (adr - 0x4000) / 0x600, (adr - 0x4000) % 0x600) } else { (0x21 + adr.saturating_sub(0x100) / 0x600, adr.saturating_sub(0x100) % 0x600) };
    ((jh << 8) | (0x20 + rem / 0x10)) as u16
}

fn jis2sjis(jis: u16) -> u16 {
    let (mut c1, mut c2) = ((jis >> 8) as u32, (jis & 0xFF) as u32);
    if c1 & 1 != 0 {
        c2 += 0x1F;
        if c2 >= 0x7F {
            c2 += 1;
        }
    } else {
        c2 += 0x7E;
    }
    c1 = (c1.wrapping_sub(0x21)) / 2 + 0x81;
    if c1 >= 0xA0 {
        c1 += 0x40;
    }
    ((c1 << 8) | (c2 & 0xFF)) as u16
}

/// Where the glyph at kanji ROM address `adr` (16 per glyph) is: (in the 8x16 ANK
/// ROM, byte offset). In FNT1616.X1 a glyph is 16 rows of (left byte, right byte);
/// usize::MAX: no glyph.
fn kanji_locate(adr: u32) -> (bool, usize) {
    sjis_locate(jis2sjis(adr2jis(adr)))
}

/// The X1turbo's kanji VRAM code (bits 4-0 of the kanji VRAM byte, then the text
/// byte) as JIS (after the CSCP's adr2knj_x1t).
fn x1t_jis(code: u16) -> u16 {
    let rh = (code >> 8) & 0x1F;
    let rl = code & 0xFF;
    if rl == 0 && rh == 0 {
        return 0;
    }
    let mut j2 = rl & 0x1F;
    let mut j1 = (rl >> 5) & 7;
    if !(0x04..=0x1C).contains(&rh) {
        // rows 21h-27h, 70h-77h
        j1 |= if rh < 0x04 { 0x20 } else { 0x70 };
        match rh & 3 {
            0 => j2 |= 0x20,
            1 => j2 |= 0x60,
            2 => j2 |= 0x40,
            _ => return 0,
        }
    } else {
        j1 |= (((rh >> 1) + 7) / 3) * 0x10;
        j1 |= (rh & 1) * 8;
        j2 |= ((((rh >> 1) + 1) % 3) + 1) * 0x20;
    }
    (j1 << 8) | j2
}

/// The glyph of an X1turbo kanji VRAM code: (in the 8x16 ANK ROM, byte offset).
fn x1t_kanji_locate(code: u16) -> (bool, usize) {
    match x1t_jis(code) {
        0 => (true, 0),
        jis => sjis_locate(jis2sjis(jis)),
    }
}

fn sjis_locate(sjis: u16) -> (bool, usize) {
    let s = sjis as usize;
    if s < 0x100 {
        return (true, s * 16);
    }
    let off = match s {
        0x8140..=0x84BF => (s - 0x8140) * 32,
        0x8890..=0x9FFF => 0x7000 + (s - 0x8890) * 32,
        0xE040..=0xEAAF => 0x35E00 + (s - 0xE040) * 32,
        _ => usize::MAX,
    };
    (false, off)
}

impl X1Kanji {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(X1Kanji { kanji: bc.region("kanji")?, ank: bc.region_opt("ank")?, kaddr: 0, glyph: (false, 0), kofs: 0, kflag: 0 })
    }

    /// Row byte `i` (0-15 left half, 16-31 right half) of the latched glyph.
    fn byte(&self, i: usize, ctx: &Ctx) -> u8 {
        let (ank, off) = self.glyph;
        if ank {
            let Some(r) = self.ank else { return 0 };
            if i < 16 { ctx.w.mem.region(r).get(off + i).copied().unwrap_or(0) } else { 0 }
        } else if off == usize::MAX {
            0
        } else {
            let (row, right) = (i & 15, i >= 16);
            ctx.w.mem.region(self.kanji).get(off + row * 2 + right as usize).copied().unwrap_or(0)
        }
    }

    fn step(&mut self, bit: u8) {
        self.kflag |= bit;
        if self.kflag == 3 {
            self.kofs = (self.kofs + 1) & 15;
            self.kflag = 0;
        }
    }
}

impl Device for X1Kanji {
    fn io_regs(&self) -> u32 {
        3
    }
    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        match reg {
            0 if self.kaddr & 0xFF00 != 0 => {
                let v = self.byte(self.kofs, ctx);
                self.step(1);
                v
            }
            0 => (jis2adr(self.kaddr << 8) >> 8) as u8,
            1 if self.kaddr & 0xFF00 != 0 => {
                let v = self.byte(self.kofs + 16, ctx);
                self.step(2);
                v
            }
            _ => 0,
        }
    }
    fn io_write(&mut self, reg: u32, v: u8, _ctx: &mut Ctx) {
        match reg {
            0 => self.kaddr = (self.kaddr & 0xFF00) | v as u16,
            1 => self.kaddr = (self.kaddr & 0x00FF) | (v as u16) << 8,
            2 => {
                self.glyph = kanji_locate(self.kaddr as u32 & 0xFFF0);
                self.kofs = 0;
                self.kflag = 0;
            }
            _ => {}
        }
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.kaddr);
        s.f(&mut self.glyph);
        s.f(&mut self.kofs);
        s.f(&mut self.kflag);
    }
}

// ====================================================================== x1_emm

/// The X1turbo's EMM (extended memory reached through ports): 0D00h-0D02h take the
/// address (low, middle, high byte), 0D03h reads or writes the byte there and moves
/// the address on by one.
///
/// regs:    0-3 = 0D00h-0D03h
/// params:  size (bytes, default 1MB; the address wraps at it)
pub struct X1Emm {
    data: Vec<u8>,
    addr: u32,
}

impl X1Emm {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let size = bc.int("size", 0x10_0000);
        if !(1..=0x100_0000).contains(&size) {
            return Err("x1_emm: size is 1 to 16MB".into());
        }
        Ok(X1Emm { data: vec![0; size as usize], addr: 0 })
    }
    fn next(&mut self) -> usize {
        let a = self.addr as usize % self.data.len();
        self.addr = (self.addr + 1) & 0xFF_FFFF;
        a
    }
}

impl Device for X1Emm {
    fn io_regs(&self) -> u32 {
        4
    }
    fn io_read(&mut self, reg: u32, _ctx: &mut Ctx) -> u8 {
        if reg == 3 {
            let a = self.next();
            self.data[a]
        } else {
            0xFF
        }
    }
    fn io_write(&mut self, reg: u32, v: u8, _ctx: &mut Ctx) {
        match reg {
            0..=2 => {
                let sh = reg * 8;
                self.addr = (self.addr & !(0xFF << sh)) | (v as u32) << sh;
            }
            _ => {
                let a = self.next();
                self.data[a] = v;
            }
        }
    }
    fn debug_state(&self) -> String {
        format!("addr={:06X}", self.addr)
    }

    fn state(&mut self, s: &mut StateIo) {
        s.slice(&mut self.data);
        s.f(&mut self.addr);
    }
}

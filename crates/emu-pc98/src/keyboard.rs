//! PC-9801 keyboard and its 8251 (41h data, 43h status / command).
//!
//! The keyboard sends a key's code when it goes down and the code + 80h when it
//! comes up; held keys repeat their code. CAPS and カナ lock mechanically on the
//! PC-9801: a host press of CapsLock / KanaMode locks the key (code) and the
//! next unlocks it (code + 80h). Bytes arrive one per `byte_us` (570, 19200
//! baud); RxRDY raises `int` (IR1) until the data register is read.
//!
//! regs:    0 data (r), 1 status (r: bit 1 RxRDY, bits 0 / 2 TxRDY / TxEMPTY
//!          always 1) / mode and command (w; only the command's bits 6, the 8251's
//!          reset, and 3 count: the end of bit 3 = 1 resets the keyboard, which then
//!          tells of the keys that are down, so the start-up ROM finds a HELP held)
//! outputs: int
//! params:  keymap (optional file: `[keys]` host key name = key code, replacing
//!          the built-in JIS layout below, and `[chars]` for character input),
//!          repeat_ms (500), repeat_every_ms (40)
//!
//! Character input (a US keyboard's symbols as their key tops say): `[chars]`
//! gives a character the host layout made the key and whether it needs SHIFT;
//! SHIFT's press or release goes before the key when the host's SHIFT says
//! otherwise, and SHIFT goes back to how the host holds it when the key comes up.
//! With カナ, CTRL or GRPH down the keys go by position.

use emu_core::host::key_code;
use emu_core::{BuildCtx, Ctx, DevId, Device, KeyCode, SigId, StateIo, Time, MS, US};
use std::collections::{HashMap, VecDeque};

const EV_BYTE: u32 = 0;
const EV_REPEAT: u32 = 1;

const CAPS: u8 = 0x71;
const KANA: u8 = 0x72;
const SHIFT: u8 = 0x70;
const GRPH: u8 = 0x73;
const CTRL: u8 = 0x74;

/// Host key (W3C code) -> PC-9801 key code, JIS layout.
pub const KEYS: &[(&str, u8)] = &[
    ("Escape", 0x00), ("Digit1", 0x01), ("Digit2", 0x02), ("Digit3", 0x03), ("Digit4", 0x04),
    ("Digit5", 0x05), ("Digit6", 0x06), ("Digit7", 0x07), ("Digit8", 0x08), ("Digit9", 0x09),
    ("Digit0", 0x0A), ("Minus", 0x0B), ("Equal", 0x0C), ("IntlYen", 0x0D), ("Backspace", 0x0E),
    ("Tab", 0x0F), ("KeyQ", 0x10), ("KeyW", 0x11), ("KeyE", 0x12), ("KeyR", 0x13), ("KeyT", 0x14),
    ("KeyY", 0x15), ("KeyU", 0x16), ("KeyI", 0x17), ("KeyO", 0x18), ("KeyP", 0x19),
    ("BracketLeft", 0x1A), ("BracketRight", 0x1B), ("Enter", 0x1C), ("NumpadEnter", 0x1C),
    ("KeyA", 0x1D), ("KeyS", 0x1E), ("KeyD", 0x1F), ("KeyF", 0x20), ("KeyG", 0x21), ("KeyH", 0x22),
    ("KeyJ", 0x23), ("KeyK", 0x24), ("KeyL", 0x25), ("Semicolon", 0x26), ("Quote", 0x27),
    ("Backslash", 0x28), ("KeyZ", 0x29), ("KeyX", 0x2A), ("KeyC", 0x2B), ("KeyV", 0x2C),
    ("KeyB", 0x2D), ("KeyN", 0x2E), ("KeyM", 0x2F), ("Comma", 0x30), ("Period", 0x31),
    ("Slash", 0x32), ("IntlRo", 0x33), ("Space", 0x34), ("Convert", 0x35), ("PageUp", 0x36),
    ("PageDown", 0x37), ("Insert", 0x38), ("Delete", 0x39), ("ArrowUp", 0x3A), ("ArrowLeft", 0x3B),
    ("ArrowRight", 0x3C), ("ArrowDown", 0x3D), ("Home", 0x3E), ("End", 0x3F),
    ("NumpadSubtract", 0x40), ("NumpadDivide", 0x41), ("Numpad7", 0x42), ("Numpad8", 0x43),
    ("Numpad9", 0x44), ("NumpadMultiply", 0x45), ("Numpad4", 0x46), ("Numpad5", 0x47),
    ("Numpad6", 0x48), ("NumpadAdd", 0x49), ("Numpad1", 0x4A), ("Numpad2", 0x4B), ("Numpad3", 0x4C),
    ("NumpadEqual", 0x4D), ("Numpad0", 0x4E), ("NumpadComma", 0x4F), ("NumpadDecimal", 0x50),
    ("NonConvert", 0x51), ("F11", 0x52), ("F12", 0x53), ("F13", 0x54), ("F14", 0x55), ("F15", 0x56),
    ("Pause", 0x60), ("PrintScreen", 0x61), ("F1", 0x62), ("F2", 0x63), ("F3", 0x64), ("F4", 0x65),
    ("F5", 0x66), ("F6", 0x67), ("F7", 0x68), ("F8", 0x69), ("F9", 0x6A), ("F10", 0x6B),
    ("ShiftLeft", 0x70), ("ShiftRight", 0x70), ("CapsLock", CAPS), ("KanaMode", KANA),
    // 半角/全角: no such key on the PC-9801, XFER instead
    ("Backquote", 0x35),
    ("AltLeft", 0x73), ("AltRight", 0x73), ("ControlLeft", 0x74), ("ControlRight", 0x74),
];

/// character -> (key code, with SHIFT)
type Chars = HashMap<char, (u8, bool)>;

fn load_keymap(bc: &BuildCtx, path: &str) -> Result<(HashMap<KeyCode, u8>, Chars), String> {
    let text = String::from_utf8(bc.load_file(path)?).map_err(|_| format!("{}: not UTF-8", path))?;
    let t: toml::Table = toml::from_str(&text).map_err(|e| format!("{}: {}", path, e))?;
    let keys = t.get("keys").and_then(|v| v.as_table()).ok_or_else(|| format!("{}: missing [keys]", path))?;
    let mut m = HashMap::new();
    for (name, v) in keys {
        let code = key_code(name).ok_or_else(|| format!("{}: unknown host key '{}'", path, name))?;
        let n = v.as_integer().filter(|n| (0..0x80).contains(n)).ok_or_else(|| format!("{}: '{}': expected a key code", path, name))?;
        m.insert(code, n as u8);
    }
    let mut chars = HashMap::new();
    for (ch, v) in t.get("chars").and_then(|v| v.as_table()).into_iter().flatten() {
        let mut it = ch.chars();
        let (Some(c), None) = (it.next(), it.next()) else {
            return Err(format!("{}: [chars] key '{}' must be one character", path, ch));
        };
        let spec = v.as_str().ok_or_else(|| format!("{}: [chars] '{}' must be \"Key\" or \"Shift+Key\"", path, ch))?;
        let (sh, name) = match spec.strip_prefix("Shift+") {
            Some(n) => (true, n),
            None => (false, spec),
        };
        let code = key_code(name).and_then(|k| m.get(&k)).ok_or_else(|| format!("{}: [chars] '{}': key '{}' is not in [keys]", path, ch, name))?;
        chars.insert(c, (*code, sh));
    }
    Ok((m, chars))
}

pub struct Pc98Keyboard {
    id: DevId,
    int_out: SigId,
    keys: HashMap<KeyCode, u8>,
    chars: Chars,
    /// the host's SHIFT keys held down
    host_shift: Vec<KeyCode>,
    /// keys held by character input: (host key, key code, with SHIFT)
    char_held: Vec<(KeyCode, u8, bool)>,
    /// SHIFT as the next character of a script needs it (`char_ahead`)
    ahead: Option<bool>,
    queue: VecDeque<u8>,
    rx: u8,
    rxrdy: bool,
    caps: bool,
    kana: bool,
    /// the key that repeats (the last one pressed, while it is held)
    repeat: Option<u8>,
    /// the keys down as the computer has been told, SHIFT too
    held: Vec<u8>,
    /// the 8251: the next write is the mode, the last command
    mode_next: bool,
    command: u8,
    byte_time: Time,
    repeat_first: Time,
    repeat_next: Time,
}

impl Pc98Keyboard {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let (keys, chars) = match bc.str("keymap").map(|s| s.to_string()) {
            Some(p) => load_keymap(bc, &p)?,
            None => (KEYS.iter().filter_map(|(n, c)| Some((key_code(n)?, *c))).collect(), Chars::new()),
        };
        if !chars.is_empty() {
            bc.w.char_input = true;
        }
        Ok(Pc98Keyboard {
            id: bc.id,
            int_out: bc.output("int"),
            keys,
            chars,
            host_shift: vec![],
            char_held: vec![],
            ahead: None,
            queue: VecDeque::new(),
            rx: 0xFF,
            rxrdy: false,
            caps: false,
            kana: false,
            repeat: None,
            held: vec![],
            mode_next: true,
            command: 0,
            byte_time: (bc.float("byte_us", 570.0) * US as f64) as Time,
            repeat_first: (bc.float("repeat_ms", 500.0) * MS as f64) as Time,
            repeat_next: (bc.float("repeat_every_ms", 40.0) * MS as f64) as Time,
        })
    }

    /// Queue a byte from the keyboard.
    pub fn send(&mut self, code: u8, ctx: &mut Ctx) {
        if self.queue.len() < 32 {
            self.queue.push_back(code);
        }
        if !self.rxrdy && !ctx.is_scheduled(self.id, EV_BYTE) {
            ctx.schedule_in(self.id, EV_BYTE, self.byte_time);
        }
    }

    /// The keyboard starts anew, and tells of the keys that are down.
    fn restart(&mut self, ctx: &mut Ctx) {
        self.queue.clear();
        self.rxrdy = false;
        self.repeat = None;
        ctx.cancel(self.id, EV_BYTE);
        ctx.cancel(self.id, EV_REPEAT);
        ctx.set_signal(self.int_out, 0);
        // the locks are mechanical: a locked key reports itself again
        if self.caps {
            self.send(CAPS, ctx);
        }
        if self.kana {
            self.send(KANA, ctx);
        }
        for code in std::mem::take(&mut self.held) {
            self.key(code, true, ctx);
        }
    }

    /// A key other than the locks goes down (once) or comes up.
    fn key(&mut self, code: u8, down: bool, ctx: &mut Ctx) {
        if down {
            if self.held.contains(&code) {
                return;
            }
            self.held.push(code);
            self.send(code, ctx);
            // modifiers do not repeat
            if code < 0x70 {
                self.repeat = Some(code);
                ctx.cancel(self.id, EV_REPEAT);
                ctx.schedule_in(self.id, EV_REPEAT, self.repeat_first);
            }
        } else {
            self.held.retain(|&c| c != code);
            self.send(code | 0x80, ctx);
            if self.repeat == Some(code) {
                self.repeat = None;
                ctx.cancel(self.id, EV_REPEAT);
            }
        }
    }

    /// SHIFT as the last character held wants it, or a script's next one, else as the
    /// host holds it. True if the computer is told of a change.
    fn sync_shift(&mut self, ctx: &mut Ctx) -> bool {
        let want = self.char_held.last().map(|h| h.2).or(self.ahead).unwrap_or(!self.host_shift.is_empty());
        let change = want != self.held.contains(&SHIFT);
        if change {
            self.key(SHIFT, want, ctx);
        }
        change
    }
}

impl Device for Pc98Keyboard {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.held.clear();
        self.mode_next = true;
        self.command = 0;
        self.host_shift.clear();
        self.char_held.clear();
        self.ahead = None;
        self.restart(ctx);
    }

    fn io_regs(&self) -> u32 {
        2
    }

    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        if reg == 0 {
            if self.rxrdy {
                self.rxrdy = false;
                ctx.set_signal(self.int_out, 0);
                if !self.queue.is_empty() {
                    ctx.schedule_in(self.id, EV_BYTE, self.byte_time);
                }
            }
            self.rx
        } else {
            0x85 | (self.rxrdy as u8) << 1
        }
    }

    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        if reg != 1 {
            return;
        }
        if std::mem::take(&mut self.mode_next) {
            return;
        }
        let keyboard_reset = self.command & !v & 0x08 != 0;
        self.command = v;
        self.mode_next = v & 0x40 != 0;
        if keyboard_reset {
            self.restart(ctx);
        }
    }

    fn key_event(&mut self, key: KeyCode, down: bool, ctx: &mut Ctx) -> bool {
        let Some(&code) = self.keys.get(&key) else { return false };
        if code == CAPS || code == KANA {
            if down {
                let lock = if code == CAPS { &mut self.caps } else { &mut self.kana };
                *lock = !*lock;
                let v = if *lock { code } else { code | 0x80 };
                self.send(v, ctx);
            }
            return true;
        }
        if code == SHIFT {
            // either SHIFT key: the computer sees one, down while any is held
            self.host_shift.retain(|&k| k != key);
            if down {
                self.host_shift.push(key);
            }
            self.sync_shift(ctx);
            return true;
        }
        self.key(code, down, ctx);
        true
    }

    fn char_event(&mut self, key: KeyCode, ch: Option<char>, down: bool, ctx: &mut Ctx) -> bool {
        if down {
            let Some(&(code, sh)) = ch.and_then(|c| self.chars.get(&c)) else { return false };
            if self.char_held.iter().any(|h| h.0 == key) {
                return true;
            }
            if self.kana || self.held.contains(&CTRL) || self.held.contains(&GRPH) {
                return false;
            }
            self.char_held.push((key, code, sh));
            self.sync_shift(ctx);
            self.key(code, true, ctx);
        } else {
            let Some(i) = self.char_held.iter().position(|h| h.0 == key) else { return false };
            let (_, code, _) = self.char_held.remove(i);
            self.key(code, false, ctx);
            self.sync_shift(ctx);
        }
        true
    }

    /// Capitals take SHIFT, or none while CAPS is locked.
    fn char_ahead(&mut self, ch: Option<char>, ctx: &mut Ctx) -> bool {
        self.ahead = ch.map(|c| if c.is_ascii_alphabetic() { c.is_ascii_uppercase() != self.caps } else { self.chars.get(&c).is_some_and(|k| k.1) });
        self.sync_shift(ctx)
    }

    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        match tag {
            EV_BYTE => {
                if let Some(v) = self.queue.pop_front() {
                    self.rx = v;
                    self.rxrdy = true;
                    ctx.set_signal(self.int_out, 1);
                }
            }
            _ => {
                if let Some(code) = self.repeat {
                    self.send(code, ctx);
                    ctx.schedule_in(self.id, EV_REPEAT, self.repeat_next);
                }
            }
        }
    }

    fn query(&self, key: &str) -> Option<i64> {
        match key {
            "rxrdy" => Some(self.rxrdy as i64),
            "queued" => Some(self.queue.len() as i64),
            // the keys locked down: CAPS, カナ
            "lamps" => Some(self.caps as i64 | (self.kana as i64) << 1),
            _ => None,
        }
    }

    fn state(&mut self, s: &mut StateIo) {
        let mut q: Vec<u8> = self.queue.iter().copied().collect();
        s.f(&mut q);
        self.queue = q.into_iter().collect();
        s.f(&mut self.rx);
        s.f(&mut self.rxrdy);
        s.f(&mut self.caps);
        s.f(&mut self.kana);
        s.f(&mut self.repeat);
        s.f(&mut self.held);
        s.f(&mut self.mode_next);
        s.f(&mut self.command);
    }
}

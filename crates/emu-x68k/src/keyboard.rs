//! X68000 keyboard, on the MFP's USART: a key's code when it goes down, the code
//! + 80h when it comes up, the held key repeated by the keyboard itself.
//!
//! inputs:  ready (the MFP's receiver is on and its buffer empty, and the computer
//!          lets the keyboard send, E8E007h bit 3: the next byte goes),
//!          cmd (bytes from the computer: bits 7-0, a new byte each time the
//!          value changes: LED states (80h-FFh), the repeat delay (60h-6Fh) and
//!          interval (70h-7Fh))
//! outputs: tx (a byte to the MFP: bits 7-0, bits 8 and up count the bytes)
//! params:  keymap (the file of `[keys]`: host key name = key code, as
//!          machines/x68000_keymap.toml, `[right_ctrl]` for the keys pressed with
//!          the right Ctrl key held, and `[chars]` for character input),
//!          byte_us (the time a byte takes, 4160: 2400 baud, as the IPL sets the MFP's
//!          timer B for it. The XVI's IPL masks the interrupt for 2 ms just after it
//!          lets the keyboard send: a byte then would never be read)
//!
//! The lock keys (CAPS, かな, INS and the rest) are ordinary keys here: the
//! computer keeps their state and lights the LEDs.
//!
//! The right Ctrl key is CTRL like the left one until a key of `[right_ctrl]` goes
//! down with it: then CTRL comes up and that key's code is sent instead, for the
//! keys the host's keyboard has none for (XF1-XF5, かな, BREAK ...).
//!
//! Character input (a US keyboard's symbols as their key tops say): `[chars]`
//! gives a character the host layout made the key and whether it needs SHIFT;
//! the keyboard sends SHIFT's press or release before the key when the host's
//! SHIFT says otherwise, and puts SHIFT back as the host holds it when the key
//! comes up.

use emu_core::host::key_code;
use emu_core::{BuildCtx, Ctx, DevId, Device, KeyCode, SigId, StateIo, Time, MS, US};
use std::collections::{HashMap, VecDeque};

const EV_BYTE: u32 = 0;
const EV_REPEAT: u32 = 1;
const SHIFT: u8 = 0x70;
const CTRL: u8 = 0x71;
const COPY: u8 = 0x62;

struct Keymap {
    /// host key -> key code
    keys: HashMap<KeyCode, u8>,
    /// the same with the right Ctrl key held
    right_ctrl: HashMap<KeyCode, u8>,
    /// character -> (key code, with SHIFT)
    chars: HashMap<char, (u8, bool)>,
}

fn load_keymap(bc: &BuildCtx, path: &str) -> Result<Keymap, String> {
    let text = String::from_utf8(bc.load_file(path)?).map_err(|_| format!("{}: not UTF-8", path))?;
    let t: toml::Table = toml::from_str(&text).map_err(|e| format!("{}: {}", path, e))?;
    let codes = |table: &str| -> Result<HashMap<KeyCode, u8>, String> {
        let mut m = HashMap::new();
        for (name, v) in t.get(table).and_then(|v| v.as_table()).into_iter().flatten() {
            let code = key_code(name).ok_or_else(|| format!("{}: unknown host key '{}'", path, name))?;
            let n = v.as_integer().filter(|n| (1..0x80).contains(n)).ok_or_else(|| format!("{}: '{}': expected a key code", path, name))?;
            m.insert(code, n as u8);
        }
        Ok(m)
    };
    let m = codes("keys")?;
    if m.is_empty() {
        return Err(format!("{}: missing [keys]", path));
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
    Ok(Keymap { right_ctrl: codes("right_ctrl")?, keys: m, chars })
}

pub struct X68kKeyboard {
    id: DevId,
    ready: SigId,
    tx_out: SigId,
    keys: HashMap<KeyCode, u8>,
    right_ctrl: HashMap<KeyCode, u8>,
    chars: HashMap<char, (u8, bool)>,
    /// the host's Ctrl keys held down, and the right one's use as CTRL ended by a
    /// key of `right_ctrl` (until it comes up)
    ctrl_held: [bool; 2],
    ctrl_taken: bool,
    /// CTRL as the computer has been told
    ctrl_sent: bool,
    /// keys held by `right_ctrl`: (host key, key code)
    combo_held: Vec<(KeyCode, u8)>,
    /// the host's SHIFT keys held down
    host_shift: Vec<KeyCode>,
    /// SHIFT as the computer has been told
    shift_sent: bool,
    /// keys held by character input: (host key, key code, with SHIFT)
    char_held: Vec<(KeyCode, u8, bool)>,
    /// SHIFT as the next character of a script needs it (`char_ahead`)
    ahead: Option<bool>,
    queue: VecDeque<u8>,
    sent: u32,
    leds: u8,
    repeat: Option<u8>,
    held: Vec<u8>,
    byte_time: Time,
    /// 60h-6Fh: 200 + n * 100 ms; 70h-7Fh: 30 + n * n * 5 ms
    delay: u8,
    interval: u8,
}

impl X68kKeyboard {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let path = bc.str("keymap").ok_or("x68k_keyboard: no keymap")?.to_string();
        let Keymap { keys, right_ctrl, chars } = load_keymap(bc, &path)?;
        if !chars.is_empty() {
            bc.w.char_input = true;
        }
        bc.input_listen("cmd", 0, 1);
        Ok(X68kKeyboard {
            id: bc.id,
            ready: bc.input_listen("ready", 0, 0),
            tx_out: bc.output("tx"),
            keys,
            right_ctrl,
            chars,
            ctrl_held: [false; 2],
            ctrl_taken: false,
            ctrl_sent: false,
            combo_held: vec![],
            host_shift: vec![],
            shift_sent: false,
            char_held: vec![],
            ahead: None,
            queue: VecDeque::new(),
            sent: 0,
            leds: 0xFF,
            repeat: None,
            held: vec![],
            byte_time: (bc.float("byte_us", 4160.0) * US as f64) as Time,
            delay: 3,
            interval: 4,
        })
    }

    fn send(&mut self, code: u8, ctx: &mut Ctx) {
        if self.queue.len() < 64 {
            self.queue.push_back(code);
        }
        if !ctx.is_scheduled(self.id, EV_BYTE) {
            ctx.schedule_in(self.id, EV_BYTE, self.byte_time);
        }
    }

    fn delay_time(&self) -> Time {
        (200 + self.delay as Time * 100) * MS
    }

    fn interval_time(&self) -> Time {
        let n = self.interval as Time;
        (30 + n * n * 5) * MS
    }

    /// SHIFT as the last character held wants it, or a script's next one, else as the
    /// host holds it.
    fn sync_shift(&mut self, ctx: &mut Ctx) {
        let want = self.char_held.last().map(|h| h.2).or(self.ahead).unwrap_or(!self.host_shift.is_empty());
        if want != self.shift_sent {
            self.shift_sent = want;
            self.send(if want { SHIFT } else { SHIFT | 0x80 }, ctx);
        }
    }

    fn sync_ctrl(&mut self, ctx: &mut Ctx) {
        let want = self.ctrl_held[0] || self.ctrl_held[1] && !self.ctrl_taken;
        if want != self.ctrl_sent {
            self.ctrl_sent = want;
            self.send(if want { CTRL } else { CTRL | 0x80 }, ctx);
        }
    }

    /// A key other than SHIFT and CTRL goes down (once) or comes up.
    fn key(&mut self, code: u8, down: bool, ctx: &mut Ctx) {
        if down {
            if !self.held.contains(&code) {
                self.held.push(code);
                self.press(code, ctx);
            }
        } else {
            self.held.retain(|&c| c != code);
            self.release(code, ctx);
        }
    }

    fn press(&mut self, code: u8, ctx: &mut Ctx) {
        self.send(code, ctx);
        if code < 0x70 {
            self.repeat = Some(code);
            ctx.cancel(self.id, EV_REPEAT);
            ctx.schedule_in(self.id, EV_REPEAT, self.delay_time());
        }
    }

    fn release(&mut self, code: u8, ctx: &mut Ctx) {
        self.send(code | 0x80, ctx);
        if self.repeat == Some(code) {
            self.repeat = None;
            ctx.cancel(self.id, EV_REPEAT);
        }
    }
}

impl Device for X68kKeyboard {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.queue.clear();
        self.repeat = None;
        self.held.clear();
        self.host_shift.clear();
        self.shift_sent = false;
        self.char_held.clear();
        self.ahead = None;
        self.ctrl_held = [false; 2];
        self.ctrl_taken = false;
        self.ctrl_sent = false;
        self.combo_held.clear();
        ctx.cancel(self.id, EV_BYTE);
        ctx.cancel(self.id, EV_REPEAT);
    }

    fn key_event(&mut self, key: KeyCode, down: bool, ctx: &mut Ctx) -> bool {
        // a key of the right Ctrl key's, up again whichever of the two is let go first
        if down && self.ctrl_held[1] {
            if let Some(&code) = self.right_ctrl.get(&key) {
                self.ctrl_taken = true;
                self.sync_ctrl(ctx);
                self.combo_held.push((key, code));
                self.key(code, true, ctx);
                return true;
            }
        }
        if let Some(i) = self.combo_held.iter().position(|h| !down && h.0 == key) {
            let (_, code) = self.combo_held.remove(i);
            self.key(code, false, ctx);
            return true;
        }
        let Some(&code) = self.keys.get(&key) else { return false };
        if code == CTRL {
            let right = Some(key) == key_code("ControlRight");
            self.ctrl_held[right as usize] = down;
            self.ctrl_taken &= !right;
            self.sync_ctrl(ctx);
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
        // Windows tells of Print Screen only when it comes up
        if !down && code == COPY && !self.held.contains(&code) {
            self.key(code, true, ctx);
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
            self.char_held.push((key, code, sh));
            self.sync_shift(ctx);
            self.press(code, ctx);
        } else {
            let Some(i) = self.char_held.iter().position(|h| h.0 == key) else { return false };
            let (_, code, _) = self.char_held.remove(i);
            self.release(code, ctx);
            self.sync_shift(ctx);
        }
        true
    }

    /// Capitals take SHIFT, or none while the CAPS lamp is on.
    fn char_ahead(&mut self, ch: Option<char>, ctx: &mut Ctx) -> bool {
        let caps = self.leds & 0x08 == 0;
        self.ahead = ch.map(|c| if c.is_ascii_alphabetic() { c.is_ascii_uppercase() != caps } else { self.chars.get(&c).is_some_and(|k| k.1) });
        let before = self.shift_sent;
        self.sync_shift(ctx);
        self.shift_sent != before
    }

    fn on_signal(&mut self, input: u32, value: u32, ctx: &mut Ctx) {
        if input == 0 {
            if value != 0 && !self.queue.is_empty() && !ctx.is_scheduled(self.id, EV_BYTE) {
                ctx.schedule_in(self.id, EV_BYTE, self.byte_time);
            }
            return;
        }
        let b = value as u8;
        match b {
            0x80..=0xFF => self.leds = b,
            0x60..=0x6F => self.delay = b & 15,
            0x70..=0x7F => self.interval = b & 15,
            _ => {}
        }
    }

    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        match tag {
            EV_BYTE => {
                // the MFP takes it when ready; else wait for `ready`
                if ctx.signal(self.ready) == 0 {
                    return;
                }
                if let Some(b) = self.queue.pop_front() {
                    self.sent = self.sent.wrapping_add(1);
                    ctx.set_signal(self.tx_out, (self.sent << 8) | b as u32);
                }
                if !self.queue.is_empty() {
                    ctx.schedule_in(self.id, EV_BYTE, self.byte_time);
                }
            }
            _ => {
                if let Some(code) = self.repeat {
                    self.send(code, ctx);
                    let t = self.interval_time();
                    ctx.schedule_in(self.id, EV_REPEAT, t);
                }
            }
        }
    }

    fn query(&self, key: &str) -> Option<i64> {
        match key {
            "queued" => Some(self.queue.len() as i64),
            "leds" => Some(self.leds as i64),
            // the lamps that are lit (a bit is 0 for on): かな, ローマ字, コード入力,
            // CAPS, INS, ひらがな, 全角
            "lamps" => Some((!self.leds & 0x7F) as i64),
            _ => None,
        }
    }

    fn state(&mut self, s: &mut StateIo) {
        let mut q: Vec<u8> = self.queue.iter().copied().collect();
        s.f(&mut q);
        self.queue = q.into_iter().collect();
        s.f(&mut self.sent);
        s.f(&mut self.leds);
        s.f(&mut self.repeat);
        s.f(&mut self.held);
        s.f(&mut self.delay);
        s.f(&mut self.interval);
    }
}

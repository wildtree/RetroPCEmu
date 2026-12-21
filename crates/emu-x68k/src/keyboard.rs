//! X68000 keyboard, on the MFP's USART: a key's code when it goes down, the code
//! + 80h when it comes up, the held key repeated by the keyboard itself.
//!
//! inputs:  ready (the MFP's receiver is on and its buffer empty: the next byte
//!          goes), cmd (bytes from the computer: bits 7-0, a new byte each time the
//!          value changes: LED states (80h-FFh), the repeat delay (60h-6Fh) and
//!          interval (70h-7Fh))
//! outputs: tx (a byte to the MFP: bits 7-0, bits 8 and up count the bytes)
//! params:  keymap (the file of `[keys]`: host key name = key code, as
//!          machines/x68000_keymap.toml), byte_us (the time a byte takes, 2000)
//!
//! The lock keys (CAPS, かな, INS and the rest) are ordinary keys here: the
//! computer keeps their state and lights the LEDs.

use emu_core::host::key_code;
use emu_core::{BuildCtx, Ctx, DevId, Device, KeyCode, SigId, StateIo, Time, MS, US};
use std::collections::{HashMap, VecDeque};

const EV_BYTE: u32 = 0;
const EV_REPEAT: u32 = 1;


fn load_keymap(bc: &BuildCtx, path: &str) -> Result<HashMap<KeyCode, u8>, String> {
    let text = String::from_utf8(bc.load_file(path)?).map_err(|_| format!("{}: not UTF-8", path))?;
    let t: toml::Table = toml::from_str(&text).map_err(|e| format!("{}: {}", path, e))?;
    let keys = t.get("keys").and_then(|v| v.as_table()).ok_or_else(|| format!("{}: missing [keys]", path))?;
    let mut m = HashMap::new();
    for (name, v) in keys {
        let code = key_code(name).ok_or_else(|| format!("{}: unknown host key '{}'", path, name))?;
        let n = v.as_integer().filter(|n| (1..0x80).contains(n)).ok_or_else(|| format!("{}: '{}': expected a key code", path, name))?;
        m.insert(code, n as u8);
    }
    Ok(m)
}

pub struct X68kKeyboard {
    id: DevId,
    ready: SigId,
    tx_out: SigId,
    keys: HashMap<KeyCode, u8>,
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
        let keys = load_keymap(bc, &path)?;
        bc.input_listen("cmd", 0, 1);
        Ok(X68kKeyboard {
            id: bc.id,
            ready: bc.input_listen("ready", 0, 0),
            tx_out: bc.output("tx"),
            keys,
            queue: VecDeque::new(),
            sent: 0,
            leds: 0xFF,
            repeat: None,
            held: vec![],
            byte_time: (bc.float("byte_us", 2000.0) * US as f64) as Time,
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
}

impl Device for X68kKeyboard {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.queue.clear();
        self.repeat = None;
        self.held.clear();
        ctx.cancel(self.id, EV_BYTE);
        ctx.cancel(self.id, EV_REPEAT);
    }

    fn key_event(&mut self, key: KeyCode, down: bool, ctx: &mut Ctx) -> bool {
        let Some(&code) = self.keys.get(&key) else { return false };
        if down {
            if self.held.contains(&code) {
                return true;
            }
            self.held.push(code);
            self.send(code, ctx);
            if code < 0x70 {
                self.repeat = Some(code);
                ctx.cancel(self.id, EV_REPEAT);
                ctx.schedule_in(self.id, EV_REPEAT, self.delay_time());
            }
        } else {
            self.held.retain(|&c| c != code);
            self.send(code | 0x80, ctx);
            if self.repeat == Some(code) {
                self.repeat = None;
                ctx.cancel(self.id, EV_REPEAT);
            }
        }
        true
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

//! Fujitsu FM-7 parts. The hardware facts follow XM7 (mainetc.c, subctrl.c,
//! display.c, keyboard.c) and MAME's fm7 driver.
//!
//! * `fm7_sys`: the main CPU's I/O at FD00h-FD05h and FD0Fh and the sub system's at
//!   D400h-D40Ah: interrupt flags and masks, the 2.0345ms timer, the main/sub
//!   handshake (HALT, CANCEL, ATTENTION, BUSY), the BASIC ROM switch, BEEP and the
//!   cassette control bits.
//! * `fm7_keyboard`: the keyboard encoder (host keys -> 9-bit FM-7 codes, with
//!   SHIFT / CTRL / GRAPH / CAP / カナ, key repeat and BREAK).
//! * `fm7_video`: the sub system's 48KB VRAM (three 16KB planes B, R, G) with the
//!   scroll offset of D40Eh/D40Fh, and the 640x200 8-colour picture.

use crate::fm7_keys;
use crate::video::fetch_palette;
use emu_core::host::{Layer, OPAQUE};
use emu_core::memory::RegionId;
use emu_core::{key_code, BuildCtx, Ctx, DevId, Device, KeyCode, SigId, StateIo, Time, MS};
use std::collections::HashMap;

// ====================================================================== fm7_sys

/// Main CPU registers 0-6 (FD00h-FD05h, FD0Fh) and sub CPU registers 16-26
/// (D400h-D40Ah) and 29 (D40Dh) of the FM-7's glue logic.
///
/// | reg | port | read | write |
/// |---|---|---|---|
/// | 0 | FD00h | bit 7: key code bit 8, bit 0: 1 (2MHz) | bit 0: cassette out, bit 1: motor |
/// | 1 | FD01h | key code bits 7-0 (clears the key interrupt) | printer data (ignored) |
/// | 2 | FD02h | bit 7: cassette in, bits 6-0 high (no printer) | IRQ mask (bit 0 key, 2 timer, 4 FDC, 5 TxRDY, 6 RxRDY) |
/// | 3 | FD03h | IRQ causes, active low (bit 0 key, 2 timer, 3 FDC / other); reading clears the timer | bit 0 speaker, bit 6 BEEP 205ms, bit 7 BEEP on |
/// | 4 | FD04h | bit 0: 0 = ATTENTION (cleared by the read), bit 1: 0 = BREAK, bit 7: BUSY | - |
/// | 5 | FD05h | bit 7: sub CPU BUSY (or halted) | bit 7: HALT the sub CPU, bit 6: CANCEL interrupt, bit 0: run the Z80 card (with `z80card`) |
/// | 6 | FD0Fh | F-BASIC ROM on | F-BASIC ROM off (RAM) |
/// | 16 | D400h | bit 7: key code bit 8 | - |
/// | 17 | D401h | key code bits 7-0 (clears the key interrupt) | - |
/// | 18 | D402h | acknowledges CANCEL | - |
/// | 19 | D403h | BEEP 205ms | - |
/// | 20 | D404h | ATTENTION (FIRQ on the main CPU) | - |
/// | 24 | D408h | display on | display off |
/// | 25 | D409h | VRAM access on | VRAM access off |
/// | 26 | D40Ah | BUSY off (ready) | BUSY on |
/// | 29 | D40Dh | INS LED on | INS LED off |
///
/// inputs:  key_code, key_stb (each change: a new key), brk (BREAK held),
///          mfd (FDC interrupt request), ext_irq (other IRQ sources, FD03h bit 3),
///          txrdy, rxrdy (the RS-232C card's 8251: FD03h bit 3 too),
///          cmt_in (cassette read level), dos (1: DOS boot mode: F-BASIC ROM off at reset),
///          z80card (1: a Z80 card is fitted, so FD05h bit 0 switches CPUs)
/// outputs: main_irq, main_firq, sub_irq, sub_firq, sub_halt, basic_rom, crt_on,
///          vram_access, beep (the tone is on), cmt_out, cmt_motor, busy, ins_led,
///          z80 (1: the Z80 runs and the main 6809 is halted; off at reset)
pub struct Fm7Sys {
    id: DevId,
    key_code: SigId,
    brk: SigId,
    mfd: SigId,
    ext_irq: SigId,
    txrdy: SigId,
    rxrdy: SigId,
    cmt_in: SigId,
    dos: SigId,
    z80card: SigId,
    o_main_irq: SigId,
    o_main_firq: SigId,
    o_sub_irq: SigId,
    o_sub_firq: SigId,
    o_sub_halt: SigId,
    o_basic: SigId,
    o_crt: SigId,
    o_vram: SigId,
    o_beep: SigId,
    o_cmt_out: SigId,
    o_cmt_motor: SigId,
    o_busy: SigId,
    o_ins_led: SigId,
    o_z80: SigId,
    timer_period: Time,
    key_flag: bool,
    mask: u8,
    timer_flag: bool,
    speaker: bool,
    beep: bool,
    halt: bool,
    cancel: bool,
    attn: bool,
    busy: bool,
    basic: bool,
    crt: bool,
    vram_access: bool,
    cmt: u8,
    ins_led: bool,
    z80: bool,
}

const EV_TIMER: u32 = 0;
const EV_BEEP: u32 = 1;

impl Fm7Sys {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        // listened to only: each change is a new key
        bc.input_listen("key_stb", 0, 0);
        Ok(Fm7Sys {
            id: bc.id,
            key_code: bc.input("key_code", 0),
            brk: bc.input_listen("brk", 0, 1),
            mfd: bc.input_listen("mfd", 0, 2),
            ext_irq: bc.input_listen("ext_irq", 0, 3),
            txrdy: bc.input_listen("txrdy", 0, 3),
            rxrdy: bc.input_listen("rxrdy", 0, 3),
            cmt_in: bc.input("cmt_in", 0),
            dos: bc.input("dos", 0),
            z80card: bc.input("z80card", 0),
            o_main_irq: bc.output("main_irq"),
            o_main_firq: bc.output("main_firq"),
            o_sub_irq: bc.output("sub_irq"),
            o_sub_firq: bc.output("sub_firq"),
            o_sub_halt: bc.output("sub_halt"),
            o_basic: bc.output("basic_rom"),
            o_crt: bc.output("crt_on"),
            o_vram: bc.output("vram_access"),
            o_beep: bc.output("beep"),
            o_cmt_out: bc.output("cmt_out"),
            o_cmt_motor: bc.output("cmt_motor"),
            o_busy: bc.output("busy"),
            o_ins_led: bc.output("ins_led"),
            o_z80: bc.output("z80"),
            // the 4.9152MHz clock divided down: 2.0345ms
            timer_period: (bc.float("timer_us", 2034.5) * 1e6) as Time,
            key_flag: false,
            mask: 0,
            timer_flag: false,
            speaker: false,
            beep: false,
            halt: false,
            cancel: false,
            attn: false,
            busy: true,
            basic: true,
            crt: false,
            vram_access: false,
            cmt: 0,
            ins_led: false,
            z80: false,
        })
    }

    /// The causes FD03h shows together in bit 3.
    fn ext_flag(&self, ctx: &Ctx) -> bool {
        let on = |bit: u8, s: SigId| self.mask & bit != 0 && ctx.signal(s) != 0;
        on(0x10, self.mfd) || on(0x20, self.txrdy) || on(0x40, self.rxrdy) || ctx.signal(self.ext_irq) != 0
    }

    /// Recompute every output from the flags.
    fn update(&self, ctx: &mut Ctx) {
        let key_main = self.key_flag && self.mask & 0x01 != 0;
        let irq = key_main || self.timer_flag || self.ext_flag(ctx);
        ctx.set_signal(self.o_main_irq, irq as u32);
        ctx.set_signal(self.o_main_firq, (self.attn || ctx.signal(self.brk) != 0) as u32);
        ctx.set_signal(self.o_sub_firq, (self.key_flag && self.mask & 0x01 == 0) as u32);
        ctx.set_signal(self.o_sub_irq, self.cancel as u32);
        ctx.set_signal(self.o_sub_halt, self.halt as u32);
        ctx.set_signal(self.o_basic, self.basic as u32);
        ctx.set_signal(self.o_crt, self.crt as u32);
        ctx.set_signal(self.o_vram, self.vram_access as u32);
        ctx.set_signal(self.o_beep, (self.beep && self.speaker) as u32);
        ctx.set_signal(self.o_cmt_out, (self.cmt & 1) as u32);
        ctx.set_signal(self.o_cmt_motor, (self.cmt >> 1 & 1) as u32);
        ctx.set_signal(self.o_busy, self.busy as u32);
        ctx.set_signal(self.o_ins_led, self.ins_led as u32);
        ctx.set_signal(self.o_z80, self.z80 as u32);
    }

    fn key_hi(&self, ctx: &Ctx) -> u8 {
        if ctx.signal(self.key_code) & 0x100 != 0 { 0xFF } else { 0x7F }
    }

    fn key_lo(&mut self, ctx: &mut Ctx) -> u8 {
        self.key_flag = false;
        self.update(ctx);
        ctx.signal(self.key_code) as u8
    }

    fn beep_once(&mut self, ctx: &mut Ctx) {
        self.beep = true;
        ctx.schedule_in(self.id, EV_BEEP, 205 * MS);
        self.update(ctx);
    }
}

impl Device for Fm7Sys {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.key_flag = false;
        self.mask = 0;
        self.timer_flag = false;
        self.speaker = false;
        self.beep = false;
        self.halt = false;
        self.ins_led = false;
        self.z80 = false;
        self.cancel = false;
        self.attn = false;
        self.busy = true;
        self.basic = ctx.signal(self.dos) == 0;
        self.crt = false;
        self.vram_access = false;
        self.cmt = 0;
        ctx.cancel(self.id, EV_BEEP);
        ctx.schedule_in(self.id, EV_TIMER, self.timer_period);
        self.update(ctx);
    }

    fn io_regs(&self) -> u32 {
        27
    }

    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        match reg {
            0 => self.key_hi(ctx),
            1 => self.key_lo(ctx),
            2 => 0x7F | if ctx.signal(self.cmt_in) != 0 { 0x80 } else { 0 },
            3 => {
                let mut v = 0xFF;
                if self.key_flag && self.mask & 0x01 != 0 {
                    v &= !0x01;
                }
                if self.timer_flag {
                    v &= !0x04;
                    self.timer_flag = false;
                }
                if self.ext_flag(ctx) {
                    v &= !0x08;
                }
                self.update(ctx);
                v
            }
            4 => {
                let mut v = if self.busy { 0xFF } else { 0x7F };
                if self.attn {
                    v &= !0x01;
                    self.attn = false;
                }
                if ctx.signal(self.brk) != 0 {
                    v &= !0x02;
                }
                self.update(ctx);
                v
            }
            5 => {
                if self.busy || self.halt {
                    0xFE
                } else {
                    0x7E
                }
            }
            6 => {
                self.basic = true;
                self.update(ctx);
                0xFF
            }
            16 => self.key_hi(ctx),
            17 => self.key_lo(ctx),
            18 => {
                self.cancel = false;
                self.update(ctx);
                0xFF
            }
            19 => {
                self.beep_once(ctx);
                0xFF
            }
            20 => {
                self.attn = true;
                self.update(ctx);
                // let the main CPU see it now
                ctx.yield_now();
                0xFF
            }
            24 => {
                self.crt = true;
                self.update(ctx);
                0xFF
            }
            25 => {
                self.vram_access = true;
                self.update(ctx);
                0xFF
            }
            26 => {
                self.busy = false;
                self.update(ctx);
                ctx.yield_now();
                0xFF
            }
            29 => {
                self.ins_led = true;
                self.update(ctx);
                0xFF
            }
            _ => 0xFF,
        }
    }

    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        match reg {
            0 => self.cmt = v & 3,
            2 => self.mask = v,
            3 => {
                self.speaker = v & 0x01 != 0;
                if v & 0x40 != 0 {
                    self.beep_once(ctx);
                    return;
                }
                self.beep = v & 0x80 != 0;
            }
            5 => {
                self.halt = v & 0x80 != 0;
                if self.halt {
                    self.busy = true;
                }
                if v & 0x40 != 0 {
                    self.cancel = true;
                }
                // bit 0: the 6809 halts and the Z80 runs, or the other way round
                self.z80 = v & 0x01 != 0 && ctx.signal(self.z80card) != 0;
                self.update(ctx);
                // the sub CPU (and the other main CPU) catch up to this moment before going on
                ctx.yield_now();
                return;
            }
            6 => self.basic = false,
            24 => self.crt = false,
            25 => self.vram_access = false,
            26 => {
                self.busy = true;
                ctx.yield_now();
            }
            29 => self.ins_led = false,
            _ => return,
        }
        self.update(ctx);
    }

    fn on_signal(&mut self, input: u32, _value: u32, ctx: &mut Ctx) {
        if input == 0 {
            // a new key from the encoder
            self.key_flag = true;
        }
        self.update(ctx);
    }

    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        match tag {
            EV_TIMER => {
                // the timer clocks the mask bit into the flag
                self.timer_flag = self.mask & 0x04 != 0;
                ctx.schedule_in(self.id, EV_TIMER, self.timer_period);
            }
            _ => self.beep = false,
        }
        self.update(ctx);
    }

    fn query(&self, key: &str) -> Option<i64> {
        Some(match key {
            "mask" => self.mask as i64,
            "busy" => self.busy as i64,
            "halt" => self.halt as i64,
            "key_flag" => self.key_flag as i64,
            "timer_flag" => self.timer_flag as i64,
            "ins_led" => self.ins_led as i64,
            "z80" => self.z80 as i64,
            _ => return None,
        })
    }

    fn debug_state(&self) -> String {
        format!(
            "mask={:02X} key={} timer={} attn={} cancel={} halt={} busy={} basic={} crt={} beep={}",
            self.mask, self.key_flag as u8, self.timer_flag as u8, self.attn as u8, self.cancel as u8, self.halt as u8, self.busy as u8, self.basic as u8, self.crt as u8, self.beep as u8
        )
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.key_flag);
        s.f(&mut self.mask);
        s.f(&mut self.timer_flag);
        s.f(&mut self.speaker);
        s.f(&mut self.beep);
        s.f(&mut self.halt);
        s.f(&mut self.cancel);
        s.f(&mut self.attn);
        s.f(&mut self.busy);
        s.f(&mut self.basic);
        s.f(&mut self.crt);
        s.f(&mut self.vram_access);
        s.f(&mut self.cmt);
        s.f(&mut self.ins_led);
        s.f(&mut self.z80);
    }
}

// ====================================================================== fm7_keyboard

const K_CTRL: u8 = 0x52;
const K_LSHIFT: u8 = 0x53;
const K_RSHIFT: u8 = 0x54;
const K_CAP: u8 = 0x55;
const K_GRAPH: u8 = 0x56;
const K_KANA: u8 = 0x5A;
const K_BREAK: u8 = 0x5C;

/// Host key -> FM-7 key number on a Japanese keyboard.
fn host_keys() -> HashMap<KeyCode, u8> {
    let fixed: [(&str, u8); 56] = [
        ("Escape", 0x01),
        ("Minus", 0x0C),
        ("Equal", 0x0D),
        ("IntlYen", 0x0E),
        ("Backspace", 0x0F),
        ("Tab", 0x10),
        ("BracketLeft", 0x1B),
        ("BracketRight", 0x1C),
        ("Enter", 0x1D),
        ("Semicolon", 0x27),
        ("Quote", 0x28),
        ("Backslash", 0x29),
        ("Comma", 0x31),
        ("Period", 0x32),
        ("Slash", 0x33),
        ("IntlRo", 0x34),
        ("Space", 0x35),
        ("NonConvert", 0x35),
        ("Convert", 0x35),
        ("NumpadMultiply", 0x36),
        ("NumpadDivide", 0x37),
        ("NumpadAdd", 0x38),
        ("NumpadSubtract", 0x39),
        ("Numpad7", 0x3A),
        ("Numpad8", 0x3B),
        ("Numpad9", 0x3C),
        ("NumpadEqual", 0x3D),
        ("Numpad4", 0x3E),
        ("Numpad5", 0x3F),
        ("Numpad6", 0x40),
        ("NumpadComma", 0x41),
        ("Numpad1", 0x42),
        ("Numpad2", 0x43),
        ("Numpad3", 0x44),
        ("NumpadEnter", 0x45),
        ("Numpad0", 0x46),
        ("NumpadDecimal", 0x47),
        ("Insert", 0x48),
        ("End", 0x49),       // EL
        ("PageUp", 0x4A),    // CLS
        ("Delete", 0x4B),
        ("PageDown", 0x4C),  // DUP
        ("ArrowUp", 0x4D),
        ("Home", 0x4E),
        ("ArrowLeft", 0x4F),
        ("ArrowDown", 0x50),
        ("ArrowRight", 0x51),
        ("ControlLeft", K_CTRL),
        ("ControlRight", K_CTRL),
        ("ShiftLeft", K_LSHIFT),
        ("ShiftRight", K_RSHIFT),
        ("CapsLock", K_CAP),
        ("AltLeft", K_GRAPH),
        ("AltRight", K_GRAPH),
        ("KanaMode", K_KANA),
        ("Pause", K_BREAK),
    ];
    let mut v: Vec<(String, u8)> = fixed.iter().map(|(n, k)| (n.to_string(), *k)).collect();
    for (i, d) in "1234567890".chars().enumerate() {
        v.push((format!("Digit{}", d), 0x02 + i as u8));
    }
    for (row, base) in [("QWERTYUIOP", 0x11u8), ("ASDFGHJKL", 0x1E), ("ZXCVBNM", 0x2A)] {
        for (i, c) in row.chars().enumerate() {
            v.push((format!("Key{}", c), base + i as u8));
        }
    }
    for i in 0..10u8 {
        v.push((format!("F{}", i + 1), 0x5D + i));
    }
    v.into_iter().filter_map(|(n, k)| Some((key_code(&n)?, k))).collect()
}

/// The FM-7 keyboard encoder: it turns key presses into 9-bit codes and
/// announces each one (the CPUs read it at FD00h/FD01h or D400h/D401h).
///
/// params:  keymap (optional file: `[keys]` host key name = FM-7 key number, as in
///          the table below; replaces the built-in Japanese layout),
///          repeat_ms (700), repeat_every_ms (70)
/// outputs: code (the last code), stb (changes with every code), brk (BREAK held)
///
/// Key numbers: 01h ESC, 02h-0Bh 1-0, 0Ch-0Eh - ^ ¥, 0Fh BS, 10h TAB, 11h-1Ah Q-P,
/// 1Bh @, 1Ch [, 1Dh RETURN, 1Eh-26h A-L, 27h ;, 28h :, 29h ], 2Ah-30h Z-M, 31h-33h
/// , . /, 34h _, 35h space, 36h-47h ten-key, 48h INS, 49h EL, 4Ah CLS, 4Bh DEL,
/// 4Ch DUP, 4Dh ↑, 4Eh HOME, 4Fh ←, 50h ↓, 51h →, 52h CTRL, 53h/54h SHIFT, 55h CAP,
/// 56h GRAPH, 5Ah カナ, 5Ch BREAK, 5Dh-66h PF1-PF10. SHIFT+CTRL+0 turns key repeat
/// off, SHIFT+CTRL+1 on.
pub struct Fm7Keyboard {
    id: DevId,
    o_code: SigId,
    o_stb: SigId,
    o_brk: SigId,
    keys: HashMap<KeyCode, u8>,
    held: Vec<KeyCode>,
    lshift: bool,
    rshift: bool,
    ctrl: bool,
    graph: bool,
    caps: bool,
    kana: bool,
    brk: bool,
    repeat_on: bool,
    /// the host key repeating and the code it repeats
    repeat_key: Option<KeyCode>,
    repeat_code: u16,
    /// host keys typed as characters (character input), until released
    char_held: Vec<KeyCode>,
    repeat_first: Time,
    repeat_next: Time,
    code: u16,
    stb: u16,
}

fn load_fm7_keymap(bc: &BuildCtx, path: &str) -> Result<HashMap<KeyCode, u8>, String> {
    let text = String::from_utf8(bc.load_file(path)?).map_err(|_| format!("{}: not UTF-8", path))?;
    let t: toml::Table = toml::from_str(&text).map_err(|e| format!("{}: {}", path, e))?;
    let keys = t.get("keys").and_then(|v| v.as_table()).ok_or_else(|| format!("{}: missing [keys]", path))?;
    let mut m = HashMap::new();
    for (name, v) in keys {
        let code = key_code(name).ok_or_else(|| format!("{}: unknown host key '{}'", path, name))?;
        let n = v.as_integer().filter(|n| (1..0x80).contains(n)).ok_or_else(|| format!("{}: '{}': expected an FM-7 key number", path, name))?;
        m.insert(code, n as u8);
    }
    Ok(m)
}

impl Fm7Keyboard {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let keys = match bc.str("keymap").map(|s| s.to_string()) {
            Some(p) => load_fm7_keymap(bc, &p)?,
            None => host_keys(),
        };
        // the encoder sends character codes: the host's characters can be typed as they are
        bc.w.char_input = true;
        Ok(Fm7Keyboard {
            id: bc.id,
            o_code: bc.output("code"),
            o_stb: bc.output("stb"),
            o_brk: bc.output("brk"),
            keys,
            held: vec![],
            lshift: false,
            rshift: false,
            ctrl: false,
            graph: false,
            caps: false,
            kana: false,
            brk: false,
            repeat_on: true,
            repeat_key: None,
            repeat_code: 0,
            char_held: vec![],
            repeat_first: (bc.float("repeat_ms", 700.0) * MS as f64) as Time,
            repeat_next: (bc.float("repeat_every_ms", 70.0) * MS as f64) as Time,
            code: 0,
            stb: 0,
        })
    }

    /// The code of key `k` with the current modifiers (None: the key gives nothing).
    pub fn translate(&self, k: u8) -> Option<u16> {
        let shift = self.lshift || self.rshift;
        let table = if self.ctrl {
            fm7_keys::CTRL
        } else if self.graph {
            fm7_keys::GRAPH
        } else if self.kana {
            fm7_keys::KANA
        } else if self.caps {
            fm7_keys::CAPS
        } else {
            fm7_keys::NORM
        };
        let (_, n, s) = table.iter().find(|e| e.0 == k)?;
        let c = if shift { *s } else { *n };
        (c != 0xFFFF).then_some(c)
    }

    fn send(&mut self, code: u16, ctx: &mut Ctx) {
        self.code = code;
        self.stb = self.stb.wrapping_add(1);
        ctx.set_signal(self.o_code, code as u32);
        ctx.set_signal(self.o_stb, self.stb as u32);
    }

    /// Send `code` and repeat it while host key `key` is held (PF keys do not repeat).
    fn press(&mut self, key: KeyCode, code: u16, ctx: &mut Ctx) {
        self.send(code, ctx);
        if !(0x101..=0x10A).contains(&code) {
            self.repeat_key = Some(key);
            self.repeat_code = code;
            ctx.schedule_in(self.id, 0, self.repeat_first);
        }
    }

    fn stop_repeat(&mut self, key: KeyCode, ctx: &mut Ctx) {
        if self.repeat_key == Some(key) {
            self.repeat_key = None;
            ctx.cancel(self.id, 0);
        }
    }

    /// Host key `key` went down: FM-7 key number `k`, not a modifier.
    fn make(&mut self, key: KeyCode, k: u8, ctx: &mut Ctx) {
        let shift = self.lshift || self.rshift;
        if shift && self.ctrl {
            match k {
                0x0B | 0x46 => {
                    self.repeat_on = false;
                    return;
                }
                0x02 | 0x42 => {
                    self.repeat_on = true;
                    return;
                }
                _ => {}
            }
        }
        ctx.cancel(self.id, 0);
        self.repeat_key = None;
        let Some(code) = self.translate(k) else { return };
        self.press(key, code, ctx);
    }
}

impl Device for Fm7Keyboard {
    fn reset(&mut self, ctx: &mut Ctx) {
        ctx.cancel(self.id, 0);
        self.repeat_key = None;
        self.repeat_on = true;
        self.kana = false;
        self.caps = false;
        ctx.set_signal(self.o_code, self.code as u32);
        ctx.set_signal(self.o_brk, self.brk as u32);
    }

    fn release_keys(&mut self) {
        self.held.clear();
        self.char_held.clear();
        self.lshift = false;
        self.rshift = false;
        self.ctrl = false;
        self.graph = false;
        self.brk = false;
    }

    fn key_event(&mut self, key: KeyCode, down: bool, ctx: &mut Ctx) -> bool {
        let Some(&k) = self.keys.get(&key) else { return false };
        if down {
            if self.held.contains(&key) {
                // the host's own auto-repeat: the encoder repeats by itself
                return true;
            }
            self.held.push(key);
        } else {
            self.held.retain(|h| *h != key);
        }
        match k {
            K_CTRL => self.ctrl = down,
            K_LSHIFT => self.lshift = down,
            K_RSHIFT => self.rshift = down,
            K_GRAPH => self.graph = down,
            K_CAP if down => self.caps = !self.caps,
            K_KANA if down => self.kana = !self.kana,
            K_CAP | K_KANA => {}
            K_BREAK => {
                self.brk = down;
                ctx.set_signal(self.o_brk, down as u32);
            }
            _ if down => self.make(key, k, ctx),
            _ => self.stop_repeat(key, ctx),
        }
        true
    }

    fn char_event(&mut self, key: KeyCode, ch: Option<char>, down: bool, ctx: &mut Ctx) -> bool {
        if down {
            // type the host's character, unless the FM-7's own modifiers make
            // something else of the key
            let Some(c) = ch.filter(|c| (' '..='~').contains(c)) else { return false };
            if self.kana || self.ctrl || self.graph {
                return false;
            }
            if self.held.contains(&key) {
                return true;
            }
            self.held.push(key);
            self.char_held.push(key);
            ctx.cancel(self.id, 0);
            self.press(key, c as u16, ctx);
            true
        } else if let Some(i) = self.char_held.iter().position(|k| *k == key) {
            self.char_held.swap_remove(i);
            self.held.retain(|h| *h != key);
            self.stop_repeat(key, ctx);
            true
        } else {
            false
        }
    }

    fn on_event(&mut self, _tag: u32, ctx: &mut Ctx) {
        if self.repeat_key.is_none() {
            return;
        }
        if self.repeat_on {
            self.send(self.repeat_code, ctx);
        }
        ctx.schedule_in(self.id, 0, self.repeat_next);
    }

    fn query(&self, key: &str) -> Option<i64> {
        match key {
            "kana" => Some(self.kana as i64),
            "caps" => Some(self.caps as i64),
            // the lamps of CAP and カナ (INS's is the main side's `ins_led`)
            "lamps" => Some(self.caps as i64 | (self.kana as i64) << 1),
            _ => None,
        }
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.lshift);
        s.f(&mut self.rshift);
        s.f(&mut self.ctrl);
        s.f(&mut self.graph);
        s.f(&mut self.caps);
        s.f(&mut self.kana);
        s.f(&mut self.brk);
        s.f(&mut self.repeat_on);
        s.f(&mut self.repeat_key);
        s.f(&mut self.repeat_code);
        s.f(&mut self.code);
        s.f(&mut self.stb);
    }
}

// ====================================================================== fm7_video

/// The sub system's VRAM and the 640x200 picture. Mapped with `rw = "@name"` over
/// the sub CPU's 0000h-BFFFh: 0000h-3FFFh blue, 4000h-7FFFh red, 8000h-BFFFh green.
/// The CPU and the display both see address `a` of a plane at `(a + offset) & 3FFFh`,
/// so changing the offset scrolls the picture.
///
/// regs:    0 = D40Eh (offset bits 13-8), 1 = D40Fh (offset bits 7-5; the FM-7 has
///          no finer steps)
/// inputs:  access_mask (bit n = 1: plane n cannot be read (FFh) or written; FD37h
///          bits 2-0), display_mask (bit n = 1: plane n is not shown; FD37h bits 6-4)
/// params:  vram (region, 48KB), palette (colour index: bit 0 blue, 1 red, 2 green)
pub struct Fm7Video {
    vram: RegionId,
    palette: DevId,
    access_mask: SigId,
    display_mask: SigId,
    offset: u16,
}

impl Fm7Video {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(Fm7Video {
            vram: bc.region("vram")?,
            palette: bc.device("palette")?.ok_or_else(|| format!("fm7_video '{}': needs 'palette'", bc.name))?,
            access_mask: bc.input("access_mask", 0),
            display_mask: bc.input("display_mask", 0),
            offset: 0,
        })
    }

    /// Where CPU address `a` (0000h-BFFFh) is in the region, or None for a plane
    /// the CPU may not touch.
    fn phys(&self, a: u32, ctx: &Ctx) -> Option<usize> {
        let plane = (a >> 14) & 3;
        if plane > 2 || ctx.signal(self.access_mask) & (1 << plane) != 0 {
            return None;
        }
        Some(((a & 0xC000) | ((a + self.offset as u32) & 0x3FFF)) as usize)
    }
}

impl Device for Fm7Video {
    fn reset(&mut self, _ctx: &mut Ctx) {
        self.offset = 0;
    }

    fn io_regs(&self) -> u32 {
        2
    }

    fn io_write(&mut self, reg: u32, v: u8, _ctx: &mut Ctx) {
        self.offset = match reg {
            0 => ((v as u16 & 0x3F) << 8) | (self.offset & 0x00FF),
            _ => (self.offset & 0x3F00) | (v as u16 & 0xE0),
        };
    }

    fn mem_read(&mut self, offset: u32, ctx: &mut Ctx) -> u8 {
        match self.phys(offset, ctx) {
            Some(p) => ctx.w.mem.region(self.vram)[p],
            None => 0xFF,
        }
    }

    fn mem_write(&mut self, offset: u32, v: u8, ctx: &mut Ctx) {
        if let Some(p) = self.phys(offset, ctx) {
            ctx.w.mem.region_mut(self.vram)[p] = v;
        }
    }

    fn render(&mut self, ctx: &mut Ctx, out: &mut Layer) {
        out.resize(640, 200);
        let pal = fetch_palette(ctx, self.palette);
        let lut: Vec<u32> = (0..8).map(|i| OPAQUE | pal.get(i).copied().unwrap_or(0)).collect();
        let show = !ctx.signal(self.display_mask) & 7;
        let m = |p: u32| if show & (1 << p) != 0 { 0xFF } else { 0 };
        let (mb, mr, mg) = (m(0), m(1), m(2));
        let vram = ctx.w.mem.region(self.vram);
        for y in 0..200usize {
            let row = &mut out.pixels[y * 640..(y + 1) * 640];
            for xb in 0..80usize {
                let a = (y * 80 + xb + self.offset as usize) & 0x3FFF;
                let (b, r, g) = (vram[a] & mb, vram[0x4000 + a] & mr, vram[0x8000 + a] & mg);
                for bit in 0..8 {
                    let s = 7 - bit;
                    let i = ((b >> s) & 1) | ((r >> s) & 1) << 1 | ((g >> s) & 1) << 2;
                    row[xb * 8 + bit] = lut[i as usize];
                }
            }
        }
    }

    fn query(&self, key: &str) -> Option<i64> {
        (key == "offset").then_some(self.offset as i64)
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.offset);
    }
}

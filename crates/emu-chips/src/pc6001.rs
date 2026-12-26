//! NEC PC-6001mkII specific parts: the keyboard/cassette sub-CPU (an i8049 whose
//! program is not available, so it is emulated at the level of its protocol) with the
//! interrupt and timer logic around it, and the mkII video.
//!
//! Behaviour follows MAME's pc6001 driver (BSD-3-Clause, Angelo Salese), which
//! documents the sub-CPU commands, key codes, interrupt vectors and screen modes.

use emu_core::host::{key_code, Layer, OPAQUE, PAD_B0, PAD_DOWN, PAD_LEFT, PAD_RIGHT, PAD_UP};
use emu_core::memory::RegionId;
use emu_core::{BuildCtx, Ctx, DevId, Device, KeyCode, MediaCmd, MediaInfo, MediaKind, MediaStatus, SigId, StateIo, TapeState, TapeStatus, MS, SEC, US};

// ====================================================================== p6_sub

const EV_TIMER: u32 = 0;
const EV_REPEAT: u32 = 1;
const EV_JOY: u32 = 2;
const EV_TAPE: u32 = 3;
const EV_VRTC_END: u32 = 4;

const IRQ_SUB: u8 = 1;
const IRQ_JOY: u8 = 2;
const IRQ_TIMER: u8 = 4;
const IRQ_VRTC: u8 = 8;
const IRQ_SERIAL: u8 = 16;

// on_signal input indices
const IN_JOY1: u32 = 2;
const IN_SR: u32 = 3;
const IN_VRTC: u32 = 4;
const IN_SERIAL: u32 = 5;

/// The PAGE key's place in the matrix
const PAGE: (usize, usize) = (9, 3);

/// TV reservation data at power-on (PC6001VX)
const TVR_RESET: [u8; 32] = {
    let mut t = [0xFF; 32];
    t[0] = 0xA6;
    t
};

/// Key codes the sub-CPU sends: [normal, shift, kana, kana+shift][row * 8 + bit]
/// (matrix of 10 rows; row 0: -, CTRL, SHIFT, GRAPH; row 9: かな, INS, DEL, PAGE,
/// HOME/CLR, and the MODE and CAPS of the machines after the PC-6001; their codes as
/// PC6001VX has them). F0h-FFh (70h-7Fh with かな) come with the function keys' vector,
/// all but PAGE.
#[rustfmt::skip]
static KEYTABLE: [[u8; 80]; 4] = [
    [0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00, 0x31,0x71,0x61,0x7a,0x6b,0x69,0x38,0x2c,
     0x32,0x77,0x73,0x78,0x6c,0x6f,0x39,0x2e, 0x33,0x65,0x64,0x63,0x3b,0x70,0xf0,0x2f,
     0x34,0x72,0x66,0x76,0x3a,0x40,0xf1,0x5f, 0x35,0x74,0x67,0x62,0x5d,0x5b,0xf2,0x20,
     0x36,0x79,0x68,0x6e,0x2d,0x5e,0xf3,0x30, 0x37,0x75,0x6a,0x6d,0x00,0x5c,0xf4,0x00,
     0x0d,0xfa,0x1e,0x1f,0x1c,0x1d,0x09,0x1b, 0x00,0x12,0x08,0xfe,0x0b,0xfd,0xfb,0x00],
    [0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00, 0x21,0x51,0x41,0x5a,0x4b,0x49,0x28,0x3c,
     0x22,0x57,0x53,0x58,0x4c,0x4f,0x29,0x3e, 0x23,0x45,0x44,0x43,0x2b,0x50,0xf5,0x3f,
     0x24,0x52,0x46,0x56,0x2a,0x40,0xf6,0x5f, 0x25,0x54,0x47,0x42,0x7d,0x7b,0xf7,0x20,
     0x26,0x59,0x48,0x4e,0x3d,0x7e,0xf8,0x30, 0x27,0x55,0x4a,0x4d,0x00,0x7c,0xf9,0x00,
     0x0d,0xfa,0x1e,0x1f,0x1c,0x1d,0x09,0x1b, 0x00,0x12,0x08,0xfe,0x0c,0xfd,0xfb,0x00],
    [0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00, 0xe7,0xe0,0xe1,0xe2,0xe9,0xe6,0xf5,0xe8,
     0xec,0xe3,0xe4,0x9b,0xf8,0xf7,0xf6,0xf9, 0x91,0x92,0x9c,0x9f,0xfa,0x9e,0x70,0xf2,
     0x93,0x9d,0xea,0xeb,0x99,0xde,0x71,0xfb, 0x94,0x96,0x97,0x9a,0xf1,0xdf,0x72,0x20,
     0x95,0xfd,0x98,0xf0,0xee,0xed,0x73,0xfc, 0xf4,0xe5,0xef,0xf3,0x00,0xb0,0x74,0x00,
     0x0d,0x7a,0x1e,0x1f,0x1c,0x1d,0x09,0x1b, 0x00,0x12,0x08,0xfe,0x0b,0x7d,0x7b,0x00],
    [0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00, 0xe7,0xe0,0xe1,0x8f,0xe9,0xe6,0x8d,0xa4,
     0xec,0xe3,0xe4,0x9b,0xf8,0xf7,0x8e,0xa1, 0x87,0x88,0x9c,0x9f,0xfa,0x9e,0x75,0xa5,
     0x89,0x9d,0xea,0xeb,0x99,0xde,0x76,0xfb, 0x8a,0x96,0x97,0x9a,0xa3,0xa2,0x77,0x20,
     0x95,0xfd,0x98,0xf0,0xee,0xed,0x78,0x86, 0x8c,0xe5,0xef,0xf3,0x00,0xb0,0x79,0x00,
     0x0d,0x7a,0x1e,0x1f,0x1c,0x1d,0x09,0x1b, 0x00,0x12,0x08,0xfe,0x0c,0x7d,0x7b,0x00],
];

/// The same for GRAPH, rows 1-7: codes that come with the function keys' vector (the
/// sub-CPU's own program, whose dump at hand has a wrong byte for 年 (Y); that one as
/// PC6001VX has it). SHIFT and CTRL come before GRAPH, and with かな it gives nothing.
#[rustfmt::skip]
static GRAPHTABLE: [u8; 56] = [
    0x07,0x00,0x00,0x00,0x00,0x16,0x0d,0x1f, 0x01,0x00,0x0c,0x1c,0x1e,0x00,0x0e,0x1d,
    0x02,0x18,0x14,0x1a,0x82,0x10,0xf0,0x80, 0x03,0x12,0x15,0x11,0x81,0x00,0xf1,0x83,
    0x04,0x19,0x13,0x1b,0x85,0x84,0xf2,0x00, 0x05,0x08,0x0a,0x00,0x17,0x00,0xf3,0x0f,
    0x06,0x00,0x00,0x0b,0x00,0x09,0xf4,0x00];

/// PC-6001 sub-CPU (keyboard, cassette, keyboard-joystick) plus the main CPU's
/// interrupt logic and timer, seen through the 8255 at 90h-93h.
///
/// regs:    0 read key/tape data, write sub-CPU command; 1 printer data;
///          2 port C; 3 8255 control (port C bit set/reset)
/// params:  keymap (file: `[keys]` host key -> [row, bit] of the 10x8 matrix)
/// inputs:  timer_on (timer running), timer_div (F6h), timer_vector (F7h),
///          timer_mask (F3h bit 2), motor (cassette relay, B0h bit 3), rxrdy (the
///          RS-232C's 8251 has a character)
///
/// Tape bytes keep the real 600/1200 baud spacing (BASIC needs it while it prints
/// "Found:"); the frontend runs the machine at full speed while a tape moves.
/// outputs: int, pc (8255 port C output latch: bit 2 = CGSW, 0 maps the
///          character ROM at 6000h)
/// media:   "tape": .cas / .p6 (the raw bytes the sub-CPU delivers). Recording: the
///          main CPU sends each byte as command 38h followed by the byte; with the
///          deck in record mode (MediaCmd::Record) they are written at the tape
///          position.
///
/// Interrupt vectors: 02h key, 04h RS-232C (once for each command 0Ch, which allows the
/// next one; in SR mode for each character), 14h function key / STOP, 08h tape byte, 12h
/// end of tape, 16h joystick reply, timer: the F7h value.
///
/// PC-6001mkIISR / PC-6601SR (param `sr` = 1, after PC6001VX's IRQ64): regs 4-11 are
/// the vector registers B8h-BFh (sub CPU, joystick, timer, voice, VRTC, RS-232C,
/// printer, external), 12 port FAh (bit n = 1 masks source n; all masked at reset),
/// 13 port FBh (bit n = 1: source n takes its vector from the register). They apply
/// while input `sr_mode` is 1 (SR mode); otherwise the mkII behaviour holds. Input
/// `vrtc` (rising edge, the end of vertical sync) requests the VRTC interrupt
/// (vector 22h) in SR mode while the timer is enabled; it lapses after a line if
/// not taken. The timer counts `timer_div` + 1 periods of 56 CPU clocks in SR mode
/// and 1792 otherwise (`cpu_hz`, 3.58MHz).
///
/// The SR sub-CPU also answers (after PC6001VX's SUB68): 30h TV reservation write
/// (the bytes that follow, up to FFh or 32 of them, are stored), 31h TV reservation
/// read (interrupt 18h, then the stored bytes up to FFh), 32h date (interrupt 1Ah,
/// then five BCD bytes: month << 4 | weekday (Monday 0 - Sunday 6), day, hour,
/// minute, second, from the host's local time). Each read of port 90h after the
/// interrupt gives the next byte.
pub struct P6Sub {
    id: DevId,
    map: Vec<Vec<(u8, u8)>>,
    count: [u8; 80],
    kana: bool,
    /// kana come as katakana (SHIFT + PAGE changes it), not hiragana
    katakana: bool,
    int: SigId,
    pc_out: SigId,
    timer_on: SigId,
    timer_div: SigId,
    timer_vec: SigId,
    timer_mask: SigId,
    motor: SigId,
    pending: u8,
    rxrdy: SigId,
    /// command 0Ch came: the next character received interrupts
    serial_armed: bool,
    sub_vector: u8,
    keycode: u8,
    port_c: u8,
    pc_latch: u8,
    /// host key whose character is repeating, and its code / function-key flag
    repeat: Option<(KeyCode, u8, bool)>,
    /// host keys typed as characters: their matrix positions are held too, so the
    /// game-key reply (STICK/STRIG 0: space, cursors) sees them
    char_held: Vec<KeyCode>,
    // cassette
    tape: Vec<u8>,
    tape_name: String,
    tape_pos: usize,
    tape_loaded: bool,
    tape_modified: bool,
    /// deck in record mode
    recording: bool,
    /// the next byte written to port A is data to record (after command 38h)
    rec_byte: bool,
    cas_switch: bool,
    baud: u32,
    /// a tape byte was delivered and its interrupt not yet taken: the next one waits
    tape_unread: bool,
    /// joystick 1 (`host::PAD_*` bits) as the game-key / joystick reply sees it
    joy: u32,
    // ---- SR
    sr: bool,
    sr_mode: SigId,
    cpu_hz: f64,
    vectors: [u8; 8],
    /// port FAh: masked sources
    sr_mask: u8,
    /// port FBh: sources using their vector register
    sr_vec_on: u8,
    /// TV reservation data (command 30h stores, 31h reads back)
    tvr: [u8; 32],
    /// command 30h: bytes stored so far (None: not receiving)
    tvr_write: Option<u8>,
    /// bytes still to come after the one in `keycode` (31h / 32h replies)
    reply: Vec<u8>,
}

impl P6Sub {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let mut map: Vec<Vec<(u8, u8)>> = vec![vec![]; 256];
        if let Some(path) = bc.str("keymap").map(|s| s.to_string()) {
            let text = String::from_utf8(bc.load_file(&path)?).map_err(|_| "keymap is not UTF-8".to_string())?;
            let t: toml::Table = toml::from_str(&text).map_err(|e| format!("{}: {}", path, e))?;
            let keys = t.get("keys").and_then(|v| v.as_table()).ok_or_else(|| format!("{}: missing [keys]", path))?;
            for (name, v) in keys {
                let code = key_code(name).ok_or_else(|| format!("{}: unknown host key '{}'", path, name))?;
                let arr = v.as_array().ok_or_else(|| format!("{}: '{}' must be [row, bit]", path, name))?;
                let pair = |a: &toml::Value| -> Option<(u8, u8)> {
                    let a = a.as_array()?;
                    Some((a.first()?.as_integer()? as u8, a.get(1)?.as_integer()? as u8))
                };
                let pos: Vec<(u8, u8)> =
                    if arr.first().is_some_and(|x| x.is_array()) { arr.iter().filter_map(pair).collect() } else { pair(v).into_iter().collect() };
                if pos.iter().any(|(r, b)| *r >= 10 || *b > 7) {
                    return Err(format!("{}: '{}' out of the 10x8 matrix", path, name));
                }
                map[code as usize] = pos;
            }
        }
        bc.w.char_input = true;
        bc.input_listen("joy1", 0, IN_JOY1);
        let sr = bc.int("sr", 0) != 0;
        let sr_mode = bc.input_listen("sr_mode", sr as u32, IN_SR);
        if sr {
            bc.input_listen("vrtc", 0, IN_VRTC);
        }
        Ok(P6Sub {
            id: bc.id,
            map,
            count: [0; 80],
            kana: false,
            katakana: false,
            int: bc.output("int"),
            pc_out: bc.output("pc"),
            timer_on: bc.input_listen("timer_on", 0, 0),
            timer_div: bc.input_listen("timer_div", 3, 1),
            timer_vec: bc.input("timer_vector", 0x06),
            timer_mask: bc.input("timer_mask", 0),
            motor: bc.input("motor", 0),
            pending: 0,
            rxrdy: bc.input_listen("rxrdy", 0, IN_SERIAL),
            serial_armed: false,
            sub_vector: 0,
            keycode: 0,
            port_c: 0xFF,
            pc_latch: 0xFF,
            repeat: None,
            char_held: vec![],
            tape: vec![],
            tape_name: String::new(),
            tape_pos: 0,
            tape_loaded: false,
            tape_modified: false,
            recording: false,
            rec_byte: false,
            cas_switch: false,
            baud: 1200,
            tape_unread: false,
            joy: 0,
            sr,
            sr_mode,
            cpu_hz: bc.float("cpu_hz", 3_580_000.0),
            vectors: [0; 8],
            sr_mask: 0xFF,
            sr_vec_on: 0,
            tvr: TVR_RESET,
            tvr_write: None,
            reply: vec![],
        })
    }

    /// An interrupt whose data is several bytes: the first is read with the vector's
    /// data, the rest one per read of port 90h.
    fn sub_irq_data(&mut self, vector: u8, data: &[u8], ctx: &mut Ctx) {
        let Some((first, rest)) = data.split_first() else { return };
        self.keycode = *first;
        self.reply = rest.iter().rev().copied().collect();
        self.sub_irq(vector, ctx);
    }

    /// The date reply of command 32h: the host's local time.
    fn date_bytes() -> [u8; 5] {
        let t = crate::upd1990::host_unix_time() + crate::upd1990::host_utc_offset();
        let days = t.div_euclid(86400);
        let secs = t.rem_euclid(86400);
        let (_, m, d) = crate::upd1990::civil(days);
        // 1970-01-01 was a Thursday; Monday = 0
        let wday = (days + 3).rem_euclid(7);
        let bcd = |v: i64| (((v / 10) << 4) | (v % 10)) as u8;
        [((m << 4) | wday) as u8, bcd(d), bcd(secs / 3600), bcd(secs / 60 % 60), bcd(secs % 60)]
    }

    fn raise(&mut self, bit: u8, ctx: &mut Ctx) {
        self.pending |= bit;
        self.update_int(ctx);
    }

    fn sr_active(&self, ctx: &Ctx) -> bool {
        self.sr && ctx.signal(self.sr_mode) != 0
    }

    /// Requests the CPU may take: in SR mode port FAh masks them.
    fn active(&self, ctx: &Ctx) -> u8 {
        if self.sr_active(ctx) {
            // FAh bits: 0 sub CPU, 1 joystick, 2 timer, 4 VRTC, 5 RS-232C
            let m = self.sr_mask;
            let mut ok = 0;
            for (bit, src) in [(IRQ_SUB, 0), (IRQ_JOY, 1), (IRQ_TIMER, 2), (IRQ_VRTC, 4), (IRQ_SERIAL, 5)] {
                if m & (1 << src) == 0 {
                    ok |= bit;
                }
            }
            self.pending & ok
        } else {
            self.pending
        }
    }

    fn update_int(&mut self, ctx: &mut Ctx) {
        let v = self.active(ctx) != 0;
        ctx.set_signal(self.int, v as u32);
    }

    /// The vector of SR source `src`, or `default`.
    fn sr_vector(&self, src: usize, default: u8, ctx: &Ctx) -> u8 {
        if self.sr_active(ctx) && self.sr_vec_on & (1 << src) != 0 {
            self.vectors[src]
        } else {
            default
        }
    }

    fn sub_irq(&mut self, vector: u8, ctx: &mut Ctx) {
        self.sub_vector = vector;
        self.raise(IRQ_SUB, ctx);
    }

    /// A character waits in the 8251: interrupt, when that is allowed.
    fn serial_irq(&mut self, ctx: &mut Ctx) {
        if ctx.signal(self.rxrdy) != 0 && (self.serial_armed || self.sr_active(ctx)) {
            self.serial_armed = false;
            self.raise(IRQ_SERIAL, ctx);
        }
    }

    /// Count a host key's matrix positions as pressed or released.
    fn hold_matrix(&mut self, key: KeyCode, down: bool) {
        let Some(pos) = self.map.get(key as usize).cloned() else { return };
        for (r, b) in pos {
            let i = r as usize * 8 + b as usize;
            self.count[i] = if down { self.count[i].saturating_add(1) } else { self.count[i].saturating_sub(1) };
        }
    }

    fn held(&self, r: usize, b: usize) -> bool {
        self.count[r * 8 + b] > 0
    }

    fn schedule_timer(&mut self, ctx: &mut Ctx) {
        ctx.cancel(self.id, EV_TIMER);
        if ctx.signal(self.timer_on) != 0 {
            let div = (ctx.signal(self.timer_div) & 0xFF) as u64 + 1;
            if self.sr {
                let clocks = if self.sr_active(ctx) { 56.0 } else { 1792.0 };
                ctx.schedule_in(self.id, EV_TIMER, ((div as f64 * clocks / self.cpu_hz) * SEC as f64) as u64);
            } else {
                // 487.5Hz * 4 / (divider + 1)
                ctx.schedule_in(self.id, EV_TIMER, SEC * 2 * div / 3900);
            }
        }
    }

    /// A key code produced by the keyboard (or typed as a host character).
    fn key(&mut self, code: u8, fnkey: bool, ctx: &mut Ctx) {
        if !self.reply.is_empty() {
            // the sub-CPU is still sending a reply: the key waits (dropped here)
            return;
        }
        if fnkey {
            if code == 0xFA || !self.cas_switch {
                self.keycode = code;
                self.cas_switch = false;
                self.sub_irq(0x14, ctx);
            }
        } else if !self.cas_switch {
            self.keycode = code;
            self.sub_irq(0x02, ctx);
        }
    }

    fn translate(&self, r: usize, b: usize) -> Option<(u8, bool)> {
        if (1..8).contains(&r) && self.held(0, 3) && !self.held(0, 1) && !self.held(0, 2) {
            let code = if self.kana { 0 } else { GRAPHTABLE[(r - 1) * 8 + b] };
            return (code != 0).then_some((code, true));
        }
        let mode = self.held(0, 2) as usize | ((self.kana as usize) << 1);
        let mut res = KEYTABLE[mode][r * 8 + b];
        if res == 0 {
            return None;
        }
        let fn_mask = 0x70 | (((!self.kana) as u8) << 7);
        let fnkey = res & 0xF0 == fn_mask && (r, b) != PAGE;
        if fnkey {
            res |= 0x80;
        } else if self.held(0, 1) && (0x40..0x80).contains(&res) {
            res &= 0x1F; // CTRL
        } else if self.kana && self.katakana && r != 9 {
            // the hiragana 86h-9Fh, E0h-FDh have their katakana at A6h-BFh, C0h-DDh
            res = match res {
                0x86..=0x8F | 0x91..=0x9F => res + 0x20,
                0xE0..=0xFD => res - 0x20,
                _ => res,
            };
        }
        Some((res, fnkey))
    }

    fn joy_code(&self) -> u8 {
        let dirs = (0..8).filter(|b| self.held(8, *b)).fold(0u8, |a, b| a | (1 << b)) & 0x3C;
        let keys = ((self.held(5, 7) as u8) << 7) | dirs | ((self.held(8, 1) as u8) << 1) | self.held(0, 2) as u8;
        keys | Self::pad_bits(self.joy)
    }

    /// A gamepad (`host::PAD_*`) folded into the game-key / joystick reply byte, at
    /// the same bits the cursor keys and space use (up 2, down 3, right 4, left 5,
    /// trigger 7), so a pad used as joystick 1 drives games that read this reply.
    fn pad_bits(pad: u32) -> u8 {
        ((pad & PAD_UP != 0) as u8) << 2
            | ((pad & PAD_DOWN != 0) as u8) << 3
            | ((pad & PAD_RIGHT != 0) as u8) << 4
            | ((pad & PAD_LEFT != 0) as u8) << 5
            | ((pad & (PAD_B0 | PAD_B0 << 1) != 0) as u8) << 7
    }

    fn start_repeat(&mut self, key: KeyCode, code: u8, fnkey: bool, ctx: &mut Ctx) {
        self.repeat = Some((key, code, fnkey));
        ctx.cancel(self.id, EV_REPEAT);
        ctx.schedule_in(self.id, EV_REPEAT, 500 * MS);
    }

    fn tape_next(&mut self, ctx: &mut Ctx) {
        ctx.schedule_in(self.id, EV_TAPE, SEC * 16 / self.baud as u64);
    }
}

impl Device for P6Sub {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.pending = 0;
        self.serial_armed = false;
        ctx.set_signal(self.int, 0);
        self.vectors = [0; 8];
        self.sr_mask = 0xFF;
        self.sr_vec_on = 0;
        self.tvr_write = None;
        self.reply.clear();
        self.port_c = 0xFF;
        self.pc_latch = 0xFF;
        ctx.set_signal(self.pc_out, 0xFF);
        self.cas_switch = false;
        self.rec_byte = false;
        self.baud = 1200;
        self.repeat = None;
        for t in [EV_REPEAT, EV_JOY, EV_TAPE, EV_VRTC_END] {
            ctx.cancel(self.id, t);
        }
        self.schedule_timer(ctx);
    }
    fn io_regs(&self) -> u32 {
        if self.sr {
            14
        } else {
            4
        }
    }
    fn io_read(&mut self, reg: u32, _ctx: &mut Ctx) -> u8 {
        match reg {
            0 => {
                let v = self.keycode;
                if let Some(next) = self.reply.pop() {
                    self.keycode = next;
                }
                v
            }
            2 => self.port_c,
            12 => self.sr_mask,
            13 => self.sr_vec_on,
            _ => 0xFF,
        }
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        match reg {
            0 if self.rec_byte => {
                self.rec_byte = false;
                if self.recording {
                    if self.tape_pos < self.tape.len() {
                        self.tape[self.tape_pos] = v;
                    } else {
                        self.tape.push(v);
                    }
                    self.tape_pos += 1;
                    self.tape_modified = true;
                }
            }
            0 if self.tvr_write.is_some() => {
                let n = self.tvr_write.unwrap_or(0);
                self.tvr[n as usize] = v;
                self.tvr_write = if v == 0xFF || n + 1 >= 32 { None } else { Some(n + 1) };
            }
            0 => match v {
                0x30 if self.sr => self.tvr_write = Some(0),
                0x31 if self.sr => {
                    let end = self.tvr.iter().position(|&b| b == 0xFF).map_or(32, |i| i + 1);
                    let data = self.tvr[..end].to_vec();
                    self.sub_irq_data(0x18, &data, ctx);
                }
                0x32 if self.sr => self.sub_irq_data(0x1A, &Self::date_bytes(), ctx),
                0x38 => self.rec_byte = true,
                0x0C => {
                    self.serial_armed = true;
                    self.serial_irq(ctx);
                }
                0x06 => ctx.schedule_in(self.id, EV_JOY, 3333 * US),
                0x19 | 0x39 => {
                    self.cas_switch = true;
                    self.tape_unread = false;
                    ctx.cancel(self.id, EV_TAPE);
                    self.tape_next(ctx);
                }
                0x1A => {
                    self.cas_switch = false;
                    ctx.cancel(self.id, EV_TAPE);
                }
                0x1D | 0x3D | 0x1E | 0x3E => self.baud = if v & 0x1F == 0x1E { 1200 } else { 600 },
                _ => {}
            },
            2 => {
                self.pc_latch = v;
                ctx.set_signal(self.pc_out, v as u32);
            }
            4..=11 => self.vectors[reg as usize - 4] = v,
            12 => {
                self.sr_mask = v;
                self.update_int(ctx);
            }
            13 => self.sr_vec_on = v,
            3 => {
                if v & 0x80 != 0 {
                    // mode set: outputs cleared
                    self.pc_latch = 0;
                } else {
                    let m = 1 << ((v >> 1) & 7);
                    if v & 1 != 0 {
                        self.port_c |= m;
                        self.pc_latch |= m;
                    } else {
                        self.port_c &= !m;
                        self.pc_latch &= !m;
                    }
                    self.port_c |= 0xA8;
                }
                ctx.set_signal(self.pc_out, self.pc_latch as u32);
            }
            _ => {}
        }
    }
    fn int_ack(&mut self, ctx: &mut Ctx) -> u8 {
        let act = self.active(ctx);
        let v = if act & IRQ_SUB != 0 {
            self.pending &= !IRQ_SUB;
            if self.sub_vector == 0x08 {
                // the tape-data interrupt is being serviced: the next byte may follow
                self.tape_unread = false;
            }
            self.sr_vector(0, self.sub_vector, ctx)
        } else if act & IRQ_JOY != 0 {
            self.pending &= !IRQ_JOY;
            self.sr_vector(1, 0x16, ctx)
        } else if act & IRQ_SERIAL != 0 {
            self.pending &= !IRQ_SERIAL;
            self.sr_vector(5, 0x04, ctx)
        } else if act & IRQ_TIMER != 0 {
            self.pending &= !IRQ_TIMER;
            // in SR mode the timer's vector is 06h unless FBh selects register BAh
            let legacy = if self.sr_active(ctx) { 0x06 } else { ctx.signal(self.timer_vec) as u8 };
            self.sr_vector(2, legacy, ctx)
        } else if act & IRQ_VRTC != 0 {
            self.pending &= !IRQ_VRTC;
            ctx.cancel(self.id, EV_VRTC_END);
            self.sr_vector(4, 0x22, ctx)
        } else {
            0x06
        };
        self.update_int(ctx);
        v
    }
    fn on_signal(&mut self, input: u32, value: u32, ctx: &mut Ctx) {
        match input {
            IN_JOY1 => self.joy = value,
            IN_SERIAL => self.serial_irq(ctx),
            IN_VRTC => {
                if value != 0 && self.sr_active(ctx) && ctx.signal(self.timer_on) != 0 {
                    self.raise(IRQ_VRTC, ctx);
                    // not taken by the next line: it lapses
                    ctx.cancel(self.id, EV_VRTC_END);
                    ctx.schedule_in(self.id, EV_VRTC_END, 64 * US);
                }
            }
            IN_SR => {
                self.update_int(ctx);
                self.schedule_timer(ctx);
            }
            _ => self.schedule_timer(ctx),
        }
    }
    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        match tag {
            EV_TIMER => {
                if !self.cas_switch && (self.sr_active(ctx) || ctx.signal(self.timer_mask) == 0) {
                    self.raise(IRQ_TIMER, ctx);
                }
                self.schedule_timer(ctx);
            }
            EV_REPEAT => {
                if let Some((_, code, f)) = self.repeat {
                    self.key(code, f, ctx);
                    ctx.schedule_in(self.id, EV_REPEAT, 50 * MS);
                }
            }
            EV_JOY => {
                self.keycode = self.joy_code();
                self.raise(IRQ_JOY, ctx);
            }
            EV_VRTC_END => {
                self.pending &= !IRQ_VRTC;
                self.update_int(ctx);
            }
            EV_TAPE => {
                if ctx.signal(self.motor) == 0 {
                    if self.cas_switch {
                        self.tape_next(ctx);
                    }
                    return;
                }
                if self.cas_switch {
                    if self.tape_unread {
                        // the previous byte has not been read: wait (no data is lost)
                        self.tape_next(ctx);
                        return;
                    }
                    if self.tape_pos < self.tape.len() {
                        self.tape_unread = true;
                        self.keycode = self.tape[self.tape_pos];
                        self.tape_pos += 1;
                        self.sub_irq(0x08, ctx);
                        self.tape_next(ctx);
                    } else {
                        self.cas_switch = false;
                        self.sub_irq(0x12, ctx);
                    }
                }
            }
            _ => {}
        }
    }
    fn release_keys(&mut self) {
        self.count.fill(0);
        self.char_held.clear();
    }

    fn key_event(&mut self, key: KeyCode, down: bool, ctx: &mut Ctx) -> bool {
        let Some(pos) = self.map.get(key as usize).cloned() else { return false };
        if pos.is_empty() {
            return false;
        }
        for &(r, b) in &pos {
            let i = r as usize * 8 + b as usize;
            self.count[i] = if down { self.count[i].saturating_add(1) } else { self.count[i].saturating_sub(1) };
        }
        if down {
            // the code comes from the last non-modifier position of the combination
            if let Some(&(r, b)) = pos.iter().rev().find(|(r, b)| !(*r == 0 || (*r == 9 && *b == 0))) {
                if (r as usize, b as usize) == PAGE && self.held(0, 2) {
                    self.katakana = !self.katakana;
                } else if let Some((code, f)) = self.translate(r as usize, b as usize) {
                    self.key(code, f, ctx);
                    self.start_repeat(key, code, f, ctx);
                }
            } else if pos.contains(&(9, 0)) {
                self.kana = !self.kana;
            }
        } else if self.repeat.is_some_and(|r| r.0 == key) {
            self.repeat = None;
            ctx.cancel(self.id, EV_REPEAT);
        }
        true
    }
    fn char_event(&mut self, key: KeyCode, ch: Option<char>, down: bool, ctx: &mut Ctx) -> bool {
        if down {
            // the sub-CPU sends ASCII: type the host's character directly
            let Some(c) = ch.filter(|c| (' '..='~').contains(c)) else { return false };
            if self.kana || self.held(0, 1) || self.held(0, 3) {
                return false;
            }
            let code = c as u8;
            self.key(code, false, ctx);
            self.start_repeat(key, code, false, ctx);
            if !self.char_held.contains(&key) {
                self.char_held.push(key);
                self.hold_matrix(key, true);
            }
            true
        } else if let Some(i) = self.char_held.iter().position(|k| *k == key) {
            self.char_held.swap_remove(i);
            self.hold_matrix(key, false);
            if self.repeat.is_some_and(|r| r.0 == key) {
                self.repeat = None;
                ctx.cancel(self.id, EV_REPEAT);
            }
            true
        } else if self.repeat.is_some_and(|r| r.0 == key) && self.map.get(key as usize).is_none_or(|p| p.is_empty() || !p.iter().all(|x| self.held(x.0 as usize, x.1 as usize))) {
            self.repeat = None;
            ctx.cancel(self.id, EV_REPEAT);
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
        MediaInfo { kind: MediaKind::Tape, label: "Cassette".into(), extensions: vec!["p6".into(), "cas".into()] }
    }
    fn media_insert(&mut self, _slot: usize, data: Vec<u8>, name: &str, _ctx: &mut Ctx) -> Result<(), String> {
        self.tape = data;
        self.tape_name = name.to_string();
        self.tape_pos = 0;
        self.tape_loaded = true;
        self.tape_modified = false;
        self.recording = false;
        Ok(())
    }
    fn media_eject(&mut self, slot: usize, _ctx: &mut Ctx) -> Option<Vec<u8>> {
        let out = if self.tape_modified { self.media_save(slot) } else { None };
        self.tape.clear();
        self.tape_name.clear();
        self.tape_pos = 0;
        self.tape_loaded = false;
        self.tape_modified = false;
        self.recording = false;
        out
    }
    fn media_saved(&mut self, _slot: usize) {
        self.tape_modified = false;
    }
    fn media_save(&self, _slot: usize) -> Option<Vec<u8>> {
        if self.tape_loaded { Some(self.tape.clone()) } else { None }
    }
    fn media_status(&self, _slot: usize) -> MediaStatus {
        let secs = |n: usize| n as f64 * 16.0 / self.baud as f64;
        MediaStatus {
            loaded: self.tape_loaded,
            name: self.tape_name.clone(),
            modified: self.tape_modified,
            tape: Some(TapeStatus {
                state: if self.recording {
                    TapeState::Recording
                } else if self.cas_switch {
                    TapeState::Playing
                } else {
                    TapeState::Stopped
                },
                moving: self.cas_switch,
                position_s: secs(self.tape_pos),
                length_s: secs(self.tape.len()),
            }),
            ..Default::default()
        }
    }
    fn media_command(&mut self, _slot: usize, cmd: MediaCmd, _ctx: &mut Ctx) -> Result<(), String> {
        match cmd {
            MediaCmd::Rewind => {
                self.tape_pos = 0;
                self.recording = false;
            }
            // the computer starts and stops the tape itself (sub-CPU commands)
            MediaCmd::Play | MediaCmd::Stop => self.recording = false,
            MediaCmd::Record | MediaCmd::NewBlank => {
                if !self.tape_loaded || cmd == MediaCmd::NewBlank {
                    self.tape.clear();
                    self.tape_name.clear();
                    self.tape_pos = 0;
                    self.tape_loaded = true;
                    self.tape_modified = false;
                }
                self.recording = cmd == MediaCmd::Record;
            }
            _ => return Err("not supported by a cassette deck".into()),
        }
        Ok(())
    }
    fn query(&self, key: &str) -> Option<i64> {
        // the lamp beside かな; bit 1, which no keyboard shows, is katakana
        (key == "lamps").then_some(self.kana as i64 | (self.katakana as i64) << 1)
    }
    fn debug_state(&self) -> String {
        format!(
            "pending={:02X} vec={:02X} key={:02X} pc={:02X}/{:02X} kana={} cas={} pos={}/{} gamekey={:02X} held=[{}] char_held={}",
            self.pending,
            self.sub_vector,
            self.keycode,
            self.port_c,
            self.pc_latch,
            self.kana,
            self.cas_switch,
            self.tape_pos,
            self.tape.len(),
            self.joy_code(),
            (0..80).filter(|i| self.count[*i] > 0).map(|i| format!("{}.{}", i / 8, i % 8)).collect::<Vec<_>>().join(" "),
            self.char_held.len()
        )
    }

    /// The sub-CPU's protocol state, the keyboard matrix and the deck. The tape's
    /// contents are the medium, but where it stands is kept.
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.count);
        // (one byte, as before there was a katakana mode)
        let mut kana = self.kana as u8 | (self.katakana as u8) << 1;
        s.f(&mut kana);
        self.kana = kana & 1 != 0;
        self.katakana = kana & 2 != 0;
        s.f(&mut self.pending);
        s.f(&mut self.serial_armed);
        s.f(&mut self.sub_vector);
        s.f(&mut self.keycode);
        s.f(&mut self.port_c);
        s.f(&mut self.pc_latch);
        s.f(&mut self.tape_pos);
        s.f(&mut self.recording);
        s.f(&mut self.rec_byte);
        s.f(&mut self.cas_switch);
        s.f(&mut self.baud);
        s.f(&mut self.tape_unread);
        s.f(&mut self.vectors);
        s.f(&mut self.sr_mask);
        s.f(&mut self.sr_vec_on);
        s.f(&mut self.tvr);
        s.f(&mut self.tvr_write);
        s.f(&mut self.reply);
    }
}

// ====================================================================== p6_video

#[rustfmt::skip]
const MK2_COLORS: [u32; 16] = [
    0x000000, 0xffaf00, 0x00ffaf, 0xafff00, 0xaf00ff, 0xff00af, 0x00afff, 0xafafaf,
    0x000000, 0xff0000, 0x00ff00, 0xffff00, 0x0000ff, 0xff00ff, 0x00ffff, 0xffffff,
];
/// PC-6001 (VDG-like) colours: green, yellow, blue, red, buff, cyan, magenta, orange
#[rustfmt::skip]
const P6_COLORS: [u32; 8] = [0x07ff00, 0xffff00, 0x3b08ff, 0xcc003b, 0xffffff, 0x07e399, 0xff1cff, 0xff8100];
/// pens 0-7 of the PC-6001 compatible modes on the mkII: black, red, green, yellow,
/// cyan, pink, blue, white
#[rustfmt::skip]
const LOW_COLORS: [u32; 8] = [0x000000, 0xff0000, 0x00ff00, 0xffff00, 0x00ffff, 0xff00ff, 0x0000ff, 0xffffff];

/// MC6847 alphanumeric colours (PC-6001): dark green, bright green (as PC6001VX shows
/// them), dark orange, bright orange (MAME's values)
const VDG_TEXT: [u32; 4] = [0x046a04, 0x32ee0f, 0x910000, 0xff8100];

pub(crate) fn pen(n: u32) -> u32 {
    OPAQUE
        | match n {
            0..=7 => LOW_COLORS[n as usize],
            8..=15 => P6_COLORS[n as usize - 8],
            _ => MK2_COLORS[(n as usize - 16) & 15],
        }
}

/// PC-6001mkII screen: the PC-6001 compatible 32x16 text / semigraphics /
/// graphics modes, and the mkII 40x20 text, 320x200 4-colour and 160x200
/// 16-colour modes. Draws 320x240 (the 200-line modes centred).
///
/// params:  ram (region holding VRAM), font (character ROM region: 16 bytes per
///          glyph; the mkII text font at glyph 200h)
/// inputs:  base (VRAM offset in `ram`), c0 (port C0h: colour set), c1 (port C1h:
///          mode), colour_mode (PC-6001 graphics colour setting, 0 = monochrome)
/// params:  vdg (1: the PC-6001's own MC6847 colours in the 32x16 modes: text in
///          bright green on dark green (orange with CSS; INV swaps), and in the graphics
///          modes a green (buff with CSS) border; 0: as the mkII shows them, white or
///          green on black)
pub struct P6Video {
    ram: RegionId,
    font: RegionId,
    vdg: bool,
    base: SigId,
    c0: SigId,
    c1: SigId,
    col_mode: SigId,
}

impl P6Video {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(P6Video {
            ram: bc.region("ram")?,
            font: bc.region("font")?,
            vdg: bc.int("vdg", 0) != 0,
            base: bc.input("base", 0xC000),
            c0: bc.input("c0", 0),
            c1: bc.input("c1", 2),
            col_mode: bc.input("colour_mode", 1),
        })
    }
}

impl Device for P6Video {
    fn render(&mut self, ctx: &mut Ctx, out: &mut Layer) {
        out.resize(320, 240);
        let ram = ctx.w.mem.region(self.ram);
        let font = ctx.w.mem.region(self.font);
        let base = ctx.signal(self.base) as usize;
        let v = |a: usize| ram[(base + a) & (ram.len() - 1)];
        let c0 = ctx.signal(self.c0);
        let c1 = ctx.signal(self.c1);
        let px = out.pixels.as_mut_slice();
        let w = 320usize;
        px.iter_mut().for_each(|p| *p = OPAQUE);
        let top = 20; // 200-line modes
        if c1 & 8 != 0 {
            // 160x200, 16 colours: 2 bits from each of two planes, doubled horizontally
            let mut n = 0;
            for y in 0..200 {
                for x in (0..160).step_by(4) {
                    for i in 0..4 {
                        let p0 = (v(n) >> (6 - i * 2)) & 3;
                        let p1 = (v(n + 0x2000) >> (6 - i * 2)) & 3;
                        let c = 0x10 | ((p0 >> 1) & 1) as u32 | (((p1 & 1) as u32) << 1) | (((p0 & 1) as u32) << 2) | ((((p1 >> 1) & 1) as u32) << 3);
                        let o = (y + top) * w + (x + i) * 2;
                        px[o] = pen(c);
                        px[o + 1] = pen(c);
                    }
                    n += 1;
                }
            }
        } else if c1 & 6 == 0 {
            // 320x200, 4 colours from two 1-bit planes
            let mut n = 0;
            for y in 0..200 {
                for x in (0..320).step_by(8) {
                    for i in 0..8 {
                        let p0 = ((v(n) >> (7 - i)) & 1) as u32;
                        let p1 = ((v(n + 0x2000) >> (7 - i)) & 1) as u32;
                        let c = if c0 & 4 != 0 {
                            0x08 | p0 | (p1 << 1) | ((c0 & 1) << 2)
                        } else {
                            0x10 | p1 | ((c0 & 1) << 1) | (p0 << 2) | (((c0 >> 1) & 1) << 3)
                        };
                        px[(y + top) * w + x + i] = pen(c);
                    }
                    n += 1;
                }
            }
        } else if c1 & 2 == 0 {
            // 40x20 text, 8x10 cells, attribute: bit 7 font bank, 6-4 background, 3-0 foreground
            for y in 0..20 {
                for x in 0..40 {
                    let cell = x + y * 40;
                    let attr = v(cell & 0x3FF) as u32;
                    let tile = v(cell + 0x400) as usize + 0x200 + (((attr & 0x80) as usize) << 1);
                    let fg = pen((attr & 0x0F) + 0x10);
                    let bg = pen(((attr & 0x70) >> 4) + 0x10 + ((c0 & 2) << 2));
                    for yi in 0..10 {
                        let bits = font.get(tile * 16 + yi).copied().unwrap_or(0);
                        let row = (y * 10 + yi + top) * w + x * 8;
                        for xi in 0..8 {
                            px[row + xi] = if bits & (0x80 >> xi) != 0 { fg } else { bg };
                        }
                    }
                }
            }
        } else {
            // PC-6001 compatible: 32x16 cells of 8x12 in 256x192, border 32/24
            let col_mode = ctx.signal(self.col_mode) & 7;
            let (bx, by) = (32usize, 24usize);
            if self.vdg && v(0) & 0x80 != 0 {
                // graphics: the border takes the mode's background colour (green / buff)
                let b = pen(if v(0) & 2 != 0 { 12 } else { 8 });
                px.iter_mut().for_each(|p| *p = b);
            }
            let put = |px: &mut [u32], x: usize, y: usize, c: u32| px[(y + by) * w + x + bx] = pen(c);
            for y in 0..16 {
                for x in 0..32 {
                    let ao = x + y * 32;
                    let attr = v(ao & 0x1FF);
                    if attr & 0x80 != 0 {
                        // graphics (GM bits swapped)
                        let g = (attr >> 2) & 7;
                        let gm = ((g & 1) << 2) | (g & 2) | ((g >> 2) & 1);
                        for yi in 0..12 {
                            let dy = y * 12 + yi;
                            if gm & 1 != 0 {
                                let ys = [3, 2, 1, 1][(gm >> 1) as usize];
                                let xs = (gm != 7) as usize;
                                let tile = v(((x >> xs) + dy / ys * (32 >> xs)) + 0x200);
                                if col_mode == 0 {
                                    let fg = if attr & 2 != 0 { 7 } else { 2 };
                                    for xi in 0..8 {
                                        put(px, x * 8 + xi, dy, if tile & (0x80 >> xi) != 0 { fg } else { 0 });
                                    }
                                } else {
                                    const G: [[u32; 4]; 4] = [[0, 1, 6, 2], [0, 6, 1, 2], [0, 5, 2, 2], [0, 2, 5, 2]];
                                    const WA: [[u32; 4]; 4] = [[0, 1, 6, 7], [0, 6, 1, 7], [0, 5, 2, 7], [0, 2, 5, 7]];
                                    for xi in 0..4 {
                                        let f = ((tile >> (6 - xi * 2)) & 3) as usize;
                                        let k = (col_mode as usize - 1) & 3;
                                        let c = if attr & 2 != 0 { WA[k][f] } else { G[k][f] };
                                        put(px, x * 8 + xi * 2, dy, c);
                                        put(px, x * 8 + xi * 2 + 1, dy, c);
                                    }
                                }
                            } else {
                                let ys = [3, 3, 2, 1][(gm >> 1) as usize];
                                let xs = (gm == 0) as usize;
                                let tile = v(((x >> xs) + dy / ys * (32 >> xs)) + 0x200);
                                for xi in 0..4 {
                                    let c = ((tile >> (6 - xi * 2)) & 3) as u32 + 8 + (((attr & 2) as u32) << 1);
                                    put(px, x * 8 + xi * 2, dy, c);
                                    put(px, x * 8 + xi * 2 + 1, dy, c);
                                }
                            }
                        }
                    } else {
                        let tile = v(ao + 0x200);
                        if attr & 0x40 != 0 {
                            // semigraphics
                            let p = if attr & 0x10 != 0 { ((tile & 0x70) >> 4) as u32 } else { (((tile & 0xC0) >> 6) | ((attr & 2) << 1)) as u32 };
                            for yi in 0..12 {
                                for xi in 0..8 {
                                    let mut i = (xi & 4) >> 2;
                                    if attr & 0x10 != 0 {
                                        i += if yi >= 6 { 2 } else { 0 };
                                    } else {
                                        i += (yi & 4) >> 1;
                                        i += (yi & 8) >> 1;
                                    }
                                    let c = if (tile >> i) & 1 != 0 { p + 8 } else { 0 };
                                    put(px, x * 8 + (7 - xi), y * 12 + (11 - yi), c);
                                }
                            }
                        } else if self.vdg {
                            // bright characters on a dark ground; INV swaps them
                            let css = (attr & 2) as usize;
                            let (dark, bright) = (OPAQUE | VDG_TEXT[css], OPAQUE | VDG_TEXT[css + 1]);
                            for yi in 0..12 {
                                let bits = font.get(tile as usize * 16 + yi).copied().unwrap_or(0);
                                for xi in 0..8 {
                                    let on = bits & (0x80 >> xi) != 0;
                                    px[(y * 12 + yi + by) * w + x * 8 + xi + bx] = if on != (attr & 1 != 0) { bright } else { dark };
                                }
                            }
                        } else {
                            let fg = if attr & 2 != 0 { 2 } else { 7 };
                            for yi in 0..12 {
                                let bits = font.get(tile as usize * 16 + yi).copied().unwrap_or(0);
                                for xi in 0..8 {
                                    let on = bits & (0x80 >> xi) != 0;
                                    put(px, x * 8 + xi, y * 12 + yi, if on != (attr & 1 != 0) { fg } else { 0 });
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

//! Small generic devices: priority interrupt controller, periodic timer, key matrix,
//! kanji ROM port reader, beeper and a minimal 8251 USART.

use emu_core::audio::StreamId;
use emu_core::memory::RegionId;
use emu_core::serial::{Parity, SerialFormat};
use emu_core::{key_code, BuildCtx, Ctx, DevId, Device, Freq, KeyCode, SigId, StateIo, Time, SEC};

// ---------------------------------------------------------------- priority_intc

/// Priority interrupt controller in the style of the i8214 as used by NEC PCs.
///
/// inputs:  req0..req7 (rising edge latches a request), mask (bit n enables level n)
/// outputs: int
/// io reg 0 (write): level register. bit3 set = all levels, else levels < (v & 7) enabled.
/// params:  vector_base (0), vector_step (2), clear_masked (true), ack_disables (true)
pub struct PriorityIntc {
    _reqs: Vec<SigId>,
    mask: SigId,
    out: SigId,
    pending: u8,
    level_en: u8,
    base: u8,
    step: u8,
    clear_masked: bool,
    ack_disables: bool,
}

impl PriorityIntc {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let mut reqs = vec![];
        for i in 0..8 {
            reqs.push(bc.input_listen(&format!("req{}", i), 0, i));
        }
        Ok(PriorityIntc {
            _reqs: reqs,
            mask: bc.input_listen("mask", 0xFF, 8),
            out: bc.output("int"),
            pending: 0,
            level_en: 0,
            base: bc.int("vector_base", 0) as u8,
            step: bc.int("vector_step", 2) as i8 as u8,
            clear_masked: bc.bool("clear_masked", true),
            ack_disables: bc.bool("ack_disables", true),
        })
    }
    fn active(&self, ctx: &Ctx) -> u8 {
        self.pending & self.level_en & ctx.signal(self.mask) as u8
    }
    fn update(&self, ctx: &mut Ctx) {
        let v = (self.active(ctx) != 0) as u32;
        ctx.set_signal(self.out, v);
    }
}

impl Device for PriorityIntc {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.pending = 0;
        self.level_en = 0;
        self.update(ctx);
    }
    fn io_write(&mut self, _reg: u32, v: u8, ctx: &mut Ctx) {
        self.level_en = if v & 8 != 0 { 0xFF } else { !(0xFFu8.checked_shl((v & 7) as u32).unwrap_or(0)) };
        self.update(ctx);
    }
    fn on_signal(&mut self, input: u32, value: u32, ctx: &mut Ctx) {
        if input < 8 {
            if value != 0 {
                self.pending |= 1 << input;
            }
        } else if self.clear_masked {
            self.pending &= value as u8;
        }
        self.update(ctx);
    }
    fn int_ack(&mut self, ctx: &mut Ctx) -> u8 {
        let a = self.active(ctx);
        if a == 0 {
            return 0xFF;
        }
        let lvl = a.trailing_zeros() as u8;
        self.pending &= !(1 << lvl);
        if self.ack_disables {
            self.level_en = 0;
        }
        self.update(ctx);
        self.base.wrapping_add(lvl.wrapping_mul(self.step))
    }
    fn debug_state(&self) -> String {
        format!("pending={:02X} level_en={:02X}", self.pending, self.level_en)
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.pending);
        s.f(&mut self.level_en);
    }
}

// ---------------------------------------------------------------- periodic

/// Emits a pulse (or toggles) on `out` at a fixed rate. params: hz, mode = "pulse"|"toggle"
pub struct Periodic {
    id: DevId,
    out: SigId,
    period: Time,
    toggle: bool,
    level: bool,
}

impl Periodic {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let hz = bc.float("hz", 0.0);
        if hz <= 0.0 {
            return Err(format!("device '{}': periodic needs hz > 0", bc.name));
        }
        Ok(Periodic {
            id: bc.id,
            out: bc.output("out"),
            period: (SEC as f64 / hz) as Time,
            toggle: bc.str("mode") == Some("toggle"),
            level: false,
        })
    }
}

impl Device for Periodic {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.level = false;
        ctx.set_signal(self.out, 0);
        ctx.schedule_in(self.id, 0, self.period);
    }
    fn on_event(&mut self, _tag: u32, ctx: &mut Ctx) {
        if self.toggle {
            self.level = !self.level;
            ctx.set_signal(self.out, self.level as u32);
        } else {
            ctx.set_signal(self.out, 1);
            ctx.set_signal(self.out, 0);
        }
        ctx.schedule_in(self.id, 0, self.period);
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.level);
    }
}

// ---------------------------------------------------------------- matrix_keyboard

/// Keyboard matrix.
///
/// Read either through consecutive I/O ports (one row per port), or, when the `row`
/// input is connected, by strobing: the selected row appears on the `cols` output
/// (e.g. wired to a PPI input port).
///
/// params: rows (default 16), active_low (true), keymap = "file.toml"
/// inputs: row (row number to present on `cols`), caps_on (1 = the machine's software
///         has CAPS on, which turns `capitals` around)
/// outputs: cols
/// keymap file: `[keys]` table mapping W3C key codes to `[row, bit]` or a list of them.
/// Optional `[chars]` table for character input with any host layout: character →
/// "KeyName" or "Shift+KeyName", naming keys of `[keys]`. While such a character's
/// host key is held, SHIFT (the positions of `ShiftLeft`) is forced on or off as
/// the entry says, whatever the host's shift keys are doing.
/// Optional `capitals = "KeyName"` (before the tables): letters are capitals while
/// that key (CAPS where it is a plain switch, else SHIFT) is down. A script that types
/// text has it and SHIFT set ahead of each character (`Device::char_ahead`).
pub struct MatrixKeyboard {
    rows: usize,
    active_low: bool,
    /// matrix positions the keyboard ties to the pressed state, whatever the user
    /// does (`grounded = [[14, 7]]`): the PC-8801FH's keyboard reports row 0Eh bit 7
    /// as 0 for good, which is how software tells it from the older one
    row_sig: Option<SigId>,
    cols: SigId,
    map: Vec<Vec<(u8, u8)>>, // KeyCode -> matrix positions
    count: Vec<u8>,          // per matrix position: number of host keys holding it
    /// host keys held down (a second press of one changes nothing)
    down: Vec<KeyCode>,
    chars: std::collections::HashMap<char, (Vec<(u8, u8)>, bool)>,
    shift: Vec<(u8, u8)>,
    /// the `capitals` positions
    capitals: Vec<(u8, u8)>,
    /// positions a script typing text holds closed or open, a later entry over an earlier one
    forced: Vec<((u8, u8), bool)>,
    caps_on: SigId,
    grounded: Vec<(u8, u8)>,
    /// host keys currently typing a character: (key, positions, shift)
    held: Vec<(KeyCode, Vec<(u8, u8)>, bool)>,
}

impl MatrixKeyboard {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let rows = bc.int("rows", 16) as usize;
        let mut map: Vec<Vec<(u8, u8)>> = vec![vec![]; 256];
        let mut char_map = std::collections::HashMap::new();
        let mut shift_pos = vec![];
        let mut capitals = vec![];
        if let Some(path) = bc.str("keymap").map(|s| s.to_string()) {
            let text = String::from_utf8(bc.load_file(&path)?).map_err(|_| "keymap is not UTF-8".to_string())?;
            let t: toml::Table = toml::from_str(&text).map_err(|e| format!("{}: {}", path, e))?;
            let keys = t.get("keys").and_then(|v| v.as_table()).ok_or_else(|| format!("{}: missing [keys]", path))?;
            for (name, v) in keys {
                let code = key_code(name).ok_or_else(|| format!("{}: unknown host key '{}'", path, name))?;
                let arr = v.as_array().ok_or_else(|| format!("{}: '{}' must be [row, bit]", path, name))?;
                let mut pos = vec![];
                if arr.first().is_some_and(|x| x.is_array()) {
                    for e in arr {
                        let e = e.as_array().unwrap();
                        pos.push((e[0].as_integer().unwrap_or(0) as u8, e[1].as_integer().unwrap_or(0) as u8));
                    }
                } else if arr.len() == 2 {
                    pos.push((arr[0].as_integer().unwrap_or(0) as u8, arr[1].as_integer().unwrap_or(0) as u8));
                }
                for (r, b) in &pos {
                    if *r as usize >= rows || *b > 7 {
                        return Err(format!("{}: '{}' out of matrix range", path, name));
                    }
                }
                map[code as usize] = pos;
            }
            if let Some(v) = t.get("capitals") {
                let name = v.as_str().ok_or_else(|| format!("{}: capitals must be a key name", path))?;
                capitals = key_code(name).map(|c| map[c as usize].clone()).unwrap_or_default();
                if capitals.is_empty() {
                    return Err(format!("{}: capitals: key '{}' is not in [keys]", path, name));
                }
            }
            if let Some(chars) = t.get("chars").and_then(|v| v.as_table()) {
                let shift = key_code("ShiftLeft").map(|c| map[c as usize].clone()).unwrap_or_default();
                for (ch, v) in chars {
                    let mut it = ch.chars();
                    let (Some(c), None) = (it.next(), it.next()) else {
                        return Err(format!("{}: [chars] key '{}' must be one character", path, ch));
                    };
                    let spec = v.as_str().ok_or_else(|| format!("{}: [chars] '{}' must be \"Key\" or \"Shift+Key\"", path, ch))?;
                    let (sh, name) = match spec.strip_prefix("Shift+") {
                        Some(n) => (true, n),
                        None => (false, spec),
                    };
                    let code = key_code(name).ok_or_else(|| format!("{}: [chars] '{}': unknown key '{}'", path, ch, name))?;
                    let pos: Vec<(u8, u8)> = map[code as usize].iter().copied().filter(|p| !shift.contains(p)).collect();
                    if pos.is_empty() {
                        return Err(format!("{}: [chars] '{}': key '{}' is not in [keys]", path, ch, name));
                    }
                    char_map.insert(c, (pos, sh));
                }
                shift_pos = shift;
                bc.w.char_input = true;
            }
        }
        let mut grounded = vec![];
        for e in bc.table.get("grounded").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
            let p = e.as_array().filter(|a| a.len() == 2).ok_or("matrix_keyboard: grounded takes [row, bit] pairs")?;
            let (r, b) = (p[0].as_integer().unwrap_or(-1), p[1].as_integer().unwrap_or(-1));
            if !(0..rows as i64).contains(&r) || !(0..8).contains(&b) {
                return Err(format!("matrix_keyboard: grounded [{}, {}] is outside the matrix", r, b));
            }
            grounded.push((r as u8, b as u8));
        }
        let row_sig = if bc.has_input("row") { Some(bc.input_listen("row", 0, 0)) } else { None };
        let caps_on = bc.input("caps_on", 0);
        Ok(MatrixKeyboard {
            rows,
            active_low: bc.bool("active_low", true),
            row_sig,
            cols: bc.output("cols"),
            map,
            count: vec![0; rows * 8],
            down: vec![],
            chars: char_map,
            shift: shift_pos,
            capitals,
            forced: vec![],
            caps_on,
            grounded,
            held: vec![],
        })
    }

    fn row_value(&self, r: usize) -> u8 {
        if r >= self.rows {
            return if self.active_low { 0xFF } else { 0 };
        }
        let mut v = 0u8;
        for b in 0..8 {
            if self.count[r * 8 + b] > 0 {
                v |= 1 << b;
            }
        }
        for (_, pos, _) in &self.held {
            for &(pr, pb) in pos {
                if pr as usize == r {
                    v |= 1 << pb;
                }
            }
        }
        for &(gr, gb) in &self.grounded {
            if gr as usize == r {
                v |= 1 << gb;
            }
        }
        // the most recent character decides SHIFT
        if let Some((_, _, sh)) = self.held.last() {
            for &(pr, pb) in &self.shift {
                if pr as usize == r {
                    if *sh { v |= 1 << pb } else { v &= !(1 << pb) }
                }
            }
        }
        for &((pr, pb), down) in &self.forced {
            if pr as usize == r {
                if down { v |= 1 << pb } else { v &= !(1 << pb) }
            }
        }
        if self.active_low { !v } else { v }
    }

    fn update_cols(&self, ctx: &mut Ctx) {
        if let Some(rs) = self.row_sig {
            let v = self.row_value(ctx.signal(rs) as usize);
            ctx.set_signal(self.cols, v as u32);
        }
    }
}

impl Device for MatrixKeyboard {
    /// The matrix is only switches: a key held through a reset is still down,
    /// which is how a ROM sees keys held at start (the PC-8801's STOP).
    fn reset(&mut self, ctx: &mut Ctx) {
        self.update_cols(ctx);
    }
    fn release_keys(&mut self) {
        self.count.fill(0);
        self.down.clear();
        self.held.clear();
    }
    fn io_regs(&self) -> u32 {
        self.rows as u32
    }
    fn char_event(&mut self, key: KeyCode, ch: Option<char>, down: bool, ctx: &mut Ctx) -> bool {
        if down {
            let Some((pos, sh)) = ch.and_then(|c| self.chars.get(&c)).cloned() else { return false };
            self.held.retain(|h| h.0 != key);
            self.held.push((key, pos, sh));
        } else {
            let n = self.held.len();
            self.held.retain(|h| h.0 != key);
            if self.held.len() == n {
                return false;
            }
        }
        self.update_cols(ctx);
        true
    }
    fn char_ahead(&mut self, ch: Option<char>, ctx: &mut Ctx) -> bool {
        let before: Vec<u8> = (0..self.rows).map(|r| self.row_value(r)).collect();
        self.forced.clear();
        if let Some(c) = ch {
            // letters, digits and space have no entry in [chars]: their bare key
            let shift = self.chars.get(&c).is_some_and(|e| e.1);
            self.forced.extend(self.shift.iter().map(|&p| (p, shift)));
            if c.is_ascii_alphabetic() {
                let down = c.is_ascii_uppercase() != (ctx.signal(self.caps_on) != 0);
                self.forced.extend(self.capitals.iter().map(|&p| (p, down)));
            }
        }
        self.update_cols(ctx);
        (0..self.rows).any(|r| self.row_value(r) != before[r])
    }
    fn io_read(&mut self, reg: u32, _ctx: &mut Ctx) -> u8 {
        self.row_value(reg as usize)
    }
    fn on_signal(&mut self, _input: u32, _value: u32, ctx: &mut Ctx) {
        self.update_cols(ctx);
    }
    fn key_event(&mut self, key: KeyCode, down: bool, ctx: &mut Ctx) -> bool {
        let Some(pos) = self.map.get(key as usize) else { return false };
        if pos.is_empty() {
            return false;
        }
        // a key whose release was lost is let go by pressing and releasing it
        if down {
            if self.down.contains(&key) {
                return true;
            }
            self.down.push(key);
        } else {
            self.down.retain(|k| *k != key);
        }
        for &(r, b) in pos {
            let c = &mut self.count[r as usize * 8 + b as usize];
            *c = if down { c.saturating_add(1) } else { c.saturating_sub(1) };
        }
        self.update_cols(ctx);
        true
    }

    /// Which matrix positions are held down. The host keys that put them there
    /// are not part of the machine, so a snapshot taken with a key down comes
    /// back with it down until it is pressed and released again.
    fn state(&mut self, s: &mut StateIo) {
        s.slice(&mut self.count);
    }
}

// ---------------------------------------------------------------- kanji_rom

/// Kanji ROM behind an address latch. reg0: write addr low / read odd byte,
/// reg1: write addr high / read even byte. params: region, swap (false)
pub struct KanjiRom {
    region: RegionId,
    addr: u16,
    swap: bool,
}

impl KanjiRom {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(KanjiRom { region: bc.region("region")?, addr: 0, swap: bc.bool("swap", false) })
    }
}

impl Device for KanjiRom {
    fn io_regs(&self) -> u32 {
        4
    }
    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        let rom = ctx.w.mem.region(self.region);
        let base = (self.addr as usize * 2) % rom.len();
        match (reg, self.swap) {
            (0, false) | (1, true) => rom[base + 1],
            (1, false) | (0, true) => rom[base],
            _ => 0xFF,
        }
    }
    fn io_write(&mut self, reg: u32, v: u8, _ctx: &mut Ctx) {
        match reg {
            0 => self.addr = (self.addr & 0xFF00) | v as u16,
            1 => self.addr = (self.addr & 0x00FF) | ((v as u16) << 8),
            _ => {}
        }
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.addr);
    }
}

// ---------------------------------------------------------------- beeper

/// Square-wave beeper. inputs: enable (gates the tone), direct (raw speaker level)
/// params: freq (2400), rate (48000), volume
pub struct Beeper {
    stream: StreamId,
    en_sig: SigId,
    dir_sig: SigId,
    enable: bool,
    direct: bool,
    phase: f32,
    step: f32,
}

impl Beeper {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let rate = bc.float("rate", 48000.0);
        let freq = bc.float("freq", 2400.0);
        Ok(Beeper {
            stream: bc.add_stream(Freq::from_hz(rate)),
            en_sig: bc.input_listen("enable", 0, 0),
            dir_sig: bc.input_listen("direct", 0, 1),
            enable: false,
            direct: false,
            phase: 0.0,
            step: (freq / rate) as f32,
        })
    }
    fn render(&mut self, until: Time, ctx: &mut Ctx) {
        let n = ctx.stream_due(self.stream, until);
        for _ in 0..n {
            let tone = self.enable && self.phase < 0.5;
            let v = if tone || self.direct { 0.25 } else { 0.0 };
            self.phase += self.step;
            if self.phase >= 1.0 {
                self.phase -= 1.0;
            }
            ctx.stream_push(self.stream, v, v);
        }
    }
}

impl Device for Beeper {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.enable = ctx.signal(self.en_sig) != 0;
        self.direct = ctx.signal(self.dir_sig) != 0;
    }
    fn on_signal(&mut self, input: u32, value: u32, ctx: &mut Ctx) {
        let now = ctx.now();
        self.render(now, ctx);
        if input == 0 { self.enable = value != 0 } else { self.direct = value != 0 }
    }
    fn sound_update(&mut self, until: Time, ctx: &mut Ctx) {
        self.render(until, ctx);
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.enable);
        s.f(&mut self.direct);
        s.f(&mut self.phase);
    }
}

// ---------------------------------------------------------------- i8251

/// Intel 8251 USART (asynchronous use).
///
/// regs:    0 = data, 1 = mode/command (w) / status (r)
/// inputs:  rxd (a new byte each time the value changes; low 8 bits = data), rxd2 (another
///          source of them, cut to the data bits set), dsr, cts (default 1), rate (bits
///          per second when the mode divides the clock by 16; 0, the default: what is
///          written is sent at once), connected (default 1; 0: absent, reads FFh, writes
///          ignored)
/// outputs: rxrdy, txrdy, txd (changes once per transmitted byte; low 8 bits = data),
///          txempty (nothing waits or goes out), rxen (receiver enabled), rts, dtr, brk, baud (the speed the mode makes of
///          `rate`), format (`emu_core::serial::SerialFormat::pack`)
pub struct I8251 {
    id: DevId,
    expect_mode: bool,
    mode: u8,
    command: u8,
    rx_data: u8,
    rx_ready: bool,
    overrun: bool,
    tx_seq: u32,
    /// the character waiting for its turn, and the one going out
    tx_buf: Option<u8>,
    tx_shift: Option<u8>,
    rxrdy: SigId,
    txrdy: SigId,
    txempty: SigId,
    txd: SigId,
    rxen: SigId,
    rts: SigId,
    dtr: SigId,
    brk: SigId,
    baud: SigId,
    format: SigId,
    dsr: SigId,
    cts: SigId,
    rate: SigId,
    connected: SigId,
}

const IN_RXD: u32 = 0;
const IN_RXD2: u32 = 1;
const EV_SENT: u32 = 0;

impl I8251 {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let s = I8251 {
            id: bc.id,
            expect_mode: true,
            mode: 0,
            command: 0,
            rx_data: 0,
            rx_ready: false,
            overrun: false,
            tx_seq: 0,
            tx_buf: None,
            tx_shift: None,
            rxrdy: bc.output("rxrdy"),
            txrdy: bc.output("txrdy"),
            txempty: bc.output("txempty"),
            txd: bc.output("txd"),
            rxen: bc.output("rxen"),
            rts: bc.output("rts"),
            dtr: bc.output("dtr"),
            brk: bc.output("brk"),
            baud: bc.output("baud"),
            format: bc.output("format"),
            dsr: bc.input("dsr", 1),
            cts: bc.input_listen("cts", 1, 2),
            rate: bc.input_listen("rate", 0, 2),
            connected: bc.input("connected", 1),
        };
        bc.input_listen("rxd", 0, IN_RXD);
        bc.input_listen("rxd2", 0, IN_RXD2);
        Ok(s)
    }

    /// What the mode byte says: bits 1-0 the clock's divisor (1, 16, 64), 3-2 the data
    /// bits, 4 parity, 5 even, 7-6 the stop bits.
    fn line_format(&self, ctx: &Ctx) -> SerialFormat {
        let rate = ctx.signal(self.rate);
        SerialFormat {
            baud: match self.mode & 3 {
                2 => rate,
                3 => rate / 4,
                _ => rate.saturating_mul(16),
            },
            data_bits: 5 + (self.mode >> 2 & 3),
            parity: match self.mode >> 4 & 3 {
                1 => Parity::Odd,
                3 => Parity::Even,
                _ => Parity::None,
            },
            stop_half_bits: match self.mode >> 6 {
                2 => 3,
                3 => 4,
                _ => 2,
            },
        }
    }

    fn update(&self, ctx: &mut Ctx) {
        let bit = |b: u8| (self.command & b != 0) as u32;
        ctx.set_signal(self.rxrdy, (self.rx_ready && self.command & 0x04 != 0) as u32);
        let can_send = self.command & 0x01 != 0 && ctx.signal(self.cts) != 0;
        ctx.set_signal(self.txrdy, (can_send && self.tx_buf.is_none()) as u32);
        ctx.set_signal(self.txempty, (self.tx_buf.is_none() && self.tx_shift.is_none()) as u32);
        ctx.set_signal(self.rxen, bit(0x04));
        ctx.set_signal(self.rts, bit(0x20));
        ctx.set_signal(self.dtr, bit(0x02));
        ctx.set_signal(self.brk, bit(0x08));
        if !self.expect_mode {
            let f = self.line_format(ctx);
            ctx.set_signal(self.baud, f.baud);
            ctx.set_signal(self.format, f.pack());
        }
    }

    fn put_out(&mut self, v: u8, ctx: &mut Ctx) {
        self.tx_seq = self.tx_seq.wrapping_add(1);
        ctx.set_signal(self.txd, (self.tx_seq << 8) | v as u32);
    }

    /// Start on the waiting character, when nothing is in its way.
    fn send(&mut self, ctx: &mut Ctx) {
        if self.tx_shift.is_some() || self.command & 0x01 == 0 || ctx.signal(self.cts) == 0 {
            return;
        }
        if let Some(v) = self.tx_buf.take() {
            let f = self.line_format(ctx);
            self.tx_shift = Some(v & (0xFFu16 >> (8 - f.data_bits)) as u8);
            ctx.schedule_in(self.id, EV_SENT, f.char_time().max(1));
        }
    }
}

impl Device for I8251 {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.expect_mode = true;
        self.mode = 0;
        self.command = 0;
        self.rx_ready = false;
        self.overrun = false;
        self.tx_buf = None;
        self.tx_shift = None;
        self.update(ctx);
    }
    fn io_regs(&self) -> u32 {
        2
    }
    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        if ctx.signal(self.connected) == 0 {
            0xFF
        } else if reg == 0 {
            self.rx_ready = false;
            self.update(ctx);
            self.rx_data
        } else {
            (if self.tx_buf.is_none() { 0x01 } else { 0 })
                | if self.tx_buf.is_none() && self.tx_shift.is_none() { 0x04 } else { 0 }
                | if self.rx_ready { 0x02 } else { 0 }
                | if self.overrun { 0x10 } else { 0 }
                | if ctx.signal(self.dsr) != 0 { 0x80 } else { 0 }
        }
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        if ctx.signal(self.connected) == 0 {
            return;
        }
        if reg == 0 {
            if ctx.signal(self.rate) == 0 {
                return self.put_out(v, ctx);
            }
            self.tx_buf = Some(v);
        } else if self.expect_mode {
            self.expect_mode = false;
            self.mode = v;
        } else if v & 0x40 != 0 {
            self.expect_mode = true;
            self.command = 0;
            self.tx_buf = None;
            self.tx_shift = None;
            ctx.cancel(self.id, EV_SENT);
        } else {
            self.command = v;
            if v & 0x10 != 0 {
                self.overrun = false;
            }
        }
        self.send(ctx);
        self.update(ctx);
    }
    fn on_signal(&mut self, input: u32, value: u32, ctx: &mut Ctx) {
        if input > IN_RXD2 {
            self.send(ctx);
            return self.update(ctx);
        }
        if self.command & 0x04 == 0 {
            return; // receiver disabled: the byte is lost
        }
        if self.rx_ready {
            self.overrun = true;
        }
        self.rx_data = value as u8;
        if input == IN_RXD2 {
            self.rx_data &= (0xFFu16 >> (3 - (self.mode >> 2 & 3))) as u8;
        }
        self.rx_ready = true;
        self.update(ctx);
    }
    fn on_event(&mut self, _tag: u32, ctx: &mut Ctx) {
        if let Some(v) = self.tx_shift.take() {
            self.put_out(v, ctx);
        }
        self.send(ctx);
        self.update(ctx);
    }
    fn debug_state(&self) -> String {
        format!("mode={:02X} command={:02X} rx={:?} tx={:?}/{:?}", self.mode, self.command, self.rx_ready.then_some(self.rx_data), self.tx_buf, self.tx_shift)
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.expect_mode);
        s.f(&mut self.command);
        s.f(&mut self.rx_data);
        s.f(&mut self.rx_ready);
        s.f(&mut self.overrun);
        s.f(&mut self.tx_seq);
        s.f(&mut self.mode);
        s.f(&mut self.tx_buf);
        s.f(&mut self.tx_shift);
    }
}

// ---------------------------------------------------------------- joystick

/// A host gamepad as the machine's joystick. Wire `state` into whatever reads the
/// joystick (a PSG I/O port, a PPI...) with expressions, e.g. active-low 4 bits:
/// `porta = "~joy & 0x0F"`.
///
/// params:  pad (host gamepad number, 0 = first), select_start (false: the port has
///          no SELECT / START, so those buttons press ESC and P on the keyboard;
///          true: they are in `state` for the machine to read)
/// outputs: state: bit 0 up, 1 down, 2 left, 3 right, 4.. buttons A, B, X, Y, L, R,
///          Select, Start (1 = pressed)
pub struct Joystick {
    pad: u32,
    out: SigId,
}

impl Joystick {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        bc.w.joysticks += 1;
        let pad = bc.int("pad", 0) as u32;
        if bc.bool("select_start", false) {
            bc.w.pad_select_start.push(pad);
        }
        Ok(Joystick { pad, out: bc.output("state") })
    }
}

impl Device for Joystick {
    fn pad_event(&mut self, pad: u32, state: u32, ctx: &mut Ctx) -> bool {
        if pad != self.pad {
            return false;
        }
        ctx.set_signal(self.out, state);
        true
    }
}

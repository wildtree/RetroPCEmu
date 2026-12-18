//! Cassette decks.
//!
//! * `serial_tape`: byte-oriented tapes read through a UART (NEC PC-8001/8801 CMT).
//!   Images: .cmt (raw bytes) and .t88 (tagged, with blank/carrier timing). Records
//!   transmitted bytes (CSAVE) and saves them as .cmt.
//! * `pulse_tape`: pulse-width tapes sampled directly by the CPU (Sharp MZ series).
//!   Images: .mzf/.mzt (128-byte header + data), encoded to the MZ pulse format.

use emu_core::{BuildCtx, Ctx, DevId, Device, MediaCmd, MediaInfo, MediaKind, MediaStatus, SigId, StateIo, TapeState, TapeStatus, Time, US};

// ====================================================================== serial_tape

#[derive(Clone, Debug)]
enum Seg {
    /// bytes delivered to the UART
    Data(Vec<u8>),
    /// silence (no carrier) for n/4800 s
    Space(u32),
    /// carrier tone without data for n/4800 s
    Mark(u32),
}

const T88_MAGIC: &[u8] = b"PC-8801 Tape Image(T88)\0";

fn parse_t88(d: &[u8]) -> Result<Vec<Seg>, String> {
    let mut segs = vec![];
    let mut p = T88_MAGIC.len();
    let rd16 = |o: usize| d[o] as u32 | (d[o + 1] as u32) << 8;
    while p + 4 <= d.len() {
        let id = rd16(p);
        let size = rd16(p + 2) as usize;
        let body = p + 4;
        if body + size > d.len() {
            break;
        }
        match id {
            0x0000 => break,
            0x0101 if size >= 12 => segs.push(Seg::Data(d[body + 12..body + size].to_vec())),
            0x0100 | 0x0102 | 0x0103 if size == 8 => {
                let t = rd16(body + 4) | rd16(body + 6) << 16;
                segs.push(if id == 0x0103 { Seg::Mark(t) } else { Seg::Space(t) });
            }
            _ => {}
        }
        p = body + size;
    }
    if segs.is_empty() {
        return Err("T88 image contains no data".into());
    }
    Ok(segs)
}

/// inputs:  motor (deck runs while non-zero), select (tape routed to the UART; default 1),
///          baud (bits per second, e.g. "port30[4] ? 1200 : 600"), txd (UART transmit, listen),
///          hold (non-zero while the UART cannot take a byte, e.g.
///          "usart_rxrdy || !usart_rxen": the tape waits instead of losing data, which
///          stands in for the gaps between blocks that .cmt images do not record),
///          fast (non-zero: the next byte follows 1ms after the previous one is read)
/// outputs: rxd (to the UART: value changes once per byte, low 8 bits = data), carrier
/// params:  frame_bits (11), leader_s (1.0: carrier tone played each time the motor
///          starts inside data, as the leader between blocks on a real tape), label
pub struct SerialTape {
    id: DevId,
    motor: SigId,
    select: SigId,
    baud: SigId,
    rxd: SigId,
    carrier: SigId,
    frame_bits: u32,
    leader: Time,
    label: String,
    segs: Vec<Seg>,
    name: String,
    loaded: bool,
    state: TapeState,
    seg: usize,
    off: usize,
    seq: u32,
    pos_s: f64,
    modified: bool,
    running: bool,
    hold: SigId,
    fast: SigId,
    /// a byte is due but the UART has not taken the previous one yet
    waiting: bool,
}

const EV_STEP: u32 = 0;
/// fast mode: delay after the computer took a byte, and leader length. The delay has
/// to cover an interrupt handler's work after it reads the byte: N88-BASIC V1 reads
/// the tape in the 8251's receive interrupt (about 270 us at 4MHz), and a byte that is
/// due sooner interrupts it again before it has unwound its stack.
const FAST_BYTE: Time = emu_core::MS;
const FAST_LEADER: Time = 20 * emu_core::MS;

impl SerialTape {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let s = SerialTape {
            id: bc.id,
            motor: bc.input_listen("motor", 0, 0),
            select: bc.input_listen("select", 1, 1),
            baud: bc.input("baud", 600),
            rxd: bc.output("rxd"),
            carrier: bc.output("carrier"),
            frame_bits: bc.int("frame_bits", 11) as u32,
            leader: (bc.float("leader_s", 1.0) * emu_core::SEC as f64) as Time,
            label: bc.str("label").unwrap_or("Data recorder").to_string(),
            segs: vec![],
            name: String::new(),
            loaded: false,
            state: TapeState::Stopped,
            seg: 0,
            off: 0,
            seq: 0,
            pos_s: 0.0,
            modified: false,
            running: false,
            hold: bc.input_listen("hold", 0, 3),
            fast: bc.input("fast", 0),
            waiting: false,
        };
        bc.input_listen("txd", 0, 2);
        Ok(s)
    }

    fn byte_time(&self, ctx: &Ctx) -> Time {
        if ctx.signal(self.fast) != 0 {
            return FAST_BYTE;
        }
        let baud = ctx.signal(self.baud).max(50) as u64;
        emu_core::SEC * self.frame_bits as u64 / baud
    }

    fn should_run(&self, ctx: &Ctx) -> bool {
        self.loaded && self.state != TapeState::Stopped && ctx.signal(self.motor) != 0 && ctx.signal(self.select) != 0
    }

    /// Start or stop the transport to match play/record state and the machine's motor.
    fn update(&mut self, ctx: &mut Ctx) {
        let run = self.should_run(ctx);
        if run == self.running {
            return;
        }
        self.running = run;
        if run && self.state == TapeState::Playing {
            // Whenever the motor starts, the tape first runs up to speed over carrier
            // tone (a real recording has leader between blocks). Loaders switch the
            // motor off after each block and re-initialise the UART before switching
            // it back on, so data arriving at once would be lost.
            let in_data = matches!(self.segs.get(self.seg), Some(Seg::Data(_)));
            self.waiting = false;
            let delay = if in_data {
                ctx.set_signal(self.carrier, 1);
                if ctx.signal(self.fast) != 0 { FAST_LEADER.min(self.leader) } else { self.leader }
            } else {
                self.byte_time(ctx)
            };
            ctx.schedule_in(self.id, EV_STEP, delay.max(1));
        } else {
            ctx.cancel(self.id, EV_STEP);
            ctx.set_signal(self.carrier, 0);
        }
    }

    fn total_s(&self, baud: f64) -> f64 {
        self.segs
            .iter()
            .map(|s| match s {
                Seg::Data(d) => d.len() as f64 * self.frame_bits as f64 / baud,
                Seg::Space(t) | Seg::Mark(t) => *t as f64 / 4800.0,
            })
            .sum()
    }

    fn step(&mut self, ctx: &mut Ctx) {
        let bt = self.byte_time(ctx);
        loop {
            let Some(seg) = self.segs.get(self.seg).cloned() else {
                // end of tape
                self.state = TapeState::Stopped;
                self.running = false;
                ctx.set_signal(self.carrier, 0);
                return;
            };
            match seg {
                Seg::Data(d) => {
                    if self.off >= d.len() {
                        self.seg += 1;
                        self.off = 0;
                        continue;
                    }
                    ctx.set_signal(self.carrier, 1);
                    if ctx.signal(self.hold) != 0 {
                        // resumed by the hold input going low
                        self.waiting = true;
                        return;
                    }
                    self.seq = self.seq.wrapping_add(1);
                    ctx.set_signal(self.rxd, (self.seq << 8) | d[self.off] as u32);
                    self.off += 1;
                    self.pos_s += bt as f64 / emu_core::SEC as f64;
                    ctx.schedule_in(self.id, EV_STEP, bt);
                    return;
                }
                Seg::Space(t) | Seg::Mark(t) => {
                    if self.off != 0 {
                        self.seg += 1;
                        self.off = 0;
                        continue;
                    }
                    ctx.set_signal(self.carrier, matches!(seg, Seg::Mark(_)) as u32);
                    self.off = 1;
                    let dur = emu_core::SEC * t as u64 / 4800;
                    self.pos_s += t as f64 / 4800.0;
                    ctx.schedule_in(self.id, EV_STEP, dur.max(1));
                    return;
                }
            }
        }
    }

    fn record_byte(&mut self, b: u8) {
        // recording overwrites everything after the current position
        let at_data_end = self.seg + 1 == self.segs.len() && matches!(self.segs.last(), Some(Seg::Data(_)));
        if at_data_end {
            if let Some(Seg::Data(d)) = self.segs.last_mut() {
                d.truncate(self.off);
                d.push(b);
                self.off = d.len();
            }
        } else {
            if self.seg < self.segs.len() && self.off > 0 {
                self.seg += 1;
            }
            self.segs.truncate(self.seg);
            self.segs.push(Seg::Data(vec![b]));
            self.seg = self.segs.len() - 1;
            self.off = 1;
        }
        self.pos_s += self.frame_bits as f64 / 600.0;
        self.modified = true;
    }
}

impl Device for SerialTape {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.running = false;
        ctx.set_signal(self.carrier, 0);
        self.update(ctx);
    }
    fn on_signal(&mut self, input: u32, value: u32, ctx: &mut Ctx) {
        if input == 2 {
            if self.state == TapeState::Recording && self.should_run(ctx) {
                self.record_byte(value as u8);
            }
            return;
        }
        if input == 3 {
            if value == 0 && self.waiting && self.running {
                self.waiting = false;
                // the byte was waiting: it follows within a bit time
                let d = if ctx.signal(self.fast) != 0 { FAST_BYTE } else { self.byte_time(ctx) / self.frame_bits.max(1) as Time };
                ctx.schedule_in(self.id, EV_STEP, d.max(1));
            }
            return;
        }
        self.update(ctx);
    }
    fn on_event(&mut self, _tag: u32, ctx: &mut Ctx) {
        if self.running && self.state == TapeState::Playing {
            self.step(ctx);
        }
    }

    fn media_slots(&self) -> Vec<String> {
        vec!["tape".into()]
    }
    fn media_info(&self, _slot: usize) -> MediaInfo {
        MediaInfo { kind: MediaKind::Tape, label: self.label.clone(), extensions: vec!["cmt".into(), "t88".into()] }
    }
    fn media_insert(&mut self, _slot: usize, data: Vec<u8>, name: &str, ctx: &mut Ctx) -> Result<(), String> {
        self.segs = if data.starts_with(T88_MAGIC) { parse_t88(&data)? } else { vec![Seg::Data(data)] };
        self.name = name.to_string();
        self.loaded = true;
        self.seg = 0;
        self.off = 0;
        self.pos_s = 0.0;
        self.modified = false;
        // like pressing PLAY on the recorder: the machine's motor decides when it moves
        self.state = TapeState::Playing;
        self.running = false;
        self.update(ctx);
        Ok(())
    }
    fn media_eject(&mut self, slot: usize, ctx: &mut Ctx) -> Option<Vec<u8>> {
        let out = if self.modified { self.media_save(slot) } else { None };
        self.loaded = false;
        self.segs.clear();
        self.name.clear();
        self.state = TapeState::Stopped;
        self.update(ctx);
        out
    }
    fn media_saved(&mut self, _slot: usize) {
        self.modified = false;
    }
    fn media_save(&self, _slot: usize) -> Option<Vec<u8>> {
        if !self.loaded {
            return None;
        }
        Some(self.segs.iter().flat_map(|s| if let Seg::Data(d) = s { d.clone() } else { vec![] }).collect())
    }
    fn media_status(&self, _slot: usize) -> MediaStatus {
        MediaStatus {
            loaded: self.loaded,
            name: self.name.clone(),
            modified: self.modified,
            // waiting for the computer to read a byte does not count as moving
            tape: Some(TapeStatus { state: self.state, moving: self.running && !self.waiting, position_s: self.pos_s, length_s: self.total_s(600.0) }),
            ..Default::default()
        }
    }
    fn media_command(&mut self, _slot: usize, cmd: MediaCmd, ctx: &mut Ctx) -> Result<(), String> {
        match cmd {
            MediaCmd::Play => {
                if !self.loaded {
                    return Err("no tape".into());
                }
                self.state = TapeState::Playing;
            }
            MediaCmd::Stop => self.state = TapeState::Stopped,
            MediaCmd::Rewind => {
                self.seg = 0;
                self.off = 0;
                self.pos_s = 0.0;
                self.state = TapeState::Stopped;
            }
            MediaCmd::Record | MediaCmd::NewBlank => {
                if !self.loaded {
                    self.segs = vec![];
                    self.name = "(new tape)".into();
                    self.loaded = true;
                    self.seg = 0;
                    self.off = 0;
                    self.pos_s = 0.0;
                }
                self.state = if cmd == MediaCmd::Record { TapeState::Recording } else { TapeState::Stopped };
            }
            _ => return Err("not supported by a tape deck".into()),
        }
        self.running = false;
        ctx.cancel(self.id, EV_STEP);
        self.update(ctx);
        Ok(())
    }
    fn debug_state(&self) -> String {
        format!("state={:?} running={} waiting={} seg={} off={} pos={:.1}s", self.state, self.running, self.waiting, self.seg, self.off, self.pos_s)
    }

    /// Where the tape stands and what the deck is doing. The tape's contents are
    /// the medium, which a snapshot does not carry.
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.state);
        s.f(&mut self.seg);
        s.f(&mut self.off);
        s.f(&mut self.seq);
        s.f(&mut self.pos_s);
        s.f(&mut self.running);
        s.f(&mut self.waiting);
    }
}

// ====================================================================== pulse_tape

/// Pulse durations in microseconds (high part, low part).
struct PulseSpec {
    short: (u32, u32),
    long: (u32, u32),
}

struct PulseEncoder<'a> {
    spec: &'a PulseSpec,
    /// alternating high/low durations in µs, starting with high
    out: Vec<u32>,
}

impl PulseEncoder<'_> {
    fn pulse(&mut self, long: bool) {
        let (h, l) = if long { self.spec.long } else { self.spec.short };
        self.out.push(h);
        self.out.push(l);
    }
    fn pulses(&mut self, long: bool, n: usize) {
        for _ in 0..n {
            self.pulse(long);
        }
    }
    fn silence(&mut self, us: u32) {
        // extend the last low part (keeps the high/low alternation)
        if let Some(l) = self.out.last_mut() {
            *l += us;
        } else {
            self.out.push(0);
            self.out.push(us);
        }
    }
    /// bytes with a long start pulse, MSB first; returns the count of 1 bits
    fn bytes(&mut self, data: &[u8]) -> u16 {
        let mut sum: u16 = 0;
        for &b in data {
            self.pulse(true);
            for i in (0..8).rev() {
                self.pulse(b & (1 << i) != 0);
            }
            sum = sum.wrapping_add(b.count_ones() as u16);
        }
        sum
    }
    /// One block (header or body) written twice, as the MZ monitor does.
    fn block(&mut self, data: &[u8]) {
        let sum = self.bytes(data);
        self.bytes(&sum.to_be_bytes());
        self.pulse(true);
        self.pulses(false, 256);
        self.bytes(data);
        self.bytes(&sum.to_be_bytes());
        self.pulse(true);
    }
}

/// Encode MZF files (128-byte header + body, possibly several) as MZ tape pulses.
fn encode_mzf(data: &[u8], spec: &PulseSpec) -> Result<Vec<u32>, String> {
    let mut e = PulseEncoder { spec, out: vec![] };
    let mut p = 0;
    let mut files = 0;
    while p + 128 <= data.len() {
        let hdr = &data[p..p + 128];
        let size = hdr[0x12] as usize | (hdr[0x13] as usize) << 8;
        let body = &data[p + 128..(p + 128 + size).min(data.len())];
        // header block: long gap, long tape mark
        e.pulses(false, 22000);
        e.pulses(true, 40);
        e.pulses(false, 40);
        e.pulse(true);
        e.block(hdr);
        e.silence(1_000_000);
        // body block: short gap, short tape mark
        e.pulses(false, 11000);
        e.pulses(true, 20);
        e.pulses(false, 20);
        e.pulse(true);
        e.block(body);
        e.silence(1_000_000);
        p += 128 + size;
        files += 1;
    }
    if files == 0 {
        return Err("not an MZF/MZT image".into());
    }
    Ok(e.out)
}

/// Split recorded pulse widths into short / long. The writing program sets the
/// widths (the MZ-700 monitor writes about 180-200 / 350-380us, shorter than it
/// accepts when reading), so the threshold comes from the recording: every block
/// starts with thousands of short leader pulses, so the 10th percentile is a short
/// pulse, and long ones are about twice as long.
pub fn classify_pulses(us: &[u32]) -> Vec<bool> {
    if us.is_empty() {
        return vec![];
    }
    let mut sorted = us.to_vec();
    sorted.sort_unstable();
    let t = sorted[sorted.len() / 10] as u64 * 3 / 2;
    us.iter().map(|&u| u as u64 > t).collect()
}

/// Decode recorded pulses back into MZF files: `bits` are the pulses as the
/// computer wrote them (true = long). Each file is a header block after a long tape
/// mark (>= 30 long + >= 30 short pulses, then a long one) and a body block after a
/// short tape mark (>= 15 + >= 15); bytes are a long start pulse and 8 bits, MSB
/// first. The second copy of each block is ignored.
pub fn decode_mz_pulses(bits: &[bool]) -> Vec<u8> {
    // position just after a tape mark of at least `n` long + `n` short pulses
    fn mark(bits: &[bool], mut p: usize, n: usize) -> Option<usize> {
        while p < bits.len() {
            let ones = bits[p..].iter().take_while(|b| **b).count();
            if ones == 0 {
                p += bits[p..].iter().take_while(|b| !**b).count();
                continue;
            }
            let q = p + ones;
            let zeros = bits[q..].iter().take_while(|b| !**b).count();
            if ones >= n && zeros >= n && bits.get(q + zeros) == Some(&true) {
                return Some(q + zeros + 1);
            }
            p = q + zeros;
        }
        None
    }
    fn bytes(bits: &[bool], mut p: usize, n: usize) -> Option<(Vec<u8>, usize)> {
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            if !*bits.get(p)? {
                return None; // missing start pulse
            }
            let mut b = 0u8;
            for i in 0..8 {
                b = (b << 1) | *bits.get(p + 1 + i)? as u8;
            }
            out.push(b);
            p += 9;
        }
        Some((out, p))
    }
    let mut out = vec![];
    let mut p = 0;
    while let Some(h) = mark(bits, p, 30) {
        let Some((hdr, after)) = bytes(bits, h, 128) else { break };
        let size = hdr[0x12] as usize | (hdr[0x13] as usize) << 8;
        let Some(b) = mark(bits, after, 15) else { break };
        let Some((body, end)) = bytes(bits, b, size) else { break };
        out.extend_from_slice(&hdr);
        out.extend_from_slice(&body);
        p = end;
    }
    out
}

/// inputs:  motor (deck runs while non-zero; default 1), wdata (level the computer
///          writes when recording), remote (the MZ's M-ON line: each rising edge
///          toggles the motor flip-flop, off at power-on; when this input is connected
///          the deck runs only while the flip-flop is on)
/// outputs: rdata (signal level read by the CPU), sense (1 while PLAY or RECORD is pressed),
///          motor_on (1 while PLAY or RECORD is pressed and the motor is switched on:
///          what the MZ monitor reads back after pulsing M-ON)
/// params:  short_us = [high, low] (240, 264), long_us = [high, low] (464, 494), label
///
/// Recording (MediaCmd::Record) measures the high time of each pulse on `wdata`,
/// and the recorded files are appended to the tape's MZF contents.
pub struct PulseTape {
    id: DevId,
    motor: SigId,
    rdata: SigId,
    sense: SigId,
    motor_on: SigId,
    /// `remote` is connected: the motor flip-flop gates the deck
    remote_used: bool,
    _remote: SigId,
    /// the motor flip-flop (toggled by rising edges of `remote`)
    motor_ff: bool,
    remote_level: bool,
    spec: PulseSpec,
    label: String,
    edges: Vec<u32>,
    total_us: u64,
    name: String,
    loaded: bool,
    state: TapeState,
    pos: usize,
    pos_us: u64,
    running: bool,
    /// MZF contents (what is saved)
    mzf: Vec<u8>,
    _wdata: SigId,
    rise: Option<Time>,
    /// high time (us) of each pulse written while recording
    rec: Vec<u32>,
    modified: bool,
    /// how much of `rec` the last save had
    rec_saved: usize,
}

impl PulseTape {
    /// Tape contents including what is being recorded.
    fn contents(&self) -> Vec<u8> {
        let mut v = self.mzf.clone();
        v.extend(decode_mz_pulses(&classify_pulses(&self.rec)));
        v
    }

    /// Move recorded files into the tape contents.
    fn flush_recording(&mut self) {
        let files = decode_mz_pulses(&classify_pulses(&self.rec));
        let unsaved = self.rec.len() > std::mem::take(&mut self.rec_saved);
        self.rec.clear();
        if !files.is_empty() {
            self.mzf.extend(files);
            self.modified |= unsaved;
            if let Ok(e) = encode_mzf(&self.mzf, &self.spec) {
                self.edges = e;
                self.total_us = self.edges.iter().map(|d| *d as u64).sum();
            }
        }
    }
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let pair = |v: Vec<i64>, d: (u32, u32)| if v.len() == 2 { (v[0] as u32, v[1] as u32) } else { d };
        let spec = PulseSpec { short: pair(bc.int_list("short_us"), (240, 264)), long: pair(bc.int_list("long_us"), (464, 494)) };
        Ok(PulseTape {
            id: bc.id,
            motor: bc.input_listen("motor", 1, 0),
            rdata: bc.output("rdata"),
            sense: bc.output("sense"),
            motor_on: bc.output("motor_on"),
            remote_used: bc.has_input("remote"),
            _remote: bc.input_listen("remote", 0, 2),
            motor_ff: false,
            remote_level: false,
            spec,
            label: bc.str("label").unwrap_or("Data recorder").to_string(),
            edges: vec![],
            total_us: 0,
            name: String::new(),
            loaded: false,
            state: TapeState::Stopped,
            pos: 0,
            pos_us: 0,
            running: false,
            mzf: vec![],
            _wdata: bc.input_listen("wdata", 0, 1),
            rise: None,
            rec: vec![],
            modified: false,
            rec_saved: 0,
        })
    }

    fn update(&mut self, ctx: &mut Ctx) {
        let motor = ctx.signal(self.motor) != 0 && (!self.remote_used || self.motor_ff);
        let pressed = self.loaded && self.state != TapeState::Stopped;
        let run = self.loaded && self.state == TapeState::Playing && motor && self.pos < self.edges.len();
        ctx.set_signal(self.sense, pressed as u32);
        ctx.set_signal(self.motor_on, (pressed && motor) as u32);
        if run == self.running {
            return;
        }
        self.running = run;
        if run {
            ctx.schedule_in(self.id, 0, 1);
        } else {
            ctx.cancel(self.id, 0);
            ctx.set_signal(self.rdata, 0);
        }
    }
}

impl Device for PulseTape {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.running = false;
        self.motor_ff = false;
        self.remote_level = false;
        ctx.set_signal(self.rdata, 0);
        self.update(ctx);
    }
    fn on_signal(&mut self, input: u32, value: u32, ctx: &mut Ctx) {
        if input == 2 {
            let level = value != 0;
            if level && !self.remote_level {
                self.motor_ff = !self.motor_ff;
            }
            self.remote_level = level;
        }
        if input == 1 {
            if self.state == TapeState::Recording {
                if value != 0 {
                    self.rise = Some(ctx.now());
                } else if let Some(t) = self.rise.take() {
                    let us = (ctx.now() - t) / US;
                    self.rec.push(us.min(u32::MAX as u64) as u32);
                }
            }
            return;
        }
        self.update(ctx);
    }
    fn on_event(&mut self, _tag: u32, ctx: &mut Ctx) {
        if !self.running {
            return;
        }
        let Some(&d) = self.edges.get(self.pos) else {
            self.state = TapeState::Stopped;
            self.running = false;
            ctx.set_signal(self.rdata, 0);
            ctx.set_signal(self.sense, 0);
            ctx.set_signal(self.motor_on, 0);
            return;
        };
        // even index = high part of a pulse
        ctx.set_signal(self.rdata, (self.pos % 2 == 0) as u32);
        self.pos += 1;
        self.pos_us += d as u64;
        ctx.schedule_in(self.id, 0, d as Time * US);
    }

    fn media_slots(&self) -> Vec<String> {
        vec!["tape".into()]
    }
    fn media_info(&self, _slot: usize) -> MediaInfo {
        MediaInfo { kind: MediaKind::Tape, label: self.label.clone(), extensions: vec!["mzt".into(), "mzf".into(), "m12".into()] }
    }
    fn media_insert(&mut self, _slot: usize, data: Vec<u8>, name: &str, ctx: &mut Ctx) -> Result<(), String> {
        self.edges = encode_mzf(&data, &self.spec)?;
        self.total_us = self.edges.iter().map(|d| *d as u64).sum();
        self.mzf = data;
        self.rec.clear();
        self.rec_saved = 0;
        self.modified = false;
        self.name = name.to_string();
        self.loaded = true;
        self.pos = 0;
        self.pos_us = 0;
        self.state = TapeState::Playing;
        self.running = false;
        self.update(ctx);
        Ok(())
    }
    fn media_eject(&mut self, _slot: usize, ctx: &mut Ctx) -> Option<Vec<u8>> {
        self.flush_recording();
        let out = if self.modified && !self.mzf.is_empty() { Some(std::mem::take(&mut self.mzf)) } else { None };
        self.loaded = false;
        self.edges.clear();
        self.mzf.clear();
        self.modified = false;
        self.name.clear();
        self.state = TapeState::Stopped;
        self.update(ctx);
        out
    }
    fn media_saved(&mut self, _slot: usize) {
        // a recording under way stays in `rec`; only what comes after counts as a change
        self.modified = false;
        self.rec_saved = self.rec.len();
    }
    fn media_save(&self, _slot: usize) -> Option<Vec<u8>> {
        let v = self.contents();
        if self.loaded && !v.is_empty() { Some(v) } else { None }
    }
    fn media_status(&self, _slot: usize) -> MediaStatus {
        MediaStatus {
            loaded: self.loaded,
            name: self.name.clone(),
            modified: self.modified || self.rec.len() > self.rec_saved,
            tape: Some(TapeStatus {
                state: self.state,
                moving: self.running,
                position_s: self.pos_us as f64 / 1e6,
                length_s: self.total_us as f64 / 1e6,
            }),
            ..Default::default()
        }
    }
    fn media_command(&mut self, _slot: usize, cmd: MediaCmd, ctx: &mut Ctx) -> Result<(), String> {
        match cmd {
            MediaCmd::Play => {
                if !self.loaded {
                    return Err("no tape".into());
                }
                // straight from recording: what was recorded becomes part of the
                // tape, and it plays from the start of that (where recording began)
                self.flush_recording();
                if self.pos >= self.edges.len() {
                    self.pos = 0;
                    self.pos_us = 0;
                }
                self.state = TapeState::Playing;
            }
            MediaCmd::Stop => {
                self.flush_recording();
                self.state = TapeState::Stopped;
            }
            MediaCmd::Rewind => {
                self.flush_recording();
                self.pos = 0;
                self.pos_us = 0;
                self.state = TapeState::Stopped;
            }
            MediaCmd::Record | MediaCmd::NewBlank => {
                self.flush_recording();
                if !self.loaded || cmd == MediaCmd::NewBlank {
                    self.mzf.clear();
                    self.edges.clear();
                    self.total_us = 0;
                    self.name.clear();
                    self.loaded = true;
                    self.modified = false;
                }
                // new files go after the existing ones
                self.pos = self.edges.len();
                self.pos_us = self.total_us;
                self.rise = None;
                self.state = if cmd == MediaCmd::Record { TapeState::Recording } else { TapeState::Stopped };
            }
            _ => return Err("not supported by a cassette deck".into()),
        }
        self.running = false;
        ctx.cancel(self.id, 0);
        self.update(ctx);
        Ok(())
    }
    fn debug_state(&self) -> String {
        format!(
            "state={:?} running={} motor={} pos={}/{} {:.1}s recorded={} pulses",
            self.state,
            self.running,
            self.motor_ff,
            self.pos,
            self.edges.len(),
            self.pos_us as f64 / 1e6,
            self.rec.len()
        )
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.state);
        s.f(&mut self.pos);
        s.f(&mut self.pos_us);
        s.f(&mut self.running);
        s.f(&mut self.rise);
        s.f(&mut self.rec);
        // the state's recording is not what was saved
        if s.loading() {
            self.rec_saved = 0;
        }
        s.f(&mut self.motor_ff);
        s.f(&mut self.remote_level);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mzf(name: &[u8], body: &[u8]) -> Vec<u8> {
        let mut h = vec![0u8; 128];
        h[0] = 1;
        h[1..1 + name.len()].copy_from_slice(name);
        h[1 + name.len()] = 0x0D;
        h[0x12..0x14].copy_from_slice(&(body.len() as u16).to_le_bytes());
        h[0x14..0x16].copy_from_slice(&0x1200u16.to_le_bytes());
        h.extend_from_slice(body);
        h
    }

    #[test]
    fn mz_pulses_decode_back_to_mzf() {
        let spec = PulseSpec { short: (240, 264), long: (464, 494) };
        let mut data = mzf(b"ONE", &[0xFF, 0x00, 0x12, 0x34, 0xFF, 0xFF, 0xFF]);
        data.extend(mzf(b"TWO", &(0..=255).collect::<Vec<u8>>()));
        let edges = encode_mzf(&data, &spec).unwrap();
        // what the recorder measures: the high time of every pulse, here with the
        // monitor's own (shorter, jittery) widths
        let widths: Vec<u32> = edges.chunks(2).enumerate().map(|(i, p)| if p[0] > 352 { 350 + (i % 31) as u32 } else { 176 + (i % 26) as u32 }).collect();
        assert_eq!(decode_mz_pulses(&classify_pulses(&widths)), data);
    }
}

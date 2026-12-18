//! `t77_tape`: a cassette deck for XM7's .t77 images (Fujitsu FM-7 series).
//!
//! A .t77 file is the 16-byte header "XM7 TAPE IMAGE 0" and then big-endian 16-bit
//! words, one per stretch of constant level: bit 15 is the level, bits 14-0 how long
//! it lasts in units of 16 main CPU clocks (1.794MHz: about 8.92µs).
//!
//! Recording turns each change of `wdata` into a word for the level that just ended
//! and writes it where the tape is, as a real deck records over what was there.
//!
//! inputs:  motor, wdata (the level written)
//! outputs: rdata (the level read: 1 = high)
//! params:  unit_ns (8918.6: the time unit of a word), label

use emu_core::{BuildCtx, Ctx, DevId, Device, MediaCmd, MediaInfo, MediaKind, MediaStatus, SigId, StateIo, TapeState, TapeStatus, Time};

pub const T77_MAGIC: &[u8; 16] = b"XM7 TAPE IMAGE 0";

/// The words of a .t77 image.
pub fn parse_t77(d: &[u8]) -> Result<Vec<u16>, String> {
    if d.len() < 16 || &d[..16] != T77_MAGIC {
        return Err("not a .t77 image (no \"XM7 TAPE IMAGE 0\" header)".into());
    }
    Ok(d[16..].chunks_exact(2).map(|w| u16::from_be_bytes([w[0], w[1]])).collect())
}

pub fn encode_t77(words: &[u16]) -> Vec<u8> {
    let mut v = T77_MAGIC.to_vec();
    for w in words {
        v.extend_from_slice(&w.to_be_bytes());
    }
    v
}

pub struct T77Tape {
    id: DevId,
    motor: SigId,
    wdata: SigId,
    rdata: SigId,
    unit: Time,
    label: String,
    words: Vec<u16>,
    name: String,
    loaded: bool,
    modified: bool,
    state: TapeState,
    /// the next word to play (or where recording goes)
    pos: usize,
    /// time from the start of the tape to `pos`, in units
    pos_units: u64,
    total_units: u64,
    running: bool,
    /// recording: the level being written and since when
    rec_level: bool,
    rec_since: Option<Time>,
}

impl T77Tape {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(T77Tape {
            id: bc.id,
            motor: bc.input_listen("motor", 1, 0),
            wdata: bc.input_listen("wdata", 0, 1),
            rdata: bc.output("rdata"),
            unit: (bc.float("unit_ns", 16.0e9 / 1_794_000.0) * 1000.0) as Time,
            label: bc.str("label").unwrap_or("Data recorder").to_string(),
            words: vec![],
            name: String::new(),
            loaded: false,
            modified: false,
            state: TapeState::Stopped,
            pos: 0,
            pos_units: 0,
            total_units: 0,
            running: false,
            rec_level: false,
            rec_since: None,
        })
    }

    fn units(w: u16) -> u64 {
        (w & 0x7FFF) as u64
    }

    fn seek_start(&mut self) {
        self.pos = 0;
        self.pos_units = 0;
    }

    /// Write the level that has lasted since `rec_since` up to now onto the tape.
    fn rec_flush(&mut self, ctx: &Ctx) {
        let Some(t) = self.rec_since else { return };
        let now = ctx.now();
        let mut n = now.saturating_sub(t) / self.unit.max(1);
        // keep the rounding remainder for the next stretch
        self.rec_since = Some(t + n as Time * self.unit);
        if n == 0 {
            return;
        }
        self.words.truncate(self.pos);
        while n > 0 {
            let d = n.min(0x7FFF);
            self.words.push(d as u16 | if self.rec_level { 0x8000 } else { 0 });
            self.pos_units += d;
            n -= d;
        }
        self.pos = self.words.len();
        self.total_units = self.pos_units;
        self.modified = true;
    }

    fn update(&mut self, ctx: &mut Ctx) {
        let motor = ctx.signal(self.motor) != 0;
        if self.state == TapeState::Recording {
            if motor && self.rec_since.is_none() {
                self.rec_level = ctx.signal(self.wdata) != 0;
                self.rec_since = Some(ctx.now());
            } else if !motor && self.rec_since.is_some() {
                self.rec_flush(ctx);
                self.rec_since = None;
            }
        }
        let run = self.loaded && self.state == TapeState::Playing && motor && self.pos < self.words.len();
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

    /// Stop whatever the deck is doing (keeping what was recorded).
    fn halt(&mut self, ctx: &mut Ctx) {
        if self.rec_since.is_some() {
            self.rec_flush(ctx);
            self.rec_since = None;
        }
        self.running = false;
        ctx.cancel(self.id, 0);
    }
}

impl Device for T77Tape {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.running = false;
        ctx.set_signal(self.rdata, 0);
        self.update(ctx);
    }

    fn on_signal(&mut self, input: u32, value: u32, ctx: &mut Ctx) {
        if input == 1 {
            if self.state == TapeState::Recording && self.rec_since.is_some() && (value != 0) != self.rec_level {
                self.rec_flush(ctx);
                self.rec_level = value != 0;
            }
            return;
        }
        self.update(ctx);
    }

    fn on_event(&mut self, _tag: u32, ctx: &mut Ctx) {
        if !self.running {
            return;
        }
        // words of no length only set the level
        while let Some(&w) = self.words.get(self.pos) {
            ctx.set_signal(self.rdata, (w >> 15) as u32);
            self.pos += 1;
            let n = Self::units(w);
            if n > 0 {
                self.pos_units += n;
                ctx.schedule_in(self.id, 0, n as Time * self.unit);
                return;
            }
        }
        // the end of the tape
        self.state = TapeState::Stopped;
        self.running = false;
        ctx.set_signal(self.rdata, 0);
    }

    fn media_slots(&self) -> Vec<String> {
        vec!["tape".into()]
    }

    fn media_info(&self, _slot: usize) -> MediaInfo {
        MediaInfo { kind: MediaKind::Tape, label: self.label.clone(), extensions: vec!["t77".into()] }
    }

    fn media_insert(&mut self, _slot: usize, data: Vec<u8>, name: &str, ctx: &mut Ctx) -> Result<(), String> {
        let words = parse_t77(&data)?;
        self.halt(ctx);
        self.total_units = words.iter().map(|w| Self::units(*w)).sum();
        self.words = words;
        self.name = name.to_string();
        self.loaded = true;
        self.modified = false;
        self.seek_start();
        self.state = TapeState::Playing;
        self.update(ctx);
        Ok(())
    }

    fn media_eject(&mut self, _slot: usize, ctx: &mut Ctx) -> Option<Vec<u8>> {
        self.halt(ctx);
        let out = (self.modified && !self.words.is_empty()).then(|| encode_t77(&self.words));
        self.loaded = false;
        self.modified = false;
        self.words.clear();
        self.name.clear();
        self.total_units = 0;
        self.seek_start();
        self.state = TapeState::Stopped;
        self.update(ctx);
        out
    }

    fn media_saved(&mut self, _slot: usize) {
        self.modified = false;
    }
    fn media_save(&self, _slot: usize) -> Option<Vec<u8>> {
        (self.loaded && !self.words.is_empty()).then(|| encode_t77(&self.words))
    }

    fn media_status(&self, _slot: usize) -> MediaStatus {
        let s = |u: u64| (u as u128 * self.unit as u128) as f64 / 1e12;
        MediaStatus {
            loaded: self.loaded,
            name: self.name.clone(),
            modified: self.modified,
            tape: Some(TapeStatus { state: self.state, moving: self.running || self.rec_since.is_some(), position_s: s(self.pos_units), length_s: s(self.total_units) }),
            ..Default::default()
        }
    }

    fn media_command(&mut self, _slot: usize, cmd: MediaCmd, ctx: &mut Ctx) -> Result<(), String> {
        self.halt(ctx);
        match cmd {
            MediaCmd::Play => {
                if !self.loaded {
                    return Err("no tape".into());
                }
                if self.pos >= self.words.len() {
                    self.seek_start();
                }
                self.state = TapeState::Playing;
            }
            MediaCmd::Stop => self.state = TapeState::Stopped,
            MediaCmd::Rewind => {
                self.seek_start();
                self.state = TapeState::Stopped;
            }
            MediaCmd::Record | MediaCmd::NewBlank => {
                if !self.loaded || cmd == MediaCmd::NewBlank {
                    self.words.clear();
                    self.total_units = 0;
                    self.name.clear();
                    self.loaded = true;
                    self.modified = false;
                    self.seek_start();
                }
                self.state = if cmd == MediaCmd::Record { TapeState::Recording } else { TapeState::Stopped };
            }
            _ => return Err("not supported by a cassette deck".into()),
        }
        self.update(ctx);
        Ok(())
    }

    fn debug_state(&self) -> String {
        format!("state={:?} running={} pos={}/{} rec={}", self.state, self.running, self.pos, self.words.len(), self.rec_since.is_some())
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.state);
        s.f(&mut self.pos);
        s.f(&mut self.pos_units);
        s.f(&mut self.total_units);
        s.f(&mut self.running);
        s.f(&mut self.rec_level);
        s.f(&mut self.rec_since);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t77_words_round_trip() {
        let words = vec![0x8010, 0x0010, 0x7FFF, 0x8001];
        let img = encode_t77(&words);
        assert_eq!(&img[..16], T77_MAGIC);
        assert_eq!(img[16..18], [0x80, 0x10]);
        assert_eq!(parse_t77(&img).unwrap(), words);
        assert!(parse_t77(b"XM7 TAPE IMAGE 1\x00\x00").is_err());
    }
}

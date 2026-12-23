//! Sharp Quick Disk drive (MZ-1500 and others) with the Z80 SIO that runs it.
//!
//! The SIO is emulated as far as the Quick Disk uses it: channel A in bisync mode
//! moves the data (hunt for the sync pair, sync-character stripping, status bits),
//! channel B only drives the motor (DTR) and reads the head's HOME signal (DCD).
//! Interrupts are not generated (the monitor polls).
//!
//! Wiring of the drive to the SIO (as on the MZ-1500):
//!   ch A RTS  -> write gate (asserted: writing)
//!   ch B DTR  -> motor (asserted: run)
//!   ch A DCD  <- disk inserted
//!   ch A CTS  <- not write protected
//!   ch B DCD  <- head in the recorded area (off at power-on, after the motor stops
//!                and at the end of the disk)
//!
//! The disk is one spiral track: blocks separated by gaps. The drive hands the SIO
//! a byte as soon as the previous one has been read (the program never waits on the
//! rotation), stops at a gap until the receiver hunts for the next block, and runs
//! back to the start when it reaches the end with the motor still on. Writes go
//! where the head is, as on the real drive.
//!
//! Images: .qdf (the drive's byte stream: "-QD format-" header, sync bytes, gaps)
//! and .mzt / .mzf / .q20 (tape-style files: 128-byte header + data each), turned
//! into Quick Disk blocks. A disk is saved back in the format it was loaded from.
//!
//! regs:    0 = ch A data, 1 = ch B data, 2 = ch A control, 3 = ch B control

use crate::swap;
use emu_core::state::StateField;
use emu_core::{BuildCtx, Ctx, DevId, Device, MediaCmd, MediaInfo, MediaKind, MediaStatus, StateIo, Time, SEC, US};
use std::collections::VecDeque;

const SYNC: u16 = 0x16;
const MARK: u16 = 0xA5;
const CRC: u16 = 0xFF;
/// A gap between blocks (where the drive switches from one block to the next).
const GAP: u16 = 0x100;

/// Bit rate of the Quick Disk.
const BIT_RATE: f64 = 101_562.5;
/// Time from the motor starting to the head reaching the recorded area.
const RESTORE: Time = 100 * US;
/// With nothing read or written for this long the head reaches the end of the disk.
const IDLE_END: Time = SEC;
/// Longest track kept (about the capacity of a QD side).
const MAX_TRACK: usize = 0x14010;

const QDF_MAGIC: &[u8] = b"-QD format-";
const QDF_SIZE: usize = 0x14010;

const EV_RESTORE: u32 = 0;
const EV_END: u32 = 1;
const EV_TX: u32 = 2;

#[derive(Clone, Default)]
struct Channel {
    wr: [u8; 8],
    ptr: usize,
    rx: VecDeque<u8>,
    hunt: bool,
    /// last received byte in hunt (for the two-byte sync pattern)
    sync_prev: bool,
    tx_busy: bool,
}

impl Channel {
    fn reset(&mut self) {
        *self = Channel { hunt: true, ..Default::default() };
    }
    fn rx_enabled(&self) -> bool {
        self.wr[3] & 1 != 0
    }
}

impl StateField for Channel {
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.wr);
        s.f(&mut self.ptr);
        s.f(&mut self.rx);
        s.f(&mut self.hunt);
        s.f(&mut self.sync_prev);
        s.f(&mut self.tx_busy);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Qdf,
    Mzt,
}

pub struct QuickDisk {
    id: DevId,
    ch: [Channel; 2],
    // ---- the disk
    track: Vec<u16>,
    loaded: bool,
    /// the machine finds the drive empty: the disk has just been changed (`swap`)
    empty: bool,
    name: String,
    format: Format,
    modified: bool,
    protect: bool,
    activity: u64,
    // ---- the drive
    motor: bool,
    on_track: bool,
    writing: bool,
    pos: usize,
    /// a block is being written: SYNC SYNC go in front of its first byte
    first_byte: bool,
    /// end of the block's data while writing (where the CRC goes)
    write_end: Option<usize>,
    byte_time: Time,
}

impl QuickDisk {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(QuickDisk {
            id: bc.id,
            ch: Default::default(),
            track: vec![],
            loaded: false,
            empty: false,
            name: String::new(),
            format: Format::Qdf,
            modified: false,
            protect: false,
            activity: 0,
            motor: false,
            on_track: false,
            writing: false,
            pos: 0,
            first_byte: true,
            write_end: None,
            byte_time: (8.0 * SEC as f64 / BIT_RATE) as Time,
        })
    }

    // ------------------------------------------------------------ SIO

    fn rr(&self, c: usize) -> u8 {
        let ch = &self.ch[c];
        match ch.ptr {
            0 => {
                let mut v = 0u8;
                if !ch.rx.is_empty() {
                    v |= 0x01;
                }
                if !ch.tx_busy {
                    v |= 0x04;
                }
                if c == 0 {
                    if self.present() {
                        v |= 0x08;
                    }
                    if !(self.present() && self.protect) {
                        v |= 0x20;
                    }
                    // waiting at a gap with no hunt: what the SIO sees as a break
                    if ch.rx.is_empty() && !ch.hunt && self.waiting_at_gap() {
                        v |= 0x80;
                    }
                } else if self.on_track {
                    v |= 0x08;
                }
                if ch.hunt {
                    v |= 0x10;
                }
                v
            }
            // all sent; no CRC/overrun errors
            1 => 0x01,
            2 if c == 1 => self.ch[1].wr[2],
            _ => 0xFF,
        }
    }

    fn rts(&self) -> bool {
        self.ch[0].wr[5] & 0x02 != 0
    }
    fn dtr_b(&self) -> bool {
        self.ch[1].wr[5] & 0x80 != 0
    }

    fn control(&mut self, c: usize, v: u8, ctx: &mut Ctx) {
        let (rts0, dtr0, brk0) = (self.rts(), self.dtr_b(), self.ch[0].wr[5] & 0x10 != 0);
        let ptr = self.ch[c].ptr;
        self.ch[c].ptr = 0;
        if ptr == 0 {
            self.ch[c].ptr = (v & 7) as usize;
            if (v >> 3) & 7 == 3 {
                // channel reset
                self.ch[c].reset();
            }
            self.ch[c].wr[0] = v;
        } else {
            self.ch[c].wr[ptr] = v;
            if ptr == 3 && c == 0 && v & 0x10 != 0 {
                let ch = &mut self.ch[0];
                ch.hunt = true;
                ch.sync_prev = false;
                ch.rx.clear();
            }
        }
        // what the drive sees
        let (rts1, dtr1, brk1) = (self.rts(), self.dtr_b(), self.ch[0].wr[5] & 0x10 != 0);
        if dtr1 != dtr0 {
            self.motor_line(dtr1, ctx);
        }
        if rts1 != rts0 {
            self.write_gate(rts1);
        }
        if brk1 && !brk0 && self.motor && self.writing {
            self.finish_block();
            self.put(GAP);
            self.first_byte = true;
            self.touch(ctx);
        }
        self.pump(ctx);
    }

    fn read_data(&mut self, c: usize, ctx: &mut Ctx) -> u8 {
        let v = self.ch[c].rx.pop_front().unwrap_or(0xFF);
        if c == 0 {
            self.pump(ctx);
        }
        v
    }

    fn write_data(&mut self, c: usize, v: u8, ctx: &mut Ctx) {
        if c != 0 || self.ch[0].wr[5] & 0x08 == 0 {
            return;
        }
        self.ch[0].tx_busy = true;
        ctx.schedule_in(self.id, EV_TX, self.byte_time);
        if self.motor && self.writing && self.on_track {
            if self.first_byte {
                self.put(SYNC);
                self.put(SYNC);
                self.first_byte = false;
            }
            self.put(v as u16);
            self.write_end = Some(self.pos);
            self.touch(ctx);
        }
    }

    /// The receiver takes a byte from the disk; false if it cannot right now.
    fn receive(&mut self, b: u8) -> bool {
        let ch = &mut self.ch[0];
        if !ch.rx_enabled() {
            return false;
        }
        if ch.hunt {
            // bisync: WR6 then WR7 (monosync: WR7 alone)
            let bisync = ch.wr[4] & 0x30 == 0x10;
            let (s1, s2) = (ch.wr[6], ch.wr[7]);
            if bisync {
                if ch.sync_prev && b == s2 {
                    ch.hunt = false;
                }
                ch.sync_prev = b == s1;
            } else if b == s2 {
                ch.hunt = false;
            }
            return true;
        }
        if ch.rx.len() >= 1 {
            return false;
        }
        let inhibit = ch.wr[3] & 0x02 != 0;
        if !(inhibit && (b == ch.wr[6] || b == ch.wr[7])) {
            ch.rx.push_back(b);
        }
        true
    }

    // ------------------------------------------------------------ drive

    /// The machine finds a disk in the drive.
    fn present(&self) -> bool {
        self.loaded && !self.empty
    }

    fn waiting_at_gap(&self) -> bool {
        self.motor && !self.writing && self.on_track && self.track.get(self.pos) == Some(&GAP)
    }

    /// Hand bytes to the receiver until it is full or the head reaches a gap.
    fn pump(&mut self, ctx: &mut Ctx) {
        if !self.motor || self.writing || !self.on_track || !self.present() {
            return;
        }
        let mut moved = false;
        // a disk can hold no sync pair at all: give up after one pass
        let mut budget = self.track.len() + 1;
        loop {
            if budget == 0 {
                break;
            }
            budget -= 1;
            match self.track.get(self.pos).copied() {
                None => {
                    self.end_of_disk(ctx);
                    return;
                }
                Some(GAP) => {
                    if !self.ch[0].hunt || !self.ch[0].rx_enabled() {
                        break;
                    }
                    self.pos += 1;
                }
                Some(b) => {
                    if !self.receive(b as u8) {
                        break;
                    }
                    self.pos += 1;
                    moved = true;
                    if !self.ch[0].rx.is_empty() {
                        break;
                    }
                }
            }
        }
        if moved {
            self.touch(ctx);
        }
    }

    fn touch(&mut self, ctx: &mut Ctx) {
        self.activity += 1;
        ctx.cancel(self.id, EV_END);
        ctx.schedule_in(self.id, EV_END, IDLE_END);
    }

    fn motor_line(&mut self, on: bool, ctx: &mut Ctx) {
        if on {
            if self.motor && !self.writing && self.on_track {
                // still turning: carry on from where the head is
                return;
            }
            self.motor = true;
            self.on_track = false;
            ctx.cancel(self.id, EV_END);
            ctx.schedule_in(self.id, EV_RESTORE, RESTORE);
        } else {
            // the drive stops at the end of its run; the program only sees the head leave
            self.finish_block();
            self.on_track = false;
        }
    }

    fn write_gate(&mut self, on: bool) {
        if on {
            self.writing = true;
            self.first_byte = true;
            self.write_end = None;
        } else {
            self.finish_block();
            self.writing = false;
        }
    }

    /// End of a written block: CRC, sync bytes and the gap after it (the head stays
    /// on the gap, so the next block written starts there).
    fn finish_block(&mut self) {
        if let Some(end) = self.write_end.take() {
            self.pos = end;
            for v in [CRC, CRC, SYNC, SYNC, GAP] {
                self.put(v);
            }
            self.pos -= 1;
        }
    }

    fn put(&mut self, v: u16) {
        if self.pos < self.track.len() {
            if self.track[self.pos] != v {
                self.track[self.pos] = v;
                self.modified = true;
            }
        } else if self.track.len() < MAX_TRACK {
            self.track.push(v);
            self.modified = true;
        } else {
            return;
        }
        self.pos += 1;
    }

    fn end_of_disk(&mut self, ctx: &mut Ctx) {
        self.finish_block();
        self.on_track = false;
        ctx.cancel(self.id, EV_END);
        if self.dtr_b() && !self.writing {
            // the motor is still on: back to the start of the disk
            ctx.schedule_in(self.id, EV_RESTORE, RESTORE);
        } else {
            self.motor = false;
        }
    }

    fn stop(&mut self, ctx: &mut Ctx) {
        self.finish_block();
        self.motor = false;
        self.on_track = false;
        self.writing = false;
        self.pos = 0;
        ctx.cancel(self.id, EV_RESTORE);
        ctx.cancel(self.id, EV_END);
    }
}

impl Device for QuickDisk {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.stop(ctx);
        for c in &mut self.ch {
            c.reset();
        }
        ctx.cancel(self.id, EV_TX);
        self.empty = swap::after_reset(self.empty, self.id, 0, ctx);
    }
    fn io_regs(&self) -> u32 {
        4
    }
    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        match reg & 3 {
            r @ 0..=1 => self.read_data(r as usize, ctx),
            r => {
                let c = r as usize - 2;
                let v = self.rr(c);
                self.ch[c].ptr = 0;
                v
            }
        }
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        match reg & 3 {
            r @ 0..=1 => self.write_data(r as usize, v, ctx),
            r => self.control(r as usize - 2, v, ctx),
        }
    }
    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        match tag {
            EV_RESTORE => {
                if self.motor {
                    self.on_track = true;
                    self.pos = 0;
                    self.touch(ctx);
                    self.pump(ctx);
                }
            }
            EV_END => {
                if self.motor {
                    self.end_of_disk(ctx);
                }
            }
            EV_TX => self.ch[0].tx_busy = false,
            swap::EV_SWAP => self.empty = false,
            _ => {}
        }
    }

    fn media_slots(&self) -> Vec<String> {
        vec!["qd".into()]
    }
    fn media_info(&self, _slot: usize) -> MediaInfo {
        MediaInfo { kind: MediaKind::QuickDisk, label: "Quick Disk".into(), extensions: vec!["qdf".into(), "mzt".into(), "mzf".into(), "q20".into()] }
    }
    fn media_insert(&mut self, _slot: usize, data: Vec<u8>, name: &str, ctx: &mut Ctx) -> Result<(), String> {
        let lower = name.to_lowercase();
        let (track, format) = if data.starts_with(QDF_MAGIC) || lower.ends_with(".qdf") {
            (parse_qdf(&data), Format::Qdf)
        } else {
            (mzt_to_track(&data)?, Format::Mzt)
        };
        self.stop(ctx);
        // in the place of another disk (not the same again, under a new name)
        if self.loaded && self.track != track {
            self.empty = swap::begin(self.id, 0, ctx);
        }
        self.track = track;
        self.format = format;
        self.loaded = true;
        self.name = name.to_string();
        self.modified = false;
        Ok(())
    }
    fn media_eject(&mut self, _slot: usize, ctx: &mut Ctx) -> Option<Vec<u8>> {
        self.stop(ctx);
        let out = if self.loaded && self.modified { self.media_save(0) } else { None };
        if self.loaded {
            self.empty = swap::begin(self.id, 0, ctx);
        }
        self.loaded = false;
        self.track.clear();
        self.name.clear();
        self.modified = false;
        out
    }
    fn media_saved(&mut self, _slot: usize) {
        self.modified = false;
    }
    fn media_save(&self, _slot: usize) -> Option<Vec<u8>> {
        if !self.loaded {
            return None;
        }
        Some(match self.format {
            Format::Qdf => track_to_qdf(&self.track),
            Format::Mzt => track_to_mzt(&self.track),
        })
    }
    fn media_status(&self, _slot: usize) -> MediaStatus {
        MediaStatus {
            loaded: self.loaded,
            name: self.name.clone(),
            modified: self.modified,
            write_protected: self.protect,
            activity: self.activity,
            ..Default::default()
        }
    }
    fn media_command(&mut self, _slot: usize, cmd: MediaCmd, ctx: &mut Ctx) -> Result<(), String> {
        match cmd {
            MediaCmd::WriteProtect(on) => self.protect = on,
            MediaCmd::NewBlank => {
                self.stop(ctx);
                if self.loaded {
                    self.empty = swap::begin(self.id, 0, ctx);
                }
                self.track.clear();
                self.format = Format::Qdf;
                self.loaded = true;
                self.name = "blank.qdf".into();
                self.modified = true;
                self.protect = false;
            }
            _ => return Err("not supported by the Quick Disk".into()),
        }
        Ok(())
    }
    fn debug_state(&self) -> String {
        format!(
            "motor {} on_track {} writing {} pos {}/{} hunt {} rx {:?} wr3 {:02X} wr5A {:02X} wr5B {:02X}",
            self.motor as u8,
            self.on_track as u8,
            self.writing as u8,
            self.pos,
            self.track.len(),
            self.ch[0].hunt as u8,
            self.ch[0].rx,
            self.ch[0].wr[3],
            self.ch[0].wr[5],
            self.ch[1].wr[5]
        )
    }

    /// The SIO and the drive. What is on the disk is the medium, which a snapshot
    /// does not carry.
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.ch);
        s.f(&mut self.motor);
        s.f(&mut self.on_track);
        s.f(&mut self.writing);
        s.f(&mut self.pos);
        s.f(&mut self.first_byte);
        s.f(&mut self.write_end);
        s.f(&mut self.activity);
        if s.loading() {
            self.empty = false;
        }
    }
}

// ====================================================================== images

/// CRC-16 (polynomial 8005h, reflected, initial 0) as the SIO computes it.
fn crc16(data: impl Iterator<Item = u8>) -> u16 {
    let mut crc = 0u16;
    for b in data {
        crc ^= b as u16;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xA001 } else { crc >> 1 };
        }
    }
    crc
}

/// The blocks of a track: the bytes between gaps without the sync bytes around them
/// (mark, contents, CRC).
fn blocks(track: &[u16]) -> Vec<Vec<u8>> {
    track
        .split(|&v| v == GAP)
        .filter_map(|b| {
            // two sync bytes before and after each block (a CRC byte may equal SYNC,
            // so only those are taken off)
            let b = b.strip_prefix(&[SYNC, SYNC][..]).unwrap_or(b);
            let b = b.strip_suffix(&[SYNC, SYNC][..]).unwrap_or(b);
            (!b.is_empty()).then(|| b.iter().map(|&v| v as u8).collect())
        })
        .collect()
}

fn push_block(track: &mut Vec<u16>, body: &[u8]) {
    track.extend([SYNC, SYNC]);
    track.extend(body.iter().map(|&b| b as u16));
    let crc = crc16(body.iter().copied());
    track.extend([crc & 0xFF, crc >> 8, SYNC, SYNC, GAP]);
}

const HEADER_ID: u8 = 0x00;
const DATA_ID: u8 = 0x05;
const BSD_HEADER_ID: u8 = 0x02;
const BSD_DATA_ID: u8 = 0x03;
const BSD_LAST_ID: u8 = 0x07;
const BSD_ATTR: u8 = 0x03;
const BSD_BLOCK: usize = 1026;

/// Tape-style files (128-byte header + data each) as a Quick Disk.
fn mzt_to_track(data: &[u8]) -> Result<Vec<u16>, String> {
    let mut bodies: Vec<Vec<u8>> = vec![];
    let mut p = 0;
    while p + 128 <= data.len() {
        let h = &data[p..p + 128];
        let size = u16::from_le_bytes([h[0x12], h[0x13]]) as usize;
        p += 128;
        let body = &data[p..(p + size).min(data.len())];
        p += size;
        let bsd = h[0] == BSD_ATTR;
        let mut hb = vec![MARK as u8, if bsd { BSD_HEADER_ID } else { HEADER_ID }, 64, 0, h[0]];
        hb.extend_from_slice(&h[1..18]);
        hb.extend_from_slice(&[h[0x3E], h[0x3F]]);
        hb.extend_from_slice(&h[0x12..0x18]);
        hb.resize(4 + 64, 0);
        bodies.push(hb);
        if bsd {
            let chunks: Vec<&[u8]> = if body.is_empty() { vec![&[][..]] } else { body.chunks(BSD_BLOCK).collect() };
            for (i, c) in chunks.iter().enumerate() {
                let mut d = vec![0u8; BSD_BLOCK];
                d[..c.len()].copy_from_slice(c);
                let id = if i + 1 == chunks.len() { BSD_LAST_ID } else { BSD_DATA_ID };
                let mut b = vec![MARK as u8, id, BSD_BLOCK as u8, (BSD_BLOCK >> 8) as u8];
                b.extend_from_slice(&d);
                bodies.push(b);
            }
        } else {
            let mut b = vec![MARK as u8, DATA_ID, size as u8, (size >> 8) as u8];
            b.extend_from_slice(body);
            b.resize(4 + size, 0);
            bodies.push(b);
        }
    }
    if bodies.is_empty() && !data.is_empty() {
        return Err("not a Quick Disk image (.qdf) or MZT file".into());
    }
    let mut track = vec![GAP];
    push_block(&mut track, &[MARK as u8, bodies.len() as u8]);
    for b in &bodies {
        push_block(&mut track, b);
    }
    Ok(track)
}

fn track_to_mzt(track: &[u16]) -> Vec<u8> {
    let mut out = vec![];
    let mut header: Option<[u8; 128]> = None;
    let mut bsd: Vec<u8> = vec![];
    let flush = |out: &mut Vec<u8>, header: &mut Option<[u8; 128]>, bsd: &mut Vec<u8>| {
        if let Some(mut h) = header.take() {
            if h[0] == BSD_ATTR {
                h[0x12..0x14].copy_from_slice(&(bsd.len() as u16).to_le_bytes());
                out.extend_from_slice(&h);
                out.append(bsd);
            }
        }
    };
    // the first block holds the number of blocks; the rest are files
    for b in blocks(track).iter().skip(1) {
        if b.len() < 4 || b[0] != MARK as u8 {
            continue;
        }
        let id = b[1];
        let size = u16::from_le_bytes([b[2], b[3]]) as usize;
        let body = &b[4..(4 + size).min(b.len())];
        if id & 1 == 0 {
            flush(&mut out, &mut header, &mut bsd);
            let mut h = [0u8; 128];
            if body.len() >= 26 {
                h[0] = body[0];
                h[1..18].copy_from_slice(&body[1..18]);
                h[0x3E] = body[18];
                h[0x3F] = body[19];
                h[0x12..0x18].copy_from_slice(&body[20..26]);
            }
            if id == BSD_HEADER_ID {
                h[0] = BSD_ATTR;
                header = Some(h);
            } else {
                out.extend_from_slice(&h);
                header = None;
            }
        } else if id == BSD_DATA_ID || id == BSD_LAST_ID {
            bsd.extend_from_slice(body);
        } else {
            out.extend_from_slice(body);
        }
    }
    flush(&mut out, &mut header, &mut bsd);
    out
}

/// A .qdf image: the bytes the drive reads, with sync runs and gaps.
fn parse_qdf(data: &[u8]) -> Vec<u16> {
    let body = if data.starts_with(QDF_MAGIC) { &data[16.min(data.len())..] } else { data };
    let mut track = vec![GAP];
    let mut p = 0;
    let mut first = true;
    while p < body.len() {
        // a block starts after two or more sync bytes
        let mut syncs = 0;
        while p < body.len() && body[p] == SYNC as u8 {
            syncs += 1;
            p += 1;
        }
        if syncs < 2 || p >= body.len() {
            p += 1;
            continue;
        }
        if body[p] != MARK as u8 {
            continue;
        }
        let len = if first {
            4
        } else {
            if p + 4 > body.len() {
                break;
            }
            4 + u16::from_le_bytes([body[p + 2], body[p + 3]]) as usize + 2
        };
        let end = (p + len).min(body.len());
        track.extend([SYNC, SYNC]);
        track.extend(body[p..end].iter().map(|&b| b as u16));
        track.extend([SYNC, SYNC, GAP]);
        first = false;
        p = end;
    }
    track
}

fn track_to_qdf(track: &[u16]) -> Vec<u8> {
    let mut out = QDF_MAGIC.to_vec();
    out.extend([0xFF; 5]);
    out.resize(out.len() + 2032 + 2793, 0);
    for (i, b) in blocks(track).iter().enumerate() {
        out.extend([SYNC as u8; 10]);
        let mut b = b.clone();
        if b.len() >= 3 {
            // the CRC the SIO would have sent
            let n = b.len();
            let crc = crc16(b[..n - 2].iter().copied());
            b[n - 2] = crc as u8;
            b[n - 1] = (crc >> 8) as u8;
        }
        out.extend_from_slice(&b);
        out.extend([SYNC as u8; 6]);
        out.resize(out.len() + if i == 0 { 2793 } else { 254 }, 0);
    }
    if out.len() < QDF_SIZE {
        out.resize(QDF_SIZE, 0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mzt(name: &str, load: u16, data: &[u8]) -> Vec<u8> {
        let mut h = vec![0u8; 128];
        h[0] = 1;
        h[1..1 + name.len()].copy_from_slice(name.as_bytes());
        h[1 + name.len()] = 0x0D;
        h[0x12..0x14].copy_from_slice(&(data.len() as u16).to_le_bytes());
        h[0x14..0x16].copy_from_slice(&load.to_le_bytes());
        h[0x16..0x18].copy_from_slice(&load.to_le_bytes());
        h.extend_from_slice(data);
        h
    }

    #[test]
    fn mzt_round_trips_through_a_track() {
        let mut file = mzt("A", 0x1200, &[1, 2, 3, 0x16, 0x16, 5]);
        file.extend(mzt("B", 0x3000, &[9; 300]));
        let track = mzt_to_track(&file).unwrap();
        // count block + header + data for each file
        assert_eq!(blocks(&track).len(), 5);
        assert_eq!(blocks(&track)[0][..2], [0xA5, 4]);
        assert_eq!(track_to_mzt(&track), file);
    }

    #[test]
    fn qdf_round_trips_through_a_track() {
        let file = mzt("GAME", 0x1200, &(0..=255u8).collect::<Vec<_>>());
        let track = mzt_to_track(&file).unwrap();
        let qdf = track_to_qdf(&track);
        assert_eq!(qdf.len(), QDF_SIZE);
        assert!(qdf.starts_with(QDF_MAGIC));
        let back = parse_qdf(&qdf);
        assert_eq!(blocks(&back), blocks(&track));
        assert_eq!(track_to_mzt(&back), file);
        // CRCs check out
        for b in blocks(&back) {
            assert_eq!(crc16(b.iter().copied()), 0, "block {:02X?}", &b[..4]);
        }
    }
}

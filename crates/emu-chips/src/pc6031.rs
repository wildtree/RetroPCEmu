//! NEC PC-6031 mini floppy disk unit (PC-6001 / PC-6001mkII), emulated at the
//! command level: the real unit has its own CPU and ROM, which are not needed by
//! anything on the computer side.
//!
//! The computer talks to it through an 8255 at D0h-D3h with a four-wire handshake.
//! (What the protocol is was learned from PC-6001V / PC6001VX, which has it from
//! research by えすび; the code is this emulator's own.)
//!
//! | port | read | write |
//! |---|---|---|
//! | D0h | data from the unit | - |
//! | D1h | last byte written | data / command to the unit |
//! | D2h | handshake lines (below) | the computer's lines (bits 7-4) |
//! | D3h | - | 8255 bit set/reset of port C (the computer's lines) |
//!
//! Lines: bit 7 ATN, 6 DAC, 5 RFD, 4 DAV (computer -> unit), bit 2 DAC, 1 RFD,
//! 0 DAV (unit -> computer).
//!
//! Commands: 00h initialize, 01h write data (blocks, drive, track, sector, data),
//! 02h read data (blocks, drive, track, sector), 03h send data, 05h format,
//! 06h send result status, 07h send drive status. A block is one 256-byte sector;
//! disks are 1D (40 tracks, 16 sectors). D88 images of 1D disks keep track t at
//! index 2t (side 0 of a two-sided layout); index t is tried as well.
//!
//! PC-6031SR (param `sr` = 1, for the PC-6001mkIISR): also 0Bh get memory (address,
//! count: bytes of the unit's buffer), 11h fast write (as 01h, but the unit
//! acknowledges every second byte by raising RFD instead of DAC), 12h fast send data
//! (as 03h, the computer takes every second byte with DAV low), 17h set mode (1D /
//! 1DD; 1DD disks have 80 tracks), as PC6001VX has them.
//!
//! params: drives (media slots, 1-4), slot_prefix, sr. inputs: connected (number of
//! drives the computer sees; 0 = no unit, ports read FFh).

use crate::d88::{Disk, Sector};
use emu_core::state::StateField;
use emu_core::{BuildCtx, Ctx, Device, MediaCmd, MediaInfo, MediaKind, MediaStatus, SigId, StateIo};

const CMD_INIT: u8 = 0x00;
const CMD_WRITE: u8 = 0x01;
const CMD_READ: u8 = 0x02;
const CMD_SEND_DATA: u8 = 0x03;
const CMD_FORMAT: u8 = 0x05;
const CMD_RESULT: u8 = 0x06;
const CMD_DRIVE_STATUS: u8 = 0x07;
const CMD_GET_MEMORY: u8 = 0x0B;
const CMD_FAST_WRITE: u8 = 0x11;
const CMD_FAST_SEND: u8 = 0x12;
const CMD_SET_MODE: u8 = 0x17;
/// no command
const IDLE: u8 = 0xFF;

// the handshake lines, as D2h shows them: the computer's and the unit's
const ATN: u8 = 0x80;
const PC_DAC: u8 = 0x40;
const PC_RFD: u8 = 0x20;
const PC_DAV: u8 = 0x10;
const DAC: u8 = 0x04;
const RFD: u8 = 0x02;
const DAV: u8 = 0x01;

const TRACKS: usize = 40;
const SECTORS: usize = 16;

#[derive(Default)]
struct Drive {
    disks: Vec<Disk>,
    cur: usize,
    name: String,
    raw: bool,
    activity: u64,
}

impl Drive {
    fn disk_mut(&mut self) -> Option<&mut Disk> {
        self.disks.get_mut(self.cur)
    }
}

impl StateField for Drive {
    /// Which disk is selected and the activity count; the images are the media.
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.cur);
        s.f(&mut self.activity);
    }
}

pub struct Pc6031 {
    drives: Vec<Drive>,
    connected: Option<SigId>,
    /// drives seen by the computer (from `connected`, sampled per access)
    units: usize,
    prefix: String,
    lines: u8,
    command: u8,
    /// the command's parameters, and how many of them have come
    args: [u8; 4],
    got: usize,
    /// what the sectors read held, the next byte of it to send, and how many to send
    buf: Vec<u8>,
    pos: usize,
    left: usize,
    /// what came to be written
    data: Vec<u8>,
    error: bool,
    last_out: u8,
    // ---- PC-6031SR
    sr: bool,
    /// fast transfer: the next byte is the second of a pair, which goes with the other
    /// half of the handshake
    second: bool,
    mode_1dd: bool,
}

/// A physically formatted, empty 1D disk (what FORMAT on the unit leaves).
fn blank_1d() -> Disk {
    let mut d = Disk::blank(0x00);
    for t in 0..TRACKS {
        d.tracks[t * 2].sectors = (1..=SECTORS as u8)
            .map(|r| Sector { c: t as u8, h: 0, r, n: 1, density: 0x00, deleted: false, status: 0, rate: 0, data: vec![0xFF; 256] })
            .collect();
    }
    d
}

/// An empty disk formatted for PC-6001 disk BASIC: track 18 holds the directory
/// (sectors 1-12, FFh = unused entries), sector 13 (zeros) and three copies of the
/// allocation table (sectors 14-16; one byte per half track, FEh = reserved for the
/// IPL track and the directory track, FFh = free).
pub(crate) fn blank_basic() -> Disk {
    let mut d = blank_1d();
    for s in &mut d.tracks[18 * 2].sectors {
        match s.r {
            13 => s.data = vec![0; 256],
            14..=16 => {
                s.data[0] = 0xFE;
                s.data[0x24] = 0xFE;
                s.data[0x25] = 0xFE;
            }
            _ => {}
        }
    }
    d
}

/// A blank disk for an 80-track (1DD) drive: 80 physically formatted tracks of 16
/// sectors (media byte 10h, as PC6001VX marks 1DD disks), with the disk BASIC
/// directory and allocation table of `blank_basic` on track 18, so BASIC that treats
/// it as a 1D disk can use its first 40 tracks.
pub(crate) fn blank_1dd_basic() -> Disk {
    let mut d = blank_basic();
    d.media = 0x10;
    for t in TRACKS..TRACKS * 2 {
        d.tracks[t * 2].sectors = (1..=SECTORS as u8)
            .map(|r| Sector { c: t as u8, h: 0, r, n: 1, density: 0x00, deleted: false, status: 0, rate: 0, data: vec![0xFF; 256] })
            .collect();
    }
    d
}

impl Pc6031 {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let n = bc.int("drives", 1).clamp(1, 4) as usize;
        Ok(Pc6031 {
            drives: (0..n).map(|_| Drive::default()).collect(),
            connected: if bc.has_input("connected") { Some(bc.input("connected", n as u32)) } else { None },
            units: n,
            prefix: bc.str("slot_prefix").unwrap_or("fdd").to_string(),
            lines: 0,
            command: IDLE,
            args: [0; 4],
            got: 0,
            buf: vec![],
            pos: 0,
            left: 0,
            data: vec![],
            error: false,
            last_out: 0,
            sr: bc.int("sr", 0) != 0,
            second: false,
            mode_1dd: false,
        })
    }

    /// The sector (track, R) of the current disk in `drv`.
    fn sector_mut(&mut self, drv: usize, trk: usize, r: usize) -> Option<&mut Sector> {
        let disk = self.drives.get_mut(drv)?.disk_mut()?;
        for idx in [trk * 2, trk] {
            if let Some(t) = disk.tracks.get(idx) {
                if let Some(i) = t.sectors.iter().position(|s| s.c as usize == trk && s.r as usize == r) {
                    return disk.tracks[idx].sectors.get_mut(i);
                }
            }
        }
        None
    }

    /// How many parameters a command takes (None: the unit does not know it).
    fn params(&self, command: u8) -> Option<usize> {
        match command {
            CMD_INIT | CMD_FORMAT | CMD_SEND_DATA | CMD_RESULT | CMD_DRIVE_STATUS => Some(0),
            CMD_READ | CMD_WRITE => Some(4),
            CMD_FAST_SEND if self.sr => Some(0),
            CMD_SET_MODE if self.sr => Some(1),
            CMD_FAST_WRITE | CMD_GET_MEMORY if self.sr => Some(4),
            _ => None,
        }
    }

    /// How many blocks a read or write is for.
    fn blocks(&self) -> usize {
        self.args[0].clamp(1, 16) as usize
    }

    /// The sectors a read or write names: the drive, and (track, R) of each, going on to
    /// the next track after sector 16.
    fn sectors(&self) -> (usize, Vec<(usize, usize)>) {
        let [_, drive, track, r] = self.args.map(usize::from);
        let first = track * SECTORS + r.max(1) - 1;
        (drive, (first..first + self.blocks()).map(|n| (n / SECTORS, n % SECTORS + 1)).collect())
    }

    fn read_sectors(&mut self) {
        let (drv, list) = self.sectors();
        if drv >= self.units {
            self.error = true;
            return;
        }
        for (t, r) in list {
            let Some((status, mut d)) = self.sector_mut(drv, t, r).map(|s| (s.status, s.data.clone())) else {
                self.error = true;
                break;
            };
            self.error |= status != 0;
            d.resize(256, 0xFF);
            self.buf.extend_from_slice(&d);
        }
        if let Some(d) = self.drives.get_mut(drv) {
            d.activity += 1;
        }
    }

    fn write_sectors(&mut self) {
        let data = std::mem::take(&mut self.data);
        let (drv, list) = self.sectors();
        if drv >= self.units || self.drives.get(drv).and_then(|d| d.disks.get(d.cur)).is_none_or(|d| d.write_protect) {
            self.error = true;
            return;
        }
        for ((t, r), block) in list.into_iter().zip(data.chunks(256)) {
            let Some(s) = self.sector_mut(drv, t, r) else {
                self.error = true;
                break;
            };
            let len = s.data.len().max(256);
            s.data = block.to_vec();
            s.data.resize(len, 0);
            s.status = 0;
        }
        if let Some(d) = self.drives.get_mut(drv) {
            d.activity += 1;
            if let Some(x) = d.disk_mut() {
                x.dirty = true;
            }
        }
    }

    /// A byte from the computer (port D1h): a command, one of its parameters, or data.
    fn data_in(&mut self, v: u8) {
        self.last_out = v;
        self.lines &= !RFD;
        if self.command == IDLE {
            self.command = v;
            self.got = 0;
            self.second = false;
            if self.params(v).is_none() {
                return; // never acknowledged
            }
            self.begin();
        } else if self.got < self.params(self.command).unwrap_or(0) {
            self.args[self.got] = v;
            self.got += 1;
            if Some(self.got) == self.params(self.command) {
                self.perform();
            }
        } else if matches!(self.command, CMD_WRITE | CMD_FAST_WRITE) {
            self.data.push(v);
            if self.data.len() == self.blocks() * 256 {
                self.write_sectors();
            }
            if self.command == CMD_FAST_WRITE {
                self.second = !self.second;
                if !self.second {
                    // a pair is complete: ready for the next one, with no DAC
                    self.next_byte();
                    return;
                }
            }
        }
        self.lines |= DAC;
    }

    fn next_byte(&mut self) {
        self.lines = self.lines & !DAC | RFD;
    }

    /// A command has come (its parameters have not yet).
    fn begin(&mut self) {
        match self.command {
            // the status commands report on the last of these
            CMD_INIT | CMD_FORMAT => self.error = false,
            CMD_WRITE | CMD_FAST_WRITE => {
                self.error = false;
                self.data.clear();
            }
            CMD_READ => {
                self.error = false;
                self.buf.clear();
                self.pos = 0;
            }
            // what of the buffer was not sent yet; an empty one gives one FFh
            CMD_SEND_DATA | CMD_FAST_SEND => self.left = self.buf.len().saturating_sub(self.pos).max(1),
            _ => {}
        }
    }

    /// The command's parameters are complete.
    fn perform(&mut self) {
        let word = |i: usize| (self.args[i] as usize) << 8 | self.args[i + 1] as usize;
        match self.command {
            CMD_READ => self.read_sectors(),
            CMD_GET_MEMORY => (self.pos, self.left) = (word(0), word(2).max(1)),
            CMD_SET_MODE => self.mode_1dd = self.args[0] & 0x0F != 0,
            _ => {}
        }
    }

    /// A byte to the computer (port D0h): there while DAV is up, and the second one of a
    /// fast transfer's pair once it is down again.
    fn data_out(&mut self) -> u8 {
        if (self.lines & DAV != 0) == self.second {
            return 0xFF;
        }
        match self.command {
            CMD_SEND_DATA | CMD_FAST_SEND => {
                self.second = self.command == CMD_FAST_SEND && !self.second;
                let v = self.send();
                if self.command == IDLE {
                    self.buf.clear();
                }
                v
            }
            CMD_GET_MEMORY if self.got == 4 => self.send(),
            // bit 6: data waiting in the read buffer, bit 0: error
            CMD_RESULT => (!self.buf.is_empty() as u8) << 6 | self.error as u8,
            // bits 7-4: the drives (all of them, connected or not)
            CMD_DRIVE_STATUS => 0xF0,
            _ => 0xFF,
        }
    }

    /// The buffer's next byte; the last one ends the command.
    fn send(&mut self) -> u8 {
        let v = self.buf.get(self.pos).copied().unwrap_or(0xFF);
        self.pos += 1;
        self.left = self.left.saturating_sub(1);
        if self.left == 0 {
            self.pos = 0;
            self.command = IDLE;
            self.second = false;
        }
        v
    }

    /// The computer changes one of its lines (8255 bit set/reset on D3h), and the unit
    /// answers with its own.
    fn line(&mut self, bit: u8, on: bool) {
        let line = 1 << bit & 0xF0u8;
        let was = self.lines & line != 0;
        self.lines = if on { self.lines | line } else { self.lines & !line };
        match (line, was, on) {
            // attention: a command follows
            (ATN, false, true) => {
                self.command = IDLE;
                self.second = false;
                self.lines |= RFD;
            }
            // ready for a byte: here it is; taken: it goes
            (PC_RFD, false, true) => self.lines |= DAV,
            (PC_DAC, false, true) => self.lines &= !DAV,
            // the computer's byte is gone from the bus
            (PC_DAV, true, false) if !self.second => self.next_byte(),
            _ => {}
        }
    }

    /// Is the unit connected (and with how many drives)?
    fn present(&mut self, ctx: &Ctx) -> bool {
        if let Some(c) = self.connected {
            self.units = (ctx.signal(c) as usize).min(self.drives.len());
        }
        self.units > 0
    }
}

impl Device for Pc6031 {
    fn reset(&mut self, _ctx: &mut Ctx) {
        self.lines = 0;
        self.command = IDLE;
        self.got = 0;
        self.buf.clear();
        self.pos = 0;
        self.left = 0;
        self.data.clear();
        self.error = false;
        self.last_out = 0;
        self.second = false;
        self.mode_1dd = false;
    }
    fn io_regs(&self) -> u32 {
        4
    }
    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        if !self.present(ctx) {
            return 0xFF;
        }
        match reg {
            0 => self.data_out(),
            1 => self.last_out,
            2 => self.lines,
            _ => 0xFF,
        }
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        if !self.present(ctx) {
            return;
        }
        match reg {
            1 => self.data_in(v),
            2 => self.lines = v & 0xF0 | self.lines & 0x0F,
            // bit 7 set: 8255 mode word (always mode 0 here)
            3 if v & 0x80 == 0 => self.line((v >> 1) & 7, v & 1 != 0),
            _ => {}
        }
    }

    fn media_slots(&self) -> Vec<String> {
        (0..self.drives.len()).map(|i| format!("{}{}", self.prefix, i)).collect()
    }
    fn media_info(&self, slot: usize) -> MediaInfo {
        MediaInfo { kind: MediaKind::Floppy, label: format!("Drive {}", slot + 1), extensions: vec!["d88".into(), "1d".into()] }
    }
    fn media_insert(&mut self, slot: usize, data: Vec<u8>, name: &str, _ctx: &mut Ctx) -> Result<(), String> {
        let raw = Disk::parse_d88(&data).is_err();
        let disks = if raw { vec![raw_1d(&data).ok_or("not a D88 image or a 1D (40x16x256) sector dump")?] } else { Disk::parse_d88(&data)? };
        let d = self.drives.get_mut(slot).ok_or("no such drive")?;
        d.disks = disks;
        d.cur = 0;
        d.name = name.to_string();
        d.raw = raw;
        Ok(())
    }
    fn media_eject(&mut self, slot: usize, _ctx: &mut Ctx) -> Option<Vec<u8>> {
        let dirty = self.drives.get(slot)?.disks.iter().any(|x| x.dirty);
        let out = if dirty { self.media_save(slot) } else { None };
        let d = self.drives.get_mut(slot)?;
        d.disks.clear();
        d.name.clear();
        out
    }
    fn media_saved(&mut self, slot: usize) {
        if let Some(d) = self.drives.get_mut(slot) {
            d.disks.iter_mut().for_each(|x| x.dirty = false);
        }
    }
    fn media_save(&self, slot: usize) -> Option<Vec<u8>> {
        let d = self.drives.get(slot)?;
        if d.disks.is_empty() {
            return None;
        }
        if d.raw && d.disks.len() == 1 {
            // back to the same flat layout: 40 tracks of 16 sectors
            let disk = &d.disks[0];
            let mut out = vec![];
            for t in 0..TRACKS {
                let tr = &disk.tracks[t * 2];
                for r in 1..=SECTORS as u8 {
                    match tr.sectors.iter().find(|s| s.r == r) {
                        Some(s) => out.extend_from_slice(&s.data),
                        None => out.extend_from_slice(&[0xFF; 256]),
                    }
                }
            }
            return Some(out);
        }
        Some(d.disks.iter().flat_map(|x| x.to_d88()).collect())
    }
    fn media_status(&self, slot: usize) -> MediaStatus {
        let Some(d) = self.drives.get(slot) else { return MediaStatus::default() };
        MediaStatus {
            loaded: !d.disks.is_empty(),
            name: d.name.clone(),
            images: if d.disks.len() > 1 {
                d.disks.iter().enumerate().map(|(i, x)| if x.name.is_empty() { format!("Disk {}", i + 1) } else { x.name.clone() }).collect()
            } else {
                vec![]
            },
            current_image: d.cur,
            modified: d.disks.iter().any(|x| x.dirty),
            write_protected: d.disks.get(d.cur).is_some_and(|x| x.write_protect),
            activity: d.activity,
            tape: None,
        }
    }
    fn media_command(&mut self, slot: usize, cmd: MediaCmd, _ctx: &mut Ctx) -> Result<(), String> {
        let sr = self.sr;
        let d = self.drives.get_mut(slot).ok_or("no such drive")?;
        match cmd {
            MediaCmd::SelectImage(i) => {
                if i >= d.disks.len() {
                    return Err("no such image".into());
                }
                d.cur = i;
            }
            MediaCmd::WriteProtect(on) => {
                if let Some(x) = d.disks.get_mut(d.cur) {
                    x.write_protect = on;
                }
            }
            MediaCmd::WriteProtectAll(on) => d.disks.iter_mut().for_each(|x| x.write_protect = on),
            MediaCmd::NewBlank => {
                // the SR unit takes 1DD disks too: give it one it can use either way
                let mut x = if sr { blank_1dd_basic() } else { blank_basic() };
                x.dirty = true;
                d.disks = vec![x];
                d.cur = 0;
                d.name = "(blank)".into();
                d.raw = false;
            }
            _ => return Err("not supported by a floppy drive".into()),
        }
        Ok(())
    }
    fn debug_state(&self) -> String {
        format!(
            "lines={:02X} cmd={:02X} args={:02X?} ({}) buf={}/{} err={}",
            self.lines,
            self.command,
            self.args,
            self.got,
            self.pos,
            self.buf.len(),
            self.error
        ) + if matches!(self.command, CMD_FAST_SEND | CMD_FAST_WRITE) { " fast" } else { "" }
            + if self.mode_1dd { " 1DD" } else { "" }
    }

    /// (In the order and widths that snapshots have always had: a flag for each line, and
    /// the place in the command counted from 1, or 0 after a read.)
    fn state(&mut self, s: &mut StateIo) {
        s.slice(&mut self.drives);
        s.f(&mut self.units);
        for line in [ATN, PC_DAC, PC_RFD, PC_DAV, DAC, RFD, DAV] {
            let mut on = self.lines & line != 0;
            s.f(&mut on);
            self.lines = if on { self.lines | line } else { self.lines & !line };
        }
        s.f(&mut self.command);
        let mut step = self.got as u8 + 1;
        s.f(&mut step);
        self.got = match step {
            0 => self.params(self.command).unwrap_or(0),
            n => (n as usize - 1).min(4),
        };
        for a in &mut self.args {
            let mut n = *a as usize;
            s.f(&mut n);
            *a = n as u8;
        }
        s.block(&mut self.buf);
        s.f(&mut self.pos);
        s.block(&mut self.data);
        s.f(&mut self.error);
        s.f(&mut self.last_out);
        let mut fast = matches!(self.command, CMD_FAST_SEND | CMD_FAST_WRITE);
        s.f(&mut fast);
        s.f(&mut self.second);
        s.f(&mut self.left);
        s.f(&mut self.mode_1dd);
        if !s.saving() && matches!(self.command, CMD_SEND_DATA | CMD_FAST_SEND) {
            // (older snapshots had no count for these)
            self.left = self.buf.len().saturating_sub(self.pos).max(1);
        }
    }
}

/// A plain 1D sector dump (40 tracks x 16 sectors x 256 bytes).
fn raw_1d(data: &[u8]) -> Option<Disk> {
    if data.len() != TRACKS * SECTORS * 256 {
        return None;
    }
    let mut d = blank_1d();
    for t in 0..TRACKS {
        for (i, s) in d.tracks[t * 2].sectors.iter_mut().enumerate() {
            let off = (t * SECTORS + i) * 256;
            s.data = data[off..off + 256].to_vec();
        }
    }
    Some(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit() -> Pc6031 {
        let mut u = Pc6031 {
            drives: vec![Drive::default()],
            connected: None,
            units: 1,
            prefix: "fd".into(),
            lines: 0,
            command: IDLE,
            args: [0; 4],
            got: 0,
            buf: vec![],
            pos: 0,
            left: 0,
            data: vec![],
            error: false,
            last_out: 0,
            sr: true,
            second: false,
            mode_1dd: false,
        };
        let mut d = blank_1d();
        for (i, s) in d.tracks[2 * 18].sectors.iter_mut().enumerate() {
            s.data = vec![i as u8; 256];
        }
        u.drives[0].disks = vec![d];
        u
    }

    /// The computer's side of one byte out: ATN for commands, DAV/DAC handshake.
    fn send(u: &mut Pc6031, v: u8, command: bool) {
        if command {
            u.line(7, true);
            assert!(u.lines & RFD != 0);
        }
        u.data_in(v);
        u.line(4, true);
        assert!(u.lines & DAC != 0);
        u.line(4, false);
        assert!(u.lines & (DAC | RFD) == RFD);
        if command {
            u.line(7, false);
        }
    }

    fn recv(u: &mut Pc6031) -> u8 {
        u.line(5, true);
        assert!(u.lines & DAV != 0);
        let v = u.data_out();
        u.line(5, false);
        u.line(6, true);
        assert!(u.lines & DAV == 0);
        u.line(6, false);
        v
    }

    #[test]
    fn reads_and_writes_sectors() {
        let mut u = unit();
        // READ DATA: 2 blocks, drive 0, track 18, sector 3
        send(&mut u, CMD_READ, true);
        for p in [2, 0, 18, 3] {
            send(&mut u, p, false);
        }
        send(&mut u, CMD_SEND_DATA, true);
        let data: Vec<u8> = (0..512).map(|_| recv(&mut u)).collect();
        assert_eq!(data[0], 2);
        assert_eq!(data[511], 3);
        send(&mut u, CMD_RESULT, true);
        assert_eq!(recv(&mut u) & 1, 0);

        // WRITE DATA: 1 block to track 18 sector 16, then read it back
        send(&mut u, CMD_WRITE, true);
        for p in [1, 0, 18, 16] {
            send(&mut u, p, false);
        }
        for i in 0..256 {
            send(&mut u, i as u8, false);
        }
        assert!(u.drives[0].disks[0].dirty);
        send(&mut u, CMD_READ, true);
        for p in [1, 0, 18, 16] {
            send(&mut u, p, false);
        }
        send(&mut u, CMD_SEND_DATA, true);
        let back: Vec<u8> = (0..256).map(|_| recv(&mut u)).collect();
        assert_eq!(back, (0..=255).collect::<Vec<u8>>());
    }

    #[test]
    fn sr_fast_transfers_alternate_the_handshake() {
        let mut u = unit();
        send(&mut u, CMD_READ, true);
        for p in [1, 0, 18, 4] {
            send(&mut u, p, false);
        }
        // fast send: odd bytes valid with DAV high (after RFD), even ones with DAV
        // low (after DAC)
        send(&mut u, CMD_FAST_SEND, true);
        let mut got = vec![];
        for _ in 0..128 {
            u.line(5, true);
            assert!(u.lines & DAV != 0);
            got.push(u.data_out());
            u.line(5, false);
            u.line(6, true);
            assert!(u.lines & DAV == 0);
            got.push(u.data_out());
            u.line(6, false);
        }
        assert_eq!(got, vec![3u8; 256]);
        assert_eq!(u.command, IDLE);
        // fast write: the unit answers every second byte with RFD instead of DAC
        send(&mut u, CMD_FAST_WRITE, true);
        for p in [1, 0, 18, 5] {
            send(&mut u, p, false);
        }
        for i in 0..256 {
            u.data_in(i as u8);
            if i % 2 == 0 {
                assert!(u.lines & DAC != 0, "byte {}", i);
                u.line(4, true);
                u.line(4, false);
            } else {
                assert!(u.lines & (DAC | RFD) == RFD, "byte {}", i);
            }
        }
        assert_eq!(u.drives[0].disks[0].tracks[36].sectors[4].data[255], 255);
    }

    #[test]
    fn missing_sector_reports_an_error() {
        let mut u = unit();
        send(&mut u, CMD_READ, true);
        for p in [1, 0, 50, 1] {
            send(&mut u, p, false);
        }
        send(&mut u, CMD_RESULT, true);
        assert_eq!(recv(&mut u) & 1, 1);
    }
}

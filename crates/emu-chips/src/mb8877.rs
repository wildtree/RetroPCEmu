//! Fujitsu MB8877 / MB8876 floppy disk controller (WD1793 / WD1791 family) with D88
//! drives. The MB8876 has an inverted data bus: everything the CPU writes reaches the
//! chip complemented and everything it reads comes back complemented (`invert`).
//!
//! Commands: restore, seek, step / step in / step out (with verify), read sector,
//! write sector (single and multiple), read address, read track, write track
//! (formatting) and force interrupt. Data moves one byte per DRQ; a byte nobody
//! takes in time is lost (LOST DATA) and the command goes on to the end of the field.
//! Of two sectors with the same ID, the one the head meets first (from where the
//! disk has turned to) is the one found.
//!
//! regs:    0 = command (w) / status (r), 1 = track, 2 = sector, 3 = data
//! inputs:  drive (selected drive number), side (head), motor (drive motor on),
//!          connected (default 1; 0: the chip is absent and its ports read FFh)
//! outputs: drq, intrq
//! params:  drives (2), slot_prefix ("fd"), invert (false),
//!          motor_on_ms (0: time for the motor to come up to speed; ready until then is
//!          off), motor_off_ms (0: time the motor keeps turning after the input drops),
//!          clock_mhz (1 or 2: the clock the chip is given, which halves the step rates
//!          of a type I command; the X1 gives it 2MHz)

use crate::d88::{Disk, Sector};
use crate::swap;
use emu_core::state::StateField;
use emu_core::{state_enum, BuildCtx, Ctx, DevId, Device, MediaCmd, MediaInfo, MediaKind, MediaStatus, SigId, StateIo, Time, MS, US};

const ST_BUSY: u8 = 0x01;
const ST_DRQ: u8 = 0x02; // type I: index
const ST_LOST: u8 = 0x04; // type I: track 00
const ST_CRC: u8 = 0x08;
const ST_RNF: u8 = 0x10; // type I: seek error
const ST_RT: u8 = 0x20; // type I: head loaded; write: write fault
const ST_WP: u8 = 0x40;
const ST_NR: u8 = 0x80;

const ST_INDEX: u8 = ST_DRQ;
const ST_TRACK0: u8 = ST_LOST;
const ST_SEEK: u8 = ST_RNF;
const ST_HEAD: u8 = ST_RT;

const EV_TYPE1: u32 = 0;
const EV_SEARCH: u32 = 1;
const EV_BYTE: u32 = 2;
const EV_RNF: u32 = 3;
const EV_MOTOR: u32 = 4;
/// The byte under DRQ was not taken (read) or given (write) in time.
const EV_LOST: u32 = 5;

/// One byte at 250 kbit/s MFM.
const BYTE_TIME: Time = 32 * US;
/// A byte nobody takes is lost once the next one comes, one byte time later on
/// the chip; a second byte time of slack here keeps a reader that is merely late
/// in emulated time from losing data the real machine would not.
const LOST_AFTER: Time = 2 * BYTE_TIME;
/// Write sector / write track wait this long for their first byte, then give up
/// without writing anything (22 bytes in MFM, as the WD179x / MB8877 do).
const FIRST_WRITE_BYTE: Time = 22 * BYTE_TIME;
/// One turn of the disk (300 rpm).
const REV: Time = 200 * MS;
/// Time from a command (or the end of a sector) to the ID of the sector wanted.
const SEARCH: Time = 500 * US;
/// Bytes of a 2D / 2DD MFM track (what write track takes before the index comes round).
const TRACK_BYTES: usize = 6250;

/// What a D88 records about a sector that did not read cleanly (its status
/// byte holds the PC-98 BIOS's result codes).
fn no_id(s: &Sector) -> bool {
    s.status & 0xF0 == 0xE0 // no address mark: the chip never sees the ID
}
fn id_crc(s: &Sector) -> bool {
    s.status & 0xF0 == 0xA0 // the ID is there, its CRC is bad
}
fn data_crc(s: &Sector) -> bool {
    s.status & 0xF0 == 0xB0 // the data is there, its CRC is bad
}
fn no_data(s: &Sector) -> bool {
    s.status & 0xF0 == 0xF0 // the ID is there, no data mark follows it
}

/// How many commands the debug view keeps.
const LOG_LEN: usize = 16;

/// Where each sector's ID comes under the head, in bytes from the index hole:
/// the layout read track gives the track (squeezed into one turn if the image
/// holds more than fits).
fn id_positions(secs: &[Sector]) -> Vec<usize> {
    let mut at = 80 + 12 + 4 + 50;
    let mut out = Vec::with_capacity(secs.len());
    for s in secs {
        out.push(at);
        at += 12 + 10 + 22 + if no_data(s) { 0 } else { 12 + 4 + s.data.len() + 2 } + 54;
    }
    if at > TRACK_BYTES {
        for p in &mut out {
            *p = *p * TRACK_BYTES / at;
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Cmd {
    None,
    Type1,
    Read,
    Write,
    ReadAddress,
    ReadTrack,
    WriteTrack,
}

#[derive(Default)]
struct Drive {
    disks: Vec<Disk>,
    cur: usize,
    name: String,
    raw: bool,
    cyl: u8,
    activity: u64,
    /// sector index the next read address returns
    next_id: usize,
    /// the machine finds the drive empty: the disk has just been changed (`swap`)
    empty: bool,
}

impl Drive {
    /// The disk the machine finds in the drive.
    fn disk(&self) -> Option<&Disk> {
        self.disks.get(self.cur).filter(|_| !self.empty)
    }
    fn disk_mut(&mut self) -> Option<&mut Disk> {
        self.disks.get_mut(self.cur).filter(|_| !self.empty)
    }
}

state_enum!(Cmd {
    Cmd::None,
    Cmd::Type1,
    Cmd::Read,
    Cmd::Write,
    Cmd::ReadAddress,
    Cmd::ReadTrack,
    Cmd::WriteTrack,
});

impl StateField for Drive {
    /// Where the head stands, not what is on the disk.
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.cur);
        s.f(&mut self.cyl);
        s.f(&mut self.activity);
        s.f(&mut self.next_id);
        if s.loading() {
            self.empty = false;
        }
    }
}

pub struct Mb8877 {
    id: DevId,
    drives: Vec<Drive>,
    prefix: String,
    invert: bool,
    motor_on: Time,
    motor_off: Time,
    /// the chip has a 2MHz clock, so it steps twice as fast
    fast: bool,
    in_drive: SigId,
    in_side: SigId,
    in_motor: SigId,
    in_connected: SigId,
    out_drq: SigId,
    out_intrq: SigId,
    // registers
    command: u8,
    status: u8,
    track: u8,
    sector: u8,
    data: u8,
    cmd: Cmd,
    /// last step direction: true = in (towards higher cylinders)
    step_in: bool,
    spinning: bool,
    // transfer
    buf: Vec<u8>,
    pos: usize,
    /// sector being read or written (index in the track)
    target: Option<usize>,
    /// the last commands and what they ended with, for the debug view
    log: std::collections::VecDeque<String>,
    /// bytes of the field the CPU (or DMA) took or gave, for the debug view
    taken: usize,
    /// the track the last read or write went to (drive, track index), for the debug view
    seen: Option<(usize, usize)>,
}

impl Mb8877 {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let n = bc.int("drives", 2).clamp(1, 4) as usize;
        Ok(Mb8877 {
            id: bc.id,
            drives: (0..n).map(|_| Drive::default()).collect(),
            prefix: bc.str("slot_prefix").unwrap_or("fd").to_string(),
            invert: bc.bool("invert", false),
            motor_on: bc.int("motor_on_ms", 0).max(0) as Time * MS,
            motor_off: bc.int("motor_off_ms", 0).max(0) as Time * MS,
            fast: bc.int("clock_mhz", 1) >= 2,
            in_drive: bc.input("drive", 0),
            in_side: bc.input("side", 0),
            in_motor: bc.input_listen("motor", 1, 0),
            in_connected: bc.input("connected", 1),
            out_drq: bc.output("drq"),
            out_intrq: bc.output("intrq"),
            command: 0,
            status: 0,
            track: 0,
            sector: 1,
            data: 0,
            cmd: Cmd::None,
            step_in: true,
            spinning: false,
            buf: vec![],
            pos: 0,
            target: None,
            log: Default::default(),
            taken: 0,
            seen: None,
        })
    }

    /// The sectors of the track the last read or write went to, as the image
    /// holds them, for the debug view.
    fn seen_track(&self) -> String {
        let Some((d, t)) = self.seen else { return String::new() };
        let Some(tr) = self.drives[d].disk().and_then(|k| k.tracks.get(t)) else { return String::new() };
        let mut out = format!("\ndrive {} cyl {} side {}: {} sectors", d, t / 2, t % 2, tr.sectors.len());
        for s in &tr.sectors {
            out += &format!(
                "\n  C {:02X} H {:02X} R {:02X} N {:02X} {:4} bytes{}{}",
                s.c,
                s.h,
                s.r,
                s.n,
                s.data.len(),
                if s.deleted { " deleted" } else { "" },
                if s.status != 0 { format!(" status {:02X}", s.status) } else { String::new() }
            );
        }
        out
    }

    /// Note a command for the debug view (its result is filled in by `finish`).
    fn note(&mut self, v: u8, ctx: &Ctx) {
        let name = match v >> 4 {
            0x0 => "RESTORE",
            0x1 => "SEEK",
            0x2 | 0x3 => "STEP",
            0x4 | 0x5 => "STEP-IN",
            0x6 | 0x7 => "STEP-OUT",
            0x8 | 0x9 => "READ",
            0xA | 0xB => "WRITE",
            0xC => "READ-ADR",
            0xD => "FORCE-INT",
            0xE => "READ-TRK",
            _ => "WRITE-TRK",
        };
        let sel = self.sel(ctx);
        let disk = self.drives[sel].cur;
        if self.log.len() == LOG_LEN {
            self.log.pop_front();
        }
        self.log.push_back(format!(
            "{:02X} {:<9} drive {} disk {} cyl {:2} side {} | T {:02X} S {:02X} D {:02X} ->",
            v, name, sel, disk, self.drives[sel].cyl, self.side(ctx), self.track, self.sector, self.data
        ));
    }

    fn sel(&self, ctx: &Ctx) -> usize {
        (ctx.signal(self.in_drive) as usize).min(self.drives.len() - 1)
    }
    fn side(&self, ctx: &Ctx) -> usize {
        (ctx.signal(self.in_side) & 1) as usize
    }
    fn ready(&self, ctx: &Ctx) -> bool {
        self.spinning && self.drives[self.sel(ctx)].disk().is_some()
    }
    fn protected(&self, ctx: &Ctx) -> bool {
        self.drives[self.sel(ctx)].disk().is_some_and(|d| d.write_protect)
    }

    fn set_drq(&mut self, on: bool, ctx: &mut Ctx) {
        if on {
            self.status |= ST_DRQ;
        } else {
            self.status &= !ST_DRQ;
        }
        ctx.set_signal(self.out_drq, on as u32);
    }

    /// End the command: not busy, interrupt request.
    fn finish(&mut self, extra: u8, ctx: &mut Ctx) {
        self.status = (self.status | extra) & !ST_BUSY;
        // the bytes moved, for the commands that move any
        let result = match self.cmd {
            Cmd::Type1 | Cmd::None => format!(" {:02X}", self.status),
            _ => format!(" {:02X} ({}/{} bytes taken)", self.status, self.taken, self.buf.len()),
        };
        if let Some(l) = self.log.back_mut() {
            if l.ends_with("->") {
                l.push_str(&result);
            }
        }
        self.set_drq(false, ctx);
        ctx.cancel(self.id, EV_SEARCH);
        ctx.cancel(self.id, EV_BYTE);
        ctx.cancel(self.id, EV_RNF);
        ctx.cancel(self.id, EV_LOST);
        ctx.set_signal(self.out_intrq, 1);
    }

    /// The bytes a read or write of sector `s` moves: the chip takes the length
    /// from the low two bits of the ID's N (N = 6 is 512 bytes), whatever the
    /// image stored for it.
    fn field_len(s: &Sector) -> usize {
        128 << (s.n & 3)
    }

    /// Sectors under the head of the selected drive.
    fn sectors<'a>(&self, ctx: &Ctx, drives: &'a [Drive]) -> Option<&'a [Sector]> {
        let d = &drives[self.sel(ctx)];
        let t = d.cyl as usize * 2 + self.side(ctx);
        d.disk()?.tracks.get(t).map(|t| t.sectors.as_slice())
    }

    /// The sector the track and sector registers name, as the chip finds it
    /// going round the track from where the head is now (of two with the same ID,
    /// the one that comes first): one without an address mark is not there, one
    /// whose ID has a bad CRC never matches, and one without a data mark has
    /// nothing to read (a write lays down its own mark, so it may use it). With
    /// none, whether an ID with a CRC error went by (Err(true)).
    fn find_sector(&self, ctx: &Ctx) -> Result<usize, bool> {
        let side_check = self.command & 0x02 != 0;
        let want_h = (self.command >> 3) & 1;
        let write = self.cmd == Cmd::Write;
        let mut crc = false;
        let secs = self.sectors(ctx, &self.drives).unwrap_or(&[]);
        let head = ((ctx.now() % REV) / BYTE_TIME) as usize;
        let first = id_positions(secs).iter().position(|&p| p >= head).unwrap_or(0);
        for i in (0..secs.len()).map(|k| (first + k) % secs.len()) {
            let s = &secs[i];
            if s.c != self.track || s.r != self.sector || (side_check && s.h & 1 != want_h) || no_id(s) {
                continue;
            }
            if id_crc(s) {
                crc = true;
                continue;
            }
            if no_data(s) && !write {
                continue;
            }
            return Ok(i);
        }
        Err(crc)
    }

    fn command(&mut self, v: u8, ctx: &mut Ctx) {
        // force interrupt works at any time
        if v & 0xF0 == 0xD0 {
            let busy = self.status & ST_BUSY != 0;
            ctx.cancel(self.id, EV_TYPE1);
            ctx.cancel(self.id, EV_SEARCH);
            ctx.cancel(self.id, EV_BYTE);
            ctx.cancel(self.id, EV_RNF);
            ctx.cancel(self.id, EV_LOST);
            if self.cmd == Cmd::WriteTrack {
                self.format_track(ctx);
            }
            if !busy || self.cmd == Cmd::None {
                self.cmd = Cmd::Type1;
                self.status = ST_HEAD;
            }
            self.status &= !ST_BUSY;
            self.set_drq(false, ctx);
            self.command = v;
            self.note(v, ctx);
            ctx.set_signal(self.out_intrq, (v & 0x0F != 0) as u32);
            return;
        }
        if self.status & ST_BUSY != 0 {
            return;
        }
        self.command = v;
        self.note(v, ctx);
        ctx.set_signal(self.out_intrq, 0);
        self.set_drq(false, ctx);
        let sel = self.sel(ctx);
        self.drives[sel].activity += 1;
        if v & 0x80 == 0 {
            self.type1(v, ctx);
            return;
        }
        self.status = ST_BUSY;
        self.buf.clear();
        self.pos = 0;
        self.target = None;
        self.cmd = match v & 0xF0 {
            0x80 | 0x90 => Cmd::Read,
            0xA0 | 0xB0 => Cmd::Write,
            0xC0 => Cmd::ReadAddress,
            0xE0 => Cmd::ReadTrack,
            _ => Cmd::WriteTrack,
        };
        if !self.ready(ctx) {
            self.finish(ST_NR, ctx);
            return;
        }
        if matches!(self.cmd, Cmd::Write | Cmd::WriteTrack) && self.protected(ctx) {
            self.finish(ST_WP, ctx);
            return;
        }
        // E: 15ms head settling
        let delay = if v & 0x04 != 0 { 15 * MS } else { 0 } + SEARCH;
        ctx.schedule_in(self.id, EV_SEARCH, delay);
    }

    fn type1(&mut self, v: u8, ctx: &mut Ctx) {
        self.cmd = Cmd::Type1;
        self.status = ST_BUSY | ST_HEAD;
        let sel = self.sel(ctx);
        let cyl = self.drives[sel].cyl as i32;
        // step commands: bit 4 = update the track register
        let update = v & 0x10 != 0;
        let (steps, dir_in) = match v >> 4 {
            0 => (cyl.max(0), false), // restore: until track 0
            1 => {
                let d = self.data as i32 - self.track as i32;
                (d.abs(), d > 0)
            }
            2 | 3 => (1, self.step_in),
            4 | 5 => (1, true),
            _ => (1, false),
        };
        self.step_in = dir_in;
        let new_cyl = if dir_in { (cyl + steps).min(83) } else { (cyl - steps).max(0) };
        self.drives[sel].cyl = new_cyl as u8;
        if v >> 4 == 0 {
            self.track = 0;
        } else if v >> 4 == 1 {
            self.track = self.data;
        } else if update {
            self.track = if dir_in { self.track.wrapping_add(1) } else { self.track.wrapping_sub(1) };
        }
        // step rates: 6, 12, 20, 30ms with a 1MHz clock, half that with 2MHz
        let rates = if self.fast { [3, 6, 10, 15] } else { [6, 12, 20, 30] };
        let rate = rates[(v & 3) as usize] as Time * MS;
        let verify = if v & 0x04 != 0 { 15 * MS } else { 0 };
        ctx.schedule_in(self.id, EV_TYPE1, steps as Time * rate + verify + 50 * US);
    }

    fn type1_done(&mut self, ctx: &mut Ctx) {
        let mut st = ST_HEAD;
        if self.command & 0x04 != 0 {
            // verify: an ID with the track register's number under the head
            let ok = self.ready(ctx) && self.sectors(ctx, &self.drives).is_some_and(|s| s.iter().any(|s| s.c == self.track));
            if !ok {
                st |= ST_SEEK;
            }
        }
        self.status = st | ST_BUSY;
        self.finish(0, ctx);
    }

    /// The head reached the sector (or the place) the command wants.
    fn search_done(&mut self, ctx: &mut Ctx) {
        if !self.ready(ctx) {
            self.finish(ST_NR, ctx);
            return;
        }
        let sel = self.sel(ctx);
        match self.cmd {
            Cmd::Read | Cmd::Write => match self.find_sector(ctx) {
                Err(crc) => {
                    // five turns of the disk, an ID with a bad CRC among what went by
                    if crc {
                        self.status |= ST_CRC;
                    }
                    ctx.schedule_in(self.id, EV_RNF, 5 * REV)
                }
                Ok(i) => {
                    let s = &self.sectors(ctx, &self.drives).unwrap()[i];
                    let len = Self::field_len(s);
                    self.target = Some(i);
                    self.taken = 0;
                    self.seen = Some((sel, self.drives[sel].cyl as usize * 2 + self.side(ctx)));
                    if self.cmd == Cmd::Read {
                        // A sector stored longer than its N says is cut there; one
                        // stored shorter goes on into what follows it on the disk:
                        // its CRC, then the gap.
                        self.buf = s.data.clone();
                        if self.buf.len() < len {
                            let crc = crc16(&s.data);
                            self.buf.extend_from_slice(&[(crc >> 8) as u8, crc as u8]);
                        }
                        self.buf.resize(len, 0x4E);
                        if s.deleted {
                            self.status |= ST_RT;
                        }
                    } else {
                        self.buf = vec![0; len];
                    }
                    self.pos = 0;
                    ctx.schedule_in(self.id, EV_BYTE, BYTE_TIME);
                }
            },
            Cmd::ReadAddress => {
                let next = self.drives[sel].next_id;
                // the next ID to come under the head (one without an address mark
                // never does)
                let secs = self.sectors(ctx, &self.drives).unwrap_or(&[]);
                let n = secs.len();
                let Some(i) = (0..n).map(|k| (next + k) % n.max(1)).find(|&i| !no_id(&secs[i])) else {
                    ctx.schedule_in(self.id, EV_RNF, 5 * REV);
                    return;
                };
                let s = &secs[i];
                self.buf = vec![s.c, s.h, s.r, s.n, 0, 0];
                let mut crc = crc16(&[0xA1, 0xA1, 0xA1, 0xFE, s.c, s.h, s.r, s.n]);
                if id_crc(s) {
                    crc ^= 0xFFFF; // what the disk holds does not match
                }
                self.buf[4] = (crc >> 8) as u8;
                self.buf[5] = crc as u8;
                self.drives[sel].next_id = i.wrapping_add(1);
                self.pos = 0;
                ctx.schedule_in(self.id, EV_BYTE, BYTE_TIME);
            }
            Cmd::ReadTrack => {
                self.buf = self.sectors(ctx, &self.drives).map(raw_track).unwrap_or_else(|| vec![0x4E; TRACK_BYTES]);
                self.pos = 0;
                ctx.schedule_in(self.id, EV_BYTE, BYTE_TIME);
            }
            Cmd::WriteTrack => {
                self.buf.clear();
                self.pos = 0;
                ctx.schedule_in(self.id, EV_BYTE, BYTE_TIME);
            }
            _ => {}
        }
    }

    /// Time for the next byte: DRQ.
    fn byte(&mut self, ctx: &mut Ctx) {
        if self.cmd == Cmd::WriteTrack && self.buf.len() >= TRACK_BYTES {
            self.format_track(ctx);
            self.finish(0, ctx);
            return;
        }
        self.set_drq(true, ctx);
        if matches!(self.cmd, Cmd::Read | Cmd::ReadAddress | Cmd::ReadTrack) {
            self.data = self.buf.get(self.pos).copied().unwrap_or(0);
        }
        let first_write = self.pos == 0 && matches!(self.cmd, Cmd::Write | Cmd::WriteTrack);
        ctx.schedule_in(self.id, EV_LOST, if first_write { FIRST_WRITE_BYTE } else { LOST_AFTER });
    }

    /// Nobody took (or gave) the byte under DRQ in time. The chip does not wait:
    /// a read goes on through the field, a write writes zeros, and LOST DATA is
    /// set; only a write that never got its first byte gives up there, having
    /// written nothing. (A program that reads part of a sector and then waits for
    /// BUSY to drop depends on this; so does a DMA set up for fewer bytes than
    /// the sector has.)
    fn lost(&mut self, ctx: &mut Ctx) {
        if self.status & ST_DRQ == 0 || self.status & ST_BUSY == 0 {
            return;
        }
        self.set_drq(false, ctx);
        if self.pos == 0 && matches!(self.cmd, Cmd::Write | Cmd::WriteTrack) {
            self.buf.clear();
            self.target = None;
            self.finish(ST_LOST, ctx);
            return;
        }
        self.status |= ST_LOST;
        if self.cmd == Cmd::WriteTrack {
            self.buf.push(0);
        }
        self.advance(ctx);
    }

    /// The CPU took the byte (read) or gave it (write).
    fn transferred(&mut self, ctx: &mut Ctx) {
        if self.status & ST_DRQ == 0 || self.status & ST_BUSY == 0 {
            return;
        }
        ctx.cancel(self.id, EV_LOST);
        self.set_drq(false, ctx);
        self.taken += 1;
        match self.cmd {
            Cmd::Write => {
                if let Some(b) = self.buf.get_mut(self.pos) {
                    *b = self.data;
                }
            }
            Cmd::WriteTrack => self.buf.push(self.data),
            _ => {}
        }
        self.advance(ctx);
    }

    /// On to the next byte of the field, or the end of it.
    fn advance(&mut self, ctx: &mut Ctx) {
        self.pos += 1;
        if self.cmd == Cmd::WriteTrack || self.pos < self.buf.len() {
            ctx.schedule_in(self.id, EV_BYTE, BYTE_TIME);
            return;
        }
        // end of the field
        let sel = self.sel(ctx);
        let mut extra = 0;
        match self.cmd {
            Cmd::Read => {
                if let Some(s) = self.target.and_then(|i| self.sectors(ctx, &self.drives)?.get(i)) {
                    // the two bytes after the field are the CRC only when the
                    // sector really is as long as its N says
                    if data_crc(s) || s.data.len() != Self::field_len(s) {
                        extra |= ST_CRC;
                    }
                }
            }
            Cmd::Write => {
                let t = self.drives[sel].cyl as usize * 2 + self.side(ctx);
                let deleted = self.command & 0x01 != 0;
                if let (Some(i), Some(d)) = (self.target, self.drives[sel].disk_mut()) {
                    if let Some(s) = d.tracks.get_mut(t).and_then(|t| t.sectors.get_mut(i)) {
                        // as long as the chip wrote it, with a good CRC after it
                        s.data = self.buf.clone();
                        s.deleted = deleted;
                        s.status = 0;
                        d.dirty = true;
                    }
                }
            }
            Cmd::ReadAddress => {
                self.sector = self.buf[0];
                let crc = crc16(&[0xA1, 0xA1, 0xA1, 0xFE, self.buf[0], self.buf[1], self.buf[2], self.buf[3]]);
                if self.buf[4..6] != [(crc >> 8) as u8, crc as u8] {
                    extra |= ST_CRC;
                }
            }
            _ => {}
        }
        self.drives[sel].activity += 1;
        if extra == 0 && self.command & 0x10 != 0 && matches!(self.cmd, Cmd::Read | Cmd::Write) {
            // multiple sectors: on to the next one
            self.sector = self.sector.wrapping_add(1);
            ctx.schedule_in(self.id, EV_SEARCH, SEARCH);
            return;
        }
        self.finish(extra, ctx);
    }

    /// Turn what write track received into the sectors of the track.
    fn format_track(&mut self, ctx: &mut Ctx) {
        if self.buf.is_empty() {
            return;
        }
        let sel = self.sel(ctx);
        let t = self.drives[sel].cyl as usize * 2 + self.side(ctx);
        let raw = std::mem::take(&mut self.buf);
        let mut sectors = vec![];
        let mut i = 0;
        while i < raw.len() {
            if raw[i] == 0xFE && i + 4 < raw.len() {
                let (c, h, r, n) = (raw[i + 1], raw[i + 2], raw[i + 3], raw[i + 4]);
                let size = 128usize << (n & 3);
                // the data mark follows the ID's CRC and gap
                let mut j = i + 5;
                while j < raw.len() && !matches!(raw[j], 0xFB | 0xF8) && raw[j] != 0xFE {
                    j += 1;
                }
                if j < raw.len() && raw[j] != 0xFE {
                    let data: Vec<u8> = (0..size).map(|k| raw.get(j + 1 + k).copied().unwrap_or(0)).collect();
                    sectors.push(Sector { c, h, r, n, density: 0, deleted: raw[j] == 0xF8, status: 0, rate: 0, data });
                    i = j + 1 + size;
                    continue;
                }
                i = j;
                continue;
            }
            i += 1;
        }
        if let Some(d) = self.drives[sel].disk_mut() {
            if let Some(tr) = d.tracks.get_mut(t) {
                tr.sectors = sectors;
                d.dirty = true;
            }
        }
    }

    fn status_value(&self, ctx: &Ctx) -> u8 {
        let mut st = self.status;
        if !self.ready(ctx) {
            st |= ST_NR;
        } else {
            st &= !ST_NR;
        }
        if matches!(self.cmd, Cmd::Type1 | Cmd::None) {
            st &= !(ST_WP | ST_TRACK0 | ST_INDEX);
            if self.protected(ctx) {
                st |= ST_WP;
            }
            if self.drives[self.sel(ctx)].cyl == 0 {
                st |= ST_TRACK0;
            }
            if self.ready(ctx) && ctx.now() % REV < 5 * MS {
                st |= ST_INDEX;
            }
        }
        st
    }
}

impl Device for Mb8877 {
    fn reset(&mut self, ctx: &mut Ctx) {
        for t in [EV_TYPE1, EV_SEARCH, EV_BYTE, EV_RNF, EV_LOST] {
            ctx.cancel(self.id, t);
        }
        for (i, d) in self.drives.iter_mut().enumerate() {
            d.empty = swap::after_reset(d.empty, self.id, i, ctx);
        }
        self.status = 0;
        self.cmd = Cmd::None;
        self.command = 0;
        self.track = 0;
        self.sector = 1;
        self.set_drq(false, ctx);
        ctx.set_signal(self.out_intrq, 0);
        self.on_signal(0, ctx.signal(self.in_motor), ctx);
    }
    fn io_regs(&self) -> u32 {
        4
    }
    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        if ctx.signal(self.in_connected) == 0 {
            return 0xFF;
        }
        let v = match reg & 3 {
            0 => {
                ctx.set_signal(self.out_intrq, 0);
                self.status_value(ctx)
            }
            1 => self.track,
            2 => self.sector,
            _ => {
                let v = self.data;
                if matches!(self.cmd, Cmd::Read | Cmd::ReadAddress | Cmd::ReadTrack) {
                    self.transferred(ctx);
                }
                v
            }
        };
        if self.invert { !v } else { v }
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        if ctx.signal(self.in_connected) == 0 {
            return;
        }
        let v = if self.invert { !v } else { v };
        match reg & 3 {
            0 => self.command(v, ctx),
            1 => self.track = v,
            2 => self.sector = v,
            _ => {
                self.data = v;
                if matches!(self.cmd, Cmd::Write | Cmd::WriteTrack) {
                    self.transferred(ctx);
                }
            }
        }
    }
    fn on_signal(&mut self, _input: u32, value: u32, ctx: &mut Ctx) {
        ctx.cancel(self.id, EV_MOTOR);
        let on = value != 0;
        if on == self.spinning {
            return;
        }
        let delay = if on { self.motor_on } else { self.motor_off };
        if delay == 0 {
            self.spinning = on;
        } else {
            ctx.schedule_in(self.id, EV_MOTOR, delay);
        }
    }
    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        match tag {
            EV_TYPE1 => self.type1_done(ctx),
            EV_SEARCH => self.search_done(ctx),
            EV_BYTE => self.byte(ctx),
            EV_RNF => self.finish(ST_RNF, ctx),
            EV_LOST => self.lost(ctx),
            EV_MOTOR => self.spinning = ctx.signal(self.in_motor) != 0,
            t if t >= swap::EV_SWAP => {
                // the disk that was put in is in the drive now
                if let Some(d) = self.drives.get_mut((t - swap::EV_SWAP) as usize) {
                    d.empty = false;
                }
            }
            _ => {}
        }
    }

    fn media_slots(&self) -> Vec<String> {
        (0..self.drives.len()).map(|i| format!("{}{}", self.prefix, i)).collect()
    }
    fn media_info(&self, slot: usize) -> MediaInfo {
        MediaInfo { kind: MediaKind::Floppy, label: format!("Drive {}", slot + 1), extensions: vec!["d88".into(), "d77".into(), "2d".into()] }
    }
    fn media_insert(&mut self, slot: usize, data: Vec<u8>, name: &str, ctx: &mut Ctx) -> Result<(), String> {
        let raw = Disk::parse_d88(&data).is_err();
        let disks = Disk::load(&data)?;
        let old = self.media_save(slot);
        let d = self.drives.get_mut(slot).ok_or("no such drive")?;
        d.disks = disks;
        let first = std::mem::take(&mut d.cur) == 0;
        d.name = name.to_string();
        d.raw = raw;
        // in the place of another disk (not the same again, under a new name)
        if old.is_some() && !(first && old == self.media_save(slot)) {
            self.drives[slot].empty = swap::begin(self.id, slot, ctx);
        }
        Ok(())
    }
    fn media_eject(&mut self, slot: usize, ctx: &mut Ctx) -> Option<Vec<u8>> {
        let dirty = self.drives.get(slot)?.disks.iter().any(|x| x.dirty);
        let out = if dirty { self.media_save(slot) } else { None };
        let d = self.drives.get_mut(slot)?;
        if !d.disks.is_empty() {
            d.empty = swap::begin(self.id, slot, ctx);
        }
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
            return Some(d.disks[0].to_raw());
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
    fn media_command(&mut self, slot: usize, cmd: MediaCmd, ctx: &mut Ctx) -> Result<(), String> {
        let d = self.drives.get_mut(slot).ok_or("no such drive")?;
        match cmd {
            MediaCmd::SelectImage(i) => {
                if i >= d.disks.len() {
                    return Err("no such image".into());
                }
                if i != d.cur {
                    d.empty = swap::begin(self.id, slot, ctx);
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
                let mut x = Disk::blank(0x00);
                x.dirty = true;
                if !d.disks.is_empty() {
                    d.empty = swap::begin(self.id, slot, ctx);
                }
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
            "cmd {:02X} {:?} status {:02X} track {} sector {} data {:02X} spinning {} cyl {:?} pos {}/{}",
            self.command,
            self.cmd,
            self.status,
            self.track,
            self.sector,
            self.data,
            self.spinning as u8,
            self.drives.iter().map(|d| d.cyl).collect::<Vec<_>>(),
            self.pos,
            self.buf.len()
        ) + &self.log.iter().rev().map(|l| format!("\n  {}", l)).collect::<String>()
            + &self.seen_track()
    }

    fn state(&mut self, s: &mut StateIo) {
        s.slice(&mut self.drives);
        s.f(&mut self.motor_on);
        s.f(&mut self.motor_off);
        s.f(&mut self.command);
        s.f(&mut self.status);
        s.f(&mut self.track);
        s.f(&mut self.sector);
        s.f(&mut self.data);
        s.f(&mut self.cmd);
        s.f(&mut self.step_in);
        s.f(&mut self.spinning);
        s.block(&mut self.buf);
        s.f(&mut self.pos);
        s.f(&mut self.target);
    }
}

/// CRC-CCITT as the FDC computes it over ID and data fields.
fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0xFFFFu16;
    for &b in data {
        crc ^= (b as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x1021 } else { crc << 1 };
        }
    }
    crc
}

/// The bytes read track returns for a track: gaps, IDs and data fields.
fn raw_track(secs: &[Sector]) -> Vec<u8> {
    let mut out = vec![0x4E; 80];
    out.extend([0; 12]);
    out.extend([0xC2, 0xC2, 0xC2, 0xFC]);
    out.extend([0x4E; 50]);
    for s in secs {
        // an ID (unless the sector has no address mark), its CRC bad if the image says so
        out.extend([0; 12]);
        let id = [0xA1, 0xA1, 0xA1, 0xFE, s.c, s.h, s.r, s.n];
        if no_id(s) {
            out.extend([0x4E; 10]);
        } else {
            out.extend(id);
            let crc = crc16(&id) ^ if id_crc(s) { 0xFFFF } else { 0 };
            out.extend([(crc >> 8) as u8, crc as u8]);
        }
        out.extend([0x4E; 22]);
        // the data field, unless it has no mark
        if !no_data(s) {
            out.extend([0; 12]);
            let mark = [0xA1, 0xA1, 0xA1, if s.deleted { 0xF8 } else { 0xFB }];
            out.extend(mark);
            out.extend(&s.data);
            let mut all = mark.to_vec();
            all.extend(&s.data);
            let crc = crc16(&all) ^ if data_crc(s) { 0xFFFF } else { 0 };
            out.extend([(crc >> 8) as u8, crc as u8]);
        }
        out.extend([0x4E; 54]);
    }
    out.resize(out.len().max(TRACK_BYTES), 0x4E);
    out.truncate(TRACK_BYTES);
    out
}

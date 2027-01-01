//! NEC uPD765A floppy disk controller (non-DMA / polled mode) with D88 drives.
//!
//! regs:    0 = main status (r), 1 = data (r/w), 2 = terminal count (r or w pulses TC),
//!          3 = motor control (w: bit n = drive n motor),
//!          8, 9 = 0, 1 at a second address (see the `pair` input)
//! inputs:  tc (terminal count on its rising edge, for controllers that pulse it
//!          through a register bit), reset (the RESET pin: its rising edge resets the
//!          controller, when connected), hd_mode (when connected: bit n = 1 puts drive n
//!          in 2HD mode, 0 in 2D/2DD mode; a disk of the other density is not read
//!          (no address mark), and FORMAT records the density in the image),
//!          mode_144 (when connected: bit n = 1 turns drive n at the 300rpm of the 1.44MB
//!          disks; only then are those read, and only they),
//!          ready (when connected: bit n = 1 is unit n's READY, whatever the
//!          drive holds: the X68000 feeds one line to all four; the chip polls it
//!          between commands, a change raises INT, and SENSE INTERRUPT STATUS
//!          answers C0h + the unit (C8h + the unit when it went not ready), one
//!          unit at a time, after any seek that ended. A command written with INT
//!          up takes INT down until it is over),
//!          force_ready (when connected: at 1 SEEK / RECALIBRATE end normally on a
//!          drive with no disk too, as with `seek_without_disk`: the PC-98's 94h / CCh
//!          bit 6, which its BIOS sets while it counts the drives),
//!          pair (when connected: at 1 only registers 0-1 answer, at 0 only 8-9; the
//!          others read FFh. The PC-98's 1MB and 640KB interfaces, by BEh bit 0)
//! outputs: int, drq (DMA request: with `dma = true` and SPECIFY's ND bit clear, a
//!          byte to move raises DRQ instead of INT, and register 4 is the DMA
//!          acknowledge: the data register for the DMA controller)
//! params:  dma (false: always non-DMA), drives (2), slot_prefix ("fdd"), byte_us (0 = data ready immediately),
//!          sector_gap_us (100), gap3 (32: gap after each data field when a read runs past
//!          the end of a sector and the raw track bytes have to be synthesized),
//!          seek_without_disk (false: SEEK / RECALIBRATE on a drive with no disk end
//!          with not ready; true: they end normally, as on the PC-80S31, whose drives
//!          give the FDC no ready signal for the disk and whose ROM counts the drives
//!          that RECALIBRATE finds),
//!          poll_ready (false; true: as with the `ready` input, but READY follows the disk
//!          in each drive: a disk put in or taken out raises INT and SENSE INTERRUPT
//!          STATUS answers C0h / C8h + the unit. NEC's PC-98 BIOS files that status in its
//!          work area, where software waits for a disk to be changed)

use crate::d88::{Disk, Sector};
use crate::swap;
use emu_core::{MediaCmd, MediaInfo, MediaKind, MediaStatus};
use emu_core::state::StateField;
use emu_core::{state_enum, BuildCtx, Ctx, DevId, Device, SigId, StateIo, Time, US};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Phase {
    Idle,
    Command,
    ExecRead,
    ExecWrite,
    ExecFormat,
    Result,
}

#[derive(Default)]
struct Drive {
    disks: Vec<Disk>,
    cur: usize,
    name: String,
    pcn: u8,
    index: usize,
    ready_changed: bool,
    /// the machine finds the drive empty: the disk has just been changed (`swap`)
    empty: bool,
    /// loaded from a raw sector dump: save back in the same format
    raw: bool,
    activity: u64,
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

state_enum!(Phase {
    Phase::Idle,
    Phase::Command,
    Phase::ExecRead,
    Phase::ExecWrite,
    Phase::ExecFormat,
    Phase::Result,
});

impl StateField for Drive {
    /// Where the head stands, not what is on the disk: the images are the media,
    /// which a snapshot does not carry.
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.cur);
        s.f(&mut self.pcn);
        s.f(&mut self.index);
        s.f(&mut self.ready_changed);
        s.f(&mut self.activity);
        if s.loading() {
            self.empty = false;
        }
    }
}

pub struct Upd765 {
    id: DevId,
    int_out: SigId,
    drives: Vec<Drive>,
    prefix: String,
    phase: Phase,
    cmd: [u8; 9],
    cmd_len: usize,
    cmd_pos: usize,
    result: Vec<u8>,
    res_pos: usize,
    buf: Vec<u8>,
    buf_pos: usize,
    data_ready: bool,
    seek_status: Vec<Option<u8>>,
    // current transfer
    us: usize,
    hd: u8,
    c: u8,
    h: u8,
    r: u8,
    n: u8,
    eot: u8,
    st1: u8,
    st2: u8,
    sec_index: Option<usize>,
    /// READ DIAGNOSTIC: physical sector position from the index hole
    diag_pos: Option<usize>,
    stop_after: bool,
    tc: bool,
    byte_time: Time,
    gap_time: Time,
    gap3: usize,
    int: bool,
    hd_mode: Option<SigId>,
    mode_144: Option<SigId>,
    ready_in: Option<SigId>,
    force_ready: Option<SigId>,
    pair: Option<SigId>,
    /// the chip polls the drives' READY and raises INT when one changes (`ready_in`
    /// or `poll_ready`)
    polls: bool,
    /// the drives READY was last seen on (with `polls`)
    ready_seen: u8,
    /// the unit numbers whose READY changed, not yet sensed
    ready_pend: u8,
    /// the drives the `ready` input lets report READY (all without it)
    ready_mask: u8,

    /// sectors must match the command's MF bit (FM / MFM)
    pub(crate) check_density: bool,
    /// what MediaCmd::NewBlank inserts
    pub(crate) blank_disk: fn() -> Disk,
    /// 80-track (1DD) drives
    pub(crate) dd: bool,
    /// `dma = true`: SPECIFY may select the DMA mode
    dma_capable: bool,
    /// the DMA mode is selected (ND = 0)
    dma: bool,
    /// SEEK / RECALIBRATE end normally on a drive with no disk in it
    seek_without_disk: bool,
    drq_out: SigId,
}

const EV_BYTE: u32 = 0;
const EV_NEXT_SECTOR: u32 = 1;

fn cmd_len(c: u8) -> usize {
    match c & 0x1F {
        0x02 | 0x05 | 0x06 | 0x09 | 0x0C | 0x11 | 0x19 | 0x1D => 9,
        0x03 | 0x0F => 3,
        0x04 | 0x07 | 0x0A => 2,
        0x0D => 6,
        _ => 1,
    }
}

/// Raw MFM bytes of a track starting at the data field of physical sector `si`, as a
/// standard (IBM System/34 style) format would lay them out. D88 images keep neither
/// gaps nor CRCs, so the layout follows M88 (whose READ DIAGNOSTIC copy protections
/// are known to pass): gap 3 of `gap3` x 4Eh and the CRC positions filled with 4Eh.
fn raw_track_from(secs: &[crate::d88::Sector], si: usize, len: usize, gap3: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len + 512);
    let mut k = si;
    let mut first = true;
    while out.len() < len && !secs.is_empty() {
        let s = &secs[k % secs.len()];
        if !first {
            if k % secs.len() == 0 {
                // index: gap 4a, sync, index mark, gap 1
                out.extend(std::iter::repeat_n(0x4E, 80));
                out.extend(std::iter::repeat_n(0x00, 12));
                out.extend_from_slice(&[0xC2, 0xC2, 0xC2, 0xFC]);
                out.extend(std::iter::repeat_n(0x4E, 50));
            }
            // ID field: sync, A1 A1 A1 FE C H R N, CRC (filler), gap 2
            out.extend(std::iter::repeat_n(0x00, 12));
            out.extend_from_slice(&[0xA1, 0xA1, 0xA1, 0xFE, s.c, s.h, s.r, s.n]);
            out.extend(std::iter::repeat_n(0x4E, 2 + 22));
            // data field: sync, A1 A1 A1 FB/F8
            out.extend(std::iter::repeat_n(0x00, 12));
            out.extend_from_slice(&[0xA1, 0xA1, 0xA1, if s.deleted { 0xF8 } else { 0xFB }]);
        }
        first = false;
        out.extend_from_slice(&s.data);
        // data CRC (filler) and gap 3
        out.extend(std::iter::repeat_n(0x4E, 2 + gap3));
        k += 1;
    }
    out.truncate(len);
    out
}

impl Upd765 {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let n = bc.int("drives", 2).clamp(1, 4) as usize;
        bc.input_listen("tc", 0, 0);
        if bc.has_input("reset") {
            bc.input_listen("reset", 0, 1);
        }
        let hd_mode = if bc.has_input("hd_mode") { Some(bc.input("hd_mode", 0)) } else { None };
        let mode_144 = if bc.has_input("mode_144") { Some(bc.input("mode_144", 0)) } else { None };
        let ready_in = if bc.has_input("ready") { Some(bc.input_listen("ready", 0, 2)) } else { None };
        let force_ready = if bc.has_input("force_ready") { Some(bc.input("force_ready", 0)) } else { None };
        let pair = if bc.has_input("pair") { Some(bc.input("pair", 1)) } else { None };
        let mut drives = vec![];
        for _ in 0..n {
            drives.push(Drive::default());
        }
        Ok(Upd765 {
            id: bc.id,
            int_out: bc.output("int"),
            drives,
            prefix: bc.str("slot_prefix").unwrap_or("fdd").to_string(),
            phase: Phase::Idle,
            cmd: [0; 9],
            cmd_len: 0,
            cmd_pos: 0,
            result: vec![],
            res_pos: 0,
            buf: vec![],
            buf_pos: 0,
            data_ready: false,
            seek_status: vec![None; 4],
            us: 0,
            hd: 0,
            c: 0,
            h: 0,
            r: 0,
            n: 0,
            eot: 0,
            st1: 0,
            st2: 0,
            sec_index: None,
            diag_pos: None,
            stop_after: false,
            tc: false,
            byte_time: (bc.float("byte_us", 0.0) * US as f64) as Time,
            gap_time: (bc.float("sector_gap_us", 100.0) * US as f64) as Time,
            gap3: bc.int("gap3", 32) as usize,
            int: false,
            hd_mode,
            mode_144,
            ready_in,
            force_ready,
            pair,
            polls: ready_in.is_some() || bc.bool("poll_ready", false),
            ready_seen: 0,
            ready_pend: 0,
            ready_mask: 0xFF,
            check_density: bc.int("check_density", 1) != 0,
            blank_disk: || Disk::blank(0x00),
            dd: false,
            dma_capable: bc.bool("dma", false),
            dma: false,
            seek_without_disk: bc.bool("seek_without_disk", false),
            drq_out: bc.output("drq"),
        })
    }

    // ---- for controllers that move the data themselves (DMA)

    /// In the execution phase with a byte to move: Some(false) a byte to read from
    /// the data register, Some(true) one to write to it.
    pub(crate) fn dma_request(&self) -> Option<bool> {
        match self.phase {
            Phase::ExecRead if self.data_ready => Some(false),
            Phase::ExecWrite | Phase::ExecFormat if self.data_ready => Some(true),
            _ => None,
        }
    }

    /// In the execution phase of READ / WRITE DATA or FORMAT.
    pub(crate) fn executing(&self) -> bool {
        matches!(self.phase, Phase::ExecRead | Phase::ExecWrite | Phase::ExecFormat)
    }

    pub(crate) fn tc_pulse(&mut self, ctx: &mut Ctx) {
        self.terminal_count(ctx);
    }

    /// The INT line (result phase, seek end, or a byte to move).
    pub(crate) fn int_line(&self) -> bool {
        self.int
    }

    fn set_int(&mut self, v: bool, ctx: &mut Ctx) {
        self.int = v;
        ctx.set_signal(self.int_out, v as u32);
    }

    /// A byte is ready to move: DRQ in the DMA mode, INT otherwise.
    fn signal_byte(&mut self, ctx: &mut Ctx) {
        self.data_ready = true;
        if self.dma {
            ctx.set_signal(self.drq_out, 1);
        } else {
            self.set_int(true, ctx);
        }
    }

    fn clear_byte(&mut self, ctx: &mut Ctx) {
        if self.dma {
            ctx.set_signal(self.drq_out, 0);
        }
    }

    fn ready(&self, us: usize) -> bool {
        if self.ready_in.is_some() {
            return self.ready_mask >> us & 1 != 0;
        }
        self.drives.get(us).is_some_and(|d| d.disk().is_some())
    }

    /// With `polls`: note the drives whose READY changed and raise INT.
    /// The chip polls the drives only between commands, so a change in a
    /// command shows once it ends; a change not yet sensed keeps INT up.
    fn check_ready(&mut self, ctx: &mut Ctx) {
        if !self.polls {
            return;
        }
        if let Some(sig) = self.ready_in {
            self.ready_mask = ctx.signal(sig) as u8;
        }
        if self.phase != Phase::Idle {
            return;
        }
        let now = (0..4).fold(0u8, |m, i| m | (self.ready(i) as u8) << i);
        let changed = now ^ self.ready_seen;
        self.ready_seen = now;
        if changed == 0 {
            return;
        }
        self.ready_pend |= changed;
        self.set_int(true, ctx);
    }

    /// A command is over. With `polls`: raise INT for a READY change not yet
    /// sensed, and for the end of a seek if the command took INT down (`io_write`).
    fn back_to_idle(&mut self, ctx: &mut Ctx) {
        self.phase = Phase::Idle;
        if !self.polls {
            return;
        }
        self.check_ready(ctx);
        let seek = self.cmd[0] & 0x1F != 0x08 && self.seek_status.iter().any(|s| s.is_some());
        if self.ready_pend != 0 || seek {
            self.set_int(true, ctx);
        }
    }

    /// The drive's mode (2HD or not) when the machine sets one.
    fn drive_hd(&self, us: usize, ctx: &Ctx) -> Option<bool> {
        self.hd_mode.map(|s| ctx.signal(s) >> us & 1 != 0)
    }

    /// The drive can read the inserted disk: it is a 2HD disk in a 2HD drive, or
    /// a 2D/2DD one in a 2D/2DD drive.
    fn density_ok(&self, us: usize, ctx: &Ctx) -> bool {
        let Some(d) = self.drives.get(us).and_then(|d| d.disk()) else { return true };
        let hd = d.media == 0x20;
        self.drive_hd(us, ctx).is_none_or(|on| on == hd) && self.mode_144.is_none_or(|s| !hd || (ctx.signal(s) >> us & 1 != 0) == d.is_144())
    }

    fn st0_base(&self) -> u8 {
        (self.hd << 2) | self.us as u8
    }

    fn msr(&self) -> u8 {
        let busy: u8 = 0;
        match self.phase {
            Phase::Idle => 0x80 | busy,
            Phase::Command => 0x90 | busy,
            // the DMA mode: the processor sees no request, only busy
            Phase::ExecRead | Phase::ExecWrite | Phase::ExecFormat if self.dma => 0x10,
            Phase::ExecRead => 0x30 | if self.data_ready { 0xC0 } else { 0 },
            Phase::ExecWrite | Phase::ExecFormat => 0x30 | if self.data_ready { 0x80 } else { 0 },
            Phase::Result => 0xD0,
        }
    }

    fn finish(&mut self, res: Vec<u8>, ctx: &mut Ctx) {
        self.finish_int(res, true, ctx)
    }

    /// The command ends; `int`: the end raises INT (SENSE DRIVE STATUS, with no
    /// execution phase, does not).
    fn finish_int(&mut self, res: Vec<u8>, int: bool, ctx: &mut Ctx) {
        ctx.cancel(self.id, EV_BYTE);
        ctx.cancel(self.id, EV_NEXT_SECTOR);
        self.result = res;
        self.res_pos = 0;
        self.data_ready = false;
        self.clear_byte(ctx);
        if self.result.is_empty() {
            self.back_to_idle(ctx);
        } else {
            self.phase = Phase::Result;
            if int {
                self.set_int(true, ctx);
            }
        }
    }

    fn rw_result(&mut self, st0: u8, ctx: &mut Ctx) {
        let res = vec![st0 | self.st0_base(), self.st1, self.st2, self.c, self.h, self.r, self.n];
        self.finish(res, ctx);
    }

    /// Where the head is in the image's track list (cylinder * 2 + head). In an
    /// 80-track drive (`dd`) a 1D disk is read the way PC6001VX's 1DD drives read
    /// one: cylinder n sees the image's track n of side 0, so the 1D tracks (kept
    /// at 2t) are found by double-stepping.
    fn track_index(&self) -> usize {
        let pcn = self.drives[self.us].pcn as usize;
        if self.dd && !self.drives[self.us].disk().is_some_and(|d| d.double_track()) {
            return if self.hd == 0 { pcn } else { usize::MAX };
        }
        pcn * 2 + self.hd as usize
    }

    /// Locate the sector (C,H,R,N) on the current track. Of several with the same ID
    /// the first one, but reading it again gets the next as the disk goes round (an
    /// image keeps a sector whose bytes change with every read as several of them).
    fn find_sector(&mut self) -> Option<usize> {
        let mf = self.cmd[0] & 0x40 != 0;
        let t = self.track_index();
        let (c, h, r, n) = (self.c, self.h, self.r, self.n);
        let d = self.drives[self.us].disk()?;
        let track = d.tracks.get(t)?;
        let any = !self.check_density;
        let fm0 = fm_track0(d, t);
        let hit = |s: &Sector| s.c == c && s.h == h && s.r == r && s.n == n && (any || (s.density & 0x40 == 0 && !fm0) == mf);
        let again = self.sec_index.filter(|&i| track.sectors.get(i).is_some_and(hit));
        let next = again.and_then(|i| track.sectors[i + 1..].iter().position(hit).map(|k| i + 1 + k));
        next.or_else(|| track.sectors.iter().position(hit))
    }

    fn start_rw(&mut self, write: bool, ctx: &mut Ctx) {
        self.us = (self.cmd[1] & 3) as usize;
        self.hd = (self.cmd[1] >> 2) & 1;
        self.c = self.cmd[2];
        self.h = self.cmd[3];
        self.r = self.cmd[4];
        self.n = self.cmd[5];
        self.eot = self.cmd[6];
        self.st1 = 0;
        self.st2 = 0;
        self.tc = false;
        self.stop_after = false;
        // READ DIAGNOSTIC reads physical sectors from the index regardless of their IDs
        self.diag_pos = if self.cmd[0] & 0x1F == 0x02 { Some(0) } else { None };
        if !self.ready(self.us) {
            self.rw_result(0x48, ctx);
            return;
        }
        if write && self.drives[self.us].disk().is_some_and(|d| d.write_protect) {
            self.st1 = 0x02;
            self.rw_result(0x40, ctx);
            return;
        }
        self.load_sector(write, ctx);
    }

    fn load_sector(&mut self, write: bool, ctx: &mut Ctx) {
        if !self.density_ok(self.us, ctx) {
            self.st1 |= 0x01;
            self.rw_result(0x40, ctx);
            return;
        }
        let found = match self.diag_pos {
            Some(p) => {
                let t = self.track_index();
                let track = self.drives[self.us].disk().and_then(|d| d.tracks.get(t));
                match track.and_then(|tr| tr.sectors.get(p)) {
                    Some(sec) => {
                        // as M88 reports it: ND unless the first sector is R=1 of the
                        // requested size; a size different from N also fails the data
                        // CRC (DE, DD). The data is transferred regardless. An N over 7
                        // is longer than a track: TC comes before any CRC.
                        if p == 0 && (sec.r != 1 || sec.n != self.n) {
                            self.st1 |= 0x04;
                        }
                        if sec.n != self.n && self.n <= 7 {
                            self.st1 |= 0x20;
                            self.st2 |= 0x20;
                        }
                        Some(p)
                    }
                    None => None,
                }
            }
            None => self.find_sector(),
        };
        let Some(si) = found else {
            let empty = self.drives[self.us].disk().and_then(|d| d.tracks.get(self.track_index())).is_none_or(|t| t.sectors.is_empty());
            self.st1 |= if empty { 0x01 } else { 0x04 };
            self.rw_result(0x40, ctx);
            return;
        };
        self.sec_index = Some(si);
        self.drives[self.us].activity += 1;
        let t = self.track_index();
        let sec = &self.drives[self.us].disk().unwrap().tracks[t].sectors[si];
        // N = 0: DTL bytes, but no more than the sector's 128 (NEC's PC-98 BIOS always
        // gives FFh). READ DIAGNOSTIC goes on into the gap.
        let len = match self.n {
            0 if self.diag_pos.is_some() => self.cmd[8] as usize,
            0 => self.cmd[8].min(128) as usize,
            n => 128usize << n.min(7),
        };
        let read_cmd = self.cmd[0] & 0x1F;
        if !write {
            let want_deleted = read_cmd == 0x0C;
            if sec.deleted != want_deleted && self.diag_pos.is_none() {
                self.st2 |= 0x40; // control mark
                if self.cmd[0] & 0x20 != 0 {
                    // SK: skip this sector
                    self.advance(write, ctx);
                    return;
                }
                self.stop_after = true;
            }
            if sec.status == 0xB0 || sec.status == 0xA0 {
                self.st1 |= 0x20;
                if sec.status == 0xB0 {
                    self.st2 |= 0x20;
                }
                // READ DIAGNOSTIC reports CRC errors but keeps going
                if self.diag_pos.is_none() {
                    self.stop_after = true;
                }
            }
            if sec.deleted && self.diag_pos.is_some() {
                self.st2 |= 0x40;
            }
            let data = if len > sec.data.len() {
                // the read runs past this sector: continue with the raw track bytes
                // (CRC, gap, next ID field, ...). READ DATA then fails the data CRC;
                // READ DIAGNOSTIC just keeps transferring.
                if self.diag_pos.is_none() {
                    self.st1 |= 0x20;
                    self.st2 |= 0x20;
                    self.stop_after = true;
                }
                raw_track_from(&self.drives[self.us].disk().unwrap().tracks[t].sectors, si, len, self.gap3)
            } else {
                sec.data[..len].to_vec()
            };
            self.buf = data;
            self.phase = Phase::ExecRead;
        } else {
            self.buf = vec![0; len.min(sec.data.len().max(len))];
            self.phase = Phase::ExecWrite;
        }
        self.buf_pos = 0;
        self.byte_ready(ctx);
    }

    /// The time of a byte of the sector being read: some protections wrote one slower
    /// than another (`Sector::rate`).
    fn sector_byte_time(&self) -> Time {
        let sector = match (self.phase, self.sec_index) {
            (Phase::ExecRead, Some(i)) => self.drives[self.us].disk().and_then(|d| d.tracks.get(self.track_index())?.sectors.get(i)),
            _ => None,
        };
        match sector.map_or(0, |s| s.rate) {
            0 => self.byte_time,
            rate => self.byte_time * rate as Time / 1000,
        }
    }

    fn byte_ready(&mut self, ctx: &mut Ctx) {
        if self.byte_time == 0 {
            self.signal_byte(ctx);
        } else {
            self.data_ready = false;
            ctx.schedule_in(self.id, EV_BYTE, self.sector_byte_time());
        }
    }

    fn sector_done(&mut self, write: bool, ctx: &mut Ctx) {
        if write {
            let t = self.track_index();
            // (forgotten: reading it back finds the one written)
            let si = self.sec_index.take().unwrap();
            let buf = std::mem::take(&mut self.buf);
            let us = self.us;
            if let Some(d) = self.drives[us].disk_mut() {
                let s = &mut d.tracks[t].sectors[si];
                let n = buf.len().min(s.data.len());
                s.data[..n].copy_from_slice(&buf[..n]);
                s.deleted = self.cmd[0] & 0x1F == 0x09;
                s.rate = 0; // (written anew, at the drive's own speed)
                d.dirty = true;
            }
        }
        self.data_ready = false;
        self.set_int(false, ctx);
        self.clear_byte(ctx);
        if self.tc {
            self.end_tc(ctx);
        } else if self.stop_after {
            // error: the result reports the sector that failed
            self.rw_result(0x40, ctx);
        } else {
            // wait for the gap: TC normally arrives first
            ctx.schedule_in(self.id, EV_NEXT_SECTOR, self.gap_time);
        }
    }

    fn next_chrn(&mut self) {
        let mt = self.cmd[0] & 0x80 != 0;
        if self.r == self.eot {
            self.r = 1;
            if mt && self.h & 1 == 0 {
                self.h ^= 1;
                self.hd ^= 1;
            } else {
                if mt {
                    self.h ^= 1;
                    self.hd ^= 1;
                }
                self.c = self.c.wrapping_add(1);
            }
        } else {
            self.r = self.r.wrapping_add(1);
        }
    }

    /// TC in a sector or right after it. The chip still reads on to the CRC, and a
    /// bad one ends the command abnormally (Hydlide 3's copy protection reads 512
    /// bytes of a 2048 byte sector and wants the error). READ DIAGNOSTIC reads on
    /// after an error, but one in an ID (DE without DD) ends it abnormally too (the
    /// PC-98's Xevious wants to be told).
    fn end_tc(&mut self, ctx: &mut Ctx) {
        let id_error = self.diag_pos.is_some() && self.st2 & 0x20 == 0;
        if (self.stop_after || id_error) && self.st1 & 0x20 != 0 {
            self.rw_result(0x40, ctx);
        } else {
            self.end_normal(ctx);
        }
    }

    fn end_normal(&mut self, ctx: &mut Ctx) {
        self.next_chrn();
        self.rw_result(0x00, ctx);
    }

    fn advance(&mut self, write: bool, ctx: &mut Ctx) {
        let mt = self.cmd[0] & 0x80 != 0;
        if self.r == self.eot {
            if mt && self.hd == 0 {
                self.hd = 1;
                self.h ^= 1;
                self.r = 1;
            } else {
                // ran off the end of the cylinder without TC
                self.st1 |= 0x80;
                self.next_chrn();
                self.rw_result(0x40, ctx);
                return;
            }
        } else {
            self.r = self.r.wrapping_add(1);
        }
        if let Some(p) = &mut self.diag_pos {
            *p += 1;
        }
        self.load_sector(write, ctx);
    }

    fn execute(&mut self, ctx: &mut Ctx) {
        let us = (self.cmd[1] & 3) as usize;
        match self.cmd[0] & 0x1F {
            0x03 => {
                // SPECIFY
                if self.dma_capable {
                    self.dma = self.cmd[2] & 1 == 0;
                }
                self.finish(vec![], ctx)
            }
            0x04 => {
                // SENSE DRIVE STATUS
                let hd = (self.cmd[1] >> 2) & 1;
                let mut st3 = 0x08 | (hd << 2) | us as u8;
                if self.ready_in.is_some() && self.ready(us) {
                    st3 |= 0x20;
                }
                if let Some(d) = self.drives.get(us) {
                    if let Some(disk) = d.disk() {
                        if self.ready_in.is_none() {
                            st3 |= 0x20;
                        }
                        if disk.write_protect {
                            st3 |= 0x40;
                        }
                    }
                    if d.pcn == 0 {
                        st3 |= 0x10;
                    }
                }
                self.finish_int(vec![st3], false, ctx);
            }
            0x05 | 0x09 => self.start_rw(true, ctx),
            0x02 | 0x06 | 0x0C => self.start_rw(false, ctx),
            0x07 | 0x0F => {
                // RECALIBRATE / SEEK
                let ncn = if self.cmd[0] & 0x1F == 0x07 { 0 } else { self.cmd[2] };
                // A drive with no disk is not ready: abnormal end with NR. With
                // `seek_without_disk` or `force_ready` the head moves all the same (the track 0
                // sensor needs no disk) and the command ends normally: only a
                // drive that is not there never finds track 0 (abnormal end, EC).
                // The PC-80S31 counts its drives this way at INITIALIZE.
                let forced = self.seek_without_disk || self.force_ready.is_some_and(|s| ctx.signal(s) != 0);
                let mut st0 = 0x20 | us as u8;
                if let Some(d) = self.drives.get_mut(us) {
                    d.pcn = ncn.min(83);
                    if d.disk().is_none() && !forced {
                        st0 |= 0x48;
                    }
                } else {
                    st0 |= 0x50;
                }
                self.seek_status[us] = Some(st0);
                self.phase = Phase::Idle;
                self.set_int(true, ctx);
            }
            0x08 => {
                // SENSE INTERRUPT STATUS
                // The end of a seek first, then a ready change: a disk put in or
                // taken out raises no interrupt here, so a program that only asks
                // after its own seeks (the PC-80S31's ROM, which counts its drives
                // by the ST0 of each RECALIBRATE) must get the seek's status, not a
                // ready change of another drive left over from a disk put in.
                let seek = (0..4).find_map(|i| self.seek_status[i].take().map(|st0| (i, st0)));
                let res = if let Some((i, st0)) = seek {
                    vec![st0, self.drives.get(i).map(|d| d.pcn).unwrap_or(0)]
                } else if self.ready_pend != 0 {
                    let i = self.ready_pend.trailing_zeros() as usize;
                    self.ready_pend &= self.ready_pend - 1;
                    let nr = if self.ready(i) { 0 } else { 0x08 };
                    vec![0xC0 | nr | i as u8, self.drives.get(i).map(|d| d.pcn).unwrap_or(0)]
                } else if let Some(i) = (0..self.drives.len()).find(|&i| self.drives[i].ready_changed) {
                    self.drives[i].ready_changed = false;
                    vec![0xC0 | i as u8, self.drives[i].pcn]
                } else {
                    vec![0x80]
                };
                self.set_int(false, ctx);
                self.result = res;
                self.res_pos = 0;
                self.phase = Phase::Result;
            }
            0x0A => {
                // READ ID
                self.us = us;
                self.hd = (self.cmd[1] >> 2) & 1;
                self.st1 = 0;
                self.st2 = 0;
                if !self.ready(us) {
                    self.rw_result(0x48, ctx);
                    return;
                }
                if !self.density_ok(us, ctx) {
                    self.st1 = 0x01;
                    self.rw_result(0x40, ctx);
                    return;
                }
                let t = self.track_index();
                let mf = self.cmd[0] & 0x40 != 0;
                let drive = &mut self.drives[us];
                let fm0 = fm_track0(drive.disk().unwrap(), t);
                let secs: Vec<(u8, u8, u8, u8)> = drive
                    .disk()
                    .unwrap()
                    .tracks
                    .get(t)
                    .map(|tr| {
                        tr.sectors.iter().filter(|s| !self.check_density || (s.density & 0x40 == 0 && !fm0) == mf).map(|s| (s.c, s.h, s.r, s.n)).collect()
                    })
                    .unwrap_or_default();
                if secs.is_empty() {
                    self.st1 = 0x01;
                    self.rw_result(0x40, ctx);
                    return;
                }
                drive.index = (drive.index + 1) % secs.len();
                let (c, h, r, n) = secs[drive.index];
                self.c = c;
                self.h = h;
                self.r = r;
                self.n = n;
                self.rw_result(0x00, ctx);
            }
            0x0D => {
                // FORMAT TRACK: collect 4 bytes (C,H,R,N) per sector
                self.us = us;
                self.hd = (self.cmd[1] >> 2) & 1;
                self.st1 = 0;
                self.st2 = 0;
                if !self.ready(us) {
                    self.rw_result(0x48, ctx);
                    return;
                }
                if self.drives[us].disk().is_some_and(|d| d.write_protect) {
                    self.st1 = 0x02;
                    self.rw_result(0x40, ctx);
                    return;
                }
                self.buf = vec![0; self.cmd[3] as usize * 4];
                self.buf_pos = 0;
                self.phase = Phase::ExecFormat;
                self.tc = false;
                self.byte_ready(ctx);
            }
            _ => {
                self.result = vec![0x80];
                self.res_pos = 0;
                self.phase = Phase::Result;
            }
        }
    }

    fn format_done(&mut self, ctx: &mut Ctx) {
        // the drive's mode decides what kind of disk this becomes
        if let Some(hd) = self.drive_hd(self.us, ctx) {
            if let Some(d) = self.drives[self.us].disk_mut() {
                if hd {
                    d.media = 0x20;
                } else if d.media == 0x20 {
                    d.media = 0x00;
                }
            }
        }
        let n = self.cmd[2];
        let fill = self.cmd[5];
        let mf = self.cmd[0] & 0x40 != 0;
        let t = self.track_index();
        let mut secs = vec![];
        for id in self.buf.chunks(4) {
            if id.len() == 4 {
                secs.push(crate::d88::Sector {
                    c: id[0],
                    h: id[1],
                    r: id[2],
                    n: id[3],
                    density: if mf { 0 } else { 0x40 },
                    deleted: false,
                    status: 0,
                    rate: 0,
                    data: vec![fill; 128 << n.min(7)],
                });
            }
        }
        if let Some(last) = secs.last() {
            self.c = last.c;
            self.h = last.h;
            self.r = last.r;
            self.n = last.n;
        }
        let us = self.us;
        if let Some(tr) = self.drives[us].disk_mut().and_then(|d| {
            d.dirty = true;
            d.tracks.get_mut(t)
        }) {
            tr.sectors = secs;
        }
        self.rw_result(0x00, ctx);
    }

    fn terminal_count(&mut self, ctx: &mut Ctx) {
        match self.phase {
            Phase::ExecRead | Phase::ExecWrite => {
                if self.buf_pos >= self.buf.len() || ctx.is_scheduled(self.id, EV_NEXT_SECTOR) {
                    self.end_normal(ctx);
                } else {
                    // TC in the middle of a sector: finish it then stop
                    self.tc = true;
                    if self.phase == Phase::ExecWrite {
                        self.sector_done(true, ctx);
                    } else {
                        self.end_tc(ctx);
                    }
                }
            }
            Phase::ExecFormat => self.format_done(ctx),
            _ => {}
        }
    }

    /// The register behind `reg`, if the address pair it is in answers.
    fn answers(&self, reg: u32, ctx: &Ctx) -> Option<u32> {
        let first = self.pair.is_none_or(|s| ctx.signal(s) != 0);
        match reg {
            0 | 1 => first.then_some(reg),
            8 | 9 => (!first).then_some(reg - 8),
            _ => Some(reg),
        }
    }

    fn reg_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        match reg {
            0 => self.msr(),
            1 => match self.phase {
                Phase::Result => {
                    let v = self.result.get(self.res_pos).copied().unwrap_or(0xFF);
                    if self.res_pos == 0 {
                        self.set_int(false, ctx);
                    }
                    self.res_pos += 1;
                    if self.res_pos >= self.result.len() {
                        self.back_to_idle(ctx);
                    }
                    v
                }
                Phase::ExecRead if self.data_ready => {
                    let v = self.buf[self.buf_pos];
                    self.buf_pos += 1;
                    if self.buf_pos >= self.buf.len() {
                        self.sector_done(false, ctx);
                    } else {
                        self.byte_ready(ctx);
                    }
                    v
                }
                _ => 0xFF,
            },
            2 => {
                self.terminal_count(ctx);
                0xFF
            }
            _ => 0xFF,
        }
    }

    fn reg_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        match reg {
            1 => match self.phase {
                Phase::Idle | Phase::Result => {
                    self.cmd[0] = v;
                    self.cmd_len = cmd_len(v);
                    self.cmd_pos = 1;
                    self.phase = Phase::Command;
                    if self.polls {
                        // Writing the data register takes INT down. The X68000's IPL asks
                        // for the drive's status over and over until the motor is up, with
                        // interrupts off while it writes: a READY change just before would
                        // otherwise interrupt it before it has read the result, and the
                        // handler would take that for its own.
                        self.set_int(false, ctx);
                    }
                    if self.cmd_len == 1 {
                        self.execute(ctx);
                    }
                }
                Phase::Command => {
                    self.cmd[self.cmd_pos] = v;
                    self.cmd_pos += 1;
                    if self.cmd_pos >= self.cmd_len {
                        self.execute(ctx);
                    }
                }
                Phase::ExecWrite | Phase::ExecFormat if self.data_ready => {
                    if self.buf_pos < self.buf.len() {
                        self.buf[self.buf_pos] = v;
                        self.buf_pos += 1;
                    }
                    if self.buf_pos >= self.buf.len() {
                        if self.phase == Phase::ExecFormat {
                            self.format_done(ctx);
                        } else {
                            self.sector_done(true, ctx);
                        }
                    } else {
                        self.byte_ready(ctx);
                    }
                }
                _ => {}
            },
            2 => self.terminal_count(ctx),
            _ => {}
        }
    }
}

impl Device for Upd765 {
    fn on_signal(&mut self, input: u32, value: u32, ctx: &mut Ctx) {
        if input == 0 && value != 0 {
            self.terminal_count(ctx);
        } else if input == 1 && value != 0 {
            self.reset(ctx);
        } else if input == 2 {
            self.check_ready(ctx);
        }
    }
    fn reset(&mut self, ctx: &mut Ctx) {
        self.phase = Phase::Idle;
        self.result.clear();
        self.data_ready = false;
        for (i, d) in self.drives.iter_mut().enumerate() {
            d.empty = swap::after_reset(d.empty, self.id, i, ctx);
        }
        self.seek_status = vec![None; 4];
        self.set_int(false, ctx);
        self.dma = false;
        ctx.set_signal(self.drq_out, 0);
        if let Some(sig) = self.ready_in {
            self.ready_mask = ctx.signal(sig) as u8;
        }
        if self.polls {
            self.ready_seen = (0..4).fold(0u8, |m, i| m | (self.ready(i) as u8) << i);
            self.ready_pend = 0;
            self.drives.iter_mut().for_each(|d| d.ready_changed = false);
        }
    }
    fn io_regs(&self) -> u32 {
        4
    }
    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        if reg == 4 {
            // DMA acknowledge
            if self.phase != Phase::ExecRead || !self.data_ready {
                return 0xFF;
            }
            self.clear_byte(ctx);
            return self.reg_read(1, ctx);
        }
        match self.answers(reg, ctx) {
            Some(reg) => self.reg_read(reg, ctx),
            None => 0xFF,
        }
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        if reg == 4 {
            // DMA acknowledge
            if matches!(self.phase, Phase::ExecWrite | Phase::ExecFormat) && self.data_ready {
                self.clear_byte(ctx);
                self.reg_write(1, v, ctx);
            }
        } else if let Some(reg) = self.answers(reg, ctx) {
            self.reg_write(reg, v, ctx);
        }
    }
    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        match tag {
            EV_BYTE => self.signal_byte(ctx),
            EV_NEXT_SECTOR => {
                let write = self.phase == Phase::ExecWrite;
                self.advance(write, ctx);
            }
            t if t >= swap::EV_SWAP => {
                // the disk that was put in is in the drive now
                let ready = !self.polls;
                if let Some(d) = self.drives.get_mut((t - swap::EV_SWAP) as usize) {
                    d.empty = false;
                    d.ready_changed |= ready && !d.disks.is_empty();
                }
                self.check_ready(ctx);
            }
            _ => {}
        }
    }

    fn media_slots(&self) -> Vec<String> {
        (0..self.drives.len()).map(|i| format!("{}{}", self.prefix, i)).collect()
    }
    fn media_info(&self, slot: usize) -> MediaInfo {
        MediaInfo { kind: MediaKind::Floppy, label: format!("Drive {}", slot + 1), extensions: vec!["d88".into(), "d77".into(), "2d".into(), "dsk".into(), "fdi".into(), "hdm".into(), "img".into(), "xdf".into(), "dim".into()] }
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
        // with `polls` the change is found by `check_ready`
        self.drives[slot].ready_changed = !self.polls;
        self.check_ready(ctx);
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
        d.ready_changed = !self.polls;
        self.check_ready(ctx);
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
                d.ready_changed = !self.polls;
            }
            MediaCmd::WriteProtect(on) => {
                if let Some(x) = d.disks.get_mut(d.cur) {
                    x.write_protect = on;
                }
            }
            MediaCmd::WriteProtectAll(on) => d.disks.iter_mut().for_each(|x| x.write_protect = on),
            MediaCmd::NewBlank => {
                let mut x = (self.blank_disk)();
                x.dirty = true;
                if !d.disks.is_empty() {
                    d.empty = swap::begin(self.id, slot, ctx);
                }
                d.disks = vec![x];
                d.cur = 0;
                d.name = "(blank)".into();
                d.raw = false;
                d.ready_changed = !self.polls;
            }
            _ => return Err("not supported by a floppy drive".into()),
        }
        self.check_ready(ctx);
        Ok(())
    }
    /// "disk<n>": a disk is in drive n; "protect<n>": it is write-protected.
    fn query(&self, key: &str) -> Option<i64> {
        let (k, n) = key.split_at(key.len().saturating_sub(1));
        let d = self.drives.get(n.parse::<usize>().ok()?)?;
        match k {
            "disk" => Some(d.disk().is_some() as i64),
            "protect" => Some(d.disk().is_some_and(|x| x.write_protect) as i64),
            _ => None,
        }
    }
    fn debug_state(&self) -> String {
        format!(
            "phase={:?} cmd={:02X?} res={:02X?} pcn={:?}",
            self.phase,
            &self.cmd[..self.cmd_len.max(1)],
            self.result,
            self.drives.iter().map(|d| d.pcn).collect::<Vec<_>>()
        )
    }

    fn state(&mut self, s: &mut StateIo) {
        s.slice(&mut self.drives);
        s.f(&mut self.phase);
        s.f(&mut self.cmd);
        s.f(&mut self.cmd_len);
        s.f(&mut self.cmd_pos);
        s.f(&mut self.result);
        s.f(&mut self.res_pos);
        s.block(&mut self.buf);
        s.f(&mut self.buf_pos);
        s.f(&mut self.data_ready);
        s.f(&mut self.seek_status);
        s.f(&mut self.us);
        s.f(&mut self.hd);
        s.f(&mut self.c);
        s.f(&mut self.h);
        s.f(&mut self.r);
        s.f(&mut self.n);
        s.f(&mut self.eot);
        s.f(&mut self.st1);
        s.f(&mut self.st2);
        s.f(&mut self.sec_index);
        s.f(&mut self.diag_pos);
        s.f(&mut self.stop_after);
        s.f(&mut self.tc);
        s.f(&mut self.int);
        if self.dma_capable {
            s.f(&mut self.dma);
        }
        if self.ready_in.is_some() || (self.polls && (!s.loading() || s.left() > 0)) {
            s.f(&mut self.ready_seen);
            s.f(&mut self.ready_pend);
            s.f(&mut self.ready_mask);
        } else if self.polls {
            // a state saved before `poll_ready`: the disks in the drives are no news
            self.ready_seen = (0..4).fold(0u8, |m, i| m | (self.ready(i) as u8) << i);
            self.ready_pend = 0;
        }
    }
}

/// Track 0 of a standard 2HD disk is single density (26 sectors of 128 bytes), but
/// some tools write it in a D88 image as MFM like the rest. NEC's BIOS tells the two
/// apart by READ ID, and cannot read such a track as MFM (N = 0 is FM's alone).
fn fm_track0(d: &Disk, track: usize) -> bool {
    track == 0 && d.media == 0x20 && d.tracks.first().is_some_and(|t| t.sectors.len() == 26 && t.sectors.iter().all(|s| s.n == 0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::d88::Track;
    #[test]
    fn a_2hd_track_0_of_128_byte_sectors_is_fm() {
        let s = |n: u8| Sector { c: 0, h: 0, r: 1, n, density: 0, deleted: false, status: 0, rate: 0, data: vec![0; 128 << n] };
        let mut d = Disk::blank(0x20);
        d.tracks = vec![Track { sectors: vec![s(0); 26] }, Track { sectors: vec![s(1); 26] }];
        assert!(fm_track0(&d, 0) && !fm_track0(&d, 1));
        d.tracks[0].sectors[0] = s(1);
        assert!(!fm_track0(&d, 0));
        d.tracks[0].sectors = vec![s(0); 26];
        d.media = 0x00;
        assert!(!fm_track0(&d, 0));
    }
    fn sec(r: u8, fill: u8) -> Sector {
        Sector { c: 1, h: 0, r, n: 1, density: 0, deleted: false, status: 0, rate: 0, data: vec![fill; 256] }
    }
    #[test]
    fn raw_track_continues_into_next_id_field() {
        let secs = vec![sec(1, 0xAA), sec(2, 0xBB)];
        let raw = raw_track_from(&secs, 0, 4096, 32);
        assert_eq!(&raw[..256], &[0xAA; 256][..]);
        // data CRC (filler), gap 3, sync, then A1 A1 A1 FE and the next C H R N
        let gap = 256 + 2 + 32;
        assert!(raw[256..gap].iter().all(|&b| b == 0x4E));
        assert!(raw[gap..gap + 12].iter().all(|&b| b == 0));
        assert_eq!(&raw[gap + 12..gap + 20], &[0xA1, 0xA1, 0xA1, 0xFE, 1, 0, 2, 1]);
        // CRC filler + gap 2, sync, data mark, then sector 2's data
        let dam = gap + 20 + 24 + 12;
        assert_eq!(&raw[dam..dam + 4], &[0xA1, 0xA1, 0xA1, 0xFB]);
        assert_eq!(raw[dam + 4], 0xBB);
        assert_eq!(raw.len(), 4096);
    }
}

//! SASI bus and its hard disks (the target side): a Xebec-style controller per ID
//! with logical units (LUN 0 / 1) behind it, 256-byte blocks.
//!
//! This is not a device: a host adapter (the PC-9801-27 board, the X68000's SASI
//! ports) owns a `SasiBus`, drives its lines and lays its control lines out in its
//! own status register. The bus answers at once: a command runs as soon as its last
//! byte is written, and REQ is up whenever a target holds the bus.
//!
//! Host side:
//!   select(data)   the selection (SEL with the ID bits on the data bus): true when
//!                  a target answered (BSY); an ID with no drive does not answer
//!   bsy / req / cd / io / msg   the control lines
//!   read()         a byte from the target (data in, status, message: I/O = 1)
//!   write(v)       a byte to the target (command, data out: I/O = 0)
//!   reset()        the RST line
//!
//! Commands (6-byte CDB; byte 1 bits 7-5 the LUN, bits 4-0 and bytes 2-3 the block
//! address, byte 4 the block count, 0 = 256):
//!   00h TEST DRIVE READY, 01h RECALIBRATE, 03h REQUEST SENSE (4 bytes), 04h FORMAT
//!   DRIVE (every block E5h), 06h FORMAT TRACK (the track from the address: E5h),
//!   08h READ, 0Ah WRITE, 0Bh SEEK, 0Ch / C2h the drive's parameters (8 / 10 bytes
//!   out, kept for nothing), E0h / E4h the diagnostics.
//! Status 00h (good) or 02h (check condition: REQUEST SENSE tells); message 00h.
//! Sense codes: 00h none, 04h drive not ready (no disk in that LUN), 20h invalid
//! command, 21h illegal block address, 03h write fault (a write-protected disk);
//! bit 7 set when bytes 1-3 hold the block address.

use crate::hdimage::{BlankSpec, Geometry, HardDisk, HdFormat};
use emu_core::{state_enum, MediaCmd, MediaInfo, MediaKind, MediaStatus, StateIo};

pub const BLOCK: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Phase {
    #[default]
    Free,
    Command,
    DataIn,
    DataOut,
    Status,
    Message,
}

state_enum!(Phase {
    Phase::Free,
    Phase::Command,
    Phase::DataIn,
    Phase::DataOut,
    Phase::Status,
    Phase::Message,
});

pub const SENSE_NOT_READY: u8 = 0x04;
pub const SENSE_WRITE_FAULT: u8 = 0x03;
pub const SENSE_BAD_COMMAND: u8 = 0x20;
pub const SENSE_BAD_ADDRESS: u8 = 0x21;

/// One drive on the bus: an ID and a LUN, and the disk in it.
pub struct SasiUnit {
    pub id: u8,
    pub lun: u8,
    pub disk: Option<HardDisk>,
    pub name: String,
    pub activity: u64,
}

/// What the data-out phase's bytes are for.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Out {
    #[default]
    Discard,
    Write,
}

state_enum!(Out { Out::Discard, Out::Write });

pub struct SasiBus {
    pub units: Vec<SasiUnit>,
    /// the new disks a slot can make
    pub blanks: Vec<BlankSpec>,
    /// a raw image's geometry from its size
    pub raw_geometry: fn(usize) -> Option<Geometry>,
    phase: Phase,
    target: u8,
    cmd: [u8; 12],
    cmd_len: usize,
    cmd_pos: usize,
    buf: Vec<u8>,
    pos: usize,
    want: usize,
    out: Out,
    unit: usize,
    lba: u32,
    status: u8,
    /// the last error, per unit (REQUEST SENSE)
    sense: Vec<[u8; 4]>,
}

impl SasiBus {
    /// Drives at these (ID, LUN); a slot is a drive's index here.
    pub fn new(units: &[(u8, u8)], blanks: Vec<BlankSpec>, raw_geometry: fn(usize) -> Option<Geometry>) -> SasiBus {
        SasiBus {
            units: units.iter().map(|&(id, lun)| SasiUnit { id, lun, disk: None, name: String::new(), activity: 0 }).collect(),
            blanks,
            raw_geometry,
            phase: Phase::Free,
            target: 0,
            cmd: [0; 12],
            cmd_len: 6,
            cmd_pos: 0,
            buf: vec![],
            pos: 0,
            want: 0,
            out: Out::Discard,
            unit: 0,
            lba: 0,
            status: 0,
            sense: vec![[0; 4]; units.len()],
        }
    }

    // ------------------------------------------------------------ the lines

    pub fn phase(&self) -> Phase {
        self.phase
    }
    pub fn bsy(&self) -> bool {
        self.phase != Phase::Free
    }
    pub fn req(&self) -> bool {
        self.phase != Phase::Free
    }
    pub fn cd(&self) -> bool {
        matches!(self.phase, Phase::Command | Phase::Status | Phase::Message)
    }
    pub fn io(&self) -> bool {
        matches!(self.phase, Phase::DataIn | Phase::Status | Phase::Message)
    }
    pub fn msg(&self) -> bool {
        self.phase == Phase::Message
    }
    /// In a data phase (REQ for a data byte).
    pub fn data_phase(&self) -> bool {
        matches!(self.phase, Phase::DataIn | Phase::DataOut)
    }
    /// The target that holds the bus.
    pub fn target(&self) -> u8 {
        self.target
    }

    pub fn reset(&mut self) {
        self.phase = Phase::Free;
        self.buf.clear();
        self.pos = 0;
        self.cmd_pos = 0;
    }

    /// An ID answers when one of its LUNs has a disk.
    fn id_present(&self, id: u8) -> bool {
        self.units.iter().any(|u| u.id == id && u.disk.is_some())
    }

    /// The selection phase: `data` has the target's ID bit (and the initiator's).
    /// The lowest ID that answers takes the bus.
    pub fn select(&mut self, data: u8) -> bool {
        if self.phase != Phase::Free {
            return false;
        }
        for id in 0..8 {
            if data & (1 << id) != 0 && self.id_present(id) {
                self.target = id;
                self.phase = Phase::Command;
                self.cmd_pos = 0;
                self.cmd_len = 6;
                return true;
            }
        }
        false
    }

    /// A byte from the target (I/O = 1); FFh when it has none.
    pub fn read(&mut self) -> u8 {
        match self.phase {
            Phase::DataIn => {
                let v = self.buf.get(self.pos).copied().unwrap_or(0);
                self.pos += 1;
                if self.pos >= self.buf.len() {
                    self.buf.clear();
                    self.phase = Phase::Status;
                }
                v
            }
            Phase::Status => {
                self.phase = Phase::Message;
                self.status
            }
            Phase::Message => {
                self.phase = Phase::Free;
                0
            }
            _ => 0xFF,
        }
    }

    /// A byte to the target (I/O = 0).
    pub fn write(&mut self, v: u8) {
        match self.phase {
            Phase::Command => {
                if self.cmd_pos == 0 {
                    self.cmd_len = match v >> 5 {
                        1 | 2 => 10,
                        5 => 12,
                        _ => 6,
                    };
                }
                self.cmd[self.cmd_pos] = v;
                self.cmd_pos += 1;
                if self.cmd_pos >= self.cmd_len {
                    self.execute();
                }
            }
            Phase::DataOut => {
                self.buf.push(v);
                if self.buf.len() >= self.want {
                    self.data_out_done();
                }
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------ the target

    fn unit_index(&self, lun: u8) -> Option<usize> {
        self.units.iter().position(|u| u.id == self.target && u.lun == lun)
    }

    fn finish(&mut self, unit: Option<usize>, sense: u8, addr: Option<u32>) {
        if let Some(u) = unit {
            let a = addr.unwrap_or(0);
            let lun = self.units[u].lun;
            self.sense[u] = [sense | if addr.is_some() && sense != 0 { 0x80 } else { 0 }, (lun << 5) | ((a >> 16) as u8 & 0x1F), (a >> 8) as u8, a as u8];
        }
        self.status = if sense == 0 { 0x00 } else { 0x02 };
        self.phase = Phase::Status;
    }

    fn execute(&mut self) {
        let c = self.cmd;
        let lun = c[1] >> 5;
        let lba = ((c[1] as u32 & 0x1F) << 16) | ((c[2] as u32) << 8) | c[3] as u32;
        let blocks = if c[4] == 0 { 256 } else { c[4] as u32 };
        let unit = self.unit_index(lun);
        self.unit = unit.unwrap_or(0);
        self.lba = lba;
        // REQUEST SENSE answers for any LUN; the rest need a disk
        if c[0] == 0x03 {
            let s = unit.map(|u| self.sense[u]).unwrap_or([SENSE_NOT_READY, lun << 5, 0, 0]);
            if let Some(u) = unit {
                self.sense[u] = [0; 4];
            }
            self.buf = s.to_vec();
            self.pos = 0;
            self.status = 0;
            self.phase = Phase::DataIn;
            return;
        }
        let Some(u) = unit.filter(|&u| self.units[u].disk.is_some()) else {
            self.finish(unit, SENSE_NOT_READY, None);
            return;
        };
        self.units[u].activity += 1;
        let total = self.units[u].disk.as_ref().map(|d| d.total_sectors()).unwrap_or(0);
        let protected = self.units[u].disk.as_ref().is_some_and(|d| d.write_protect);
        match c[0] {
            0x00 | 0x01 | 0xE0 | 0xE4 => self.finish(Some(u), 0, None),
            0x0B => self.finish(Some(u), if lba < total { 0 } else { SENSE_BAD_ADDRESS }, Some(lba)),
            0x08 => {
                if lba + blocks > total {
                    self.finish(Some(u), SENSE_BAD_ADDRESS, Some(lba));
                    return;
                }
                let d = self.units[u].disk.as_ref().unwrap();
                let a = lba as usize * BLOCK;
                self.buf = d.data[a..a + blocks as usize * BLOCK].to_vec();
                self.pos = 0;
                self.status = 0;
                self.sense[u] = [0; 4];
                self.phase = Phase::DataIn;
            }
            0x0A => {
                if lba + blocks > total {
                    self.finish(Some(u), SENSE_BAD_ADDRESS, Some(lba));
                } else if protected {
                    self.finish(Some(u), SENSE_WRITE_FAULT, Some(lba));
                } else {
                    self.data_out(blocks as usize * BLOCK, Out::Write);
                }
            }
            0x04 | 0x06 => {
                if protected {
                    self.finish(Some(u), SENSE_WRITE_FAULT, None);
                    return;
                }
                let d = self.units[u].disk.as_mut().unwrap();
                let (from, n) = if c[0] == 0x04 {
                    (0, total)
                } else {
                    let spt = d.geometry.sectors;
                    if lba >= total {
                        self.finish(Some(u), SENSE_BAD_ADDRESS, Some(lba));
                        return;
                    }
                    let start = lba / spt * spt;
                    (start, spt.min(total - start))
                };
                let a = from as usize * BLOCK;
                d.data[a..a + n as usize * BLOCK].fill(0xE5);
                d.dirty = true;
                self.finish(Some(u), 0, None);
            }
            0x0C => self.data_out(8, Out::Discard),
            0xC2 => self.data_out(10, Out::Discard),
            _ => self.finish(Some(u), SENSE_BAD_COMMAND, None),
        }
    }

    fn data_out(&mut self, n: usize, out: Out) {
        self.buf.clear();
        self.want = n;
        self.out = out;
        self.status = 0;
        self.phase = Phase::DataOut;
    }

    fn data_out_done(&mut self) {
        let u = self.unit;
        if self.out == Out::Write {
            if let Some(d) = self.units[u].disk.as_mut() {
                let a = self.lba as usize * BLOCK;
                d.data[a..a + self.buf.len()].copy_from_slice(&self.buf);
                d.dirty = true;
            }
        }
        self.buf.clear();
        self.sense[u] = [0; 4];
        self.status = 0;
        self.phase = Phase::Status;
    }

    // ------------------------------------------------------------ media

    pub fn slot_names(&self, prefix: &str) -> Vec<String> {
        (0..self.units.len()).map(|i| format!("{}{}", prefix, i)).collect()
    }

    /// `extensions`: the first is the format a new disk is saved in.
    pub fn media_info(&self, slot: usize, extensions: &[&str]) -> MediaInfo {
        MediaInfo { kind: MediaKind::HardDisk, label: format!("Hard disk {}", slot + 1), extensions: extensions.iter().map(|e| e.to_string()).collect() }
    }

    pub fn disk(&self, slot: usize) -> Option<&HardDisk> {
        self.units.get(slot)?.disk.as_ref()
    }

    pub fn media_insert(&mut self, slot: usize, data: Vec<u8>, name: &str) -> Result<(), String> {
        let guess = self.raw_geometry;
        let d = HardDisk::load(&data, name, &|n| guess(n))?;
        if d.geometry.sector_size as usize != BLOCK {
            return Err(format!("{} bytes a sector: a SASI disk has 256-byte sectors", d.geometry.sector_size));
        }
        let u = self.units.get_mut(slot).ok_or("no such drive")?;
        u.disk = Some(d);
        u.name = name.to_string();
        Ok(())
    }

    pub fn media_eject(&mut self, slot: usize) -> Option<Vec<u8>> {
        let u = self.units.get_mut(slot)?;
        let d = u.disk.take()?;
        u.name.clear();
        d.dirty.then(|| d.to_bytes())
    }

    pub fn media_save(&self, slot: usize) -> Option<Vec<u8>> {
        Some(self.disk(slot)?.to_bytes())
    }

    pub fn media_saved(&mut self, slot: usize) {
        if let Some(d) = self.units.get_mut(slot).and_then(|u| u.disk.as_mut()) {
            d.dirty = false;
        }
    }

    pub fn media_status(&self, slot: usize) -> MediaStatus {
        let Some(u) = self.units.get(slot) else { return MediaStatus::default() };
        MediaStatus {
            loaded: u.disk.is_some(),
            name: u.name.clone(),
            images: vec![],
            current_image: 0,
            modified: u.disk.as_ref().is_some_and(|d| d.dirty),
            write_protected: u.disk.as_ref().is_some_and(|d| d.write_protect),
            activity: u.activity,
            tape: None,
        }
    }

    pub fn blank_sizes(&self) -> Vec<u32> {
        self.blanks.iter().map(|b| b.mb).collect()
    }

    pub fn media_command(&mut self, slot: usize, cmd: MediaCmd) -> Result<(), String> {
        let blanks = self.blanks.clone();
        let u = self.units.get_mut(slot).ok_or("no such drive")?;
        match cmd {
            MediaCmd::WriteProtect(on) => {
                if let Some(d) = u.disk.as_mut() {
                    d.write_protect = on;
                }
                Ok(())
            }
            MediaCmd::NewHardDisk(mb) => {
                let spec = blanks.iter().find(|b| b.mb == mb).ok_or_else(|| format!("no {}MB disk for this drive", mb))?;
                u.disk = Some(HardDisk::blank(spec));
                u.name = format!("(new {}MB)", mb);
                Ok(())
            }
            MediaCmd::NewBlank => {
                let spec = blanks.first().ok_or("no new disks for this drive")?;
                u.disk = Some(HardDisk::blank(spec));
                u.name = format!("(new {}MB)", spec.mb);
                Ok(())
            }
            _ => Err("not supported by a hard disk drive".into()),
        }
    }

    /// The bus's own state (the disks are media, which a snapshot does not carry).
    pub fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.phase);
        s.f(&mut self.target);
        s.f(&mut self.cmd);
        s.f(&mut self.cmd_len);
        s.f(&mut self.cmd_pos);
        s.block(&mut self.buf);
        s.f(&mut self.pos);
        s.f(&mut self.want);
        s.f(&mut self.out);
        s.f(&mut self.unit);
        s.f(&mut self.lba);
        s.f(&mut self.status);
        for x in self.sense.iter_mut() {
            s.f(x);
        }
        for u in self.units.iter_mut() {
            s.f(&mut u.activity);
        }
    }
}

/// The format a new disk is written in, by the save extension.
pub fn format_for(ext: &str) -> HdFormat {
    match ext {
        "hdi" => HdFormat::Hdi,
        "nhd" => HdFormat::Nhd,
        "thd" => HdFormat::Thd,
        _ => HdFormat::Raw,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bus() -> SasiBus {
        let g = Geometry::new(10, 2, 33, 256);
        let mut b = SasiBus::new(&[(0, 0), (0, 1)], vec![BlankSpec { mb: 1, geometry: g, format: HdFormat::Raw }], |_| None);
        b.media_command(0, MediaCmd::NewHardDisk(1)).unwrap();
        b
    }

    fn command(b: &mut SasiBus, c: &[u8]) {
        assert!(b.select(0x01));
        assert!(b.bsy() && b.cd() && !b.io());
        for &x in c {
            b.write(x);
        }
    }

    fn status(b: &mut SasiBus) -> u8 {
        assert_eq!(b.phase(), Phase::Status);
        let s = b.read();
        assert!(b.msg());
        assert_eq!(b.read(), 0);
        assert!(!b.bsy());
        s
    }

    #[test]
    fn write_then_read_a_block() {
        let mut b = bus();
        command(&mut b, &[0x0A, 0, 0, 5, 1, 0]);
        assert!(b.data_phase() && !b.io());
        for i in 0..256 {
            b.write(i as u8);
        }
        assert_eq!(status(&mut b), 0);
        command(&mut b, &[0x08, 0, 0, 5, 1, 0]);
        assert!(b.data_phase() && b.io());
        let v: Vec<u8> = (0..256).map(|_| b.read()).collect();
        assert_eq!(v, (0..256).map(|i| i as u8).collect::<Vec<_>>());
        assert_eq!(status(&mut b), 0);
        assert!(b.disk(0).unwrap().dirty);
    }

    #[test]
    fn errors_go_through_request_sense() {
        let mut b = bus();
        // past the end
        command(&mut b, &[0x08, 0, 0x02, 0x94, 1, 0]);
        assert_eq!(status(&mut b), 2);
        command(&mut b, &[0x03, 0, 0, 0, 4, 0]);
        let s: Vec<u8> = (0..4).map(|_| b.read()).collect();
        assert_eq!(s, vec![0x80 | SENSE_BAD_ADDRESS, 0, 0x02, 0x94]);
        assert_eq!(status(&mut b), 0);
        // LUN 1 has no disk
        command(&mut b, &[0x00, 0x20, 0, 0, 0, 0]);
        assert_eq!(status(&mut b), 2);
        command(&mut b, &[0x03, 0x20, 0, 0, 4, 0]);
        assert_eq!(b.read(), SENSE_NOT_READY);
    }

    #[test]
    fn an_id_without_disks_does_not_answer() {
        let mut b = bus();
        assert!(!b.select(0x02));
        b.media_eject(0);
        assert!(!b.select(0x01));
    }
}

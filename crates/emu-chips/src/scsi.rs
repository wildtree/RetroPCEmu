//! SCSI bus and its hard disks (the target side): one direct-access disk per ID,
//! logical unit 0, 512-byte blocks (or the image's own sector size).
//!
//! This is not a device: a host adapter (an MB89352 SPC, `mb89352`) owns a
//! `ScsiBus`, drives the selection and the REQ / ACK handshake and shows the bus
//! lines in its own registers. The bus answers at once: a command runs as soon as
//! its last byte is written, and REQ is up whenever a target holds the bus.
//!
//! Host side:
//!   select(id, atn)  the selection of target `id` (ATN: it starts with message
//!                    out): true when a disk is there (BSY)
//!   bsy / req / msg / cd / io   the lines;  phase()  the information phase
//!   read()           a byte from the target (data in, status, message in)
//!   write(v)         a byte to the target (message out, command, data out)
//!   reset()          the RST line
//!
//! Commands: 00h TEST UNIT READY, 01h REZERO UNIT, 03h REQUEST SENSE (extended
//! sense, 4 bytes when the length is 0), 04h FORMAT UNIT (the blocks are left as
//! they are), 07h REASSIGN BLOCKS, 08h / 28h READ (6) / (10), 0Ah / 2Ah WRITE,
//! 0Bh / 2Bh SEEK, 12h INQUIRY, 15h / 55h MODE SELECT, 1Ah / 5Ah MODE SENSE (the
//! block descriptor, pages 01h, 03h, 04h, 08h), 1Bh START STOP UNIT, 1Eh PREVENT /
//! ALLOW MEDIUM REMOVAL, 25h READ CAPACITY, 2Fh VERIFY (10), 35h SYNCHRONIZE
//! CACHE, 2Eh WRITE AND VERIFY, 37h READ DEFECT DATA (none). Status 00h good or 02h check condition (REQUEST SENSE tells why); then
//! the message COMMAND COMPLETE (00h) and the bus is free.
//!
//! `nec`: the disks are as NEC's PC-9801-55 wants them. INQUIRY says NEC, and MODE
//! SENSE gives pages 01h (8 bytes), 03h and 04h with the shape of the image (heads as
//! tracks per zone; 8 heads and 32 sectors when it has none).

use crate::hdimage::{BlankSpec, Geometry, HardDisk, HdFormat};
use emu_core::{state_enum, MediaCmd, MediaInfo, MediaKind, MediaStatus, StateIo};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Phase {
    #[default]
    Free,
    MsgOut,
    Command,
    DataIn,
    DataOut,
    Status,
    MsgIn,
}

state_enum!(Phase {
    Phase::Free,
    Phase::MsgOut,
    Phase::Command,
    Phase::DataIn,
    Phase::DataOut,
    Phase::Status,
    Phase::MsgIn,
});

impl Phase {
    /// The phase as MSG / C/D / I/O (bits 2-0), as SPCs show and compare it.
    pub fn bits(self) -> u8 {
        match self {
            Phase::Free | Phase::DataOut => 0,
            Phase::DataIn => 1,
            Phase::Command => 2,
            Phase::Status => 3,
            Phase::MsgOut => 6,
            Phase::MsgIn => 7,
        }
    }
}

// sense keys and additional sense codes
const KEY_NOT_READY: u8 = 0x02;
const KEY_ILLEGAL: u8 = 0x05;
const KEY_UNIT_ATTENTION: u8 = 0x06;
const KEY_PROTECT: u8 = 0x07;
const ASC_NO_MEDIUM: u8 = 0x3A;
const ASC_BAD_OPCODE: u8 = 0x20;
const ASC_BAD_LBA: u8 = 0x21;
const ASC_BAD_FIELD: u8 = 0x24;
const ASC_BAD_LUN: u8 = 0x25;
const ASC_PROTECTED: u8 = 0x27;
const ASC_CHANGED: u8 = 0x28;

/// One target: a disk drive at an ID.
pub struct ScsiTarget {
    pub disk: Option<HardDisk>,
    pub name: String,
    pub activity: u64,
    /// key, ASC, and the information field (an LBA) for REQUEST SENSE
    sense: (u8, u8, u32),
    /// a disk was put in: the next command but INQUIRY / REQUEST SENSE fails once
    attention: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Out {
    #[default]
    Discard,
    Write,
}

state_enum!(Out { Out::Discard, Out::Write });

pub struct ScsiBus {
    pub targets: Vec<ScsiTarget>,
    /// the new disks a slot can make
    pub blanks: Vec<BlankSpec>,
    /// disks for a PC-9801 (see above)
    pub nec: bool,
    phase: Phase,
    target: u8,
    lun: u8,
    cmd: [u8; 16],
    cmd_len: usize,
    cmd_pos: usize,
    buf: Vec<u8>,
    pos: usize,
    want: usize,
    out: Out,
    lba: u32,
    status: u8,
    message: u8,
}

fn cdb_len(op: u8) -> usize {
    match op >> 5 {
        1 | 2 => 10,
        4 => 16,
        5 => 12,
        _ => 6,
    }
}

impl ScsiBus {
    /// `ids` targets, ID 0 to ids - 1; slot n is ID n.
    pub fn new(ids: usize, blanks: Vec<BlankSpec>) -> ScsiBus {
        ScsiBus {
            targets: (0..ids).map(|_| ScsiTarget { disk: None, name: String::new(), activity: 0, sense: (0, 0, 0), attention: false }).collect(),
            blanks,
            nec: false,
            phase: Phase::Free,
            target: 0,
            lun: 0,
            cmd: [0; 16],
            cmd_len: 6,
            cmd_pos: 0,
            buf: vec![],
            pos: 0,
            want: 0,
            out: Out::Discard,
            lba: 0,
            status: 0,
            message: 0,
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
    pub fn msg(&self) -> bool {
        matches!(self.phase, Phase::MsgIn | Phase::MsgOut)
    }
    pub fn cd(&self) -> bool {
        matches!(self.phase, Phase::Command | Phase::Status | Phase::MsgIn | Phase::MsgOut)
    }
    pub fn io(&self) -> bool {
        matches!(self.phase, Phase::DataIn | Phase::Status | Phase::MsgIn)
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

    /// Select target `id`; with ATN it takes a message first.
    pub fn select(&mut self, id: u8, atn: bool) -> bool {
        if self.phase != Phase::Free || !self.targets.get(id as usize).is_some_and(|t| t.disk.is_some()) {
            return false;
        }
        self.target = id;
        self.lun = 0;
        self.cmd_pos = 0;
        self.phase = if atn { Phase::MsgOut } else { Phase::Command };
        true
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
                self.phase = Phase::MsgIn;
                self.status
            }
            Phase::MsgIn => {
                self.phase = Phase::Free;
                self.message
            }
            _ => 0xFF,
        }
    }

    /// A byte to the target (I/O = 0).
    pub fn write(&mut self, v: u8) {
        match self.phase {
            Phase::MsgOut => {
                // IDENTIFY picks the logical unit; the rest are taken and dropped
                if v & 0x80 != 0 {
                    self.lun = v & 7;
                }
                self.phase = Phase::Command;
            }
            Phase::Command => {
                if self.cmd_pos == 0 {
                    self.cmd_len = cdb_len(v);
                }
                self.cmd[self.cmd_pos] = v;
                self.cmd_pos += 1;
                if self.cmd_pos >= self.cmd_len {
                    self.cmd_pos = 0;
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

    fn good(&mut self) {
        self.status = 0;
        self.message = 0;
        self.phase = Phase::Status;
    }

    fn check(&mut self, key: u8, asc: u8, info: u32) {
        let t = &mut self.targets[self.target as usize];
        t.sense = (key, asc, info);
        self.status = 0x02;
        self.message = 0;
        self.phase = Phase::Status;
    }

    fn data_in(&mut self, v: Vec<u8>) {
        if v.is_empty() {
            self.good();
            return;
        }
        self.buf = v;
        self.pos = 0;
        self.status = 0;
        self.message = 0;
        self.phase = Phase::DataIn;
    }

    fn data_out(&mut self, n: usize, out: Out) {
        if n == 0 {
            self.good();
            return;
        }
        self.buf.clear();
        self.want = n;
        self.out = out;
        self.status = 0;
        self.message = 0;
        self.phase = Phase::DataOut;
    }

    fn data_out_done(&mut self) {
        if self.out == Out::Write {
            if let Some(d) = self.targets[self.target as usize].disk.as_mut() {
                let a = self.lba as usize * d.geometry.sector_size as usize;
                let n = self.buf.len().min(d.data.len().saturating_sub(a));
                d.data[a..a + n].copy_from_slice(&self.buf[..n]);
                d.dirty = true;
            }
        }
        self.buf.clear();
        self.good();
    }

    fn inquiry(&self, lun_ok: bool) -> Vec<u8> {
        let mut v = vec![0u8; 36];
        v[0] = if lun_ok { 0x00 } else { 0x7F };
        v[2] = 0x02; // SCSI-2
        v[3] = 0x02;
        v[4] = 31;
        v[8..16].copy_from_slice(if self.nec { b"NEC     " } else { b"RETROPC " });
        v[16..32].copy_from_slice(b"HARD DISK       ");
        v[32..36].copy_from_slice(b"1.00");
        v
    }

    fn mode_sense(&self, d: &HardDisk, page: u8, ten: bool) -> Vec<u8> {
        let blocks = d.total_sectors();
        let bs = d.geometry.sector_size;
        // (heads, sectors a track), as pages 03h and 04h tell them
        let (heads, spt) = match d.geometry {
            g if self.nec && g.heads * g.sectors > 1 => (g.heads, g.sectors),
            _ => (8u32, 32u32),
        };
        let mut pages = vec![];
        let want = |p: u8| page == p || page == 0x3F;
        if want(0x01) {
            let n = if self.nec { 6 } else { 10 };
            pages.extend_from_slice(&[0x01, n]);
            pages.resize(pages.len() + n as usize, 0);
        }
        if want(0x03) {
            let mut p = vec![0u8; 24];
            p[0] = 0x03;
            p[1] = 0x16;
            if self.nec {
                p[2..4].copy_from_slice(&(heads as u16).to_be_bytes()); // tracks per zone
            }
            p[10..12].copy_from_slice(&(spt as u16).to_be_bytes());
            p[12..14].copy_from_slice(&(bs as u16).to_be_bytes());
            p[20] = 0x40; // hard sectors
            pages.extend_from_slice(&p);
        }
        if want(0x04) {
            let cyl = if self.nec { blocks / (heads * spt) } else { blocks.div_ceil(heads * spt) };
            let mut p = vec![0u8; 24];
            p[0] = 0x04;
            p[1] = 0x16;
            p[2..5].copy_from_slice(&cyl.to_be_bytes()[1..]);
            p[5] = heads as u8;
            p[20..22].copy_from_slice(&3600u16.to_be_bytes());
            pages.extend_from_slice(&p);
        }
        if want(0x08) {
            pages.extend_from_slice(&[0x08, 0x0A, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        }
        let wp = if d.write_protect { 0x80 } else { 0 };
        let mut desc = vec![0u8; 8];
        desc[1..4].copy_from_slice(&blocks.min(0xFF_FFFF).to_be_bytes()[1..]);
        desc[5..8].copy_from_slice(&bs.to_be_bytes()[1..]);
        let mut v = if ten {
            let n = 6 + 8 + pages.len();
            vec![(n >> 8) as u8, n as u8, 0, wp, 0, 0, 0, 8]
        } else {
            vec![(3 + 8 + pages.len()) as u8, 0, wp, 8]
        };
        v.extend_from_slice(&desc);
        v.extend_from_slice(&pages);
        v
    }

    fn execute(&mut self) {
        let c = self.cmd;
        let op = c[0];
        let t = self.target as usize;
        // the LUN from IDENTIFY, or from the CDB's byte 1
        let lun = if self.lun != 0 { self.lun } else { c[1] >> 5 };
        let ten = op >> 5 != 0;
        let alloc = if ten { u16::from_be_bytes([c[7], c[8]]) as usize } else { c[4] as usize };
        if op == 0x03 {
            let (key, asc, info) = std::mem::take(&mut self.targets[t].sense);
            let mut v = vec![0u8; 18];
            v[0] = if info != 0 { 0xF0 } else { 0x70 };
            v[2] = key;
            v[3..7].copy_from_slice(&info.to_be_bytes());
            v[7] = 10;
            v[12] = asc;
            v.truncate(if c[4] == 0 { 4 } else { c[4] as usize });
            self.data_in(v);
            return;
        }
        if op == 0x12 {
            let mut v = self.inquiry(lun == 0);
            v.truncate(alloc);
            self.data_in(v);
            return;
        }
        if lun != 0 {
            self.check(KEY_ILLEGAL, ASC_BAD_LUN, 0);
            return;
        }
        if self.targets[t].disk.is_none() {
            self.check(KEY_NOT_READY, ASC_NO_MEDIUM, 0);
            return;
        }
        if self.targets[t].attention {
            self.targets[t].attention = false;
            self.check(KEY_UNIT_ATTENTION, ASC_CHANGED, 0);
            return;
        }
        self.targets[t].activity += 1;
        let d = self.targets[t].disk.as_ref().unwrap();
        let total = d.total_sectors();
        let bs = d.geometry.sector_size as usize;
        let protected = d.write_protect;
        let (lba, blocks) = match op {
            0x08 | 0x0A | 0x0B => (((c[1] as u32 & 0x1F) << 16) | ((c[2] as u32) << 8) | c[3] as u32, if c[4] == 0 { 256 } else { c[4] as u32 }),
            _ => (u32::from_be_bytes([c[2], c[3], c[4], c[5]]), u16::from_be_bytes([c[7], c[8]]) as u32),
        };
        match op {
            0x00 | 0x01 | 0x1B | 0x1E | 0x35 => self.good(),
            // FORMAT UNIT: a defect list header with FmtData
            0x04 => self.data_out(if c[1] & 0x10 != 0 { 4 } else { 0 }, Out::Discard),
            0x0B | 0x2B => {
                if lba < total {
                    self.good()
                } else {
                    self.check(KEY_ILLEGAL, ASC_BAD_LBA, lba)
                }
            }
            0x08 | 0x28 => {
                if lba as u64 + blocks as u64 > total as u64 {
                    self.check(KEY_ILLEGAL, ASC_BAD_LBA, lba);
                    return;
                }
                let a = lba as usize * bs;
                let v = d.data[a..a + blocks as usize * bs].to_vec();
                self.data_in(v);
            }
            0x0A | 0x2A | 0x2E | 0x2F => {
                if lba as u64 + blocks as u64 > total as u64 {
                    self.check(KEY_ILLEGAL, ASC_BAD_LBA, lba);
                } else if op == 0x2F {
                    // VERIFY: with BytChk the data comes, to be compared (and taken)
                    let n = if c[1] & 2 != 0 { blocks as usize * bs } else { 0 };
                    self.data_out(n, Out::Discard);
                } else if protected {
                    self.check(KEY_PROTECT, ASC_PROTECTED, 0);
                } else {
                    self.lba = lba;
                    self.data_out(blocks as usize * bs, Out::Write);
                }
            }
            // READ DEFECT DATA: the header alone, an empty list
            0x37 => {
                let mut v = vec![0, c[2] & 0x1F, 0, 0];
                v.truncate(alloc);
                self.data_in(v);
            }
            0x07 => self.data_out(4, Out::Discard),
            0x15 | 0x55 => {
                let n = if op == 0x15 { c[4] as usize } else { u16::from_be_bytes([c[7], c[8]]) as usize };
                self.data_out(n, Out::Discard);
            }
            0x1A | 0x5A => {
                let page = c[2] & 0x3F;
                let v = self.mode_sense(d, page, op == 0x5A);
                if v.len() <= if op == 0x5A { 8 } else { 4 } + 8 && page != 0 && page != 0x3F {
                    self.check(KEY_ILLEGAL, ASC_BAD_FIELD, 0);
                    return;
                }
                let mut v = v;
                v.truncate(alloc);
                self.data_in(v);
            }
            0x25 => {
                let mut v = (total.saturating_sub(1)).to_be_bytes().to_vec();
                v.extend_from_slice(&(bs as u32).to_be_bytes());
                self.data_in(v);
            }
            _ => self.check(KEY_ILLEGAL, ASC_BAD_OPCODE, 0),
        }
    }

    // ------------------------------------------------------------ media

    pub fn slot_names(&self, prefix: &str) -> Vec<String> {
        (0..self.targets.len()).map(|i| format!("{}{}", prefix, i)).collect()
    }

    /// `extensions`: the first is the format a new disk is saved in.
    pub fn media_info(&self, slot: usize, extensions: &[&str]) -> MediaInfo {
        MediaInfo { kind: MediaKind::HardDisk, label: format!("SCSI ID {}", slot), extensions: extensions.iter().map(|e| e.to_string()).collect() }
    }

    pub fn disk(&self, slot: usize) -> Option<&HardDisk> {
        self.targets.get(slot)?.disk.as_ref()
    }

    pub fn media_insert(&mut self, slot: usize, data: Vec<u8>, name: &str) -> Result<(), String> {
        let d = HardDisk::load(&data, name, &raw_geometry)?;
        if !matches!(d.geometry.sector_size, 256 | 512 | 1024 | 2048) {
            return Err(format!("{} bytes a sector: not a SCSI disk's block", d.geometry.sector_size));
        }
        let t = self.targets.get_mut(slot).ok_or("no such drive")?;
        t.disk = Some(d);
        t.name = name.to_string();
        t.attention = true;
        Ok(())
    }

    pub fn media_eject(&mut self, slot: usize) -> Option<Vec<u8>> {
        let t = self.targets.get_mut(slot)?;
        let d = t.disk.take()?;
        t.name.clear();
        d.dirty.then(|| d.to_bytes())
    }

    pub fn media_save(&self, slot: usize) -> Option<Vec<u8>> {
        Some(self.disk(slot)?.to_bytes())
    }

    pub fn media_saved(&mut self, slot: usize) {
        if let Some(d) = self.targets.get_mut(slot).and_then(|t| t.disk.as_mut()) {
            d.dirty = false;
        }
    }

    pub fn media_status(&self, slot: usize) -> MediaStatus {
        let Some(t) = self.targets.get(slot) else { return MediaStatus::default() };
        MediaStatus {
            loaded: t.disk.is_some(),
            name: t.name.clone(),
            images: vec![],
            current_image: 0,
            modified: t.disk.as_ref().is_some_and(|d| d.dirty),
            write_protected: t.disk.as_ref().is_some_and(|d| d.write_protect),
            activity: t.activity,
            tape: None,
        }
    }

    pub fn blank_sizes(&self) -> Vec<u32> {
        self.blanks.iter().map(|b| b.mb).collect()
    }

    pub fn media_command(&mut self, slot: usize, cmd: MediaCmd) -> Result<(), String> {
        let blanks = self.blanks.clone();
        let t = self.targets.get_mut(slot).ok_or("no such drive")?;
        let spec = match cmd {
            MediaCmd::WriteProtect(on) => {
                if let Some(d) = t.disk.as_mut() {
                    d.write_protect = on;
                }
                return Ok(());
            }
            MediaCmd::NewHardDisk(mb) => *blanks.iter().find(|b| b.mb == mb).ok_or_else(|| format!("no {}MB disk for this drive", mb))?,
            MediaCmd::NewBlank => *blanks.first().ok_or("no new disks for this drive")?,
            _ => return Err("not supported by a hard disk drive".into()),
        };
        t.disk = Some(HardDisk::blank(&spec));
        t.name = format!("(new {}MB)", spec.mb);
        t.attention = true;
        Ok(())
    }

    /// The bus's own state (the disks are media, which a snapshot does not carry).
    pub fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.phase);
        s.f(&mut self.target);
        s.f(&mut self.lun);
        s.f(&mut self.cmd);
        s.f(&mut self.cmd_len);
        s.f(&mut self.cmd_pos);
        s.block(&mut self.buf);
        s.f(&mut self.pos);
        s.f(&mut self.want);
        s.f(&mut self.out);
        s.f(&mut self.lba);
        s.f(&mut self.status);
        s.f(&mut self.message);
        for t in self.targets.iter_mut() {
            s.f(&mut t.sense.0);
            s.f(&mut t.sense.1);
            s.f(&mut t.sense.2);
            s.f(&mut t.attention);
            s.f(&mut t.activity);
        }
    }
}

/// A raw image (the blocks alone, as XM6's HDS): 512-byte blocks.
pub fn raw_geometry(n: usize) -> Option<Geometry> {
    (n > 0 && n % 512 == 0).then(|| Geometry::new((n / 512) as u32, 1, 1, 512))
}

/// A new disk of `mb` megabytes: raw 512-byte blocks.
pub fn blank(mb: u32) -> BlankSpec {
    BlankSpec { mb, geometry: Geometry::new(mb * 2048, 1, 1, 512), format: HdFormat::Raw }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bus() -> ScsiBus {
        let mut b = ScsiBus::new(8, vec![blank(1)]);
        b.media_command(2, MediaCmd::NewHardDisk(1)).unwrap();
        b
    }

    fn command(b: &mut ScsiBus, id: u8, c: &[u8]) {
        assert!(b.select(id, false));
        assert_eq!(b.phase(), Phase::Command);
        for &x in c {
            b.write(x);
        }
    }

    fn status(b: &mut ScsiBus) -> u8 {
        assert_eq!(b.phase(), Phase::Status);
        let s = b.read();
        assert_eq!(b.phase(), Phase::MsgIn);
        assert_eq!(b.read(), 0);
        assert!(!b.bsy());
        s
    }

    #[test]
    fn a_new_disk_reports_unit_attention_once() {
        let mut b = bus();
        command(&mut b, 2, &[0, 0, 0, 0, 0, 0]);
        assert_eq!(status(&mut b), 2);
        command(&mut b, 2, &[0x03, 0, 0, 0, 18, 0]);
        let s: Vec<u8> = (0..18).map(|_| b.read()).collect();
        assert_eq!((s[0], s[2], s[12]), (0x70, KEY_UNIT_ATTENTION, ASC_CHANGED));
        assert_eq!(status(&mut b), 0);
        command(&mut b, 2, &[0, 0, 0, 0, 0, 0]);
        assert_eq!(status(&mut b), 0);
    }

    #[test]
    fn write_then_read_and_the_capacity() {
        let mut b = bus();
        command(&mut b, 2, &[0, 0, 0, 0, 0, 0]);
        status(&mut b);
        command(&mut b, 2, &[0x2A, 0, 0, 0, 0, 7, 0, 0, 1, 0]);
        assert_eq!(b.phase(), Phase::DataOut);
        for i in 0..512 {
            b.write(i as u8);
        }
        assert_eq!(status(&mut b), 0);
        command(&mut b, 2, &[0x08, 0, 0, 7, 1, 0]);
        assert!(b.io() && !b.cd());
        let v: Vec<u8> = (0..512).map(|_| b.read()).collect();
        assert_eq!(v, (0..512).map(|i| i as u8).collect::<Vec<_>>());
        assert_eq!(status(&mut b), 0);
        command(&mut b, 2, &[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let v: Vec<u8> = (0..8).map(|_| b.read()).collect();
        assert_eq!(v, vec![0, 0, 0x07, 0xFF, 0, 0, 2, 0]);
        assert_eq!(status(&mut b), 0);
    }

    #[test]
    fn nobody_answers_at_an_empty_id_and_atn_takes_identify() {
        let mut b = bus();
        assert!(!b.select(3, false));
        assert!(b.select(2, true));
        assert_eq!(b.phase(), Phase::MsgOut);
        b.write(0x80);
        assert_eq!(b.phase(), Phase::Command);
        for x in [0x12, 0, 0, 0, 36, 0] {
            b.write(x);
        }
        let v: Vec<u8> = (0..36).map(|_| b.read()).collect();
        assert_eq!(v[0], 0);
        assert_eq!(&v[8..15], b"RETROPC");
        assert_eq!(status(&mut b), 0);
    }
}

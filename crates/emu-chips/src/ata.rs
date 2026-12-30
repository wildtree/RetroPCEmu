//! An ATA (IDE) bus with up to two hard disks: the register file the host sees, for
//! any interface that puts it on its ports.
//!
//! Commands: RECALIBRATE, READ / WRITE SECTORS (also LONG), VERIFY, READ / WRITE
//! MULTIPLE, SET MULTIPLE, FORMAT TRACK, SEEK, DIAGNOSTIC, INITIALIZE DRIVE PARAMETERS,
//! IDENTIFY, SET FEATURES, READ / WRITE BUFFER, the power modes, FLUSH CACHE. Cylinder /
//! head / sector (in the shape INITIALIZE DRIVE PARAMETERS gives) and LBA. No DMA. 512
//! bytes a sector.
//!
//! The owner calls `read` / `write` (registers 0-7), `data_read` / `data_write` (words)
//! and `control` / `alt_status`. A command that takes time leaves a delay in `take_delay`:
//! the owner calls `tick` when it is over. `irq` is the interrupt line.

use crate::hdimage::{BlankSpec, Geometry, HardDisk};
use emu_core::{MediaCmd, MediaInfo, MediaKind, MediaStatus, StateIo, Time, US};

pub const SECTOR: usize = 512;
/// The most sectors READ / WRITE MULTIPLE move at once.
const MAX_MULT: u8 = 16;

// status
const BSY: u8 = 0x80;
const DRDY: u8 = 0x40;
const DWF: u8 = 0x20;
const DSC: u8 = 0x10;
const DRQ: u8 = 0x08;
const ERR: u8 = 0x01;
// error
const IDNF: u8 = 0x10;
const ABRT: u8 = 0x04;
// device control
const SRST: u8 = 0x04;
const NIEN: u8 = 0x02;
// drive / head
const LBA: u8 = 0x40;
const SLAVE: u8 = 0x10;

struct Unit {
    disk: Option<HardDisk>,
    name: String,
    /// counts the accesses (the drive's lamp)
    activity: u64,
    /// the shape INITIALIZE DRIVE PARAMETERS gave: heads, sectors
    heads: u32,
    spt: u32,
    /// SET MULTIPLE (0: not set)
    mult: u8,
    standby: bool,
}

/// What `tick` goes on with.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
enum Next {
    None = 0,
    /// the next block of a read into the buffer
    Read,
    /// the buffer, just filled by the host, to the disk
    Write,
    /// no data: the command is over
    Done,
    /// the buffer to the host (IDENTIFY, READ BUFFER)
    Give,
    Reset,
}

impl Next {
    fn from(v: u8) -> Next {
        [Next::None, Next::Read, Next::Write, Next::Done, Next::Give, Next::Reset][(v as usize).min(5)]
    }
}

pub struct AtaBus {
    units: Vec<Unit>,
    pub blanks: Vec<BlankSpec>,
    raw_geometry: fn(usize) -> Option<Geometry>,
    // the registers
    feature: u8,
    error: u8,
    count: u8,
    sector: u8,
    cyl: u16,
    drive: u8,
    status: u8,
    ctrl: u8,
    irq: bool,
    cmd: u8,
    next: Next,
    delay: Option<Time>,
    /// sectors the command still has to move, and those of the block in the buffer
    left: u32,
    block: u32,
    lba: u32,
    /// where the heads are
    at: u32,
    buf: Vec<u8>,
    pos: usize,
}

impl AtaBus {
    /// `drives`: 1 or 2. `raw_geometry` gives a raw image its shape from its size.
    pub fn new(drives: usize, blanks: Vec<BlankSpec>, raw_geometry: fn(usize) -> Option<Geometry>) -> AtaBus {
        let unit = || Unit { disk: None, name: String::new(), activity: 0, heads: 0, spt: 0, mult: 0, standby: false };
        AtaBus {
            units: (0..drives.clamp(1, 2)).map(|_| unit()).collect(),
            blanks,
            raw_geometry,
            feature: 0,
            error: 1,
            count: 1,
            sector: 1,
            cyl: 0,
            drive: 0,
            status: DRDY | DSC,
            ctrl: 0,
            irq: false,
            cmd: 0,
            next: Next::None,
            delay: None,
            left: 0,
            block: 0,
            lba: 0,
            at: 0,
            buf: vec![],
            pos: 0,
        }
    }

    /// The machine's reset, or the bus's.
    pub fn reset(&mut self) {
        self.ctrl = 0;
        self.drive = 0;
        for u in &mut self.units {
            u.defaults();
        }
        self.signature();
        self.status = DRDY | DSC;
        self.next = Next::None;
        self.delay = None;
    }
    fn signature(&mut self) {
        self.error = 1;
        self.count = 1;
        self.sector = 1;
        self.cyl = 0;
        self.drive &= SLAVE;
        self.irq = false;
        self.buf.clear();
        self.pos = 0;
        self.left = 0;
    }

    pub fn irq(&self) -> bool {
        self.irq && self.ctrl & NIEN == 0 && self.here()
    }
    /// The time the command needs from now on.
    pub fn take_delay(&mut self) -> Option<Time> {
        self.delay.take()
    }

    fn sel(&self) -> usize {
        (self.drive & SLAVE != 0) as usize
    }
    fn here(&self) -> bool {
        self.disk(self.sel()).is_some()
    }
    pub fn any(&self) -> bool {
        self.units.iter().any(|u| u.disk.is_some())
    }

    // --------------------------------------------------------- registers

    pub fn alt_status(&self) -> u8 {
        if self.here() {
            self.status
        } else if self.any() {
            // the other drive answers for the one that is not there
            0
        } else {
            0xFF
        }
    }

    /// Register 1-7 (0 is `data_read`).
    pub fn read(&mut self, reg: u32) -> u8 {
        if !self.any() {
            return 0xFF;
        }
        if self.status & BSY != 0 && self.here() {
            return self.status;
        }
        match reg {
            1 => self.error,
            2 => self.count,
            3 => self.sector,
            4 => self.cyl as u8,
            5 => (self.cyl >> 8) as u8,
            6 => self.drive | 0xA0,
            7 => {
                self.irq = false;
                self.alt_status()
            }
            _ => 0xFF,
        }
    }

    pub fn write(&mut self, reg: u32, v: u8) {
        if self.status & BSY != 0 {
            return;
        }
        match reg {
            1 => self.feature = v,
            2 => self.count = v,
            3 => self.sector = v,
            4 => self.cyl = self.cyl & 0xFF00 | v as u16,
            5 => self.cyl = self.cyl & 0xFF | (v as u16) << 8,
            6 => self.drive = v,
            7 => self.command(v),
            _ => {}
        }
    }

    pub fn control(&mut self, v: u8) {
        let old = self.ctrl;
        self.ctrl = v;
        if v & SRST != 0 {
            self.signature();
            self.status = BSY;
            self.next = Next::None;
            self.delay = None;
        } else if old & SRST != 0 {
            self.wait(Next::Reset, 50 * US);
        }
    }

    fn wait(&mut self, next: Next, t: Time) {
        self.status = BSY;
        self.next = next;
        self.delay = Some(t);
    }

    pub fn data_read(&mut self) -> u16 {
        if self.status & DRQ == 0 || self.writing() {
            return 0xFFFF;
        }
        let w = u16::from_le_bytes([self.byte(self.pos), self.byte(self.pos + 1)]);
        self.pos += 2;
        if self.pos >= self.buf.len() {
            if self.left > 0 {
                self.wait(Next::Read, 40 * US);
            } else {
                self.status = DRDY | DSC;
            }
        }
        w
    }
    fn byte(&self, i: usize) -> u8 {
        self.buf.get(i).copied().unwrap_or(0xFF)
    }
    pub fn data_write(&mut self, v: u16) {
        if self.status & DRQ == 0 || !self.writing() {
            return;
        }
        if let Some(b) = self.buf.get_mut(self.pos..self.pos + 2) {
            b.copy_from_slice(&v.to_le_bytes());
        }
        self.pos += 2;
        if self.pos >= self.buf.len() {
            self.wait(Next::Write, 40 * US);
        }
    }
    fn writing(&self) -> bool {
        matches!(self.cmd, 0x30..=0x33 | 0x50 | 0xC5 | 0xE8)
    }

    // --------------------------------------------------------- commands

    fn finish(&mut self) {
        self.status = DRDY | DSC;
        self.error = 0;
        self.irq = true;
    }
    fn fail(&mut self, e: u8) {
        self.status = DRDY | DSC | ERR;
        self.error = e;
        self.irq = true;
        self.left = 0;
        self.next = Next::None;
    }

    /// The sector the registers name.
    fn address(&self) -> Option<u32> {
        let u = &self.units[self.sel()];
        let lba = if self.drive & LBA != 0 {
            (self.drive as u32 & 15) << 24 | (self.cyl as u32) << 8 | self.sector as u32
        } else {
            let (h, s) = (self.drive as u32 & 15, self.sector as u32);
            if h >= u.heads || s == 0 || s > u.spt {
                return None;
            }
            (self.cyl as u32 * u.heads + h) * u.spt + s - 1
        };
        (lba < u.disk.as_ref()?.total_sectors()).then_some(lba)
    }
    /// The registers name sector `lba`.
    fn set_address(&mut self, lba: u32) {
        if self.drive & LBA != 0 {
            self.sector = lba as u8;
            self.cyl = (lba >> 8) as u16;
            self.drive = self.drive & 0xF0 | (lba >> 24) as u8 & 15;
        } else {
            let u = &self.units[self.sel()];
            let (h, s) = (u.heads.max(1), u.spt.max(1));
            self.sector = (lba % s) as u8 + 1;
            self.cyl = (lba / s / h) as u16;
            self.drive = self.drive & 0xF0 | (lba / s % h) as u8;
        }
    }

    /// The time the heads take to `lba`.
    fn seek(&mut self, lba: u32) -> Time {
        let t = if lba == self.at { 150 } else { 1500 + (lba.abs_diff(self.at) as u64 / 64).min(8000) };
        self.at = lba;
        t * US
    }

    fn command(&mut self, c: u8) {
        if c == 0x90 {
            // both drives test themselves
            self.cmd = c;
            self.signature();
            if self.any() {
                self.wait(Next::Done, 2000 * US);
            }
            return;
        }
        if !self.here() {
            return;
        }
        // 1xh and 7xh leave the last digit to the step rate
        let c = if matches!(c >> 4, 1 | 7) { c & 0xF0 } else { c };
        self.cmd = c;
        self.irq = false;
        self.error = 0;
        self.pos = 0;
        let n = if self.count == 0 { 256 } else { self.count as u32 };
        let i = self.sel();
        self.units[i].activity = self.units[i].activity.wrapping_add(1);
        match c {
            0x10 => {
                self.cyl = 0;
                let t = self.seek(0);
                self.wait(Next::Done, t);
            }
            0x20..=0x23 | 0x30..=0x33 | 0x40 | 0x41 | 0xC4 | 0xC5 => {
                let mult = self.units[i].mult as u32;
                if matches!(c, 0xC4 | 0xC5) && mult == 0 {
                    return self.fail(ABRT);
                }
                let Some(lba) = self.address() else { return self.fail(IDNF) };
                self.units[i].standby = false;
                self.lba = lba;
                self.left = n;
                self.block = if matches!(c, 0xC4 | 0xC5) { mult } else { 1 };
                match c {
                    0x40 | 0x41 => {
                        let end = lba + n;
                        let total = self.units[i].disk.as_ref().map_or(0, |d| d.total_sectors());
                        if end > total {
                            self.set_address(total.saturating_sub(1));
                            return self.fail(IDNF);
                        }
                        let t = self.seek(lba) + n as u64 * 20 * US;
                        self.at = end;
                        self.set_address(end - 1);
                        self.wait(Next::Done, t);
                    }
                    0x30..=0x33 | 0xC5 => {
                        if self.units[i].disk.as_ref().is_some_and(|d| d.write_protect) {
                            self.status = DRDY | DSC | DWF | ERR;
                            self.error = ABRT;
                            self.irq = true;
                            return;
                        }
                        self.want();
                    }
                    _ => {
                        let t = self.seek(lba);
                        self.wait(Next::Read, t);
                    }
                }
            }
            0x50 => {
                // a table of 512 bytes, then the track is empty
                let Some(lba) = self.address_of_track() else { return self.fail(IDNF) };
                self.lba = lba;
                self.left = 0;
                self.take(SECTOR);
            }
            0x70 => {
                // (the sector does not count)
                let Some(lba) = self.address_of_track() else { return self.fail(IDNF) };
                let t = self.seek(lba);
                self.wait(Next::Done, t);
            }
            0x91 => {
                let (h, s) = ((self.drive as u32 & 15) + 1, self.count as u32);
                if s == 0 {
                    return self.fail(ABRT);
                }
                (self.units[i].heads, self.units[i].spt) = (h, s);
                self.wait(Next::Done, 50 * US);
            }
            0xC6 => {
                let m = self.count;
                if m > MAX_MULT || (m != 0 && !m.is_power_of_two()) {
                    self.units[i].mult = 0;
                    return self.fail(ABRT);
                }
                self.units[i].mult = m;
                self.wait(Next::Done, 50 * US);
            }
            0xEC => {
                self.buf = self.units[i].identify();
                self.left = 0;
                self.wait(Next::Give, 200 * US);
            }
            0xE4 => {
                self.buf.resize(SECTOR, 0);
                self.left = 0;
                self.wait(Next::Give, 50 * US);
            }
            0xE8 => {
                self.left = 0;
                self.take(SECTOR);
            }
            0xEF => match self.feature {
                // the write cache, reading ahead, PIO modes, what a reset keeps
                0x02 | 0x82 | 0x55 | 0xAA | 0x66 | 0xCC => self.wait(Next::Done, 50 * US),
                0x03 if self.count < 0x0D => self.wait(Next::Done, 50 * US),
                _ => self.fail(ABRT),
            },
            // the power modes (E0h and so on, 94h and so on on older ones)
            0xE0 | 0xE2 | 0x94 | 0x96 | 0xE6 | 0x99 => {
                self.units[i].standby = true;
                self.wait(Next::Done, 50 * US);
            }
            0xE1 | 0xE3 | 0x95 | 0x97 => {
                self.units[i].standby = false;
                self.wait(Next::Done, 50 * US);
            }
            0xE5 | 0x98 => {
                self.count = if self.units[i].standby { 0 } else { 0xFF };
                self.wait(Next::Done, 50 * US);
            }
            0xE7 => self.wait(Next::Done, 50 * US),
            _ => self.fail(ABRT),
        }
    }
    fn address_of_track(&mut self) -> Option<u32> {
        if self.drive & LBA != 0 {
            return self.address();
        }
        let s = std::mem::replace(&mut self.sector, 1);
        let a = self.address();
        self.sector = s;
        a
    }

    /// The next block of a write is wanted from the host.
    fn want(&mut self) {
        let n = self.block.min(self.left);
        // (with the 4 bytes of ECC for the LONG commands)
        self.take(n as usize * SECTOR + if matches!(self.cmd, 0x32 | 0x33) { 8 } else { 0 });
    }
    fn take(&mut self, n: usize) {
        self.buf.clear();
        self.buf.resize(n, 0);
        self.pos = 0;
        self.status = DRDY | DSC | DRQ;
    }

    /// The delay is over.
    pub fn tick(&mut self) {
        let next = std::mem::replace(&mut self.next, Next::None);
        let i = self.sel();
        match next {
            Next::None => {}
            Next::Reset => {
                self.status = DRDY | DSC;
            }
            Next::Done => {
                self.finish();
                if self.cmd == 0x90 {
                    self.error = 1;
                }
            }
            Next::Give => {
                self.pos = 0;
                self.status = DRDY | DSC | DRQ;
                self.irq = true;
            }
            Next::Read => {
                let n = self.block.min(self.left);
                self.buf.clear();
                for k in 0..n {
                    let Some(s) = self.units[i].disk.as_ref().and_then(|d| d.sector(self.lba + k)) else {
                        self.set_address(self.lba + k);
                        return self.fail(IDNF);
                    };
                    self.buf.extend_from_slice(s);
                }
                if matches!(self.cmd, 0x22 | 0x23) {
                    self.buf.extend_from_slice(&[0; 8]);
                }
                self.moved(n);
                self.pos = 0;
                self.status = DRDY | DSC | DRQ;
                self.irq = true;
            }
            Next::Write => match self.cmd {
                0xE8 => self.finish(),
                0x50 => {
                    let spt = self.units[i].spt;
                    for k in 0..spt {
                        if let Some(d) = self.units[i].disk.as_mut() {
                            d.write_sector(self.lba + k, &[]);
                        }
                    }
                    self.finish();
                }
                _ => {
                    let n = self.block.min(self.left);
                    for k in 0..n {
                        let at = k as usize * SECTOR;
                        let ok = self.units[i].disk.as_mut().is_some_and(|d| d.write_sector(self.lba + k, &self.buf[at..at + SECTOR]));
                        if !ok {
                            self.set_address(self.lba + k);
                            return self.fail(IDNF);
                        }
                    }
                    self.moved(n);
                    if self.left > 0 {
                        self.want();
                        self.irq = true;
                    } else {
                        self.finish();
                    }
                }
            },
        }
    }
    /// `n` sectors are through: the registers name the last one.
    fn moved(&mut self, n: u32) {
        self.set_address(self.lba + n - 1);
        self.lba += n;
        self.left -= n;
        self.count = self.left as u8;
        self.at = self.lba;
    }

    // ------------------------------------------------------------ media

    pub fn slot_names(&self, prefix: &str) -> Vec<String> {
        (0..self.units.len()).map(|i| format!("{}{}", prefix, i)).collect()
    }
    pub fn media_info(&self, slot: usize, extensions: &[&str]) -> MediaInfo {
        MediaInfo { kind: MediaKind::HardDisk, label: format!("IDE hard disk {}", slot + 1), extensions: extensions.iter().map(|e| e.to_string()).collect() }
    }
    pub fn disk(&self, slot: usize) -> Option<&HardDisk> {
        self.units.get(slot)?.disk.as_ref()
    }
    pub fn media_insert(&mut self, slot: usize, data: Vec<u8>, name: &str) -> Result<(), String> {
        let guess = self.raw_geometry;
        let d = HardDisk::load(&data, name, &|n| guess(n))?;
        if d.geometry.sector_size as usize != SECTOR {
            return Err(format!("{} bytes a sector: an IDE disk has 512-byte sectors", d.geometry.sector_size));
        }
        self.put(slot, d, name.to_string())
    }
    fn put(&mut self, slot: usize, d: HardDisk, name: String) -> Result<(), String> {
        let u = self.units.get_mut(slot).ok_or("no such drive")?;
        u.disk = Some(d);
        u.name = name;
        u.defaults();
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
        let new = |b: Option<&BlankSpec>| b.map(|b| (HardDisk::blank(b), format!("(new {}MB)", b.mb)));
        let (d, name) = match cmd {
            MediaCmd::WriteProtect(on) => {
                if let Some(d) = self.units.get_mut(slot).and_then(|u| u.disk.as_mut()) {
                    d.write_protect = on;
                }
                return Ok(());
            }
            MediaCmd::NewHardDisk(mb) => new(self.blanks.iter().find(|b| b.mb == mb)).ok_or_else(|| format!("no {}MB disk for this drive", mb))?,
            MediaCmd::NewBlank => new(self.blanks.first()).ok_or("no new disks for this drive")?,
            _ => return Err("not supported by a hard disk drive".into()),
        };
        self.put(slot, d, name)
    }

    pub fn debug(&self) -> String {
        format!(
            "drive={:02X} status={:02X} error={:02X} cmd={:02X} count={:02X} sector={:02X} cyl={:04X} lba={} left={} pos={}/{} irq={}",
            self.drive, self.status, self.error, self.cmd, self.count, self.sector, self.cyl, self.lba, self.left, self.pos, self.buf.len(), self.irq
        )
    }

    /// The bus's own state (the disks are media, which a snapshot does not carry).
    pub fn state(&mut self, s: &mut StateIo) {
        for u in &mut self.units {
            s.f(&mut u.heads);
            s.f(&mut u.spt);
            s.f(&mut u.mult);
            s.f(&mut u.standby);
        }
        s.f(&mut self.feature);
        s.f(&mut self.error);
        s.f(&mut self.count);
        s.f(&mut self.sector);
        s.f(&mut self.cyl);
        s.f(&mut self.drive);
        s.f(&mut self.status);
        s.f(&mut self.ctrl);
        s.f(&mut self.irq);
        s.f(&mut self.cmd);
        let mut next = self.next as u8;
        s.f(&mut next);
        self.next = Next::from(next);
        s.f(&mut self.left);
        s.f(&mut self.block);
        s.f(&mut self.lba);
        s.f(&mut self.at);
        s.f(&mut self.buf);
        s.f(&mut self.pos);
    }
}

impl Unit {
    /// The shape the drive says it has: the image's, where the registers can name it.
    fn shape(&self) -> (u32, u32, u32) {
        let Some(d) = &self.disk else { return (0, 0, 0) };
        let g = &d.geometry;
        let (h, s) = if (1..=16).contains(&g.heads) && (1..=63).contains(&g.sectors) && g.cylinders < 65536 { (g.heads, g.sectors) } else { (16, 63) };
        ((d.total_sectors() / (h * s)).min(65535), h, s)
    }
    fn defaults(&mut self) {
        (_, self.heads, self.spt) = self.shape();
        self.mult = 0;
        self.standby = false;
    }

    fn identify(&self) -> Vec<u8> {
        let mut w = [0u16; 256];
        let (c, h, s) = self.shape();
        let total = self.disk.as_ref().map_or(0, |d| d.total_sectors());
        w[0] = 0x0040; // a fixed disk
        w[1] = c as u16;
        w[3] = h as u16;
        w[4] = (s as usize * SECTOR) as u16;
        w[5] = SECTOR as u16;
        w[6] = s as u16;
        w[20] = 3;
        w[21] = 64;
        w[22] = 4;
        let mut text = |at: usize, n: usize, t: &str| {
            let t = format!("{:<n$}", t);
            for (i, b) in t.as_bytes().chunks(2).take(n / 2).enumerate() {
                w[at + i] = (b[0] as u16) << 8 | b[1] as u16;
            }
        };
        text(10, 20, "1");
        text(23, 8, "1.0");
        text(27, 40, "RetroPCEmu IDE DISK");
        w[47] = 0x8000 | MAX_MULT as u16;
        w[49] = 0x0200; // LBA
        w[51] = 0x0200; // PIO mode 2
        w[53] = 1;
        let cur = self.heads * self.spt;
        w[54] = (total / cur.max(1)).min(65535) as u16;
        w[55] = self.heads as u16;
        w[56] = self.spt as u16;
        let cap = w[54] as u32 * cur;
        w[57] = cap as u16;
        w[58] = (cap >> 16) as u16;
        w[59] = if self.mult != 0 { 0x100 | self.mult as u16 } else { 0 };
        w[60] = total as u16;
        w[61] = (total >> 16) as u16;
        w.iter().flat_map(|v| v.to_le_bytes()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hdimage::HdFormat;

    /// 20 cylinders, 4 heads, 17 sectors.
    fn bus() -> AtaBus {
        let g = Geometry::new(20, 4, 17, 512);
        let mut b = AtaBus::new(2, vec![BlankSpec { mb: 1, geometry: g, format: HdFormat::Hdi }], |_| None);
        b.media_command(0, MediaCmd::NewHardDisk(1)).unwrap();
        b.reset();
        b
    }
    fn chs(b: &mut AtaBus, c: u16, h: u8, s: u8, n: u8) {
        for (r, v) in [(2, n), (3, s), (4, c as u8), (5, (c >> 8) as u8), (6, 0xA0 | h)] {
            b.write(r, v);
        }
    }
    /// Runs until the drive is no longer busy; whether it asked for an interrupt.
    fn wait(b: &mut AtaBus) -> bool {
        while b.take_delay().is_some() {
            assert_eq!(b.read(7), BSY);
            b.tick();
        }
        b.irq()
    }

    #[test]
    fn write_and_read() {
        let mut b = bus();
        chs(&mut b, 2, 3, 16, 3);
        b.write(7, 0x30);
        // the first sector is asked for without an interrupt
        assert!(!wait(&mut b));
        for k in 0..3u16 {
            assert_eq!(b.read(7), 0x58);
            for i in 0..256 {
                b.data_write(k << 8 | i);
            }
            assert!(wait(&mut b));
        }
        assert_eq!(b.read(7), 0x50);
        assert!(!b.irq());
        // the last sector: over the end of the head and the cylinder
        assert_eq!((b.read(4), b.read(6), b.read(3)), (3, 0xA0, 1));
        let lba = (2 * 4 + 3) * 17 + 15;
        assert_eq!(b.disk(0).unwrap().sector(lba + 2).unwrap()[..4], [0, 2, 1, 2]);
        // the same by LBA
        for (r, v) in [(2, 3), (3, lba as u8), (4, 0), (5, 0), (6, 0xE0), (7, 0x20)] {
            b.write(r, v);
        }
        for k in 0..3u16 {
            assert!(wait(&mut b));
            assert_eq!(b.read(7), 0x58);
            for i in 0..256 {
                assert_eq!(b.data_read(), k << 8 | i);
            }
        }
        assert!(!wait(&mut b));
        assert_eq!(b.read(7), 0x50);
    }

    #[test]
    fn multiple() {
        let mut b = bus();
        chs(&mut b, 0, 0, 1, 5);
        b.write(7, 0xC4);
        assert!(wait(&mut b));
        assert_eq!((b.read(7), b.read(1)), (0x51, ABRT));
        b.write(2, 4);
        b.write(7, 0xC6);
        assert!(wait(&mut b));
        assert_eq!(b.read(7), 0x50);
        // 5 sectors: 4 and 1
        chs(&mut b, 0, 0, 1, 5);
        b.write(7, 0xC4);
        for n in [4, 1] {
            assert!(wait(&mut b));
            assert_eq!(b.read(7), 0x58);
            for _ in 0..n * 256 {
                b.data_read();
            }
        }
        wait(&mut b);
        assert_eq!(b.read(7), 0x50);
    }

    #[test]
    fn identify_and_translation() {
        let mut b = bus();
        b.write(6, 0xA0);
        b.write(7, 0xEC);
        assert!(wait(&mut b));
        let w: Vec<u16> = (0..256).map(|_| b.data_read()).collect();
        assert_eq!((w[1], w[3], w[6], w[60]), (20, 4, 17, 1360));
        assert_eq!(w[27], u16::from_be_bytes(*b"Re"));
        // 2 heads of 10 sectors: 1/1/10 is sector 39
        chs(&mut b, 0, 1, 0, 10);
        b.write(7, 0x91);
        assert!(wait(&mut b));
        chs(&mut b, 1, 1, 10, 1);
        assert_eq!(b.address(), Some(39));
        chs(&mut b, 1, 1, 11, 1);
        b.write(7, 0x20);
        wait(&mut b);
        assert_eq!((b.read(7), b.read(1)), (0x51, IDNF));
        // a reset takes the drive's own shape back
        b.reset();
        chs(&mut b, 1, 1, 10, 1);
        assert_eq!(b.address(), Some(5 * 17 + 9));
    }

    #[test]
    fn a_drive_that_is_not_there() {
        let mut b = bus();
        b.write(6, 0xB0);
        assert_eq!(b.read(7), 0);
        b.write(7, 0xEC);
        assert!(!wait(&mut b));
        b.write(6, 0xA0);
        assert_eq!(b.read(7), 0x50);
        // SRST: busy until it is over, then the signature
        b.control(SRST | NIEN);
        assert_eq!(b.read(7), BSY);
        b.control(0);
        wait(&mut b);
        assert_eq!((b.read(7), b.read(1), b.read(2), b.read(3)), (0x50, 1, 1, 1));
        b.media_eject(0);
        assert_eq!(b.read(7), 0xFF);
    }

    #[test]
    fn write_protected_and_the_end() {
        let mut b = bus();
        b.media_command(0, MediaCmd::WriteProtect(true)).unwrap();
        chs(&mut b, 0, 0, 1, 1);
        b.write(7, 0x30);
        assert!(b.irq() && b.read(7) & (ERR | DRQ) == ERR);
        // reading over the end: the last sector comes, then the error
        chs(&mut b, 19, 3, 17, 2);
        b.write(7, 0x20);
        assert!(wait(&mut b));
        for _ in 0..256 {
            b.data_read();
        }
        assert!(wait(&mut b));
        assert_eq!((b.read(7), b.read(1)), (0x51, IDNF));
    }
}

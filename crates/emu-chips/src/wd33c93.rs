//! Western Digital WD33C93(A) SCSI bus interface controller, as an initiator, with
//! the disks on its bus (`scsi::ScsiBus`).
//!
//! This is not a device: a board (the PC-9801-55, emu-pc98 scsi.rs) owns it, maps
//! its two ports, moves the DMA bytes and delivers its interrupts.
//!
//! Host side:
//!   aux()              the auxiliary status: bit 7 INT, 6 LCI, 5 BSY, 0 DBR
//!   set_address(v)     the register the data port reaches; it steps by itself after
//!                      an access, but at 18h (command) and 19h (data)
//!   read() / write(v)  the data port
//!   drq()              a byte of a data phase waits for DMA (the control register's
//!                      DMA mode is not 0)
//!   dma_read() / dma_write(v)   that byte
//!   next_status()      the delay after which deliver() is due: a status is waiting
//!                      and the interrupt line is down
//!   deliver()          the status goes to 17h, INT goes up; reading 17h clears it
//!
//! Commands: 00h reset, 01h abort, 02h assert ATN, 03h negate ACK, 04h disconnect,
//! 06h / 07h select with / without ATN, 08h / 09h select-and-transfer with / without
//! ATN, 20h transfer info (bit 7: one byte). The rest end with status 40h (invalid
//! command). Reselection and the target's side are not there: no disk disconnects.
//!
//! Status (17h): 00h / 01h reset (01h with the advanced features on), 11h selected,
//! 16h select-and-transfer done, 18h-1Fh transfer info done (bits 2-0 the next
//! phase), 20h the message byte is in and ACK still up, 22h aborted, 40h invalid
//! command, 42h nobody answered, 48h-4Fh another phase than the transfer's (also
//! select-and-transfer with its count used up inside the data phase), 85h the target
//! let the bus go, 88h-8Fh the target asks for a phase.

use crate::scsi::{Phase, ScsiBus};
use emu_core::{state_enum, StateIo, Time, MS, US};

const OWN_ID: usize = 0x00;
const CONTROL: usize = 0x01;
const CDB: usize = 0x03;
const TARGET_LUN: usize = 0x0F;
const COMMAND_PHASE: usize = 0x10;
const COUNT: usize = 0x12;
const DEST_ID: usize = 0x15;
const SCSI_STATUS: usize = 0x17;
const COMMAND: u8 = 0x18;
const DATA: u8 = 0x19;

/// control register: an ending disconnect raises no interrupt of its own
const CTRL_EDI: u8 = 0x08;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Mode {
    #[default]
    Idle,
    /// transfer info, in the phase it began in
    Info,
    /// the data phase of select-and-transfer
    Combined,
}

state_enum!(Mode { Mode::Idle, Mode::Info, Mode::Combined });

pub struct Wd33c93 {
    pub bus: ScsiBus,
    regs: [u8; 32],
    addr: u8,
    int: bool,
    lci: bool,
    /// statuses to come, the first one next
    queue: [u8; 4],
    queued: u8,
    mode: Mode,
    /// the phase the transfer began in (MSG, C/D, I/O)
    phase: u8,
    /// one byte only, whatever the count says (transfer info with bit 7)
    single: bool,
    atn: bool,
    /// a message byte was taken and ACK is still up
    ack: bool,
}

impl Wd33c93 {
    pub fn new(bus: ScsiBus) -> Wd33c93 {
        Wd33c93 {
            bus,
            regs: [0; 32],
            addr: 0,
            int: false,
            lci: false,
            queue: [0; 4],
            queued: 0,
            mode: Mode::Idle,
            phase: 0,
            single: false,
            atn: false,
            ack: false,
        }
    }

    /// The reset pin; the disks let the bus go.
    pub fn reset(&mut self) {
        self.regs = [0; 32];
        self.addr = 0;
        self.stop();
        self.bus.reset();
    }

    /// Whatever ran is forgotten, with its interrupts.
    fn stop(&mut self) {
        self.int = false;
        self.lci = false;
        self.queued = 0;
        self.mode = Mode::Idle;
        self.atn = false;
        self.ack = false;
    }

    pub fn int(&self) -> bool {
        self.int
    }

    pub fn address(&self) -> u8 {
        self.addr
    }

    pub fn set_address(&mut self, v: u8) {
        self.addr = v;
    }

    pub fn aux(&self) -> u8 {
        let busy = self.mode != Mode::Idle || self.queued > 0;
        (self.int as u8) << 7 | (self.lci as u8) << 6 | (busy as u8) << 5 | (self.byte_due() && !self.drq()) as u8
    }

    // ------------------------------------------------------------ the count

    fn count(&self) -> u32 {
        (self.regs[COUNT] as u32) << 16 | (self.regs[COUNT + 1] as u32) << 8 | self.regs[COUNT + 2] as u32
    }

    fn left(&self) -> u32 {
        if self.single {
            1
        } else {
            self.count()
        }
    }

    fn count_down(&mut self) {
        let n = self.count().saturating_sub(1);
        self.regs[COUNT..COUNT + 3].copy_from_slice(&n.to_be_bytes()[1..]);
    }

    // ------------------------------------------------------------ transfers

    /// The transfer that runs can move a byte.
    fn byte_due(&self) -> bool {
        self.mode != Mode::Idle && self.left() > 0 && self.bus.req() && self.bus.phase().bits() == self.phase
    }

    fn data_phase(&self) -> bool {
        matches!(self.bus.phase(), Phase::DataIn | Phase::DataOut)
    }

    pub fn drq(&self) -> bool {
        self.byte_due() && self.data_phase() && self.regs[CONTROL] & 0xE0 != 0
    }

    pub fn dma_read(&mut self) -> u8 {
        if self.drq() && self.bus.io() {
            self.take()
        } else {
            0xFF
        }
    }

    pub fn dma_write(&mut self, v: u8) {
        if self.drq() && !self.bus.io() {
            self.give(v);
        }
    }

    fn take(&mut self) -> u8 {
        let message = self.bus.phase() == Phase::MsgIn;
        let v = self.bus.read();
        self.moved(message);
        v
    }

    fn give(&mut self, v: u8) {
        if self.bus.phase() == Phase::MsgOut {
            self.atn = false;
        }
        self.bus.write(v);
        self.moved(false);
    }

    /// A byte has moved: the transfer ends with its count, or when the target goes
    /// on to another phase.
    fn moved(&mut self, message_in: bool) {
        let last = self.left() == 1;
        if !self.single {
            self.count_down();
        }
        let same = self.bus.req() && self.bus.phase().bits() == self.phase;
        match self.mode {
            Mode::Info if last && message_in => {
                self.ack = true;
                self.finish(0x20);
            }
            Mode::Info if last || !same => self.end_info(last),
            Mode::Combined if last || !same => self.combined_goes_on(),
            _ => {}
        }
    }

    fn end_info(&mut self, complete: bool) {
        let status = if !self.bus.bsy() {
            0x85
        } else if complete {
            0x18 | self.bus.phase().bits()
        } else {
            0x48 | self.bus.phase().bits()
        };
        self.finish(status);
    }

    // ------------------------------------------------------------ interrupts

    fn post(&mut self, status: u8) {
        if (self.queued as usize) < self.queue.len() {
            self.queue[self.queued as usize] = status;
            self.queued += 1;
        }
    }

    fn finish(&mut self, status: u8) {
        self.mode = Mode::Idle;
        self.single = false;
        self.post(status);
    }

    pub fn next_status(&self) -> Option<Time> {
        (self.queued > 0 && !self.int).then(|| if self.queue[0] == 0x42 { 2 * MS } else { 20 * US })
    }

    pub fn deliver(&mut self) {
        if self.queued > 0 && !self.int {
            self.regs[SCSI_STATUS] = self.queue[0];
            self.queue.rotate_left(1);
            self.queued -= 1;
            self.int = true;
        }
    }

    // ------------------------------------------------------------ the data port

    pub fn read(&mut self) -> u8 {
        let a = self.addr;
        if a == DATA {
            return if self.byte_due() && !self.drq() && self.bus.io() { self.take() } else { 0xFF };
        }
        if a == COMMAND {
            return self.regs[COMMAND as usize];
        }
        self.step();
        match a {
            0x17 => {
                self.int = false;
                self.regs[SCSI_STATUS]
            }
            0x1F => self.aux(),
            0..=0x16 => self.regs[a as usize],
            _ => 0xFF,
        }
    }

    pub fn write(&mut self, v: u8) {
        match self.addr {
            DATA => {
                if self.byte_due() && !self.drq() && !self.bus.io() {
                    self.give(v);
                }
            }
            COMMAND => {
                self.regs[COMMAND as usize] = v;
                self.command(v);
            }
            a => {
                if a <= 0x16 {
                    self.regs[a as usize] = v;
                }
                self.step();
            }
        }
    }

    fn step(&mut self) {
        self.addr = self.addr.wrapping_add(1);
    }

    fn command(&mut self, v: u8) {
        if v & 0x7F == 0 {
            let own = self.regs[OWN_ID];
            self.stop();
            self.bus.reset();
            self.regs = [0; 32];
            self.regs[OWN_ID] = own;
            self.post((own & 0x08 != 0) as u8);
            return;
        }
        // a command given over an interrupt not yet read is ignored
        self.lci = self.int;
        if self.lci {
            return;
        }
        match v & 0x7F {
            0x01 => {
                if self.mode != Mode::Idle {
                    self.finish(0x22);
                }
            }
            0x02 => self.atn = true,
            0x03 => {
                if std::mem::take(&mut self.ack) {
                    self.post(if self.bus.bsy() { 0x88 | self.bus.phase().bits() } else { 0x85 });
                }
            }
            0x04 => {
                self.bus.reset();
                self.stop();
            }
            0x06 | 0x07 => {
                let atn = v & 1 == 0;
                if self.select(atn) {
                    self.post(0x11);
                    self.post(0x88 | self.bus.phase().bits());
                }
            }
            0x08 | 0x09 => self.combined(v & 1 == 0),
            0x20 => {
                if !self.bus.bsy() {
                    self.post(0x40);
                    return;
                }
                self.mode = Mode::Info;
                self.single = v & 0x80 != 0;
                self.phase = self.bus.phase().bits();
                if self.left() == 0 {
                    self.end_info(true);
                }
            }
            _ => self.post(0x40),
        }
    }

    fn select(&mut self, atn: bool) -> bool {
        self.atn = atn;
        self.ack = false;
        let ok = self.bus.select(self.regs[DEST_ID] & 7, atn);
        if !ok {
            self.atn = false;
            self.post(0x42);
        }
        ok
    }

    /// Select-and-transfer; with the command phase at 45h it goes on with the data
    /// phase where the last one ran out of its count.
    fn combined(&mut self, atn: bool) {
        let resume = self.bus.bsy() && self.regs[COMMAND_PHASE] >= 0x41;
        if !resume {
            self.regs[COMMAND_PHASE] = 0;
            if !self.select(atn) {
                return;
            }
            self.regs[COMMAND_PHASE] = 0x10;
            if atn {
                self.bus.write(0x80 | self.regs[TARGET_LUN] & 7);
                self.atn = false;
                self.regs[COMMAND_PHASE] = 0x20;
            }
            let mut n = 0;
            while self.bus.phase() == Phase::Command && n < 12 {
                self.bus.write(self.regs[CDB + n]);
                n += 1;
            }
            self.regs[COMMAND_PHASE] = 0x30 + n as u8;
        }
        self.combined_goes_on();
    }

    fn combined_goes_on(&mut self) {
        if self.data_phase() {
            self.phase = self.bus.phase().bits();
            if self.count() > 0 {
                self.regs[COMMAND_PHASE] = 0x45;
                self.mode = Mode::Combined;
            } else {
                self.regs[COMMAND_PHASE] = 0x46;
                self.finish(0x48 | self.phase);
            }
            return;
        }
        if self.bus.phase() != Phase::Status {
            let status = if self.bus.bsy() { 0x48 | self.bus.phase().bits() } else { 0x85 };
            self.finish(status);
            return;
        }
        self.regs[TARGET_LUN] = self.bus.read();
        self.bus.read(); // COMMAND COMPLETE
        self.regs[COMMAND_PHASE] = 0x60;
        self.finish(0x16);
        if self.regs[CONTROL] & CTRL_EDI == 0 {
            self.post(0x85);
        }
    }

    pub fn debug_state(&self) -> String {
        format!(
            "aux={:02X} addr={:02X} status={:02X} cmd={:02X} cmdphase={:02X} ctrl={:02X} count={} mode={:?} phase={:?} target={} queued={}",
            self.aux(),
            self.addr,
            self.regs[SCSI_STATUS],
            self.regs[COMMAND as usize],
            self.regs[COMMAND_PHASE],
            self.regs[CONTROL],
            self.count(),
            self.mode,
            self.bus.phase(),
            self.bus.target(),
            self.queued
        )
    }

    pub fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.regs);
        s.f(&mut self.addr);
        s.f(&mut self.int);
        s.f(&mut self.lci);
        s.f(&mut self.queue);
        s.f(&mut self.queued);
        s.f(&mut self.mode);
        s.f(&mut self.phase);
        s.f(&mut self.single);
        s.f(&mut self.atn);
        s.f(&mut self.ack);
        self.bus.state(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scsi::blank;
    use emu_core::MediaCmd;

    fn chip() -> Wd33c93 {
        let mut b = ScsiBus::new(4, vec![blank(1)]);
        b.media_command(1, MediaCmd::NewHardDisk(1)).unwrap();
        b.targets[1].disk.as_mut().unwrap().data[..1024].iter_mut().enumerate().for_each(|(i, v)| *v = (i / 3) as u8);
        let mut c = Wd33c93::new(b);
        // the new disk's unit attention
        run(&mut c, &[0; 6], 0);
        c
    }

    fn set(c: &mut Wd33c93, a: u8, v: &[u8]) {
        c.set_address(a);
        for &x in v {
            c.write(x);
        }
    }

    fn get(c: &mut Wd33c93, a: u8) -> u8 {
        c.set_address(a);
        c.read()
    }

    fn status(c: &mut Wd33c93) -> u8 {
        assert!(c.next_status().is_some());
        c.deliver();
        assert_eq!(c.aux() & 0x80, 0x80);
        get(c, 0x17)
    }

    /// Select-and-transfer (DMA, EDI) at ID 1.
    fn run(c: &mut Wd33c93, cdb: &[u8], count: u32) -> u8 {
        set(c, 0x01, &[0x88]);
        set(c, 0x15, &[1]);
        set(c, 0x03, cdb);
        set(c, 0x12, &count.to_be_bytes()[1..]);
        set(c, 0x18, &[0x09]);
        while c.drq() {
            c.dma_read();
        }
        status(c)
    }

    #[test]
    fn select_and_transfer_reads_a_block() {
        let mut c = chip();
        set(&mut c, 0x01, &[0x88]);
        set(&mut c, 0x03, &[0x08, 0, 0, 1, 1, 0]);
        set(&mut c, 0x12, &[0, 2, 0]);
        set(&mut c, 0x18, &[0x09]);
        let mut v = vec![];
        while c.drq() {
            v.push(c.dma_read());
        }
        assert_eq!(v, (512..1024).map(|i| (i / 3) as u8).collect::<Vec<_>>());
        assert_eq!(status(&mut c), 0x16);
        assert_eq!((get(&mut c, 0x0F), get(&mut c, 0x10), c.next_status()), (0, 0x60, None));
    }

    #[test]
    fn select_and_transfer_goes_on_after_its_count_ran_out() {
        let mut c = chip();
        assert_eq!(run(&mut c, &[0x08, 0, 0, 0, 1, 0], 200), 0x49);
        set(&mut c, 0x10, &[0x45]);
        set(&mut c, 0x12, &[0, 1, 0x38]);
        set(&mut c, 0x18, &[0x09]);
        assert_eq!(c.dma_read(), (200 / 3) as u8);
        while c.drq() {
            c.dma_read();
        }
        assert_eq!(status(&mut c), 0x16);
    }

    #[test]
    fn a_command_step_by_step_and_an_empty_id() {
        let mut c = chip();
        set(&mut c, 0x18, &[0x07]);
        assert_eq!((status(&mut c), status(&mut c)), (0x11, 0x8A));
        set(&mut c, 0x12, &[0, 0, 6]);
        set(&mut c, 0x18, &[0x20]);
        for _ in 0..6 {
            assert_eq!(c.aux(), 0x21);
            set(&mut c, 0x19, &[0]);
        }
        assert_eq!(status(&mut c), 0x1B);
        for want in [0x1F, 0x20] {
            set(&mut c, 0x12, &[0, 0, 1]);
            set(&mut c, 0x18, &[0x20]);
            assert_eq!(get(&mut c, 0x19), 0);
            assert_eq!(status(&mut c), want);
        }
        set(&mut c, 0x18, &[0x03]);
        assert_eq!(status(&mut c), 0x85);
        set(&mut c, 0x15, &[2]);
        set(&mut c, 0x18, &[0x07]);
        assert_eq!(status(&mut c), 0x42);
    }
}

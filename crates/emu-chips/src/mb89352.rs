//! Fujitsu MB89352 SCSI protocol controller (SPC), as an initiator, with the
//! disks on its bus (`scsi::ScsiBus`: slot n is SCSI ID n).
//!
//! regs:    0 BDID (w: own ID 0-7; r: its bit), 1 SCTL, 2 SCMD, 3 (none), 4 INTS
//!          (writing 1s clears), 5 PSNS (r: REQ ACK ATN SEL BSY MSG C/D I/O) /
//!          SDGC (w), 6 SSTS, 7 SERR, 8 PCTL, 9 MBC, 10 DREG, 11 TEMP, 12-14
//!          TCH / TCM / TCL, 15 EXBF
//! outputs: int (INTS not 0 while SCTL enables interrupts), drq (a transfer has a
//!          byte waiting in DREG, or room for one)
//! params:  slot_prefix ("scsi"), ids (8: the slots, ID 0 to ids - 1), sizes (the
//!          new disks offered, MB: [20, 40, 100, 200])
//!
//! SCMD commands (bits 7-5): 0 bus release, 1 select (TEMP: the target's bit, and
//! the SPC's own when SCTL enables arbitration; COMMAND COMPLETE when it answers,
//! TIME OUT when not: then TEMP = 0 and clearing INTS ends the selection with a
//! second TIME OUT), 2 / 3 reset / set ATN, 4 transfer (TC bytes through DREG
//! in the phase PCTL names: COMMAND COMPLETE once they have moved, SERVICE
//! REQUIRED if the target goes to another phase), 5 transfer pause, 6 / 7 reset /
//! set ACK (the CPU's own handshake: set ACK sends TEMP, or latches the target's
//! byte in TEMP); bit 4 drives RST. The bus answers at once: DREG never makes the
//! CPU wait, and SSTS shows it full or empty as the target's phase allows. When
//! the target frees the bus the SPC reports DISCONNECTED.

use crate::scsi::{self, Phase, ScsiBus};
use emu_core::{state_enum, BuildCtx, Ctx, Device, MediaCmd, MediaInfo, MediaStatus, SigId, StateIo};

const INT_DISCONNECTED: u8 = 0x20;
const INT_COMPLETE: u8 = 0x10;
const INT_SERVICE: u8 = 0x08;
const INT_TIMEOUT: u8 = 0x04;
const INT_RESET: u8 = 0x01;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum State {
    #[default]
    Free,
    /// the selection timed out and has not been given up yet
    Selecting,
    /// connected to a target as the initiator
    Connected,
}

state_enum!(State { State::Free, State::Selecting, State::Connected });

pub struct Mb89352 {
    bus: ScsiBus,
    prefix: String,
    int: SigId,
    drq: SigId,
    bdid: u8,
    sctl: u8,
    scmd: u8,
    ints: u8,
    sdgc: u8,
    pctl: u8,
    temp: u8,
    tc: u32,
    state: State,
    atn: bool,
    /// the CPU holds ACK (set ACK/REQ): the target's REQ is down
    ack: bool,
    /// a transfer command is running
    xfer: bool,
}

impl Mb89352 {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let ids = bc.int("ids", 8).clamp(1, 8) as usize;
        let sizes: Vec<u32> = match bc.table.get("sizes").and_then(|v| v.as_array()) {
            Some(a) => a.iter().filter_map(|v| v.as_integer()).map(|v| v as u32).collect(),
            None => vec![20, 40, 100, 200],
        };
        Ok(Mb89352 {
            bus: ScsiBus::new(ids, sizes.iter().map(|&mb| scsi::blank(mb)).collect()),
            prefix: bc.str("slot_prefix").unwrap_or("scsi").to_string(),
            int: bc.output("int"),
            drq: bc.output("drq"),
            bdid: 7,
            sctl: 0x80,
            scmd: 0,
            ints: 0,
            sdgc: 0,
            pctl: 0,
            temp: 0,
            tc: 0,
            state: State::Free,
            atn: false,
            ack: false,
            xfer: false,
        })
    }

    /// The target's phase matches PCTL's: a transfer may move a byte.
    fn phase_ok(&self) -> bool {
        self.bus.req() && self.bus.phase().bits() == self.pctl & 7
    }

    /// DREG holds a byte from the target (a transfer in).
    fn dreg_full(&self) -> bool {
        self.xfer && self.tc > 0 && self.phase_ok() && self.bus.io()
    }

    /// DREG can take a byte for the target (a transfer out).
    fn dreg_room(&self) -> bool {
        self.xfer && self.tc > 0 && self.phase_ok() && !self.bus.io()
    }

    fn ssts(&self) -> u8 {
        let mut v = match self.state {
            State::Free => 0,
            State::Selecting => 0xA0,
            State::Connected => 0x80,
        };
        if self.xfer {
            v |= 0x30;
        }
        if self.tc == 0 {
            v |= 0x04;
        }
        if self.dreg_full() {
            v |= 0x02;
        } else {
            v |= 0x01;
        }
        v
    }

    fn psns(&self) -> u8 {
        let b = &self.bus;
        if self.state != State::Connected || !b.bsy() {
            return (self.atn as u8) << 5;
        }
        ((b.req() && !self.ack) as u8) << 7
            | (self.ack as u8) << 6
            | (self.atn as u8) << 5
            | 1 << 3
            | (b.msg() as u8) << 2
            | (b.cd() as u8) << 1
            | b.io() as u8
    }

    /// After the bus moved: a target that let go of it has disconnected; a
    /// transfer ends when its count runs out or the target changes phase.
    fn settle(&mut self, ctx: &mut Ctx) {
        if self.state == State::Connected && !self.bus.bsy() {
            self.state = State::Free;
            self.xfer = false;
            self.ack = false;
            self.ints |= INT_DISCONNECTED;
        }
        if self.xfer {
            if self.tc == 0 {
                self.xfer = false;
                self.ints |= INT_COMPLETE;
            } else if self.bus.req() && !self.phase_ok() {
                self.xfer = false;
                self.ints |= INT_SERVICE;
            }
        }
        let on = self.ints != 0 && self.sctl & 0x81 == 0x01;
        ctx.set_signal(self.int, on as u32);
        ctx.set_signal(self.drq, (self.dreg_full() || self.dreg_room()) as u32);
    }

    fn select(&mut self) {
        let mut ids = self.temp;
        if self.sctl & 0x10 != 0 {
            ids &= !(1 << self.bdid);
        }
        let target = (0..8).find(|&i| ids & (1 << i) != 0);
        if let Some(t) = target {
            if self.bus.select(t, self.atn) {
                self.state = State::Connected;
                self.ints |= INT_COMPLETE;
                return;
            }
        }
        self.state = State::Selecting;
        self.ints |= INT_TIMEOUT;
    }

    fn command(&mut self, v: u8) {
        let old = self.scmd;
        self.scmd = v;
        if v & 0x10 != 0 && old & 0x10 == 0 {
            self.bus.reset();
            self.state = State::Free;
            self.xfer = false;
            self.ack = false;
            self.ints |= INT_RESET;
        }
        match v >> 5 {
            0 => {
                if self.state == State::Selecting {
                    self.state = State::Free;
                }
            }
            1 => {
                if self.state == State::Free && self.sctl & 0x80 == 0 {
                    self.select();
                }
            }
            2 => self.atn = false,
            3 => self.atn = true,
            4 => {
                if self.state == State::Connected {
                    self.xfer = true;
                }
            }
            5 => self.xfer = false,
            6 => self.ack = false,
            7 if self.state == State::Connected && self.bus.req() && !self.ack => {
                if self.bus.io() {
                    self.temp = self.bus.read();
                } else {
                    if self.bus.phase() == Phase::MsgOut {
                        self.atn = false;
                    }
                    self.bus.write(self.temp);
                }
                self.ack = true;
            }
            _ => {}
        }
    }

    fn read_dreg(&mut self) -> u8 {
        if self.dreg_full() {
            self.tc -= 1;
            self.bus.read()
        } else {
            0
        }
    }

    fn write_dreg(&mut self, v: u8) {
        if self.dreg_room() {
            self.tc -= 1;
            if self.bus.phase() == Phase::MsgOut {
                self.atn = false;
            }
            self.bus.write(v);
        }
    }
}

impl Device for Mb89352 {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.bus.reset();
        self.bdid = 7;
        self.sctl = 0x80;
        self.scmd = 0;
        self.ints = 0;
        self.sdgc = 0;
        self.pctl = 0;
        self.temp = 0;
        self.tc = 0;
        self.state = State::Free;
        self.atn = false;
        self.ack = false;
        self.xfer = false;
        self.settle(ctx);
    }

    fn io_regs(&self) -> u32 {
        16
    }

    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        let v = match reg {
            0 => 1 << self.bdid,
            1 => self.sctl,
            2 => self.scmd,
            4 => self.ints,
            5 => self.psns(),
            6 => self.ssts(),
            7 => 0,
            8 => self.pctl,
            9 => 0,
            10 => self.read_dreg(),
            11 => self.temp,
            12 => (self.tc >> 16) as u8,
            13 => (self.tc >> 8) as u8,
            14 => self.tc as u8,
            _ => 0xFF,
        };
        if reg == 10 {
            self.settle(ctx);
        }
        v
    }

    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        match reg {
            0 => self.bdid = v & 7,
            1 => {
                self.sctl = v;
                if v & 0x80 != 0 {
                    // reset and disable: the SPC lets go (the bus is left alone)
                    self.state = State::Free;
                    self.xfer = false;
                    self.ack = false;
                    self.ints = 0;
                    self.tc = 0;
                }
            }
            2 => self.command(v),
            4 => {
                self.ints &= !v;
                // a timed-out selection: given up when TEMP is 0, else tried again
                if v & INT_TIMEOUT != 0 && self.state == State::Selecting {
                    if self.temp == 0 {
                        self.state = State::Free;
                        self.ints |= INT_TIMEOUT;
                    } else {
                        self.state = State::Free;
                        self.select();
                    }
                }
            }
            5 => self.sdgc = v,
            8 => self.pctl = v,
            10 => self.write_dreg(v),
            11 => self.temp = v,
            12 => self.tc = (self.tc & 0x00FFFF) | (v as u32) << 16,
            13 => self.tc = (self.tc & 0xFF00FF) | (v as u32) << 8,
            14 => self.tc = (self.tc & 0xFFFF00) | v as u32,
            _ => {}
        }
        self.settle(ctx);
    }

    fn media_slots(&self) -> Vec<String> {
        self.bus.slot_names(&self.prefix)
    }
    fn media_info(&self, slot: usize) -> MediaInfo {
        self.bus.media_info(slot, &["hds", "hdi", "nhd", "img"])
    }
    fn media_insert(&mut self, slot: usize, data: Vec<u8>, name: &str, _ctx: &mut Ctx) -> Result<(), String> {
        self.bus.media_insert(slot, data, name)
    }
    fn media_eject(&mut self, slot: usize, _ctx: &mut Ctx) -> Option<Vec<u8>> {
        self.bus.media_eject(slot)
    }
    fn media_save(&self, slot: usize) -> Option<Vec<u8>> {
        self.bus.media_save(slot)
    }
    fn media_saved(&mut self, slot: usize) {
        self.bus.media_saved(slot)
    }
    fn media_status(&self, slot: usize) -> MediaStatus {
        self.bus.media_status(slot)
    }
    fn media_command(&mut self, slot: usize, cmd: MediaCmd, _ctx: &mut Ctx) -> Result<(), String> {
        self.bus.media_command(slot, cmd)
    }
    fn media_blank_sizes(&self, _slot: usize) -> Vec<u32> {
        self.bus.blank_sizes()
    }

    fn debug_state(&self) -> String {
        format!(
            "state={:?} sctl={:02X} ints={:02X} psns={:02X} ssts={:02X} pctl={:02X} tc={} phase={:?} target={}",
            self.state,
            self.sctl,
            self.ints,
            self.psns(),
            self.ssts(),
            self.pctl,
            self.tc,
            self.bus.phase(),
            self.bus.target()
        )
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.bdid);
        s.f(&mut self.sctl);
        s.f(&mut self.scmd);
        s.f(&mut self.ints);
        s.f(&mut self.sdgc);
        s.f(&mut self.pctl);
        s.f(&mut self.temp);
        s.f(&mut self.tc);
        s.f(&mut self.state);
        s.f(&mut self.atn);
        s.f(&mut self.ack);
        s.f(&mut self.xfer);
        self.bus.state(s);
    }
}

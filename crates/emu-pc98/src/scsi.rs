//! The PC-9801-55 SCSI interface board: a WD33C93 (emu-chips' `wd33c93`) with its
//! disks, the board's own registers and the bank of its BIOS ROM. What the ports do
//! was read out of NEC's SCSI BIOS, the only thing that is known to drive them here.
//!
//! regs:    0 = the chip's register number (CC0h written) / its auxiliary status
//!          (CC0h read), 1 = the register (CC2h), 2 = the board's control (CC4h), 3 =
//!          the DMA acknowledge
//!   CC4h   read: bits 1-0 the DMA channel; written: bit 0 DMA on, bit 1 DMA off
//!   registers past the chip's own, through CC0h / CC2h:
//!   30h    bit 6 the ROM bank, bit 2 the interrupt reaches the bus, bit 1 resets the
//!          chip and the SCSI bus
//!   33h    read: the switches, bits 5-3 the interrupt (0 INT0, 1 INT1, 2 INT2, 3
//!          INT3, 4 INT5, 5 INT6), bits 2-0 the board's SCSI ID (7)
//! inputs:  int_sel (the interrupt switch, as above), connected (0: not fitted)
//! outputs: irq, drq, bank (of the ROM)
//! params:  slot_prefix ("scsi"), ids (4: the slots, ID 0 to ids - 1), sizes (the new
//!          disks offered, MB), dma (0: the channel CC4h tells)
//!
//! NEC's BIOS stops the machine at a disk that is not NEC's, so these say they are;
//! it takes their shape from MODE SENSE, so new ones have a real one (8 heads, 32
//! sectors of 512 bytes). Images: HDI, NHD, THD or raw 512-byte blocks.

use emu_chips::hdimage::{BlankSpec, Geometry, HdFormat};
use emu_chips::scsi::ScsiBus;
use emu_chips::wd33c93::Wd33c93;
use emu_core::{BuildCtx, Ctx, DevId, Device, MediaCmd, MediaInfo, MediaStatus, SigId, StateIo};

const BANK_ROM: u8 = 0x40;
const BANK_INT: u8 = 0x04;
const BANK_RESET: u8 = 0x02;

pub struct Pc98Scsi {
    id: DevId,
    chip: Wd33c93,
    prefix: String,
    dma: u8,
    bank: u8,
    dma_on: bool,
    irq: SigId,
    drq: SigId,
    rom_bank: SigId,
    int_sel: SigId,
    connected: SigId,
}

fn blank(mb: u32) -> BlankSpec {
    // a cylinder is 128KB
    BlankSpec { mb, geometry: Geometry::new(mb * 8, 8, 32, 512), format: HdFormat::Hdi }
}

impl Pc98Scsi {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let ids = bc.int("ids", 4).clamp(1, 7) as usize;
        let sizes: Vec<u32> = match bc.table.get("sizes").and_then(|v| v.as_array()) {
            Some(a) => a.iter().filter_map(|v| v.as_integer()).map(|v| v as u32).collect(),
            None => vec![40, 100, 200, 500],
        };
        let mut bus = ScsiBus::new(ids, sizes.into_iter().map(blank).collect());
        bus.nec = true;
        Ok(Pc98Scsi {
            id: bc.id,
            chip: Wd33c93::new(bus),
            prefix: bc.str("slot_prefix").unwrap_or("scsi").to_string(),
            dma: bc.int("dma", 0) as u8 & 3,
            bank: 0,
            dma_on: false,
            irq: bc.output("irq"),
            drq: bc.output("drq"),
            rom_bank: bc.output("bank"),
            int_sel: bc.input("int_sel", 3),
            connected: bc.input("connected", 1),
        })
    }

    fn present(&self, ctx: &Ctx) -> bool {
        ctx.signal(self.connected) != 0
    }

    fn update(&mut self, ctx: &mut Ctx) {
        match self.chip.next_status() {
            Some(delay) if !ctx.is_scheduled(self.id, 0) => ctx.schedule_in(self.id, 0, delay),
            None => ctx.cancel(self.id, 0),
            _ => {}
        }
        ctx.set_signal(self.rom_bank, (self.bank & BANK_ROM != 0) as u32);
        ctx.set_signal(self.irq, (self.chip.int() && self.bank & BANK_INT != 0) as u32);
        ctx.set_signal(self.drq, (self.dma_on && self.chip.drq()) as u32);
    }
}

impl Device for Pc98Scsi {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.chip.reset();
        self.bank = 0;
        self.dma_on = false;
        self.update(ctx);
    }

    fn io_regs(&self) -> u32 {
        4
    }

    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        if !self.present(ctx) {
            return 0xFF;
        }
        let v = match (reg, self.chip.address()) {
            (0, _) => self.chip.aux(),
            (1, 0x30) => self.bank,
            (1, 0x33) => (ctx.signal(self.int_sel) as u8 & 7) << 3 | 7,
            (1, _) => self.chip.read(),
            (2, _) => self.dma,
            (3, _) => self.chip.dma_read(),
            _ => 0xFF,
        };
        self.update(ctx);
        v
    }

    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        if !self.present(ctx) {
            return;
        }
        match (reg, self.chip.address()) {
            (0, _) => self.chip.set_address(v),
            (1, 0x30) => {
                if v & BANK_RESET != 0 {
                    self.chip.reset();
                    self.chip.set_address(0x30);
                }
                self.bank = v;
            }
            (1, _) => self.chip.write(v),
            (2, _) => {
                if v & 2 != 0 {
                    self.dma_on = false;
                } else if v & 1 != 0 {
                    self.dma_on = true;
                }
            }
            (3, _) => self.chip.dma_write(v),
            _ => {}
        }
        self.update(ctx);
    }

    fn on_event(&mut self, _tag: u32, ctx: &mut Ctx) {
        self.chip.deliver();
        self.update(ctx);
    }

    fn media_slots(&self) -> Vec<String> {
        self.chip.bus.slot_names(&self.prefix)
    }
    fn media_info(&self, slot: usize) -> MediaInfo {
        self.chip.bus.media_info(slot, &["hdi", "nhd", "thd", "hds", "hdd", "img"])
    }
    fn media_insert(&mut self, slot: usize, data: Vec<u8>, name: &str, _ctx: &mut Ctx) -> Result<(), String> {
        self.chip.bus.media_insert(slot, data, name)
    }
    fn media_eject(&mut self, slot: usize, _ctx: &mut Ctx) -> Option<Vec<u8>> {
        self.chip.bus.media_eject(slot)
    }
    fn media_save(&self, slot: usize) -> Option<Vec<u8>> {
        self.chip.bus.media_save(slot)
    }
    fn media_saved(&mut self, slot: usize) {
        self.chip.bus.media_saved(slot)
    }
    fn media_status(&self, slot: usize) -> MediaStatus {
        self.chip.bus.media_status(slot)
    }
    fn media_command(&mut self, slot: usize, cmd: MediaCmd, _ctx: &mut Ctx) -> Result<(), String> {
        self.chip.bus.media_command(slot, cmd)
    }
    fn media_blank_sizes(&self, _slot: usize) -> Vec<u32> {
        self.chip.bus.blank_sizes()
    }

    fn debug_state(&self) -> String {
        format!("bank={:02X} dma={} {}", self.bank, self.dma_on, self.chip.debug_state())
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.bank);
        s.f(&mut self.dma_on);
        self.chip.state(s);
    }
}

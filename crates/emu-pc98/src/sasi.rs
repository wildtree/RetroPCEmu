//! The PC-9801-27 SASI hard disk interface (and the same interface built into the
//! machines with a SASI drive inside), after NEC's PC-9800 technical data book:
//!
//! regs:    0 = data (80h: ODR written, IDR read), 1 = control (82h written: OCR) /
//!          status (82h read: ISR), 2 = the DMA acknowledge (the data register for
//!          the DMA controller, channel 0)
//!   OCR    bit 7 CHEN, 6 NRDSW (1: ISR shows the bus, 0: the drive-type switches),
//!          5 SEL, 3 RST (1 -> 0 resets the bus), 1 DMAE, 0 INTE
//!   ISR    NRDSW = 1: bit 7 REQ, 6 ACK (0), 5 BSY, 4 MSG, 3 C/D, 2 I/O, 0 INT
//!          NRDSW = 0: bits 7-6 the controller type (00: PC-9801-27), 5-3 drive #1's
//!          type, 2-0 drive #2's: 000 5MB, 001 10MB, 100 20MB, 110 40MB, 111 none
//! inputs:  tc (the DMA controller's terminal count: no more DRQ until DMAE is
//!          written again), connected (0: the board is not fitted; default 1)
//! outputs: irq (INT3 / IR9 on the PC-9801), drq (DMA channel 0)
//! params:  slot_prefix ("hdd")
//!
//! The drives: #1 and #2 are LUN 0 and 1 of the controller at ID 0 (selected with
//! data 01h); 256-byte sectors, 33 a track. Images: HDI, NHD, THD, or raw sectors
//! of one of the drives' sizes. DMA mode (DMAE): DRQ while the bus is in a data
//! phase. INTE: INT when the bus reaches the status phase, or a data phase that DMA
//! does not serve; INTE = 0 clears it.

use emu_chips::hdimage::{BlankSpec, Geometry, HdFormat};
use emu_chips::sasi::{Phase, SasiBus};
use emu_core::{BuildCtx, Ctx, Device, MediaCmd, MediaInfo, MediaStatus, SigId, StateIo};

const OCR_NRDSW: u8 = 0x40;
const OCR_SEL: u8 = 0x20;
const OCR_RST: u8 = 0x08;
const OCR_DMAE: u8 = 0x02;
const OCR_INTE: u8 = 0x01;

/// The drives NEC sold (sectors of 256 bytes, 33 a track): (MB, cylinders, heads).
/// 20MB drives came in two shapes (308 x 8 "thick", 615 x 4 "thin").
const SIZES: [(u32, u32, u32); 7] = [(5, 153, 4), (10, 310, 4), (15, 310, 6), (20, 310, 8), (20, 615, 4), (30, 615, 6), (40, 615, 8)];

fn geometry(cyl: u32, heads: u32) -> Geometry {
    Geometry::new(cyl, heads, 33, 256)
}

/// A raw image's shape from its size: a known drive, or 8 (or 4) heads.
fn raw_geometry(n: usize) -> Option<Geometry> {
    if let Some(&(_, c, h)) = SIZES.iter().find(|&&(_, c, h)| geometry(c, h).bytes() == n) {
        return Some(geometry(c, h));
    }
    for h in [8, 4] {
        let cyl = 33 * 256 * h as usize;
        if n > 0 && n % cyl == 0 {
            return Some(geometry((n / cyl) as u32, h));
        }
    }
    None
}

pub struct Pc98Sasi {
    bus: SasiBus,
    prefix: String,
    ocr: u8,
    odr: u8,
    /// the DMAE flip-flop: DMA may serve the data phase (until TC)
    dma_ok: bool,
    int_ff: bool,
    irq: SigId,
    drq: SigId,
    connected: SigId,
}

impl Pc98Sasi {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        bc.input_listen("tc", 0, 0);
        let blanks = [(5, 153, 4), (10, 310, 4), (20, 310, 8), (40, 615, 8)]
            .iter()
            .map(|&(mb, c, h)| BlankSpec { mb, geometry: geometry(c, h), format: HdFormat::Hdi })
            .collect();
        Ok(Pc98Sasi {
            bus: SasiBus::new(&[(0, 0), (0, 1)], blanks, raw_geometry),
            prefix: bc.str("slot_prefix").unwrap_or("hdd").to_string(),
            ocr: 0,
            odr: 0,
            dma_ok: false,
            int_ff: false,
            irq: bc.output("irq"),
            drq: bc.output("drq"),
            connected: bc.input("connected", 1),
        })
    }

    fn present(&self, ctx: &Ctx) -> bool {
        ctx.signal(self.connected) != 0
    }

    /// The type switch of drive `slot` (3 bits).
    fn drive_type(&self, slot: usize) -> u8 {
        match self.bus.disk(slot) {
            None => 7,
            Some(d) => match d.total_sectors() {
                n if n < 30000 => 0,
                n if n < 60000 => 1,
                n if n < 120000 => 4,
                _ => 6,
            },
        }
    }

    fn dma_on(&self) -> bool {
        self.ocr & OCR_DMAE != 0 && self.dma_ok
    }

    fn update(&mut self, ctx: &mut Ctx) {
        if self.ocr & OCR_INTE == 0 {
            self.int_ff = false;
        } else if self.bus.req() && (self.bus.phase() == Phase::Status || (self.bus.data_phase() && !self.dma_on())) {
            self.int_ff = true;
        }
        ctx.set_signal(self.irq, self.int_ff as u32);
        ctx.set_signal(self.drq, (self.dma_on() && self.bus.data_phase()) as u32);
    }

    fn isr(&self) -> u8 {
        if self.ocr & OCR_NRDSW == 0 {
            return (self.drive_type(0) << 3) | self.drive_type(1);
        }
        let b = &self.bus;
        (b.req() as u8) << 7 | (b.bsy() as u8) << 5 | (b.msg() as u8) << 4 | (b.cd() as u8) << 3 | (b.io() as u8) << 2 | self.int_ff as u8
    }
}

impl Device for Pc98Sasi {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.bus.reset();
        self.ocr = 0;
        self.odr = 0;
        self.dma_ok = false;
        self.int_ff = false;
        self.update(ctx);
    }

    fn io_regs(&self) -> u32 {
        3
    }

    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        if !self.present(ctx) {
            return 0xFF;
        }
        let v = match reg {
            0 | 2 => {
                if self.bus.io() {
                    self.bus.read()
                } else {
                    0xFF
                }
            }
            1 => self.isr(),
            _ => 0xFF,
        };
        self.update(ctx);
        v
    }

    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        if !self.present(ctx) {
            return;
        }
        match reg {
            0 | 2 => {
                self.odr = v;
                if matches!(self.bus.phase(), Phase::Command | Phase::DataOut) {
                    self.bus.write(v);
                }
            }
            1 => {
                let old = self.ocr;
                self.ocr = v;
                if old & OCR_RST != 0 && v & OCR_RST == 0 {
                    self.bus.reset();
                }
                if v & OCR_DMAE != 0 {
                    self.dma_ok = true;
                }
                if v & OCR_SEL != 0 && old & OCR_SEL == 0 {
                    self.bus.select(self.odr);
                }
            }
            _ => {}
        }
        self.update(ctx);
    }

    fn on_signal(&mut self, _input: u32, value: u32, ctx: &mut Ctx) {
        if value != 0 {
            self.dma_ok = false;
            self.update(ctx);
        }
    }

    fn media_slots(&self) -> Vec<String> {
        self.bus.slot_names(&self.prefix)
    }
    fn media_info(&self, slot: usize) -> MediaInfo {
        self.bus.media_info(slot, &["hdi", "nhd", "thd", "hdd", "img"])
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
        format!("ocr={:02X} isr={:02X} phase={:?} dma_ok={} int={}", self.ocr, self.isr(), self.bus.phase(), self.dma_ok, self.int_ff)
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.ocr);
        s.f(&mut self.odr);
        s.f(&mut self.dma_ok);
        s.f(&mut self.int_ff);
        self.bus.state(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_sizes() {
        assert_eq!(raw_geometry(geometry(310, 8).bytes()), Some(geometry(310, 8)));
        assert_eq!(raw_geometry(geometry(615, 4).bytes()), Some(geometry(615, 4)));
        assert_eq!(raw_geometry(geometry(100, 8).bytes()), Some(geometry(100, 8)));
        assert_eq!(raw_geometry(1000), None);
    }
}

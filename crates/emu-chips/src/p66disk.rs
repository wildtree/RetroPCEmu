//! NEC PC-6601 built-in floppy disk interface: a uPD765A whose data moves by DMA
//! to and from a 1KB buffer the CPU sees through ports D0h-D3h. After PC6001VX
//! (DSK66), which the compatible BASIC ROMs are written against.
//!
//! | reg | port | read | write |
//! |---|---|---|---|
//! | 0-3 | D0h-D3h | buffer byte | buffer byte |
//! | 4 | D4h | 0 (motor status) | - |
//! | 5 | D6h | - | motor / drive select (ignored) |
//! | 6 | D8h | - | write precompensation (ignored) |
//! | 7 | DAh | - | DMA length: (0Fh - n) x 256 bytes |
//! | 8 | DCh | FDC main status | - |
//! | 9 | DDh | FDC data | FDC data |
//! | 10 | DEh | - | (ignored) |
//! | 11 | B1h | - | bit 2: external drive (the buffer ports go dead) |
//! | 12 | B2h | FFh while the FDC interrupts (bit 0 of B3h = 0), else 0Eh | - |
//! | 13 | B3h | - | bit 0: direction of B2h (1 = output) |
//!
//! The buffer address is the port's page (D0h-D3h = 0-3) and the upper half of the
//! port address (B of `IN r,(C)` / `OUT (C),r`): ((port & 3) << 8) | A8-A15.
//!
//! The DMA moves bytes as soon as the FDC has them and pulses TC after the
//! programmed length, so READ / WRITE DATA end when the length is done. Sectors
//! are found whatever their recorded density (D88 images of 1D disks differ).
//! Blank disks are formatted for disk BASIC (1D, 40 tracks x 16 sectors x 256 bytes,
//! directory on track 18).
//!
//! PC-6601SR (param `dd` = 1): the drives are 80-track 1DD drives. A 1DD disk
//! (D88 media byte 10h) has its tracks at cylinders 0-79; a 1D disk is seen as
//! PC6001VX's 1DD drive sees it: cylinder n reads the image's track entry n, so the
//! program double-steps to reach 1D track t (entry 2t). Blank disks are 1DD with the
//! 1D disk BASIC directory on track 18.
//!
//! params: drives (2), slot_prefix ("fdd"), sector_gap_us, dd.

use crate::upd765::Upd765;
use emu_core::{BuildCtx, Ctx, Device, MediaCmd, MediaInfo, MediaStatus, StateIo};

pub struct P66Disk {
    fdc: Upd765,
    buf: [u8; 0x400],
    /// DMA length in bytes, and how much of it has moved
    length: usize,
    moved: usize,
    ext_drive: bool,
    b2_out: bool,
}

impl P66Disk {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let mut fdc = Upd765::new(bc)?;
        fdc.check_density = false;
        fdc.dd = bc.int("dd", 0) != 0;
        fdc.blank_disk = if fdc.dd { crate::pc6031::blank_1dd_basic } else { crate::pc6031::blank_basic };
        Ok(P66Disk { fdc, buf: [0; 0x400], length: 0, moved: 0, ext_drive: false, b2_out: false })
    }

    fn buf_index(reg: u32, ctx: &Ctx) -> usize {
        ((reg as usize & 3) << 8) | ((ctx.io_port as usize >> 8) & 0xFF)
    }

    /// Move whatever the FDC has ready, ending the transfer after `length` bytes.
    fn pump(&mut self, ctx: &mut Ctx) {
        for _ in 0..0x10000 {
            match self.fdc.dma_request() {
                Some(write) => {
                    if self.moved >= self.length {
                        self.fdc.tc_pulse(ctx);
                        continue;
                    }
                    let i = self.moved & 0x3FF;
                    if write {
                        self.fdc.io_write(1, self.buf[i], ctx);
                    } else {
                        self.buf[i] = self.fdc.io_read(1, ctx);
                    }
                    self.moved += 1;
                }
                // the count ran out between sectors: TC before the FDC moves on
                None if self.moved >= self.length && self.fdc.executing() => self.fdc.tc_pulse(ctx),
                None => return,
            }
        }
    }
}

impl Device for P66Disk {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.fdc.reset(ctx);
        self.length = 0;
        self.moved = 0;
        self.ext_drive = false;
        self.b2_out = false;
    }
    fn io_regs(&self) -> u32 {
        14
    }
    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        match reg {
            0..=3 if self.ext_drive => 0xFF,
            0..=3 => self.buf[Self::buf_index(reg, ctx)],
            4 => 0x00,
            8 => self.fdc.io_read(0, ctx),
            9 => {
                let v = self.fdc.io_read(1, ctx);
                self.pump(ctx);
                v
            }
            12 => {
                if !self.b2_out && self.fdc.int_line() {
                    0xFF
                } else {
                    0x0E
                }
            }
            _ => 0xFF,
        }
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        match reg {
            0..=3 if !self.ext_drive => self.buf[Self::buf_index(reg, ctx)] = v,
            7 => self.length = if v <= 0x0F { (0x0F - v) as usize * 256 } else { 0 },
            9 => {
                // a new command restarts the DMA counter
                if self.fdc.dma_request().is_none() {
                    self.moved = 0;
                }
                self.fdc.io_write(1, v, ctx);
                self.pump(ctx);
            }
            11 => self.ext_drive = v & 0x04 != 0,
            13 => self.b2_out = v & 0x01 != 0,
            _ => {}
        }
    }
    fn on_signal(&mut self, input: u32, value: u32, ctx: &mut Ctx) {
        self.fdc.on_signal(input, value, ctx);
    }
    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        self.fdc.on_event(tag, ctx);
        self.pump(ctx);
    }

    fn media_slots(&self) -> Vec<String> {
        self.fdc.media_slots()
    }
    fn media_info(&self, slot: usize) -> MediaInfo {
        self.fdc.media_info(slot)
    }
    fn media_insert(&mut self, slot: usize, data: Vec<u8>, name: &str, ctx: &mut Ctx) -> Result<(), String> {
        self.fdc.media_insert(slot, data, name, ctx)
    }
    fn media_eject(&mut self, slot: usize, ctx: &mut Ctx) -> Option<Vec<u8>> {
        self.fdc.media_eject(slot, ctx)
    }
    fn media_saved(&mut self, slot: usize) {
        self.fdc.media_saved(slot);
    }
    fn media_save(&self, slot: usize) -> Option<Vec<u8>> {
        self.fdc.media_save(slot)
    }
    fn media_status(&self, slot: usize) -> MediaStatus {
        self.fdc.media_status(slot)
    }
    fn media_command(&mut self, slot: usize, cmd: MediaCmd, ctx: &mut Ctx) -> Result<(), String> {
        self.fdc.media_command(slot, cmd, ctx)
    }
    fn debug_state(&self) -> String {
        format!("len={} moved={} ext={} b2out={} {}", self.length, self.moved, self.ext_drive, self.b2_out, self.fdc.debug_state())
    }

    fn state(&mut self, s: &mut StateIo) {
        self.fdc.state(s);
        s.raw(&mut self.buf);
        s.f(&mut self.length);
        s.f(&mut self.moved);
        s.f(&mut self.ext_drive);
        s.f(&mut self.b2_out);
    }
}

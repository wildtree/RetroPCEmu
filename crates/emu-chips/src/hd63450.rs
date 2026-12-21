//! Hitachi HD63450 DMA controller (Motorola MC68450): four channels moving
//! bytes, words or long words between memory and devices (or memory), started by
//! the device's request line or by the controller itself, with array and linked
//! array chaining and the continue mode.
//!
//! regs:    the chip's 256 bytes: channel n at n * 40h: 00h CSR (writing 1s clears
//!          COC / BLC / NDT / ERR / DIT / PCT), 01h CER, 04h DCR, 05h OCR, 06h SCR,
//!          07h CCR, 0Ah MTC, 0Ch MAR, 14h DAR, 1Ah BTC, 1Ch BAR, 25h NIV, 27h EIV,
//!          29h MFC, 2Dh CPR, 31h DFC, 39h BFC; FFh GCR
//! inputs:  req0-req3 (a channel waiting for its device's request (OCR REQG = 10b,
//!          or 11b after the first) moves one operand on each rising edge, and
//!          keeps moving while the line stays high)
//! outputs: int (a channel with CCR INT set has finished, or found an error),
//!          done0-done3 (pulsed when a channel's last operand has moved: a
//!          floppy controller's terminal count)
//! params:  space (the memory space it works in), dack_space (optional: an I/O
//!          space whose port n, when something is bound there, is channel n's
//!          device instead of the device address register: a device that needs
//!          the acknowledge to drop its request), cpu (the device to hold off
//!          the bus), cycles (CPU cycles per operand moved, 6)
//!
//! An operand of a device with an 8-bit port (DCR DPS = 0) is moved a byte at a
//! time at DAR, DAR + 2, ...; the device address counts by 2 per byte. The
//! interrupt acknowledge (`int_ack`) answers NIV (EIV after an error) of the
//! highest-priority channel that is interrupting. Requests by the controller
//! itself (REQG 00b / 01b) move the whole block at once.

use emu_core::io::{IoId, IoRead};
use emu_core::memory::SpaceId;
use emu_core::{BuildCtx, Ctx, DevId, Device, SigId, StateIo};

const CSR_COC: u8 = 0x80;
const CSR_BLC: u8 = 0x40;
const CSR_NDT: u8 = 0x20;
const CSR_ERR: u8 = 0x10;
const CSR_ACT: u8 = 0x08;

const CCR_STR: u8 = 0x80;
const CCR_CNT: u8 = 0x40;
const CCR_HLT: u8 = 0x20;
const CCR_SAB: u8 = 0x10;
const CCR_INT: u8 = 0x08;

#[derive(Clone, Copy, Default)]
struct Chan {
    csr: u8,
    cer: u8,
    dcr: u8,
    ocr: u8,
    scr: u8,
    ccr: u8,
    mtc: u16,
    mar: u32,
    dar: u32,
    btc: u16,
    bar: u32,
    niv: u8,
    eiv: u8,
    mfc: u8,
    cpr: u8,
    dfc: u8,
    bfc: u8,
    /// the first operand of REQG 11b has moved: wait for the device from now on
    started: bool,
}

impl emu_core::state::StateField for Chan {
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.csr);
        s.f(&mut self.cer);
        s.f(&mut self.dcr);
        s.f(&mut self.ocr);
        s.f(&mut self.scr);
        s.f(&mut self.ccr);
        s.f(&mut self.mtc);
        s.f(&mut self.mar);
        s.f(&mut self.dar);
        s.f(&mut self.btc);
        s.f(&mut self.bar);
        s.f(&mut self.niv);
        s.f(&mut self.eiv);
        s.f(&mut self.mfc);
        s.f(&mut self.cpr);
        s.f(&mut self.dfc);
        s.f(&mut self.bfc);
        s.f(&mut self.started);
    }
}

pub struct Hd63450 {
    id: DevId,
    space: SpaceId,
    dack: Option<IoId>,
    cpu: Option<DevId>,
    cycles: u64,
    req: [SigId; 4],
    int_out: SigId,
    done_out: [SigId; 4],
    ch: [Chan; 4],
    gcr: u8,
    /// guard against a device that keeps its request up for ever
    busy: bool,
}

fn put_byte(x: u32, shift: u32, v: u8) -> u32 {
    (x & !(0xFF << shift)) | ((v as u32) << shift)
}

impl Hd63450 {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let req = [0, 1, 2, 3].map(|n| bc.input_listen(&format!("req{}", n), 0, n));
        let dack = if bc.table.contains_key("dack_space") { Some(bc.iospace("dack_space")?) } else { None };
        Ok(Hd63450 {
            id: bc.id,
            space: bc.space("space")?,
            dack,
            cpu: bc.device("cpu")?,
            cycles: bc.int("cycles", 6).max(0) as u64,
            req,
            int_out: bc.output("int"),
            done_out: [bc.output("done0"), bc.output("done1"), bc.output("done2"), bc.output("done3")],
            ch: [Chan::default(); 4],
            gcr: 0,
            busy: false,
        })
    }

    fn interrupting(&self, c: &Chan) -> bool {
        c.ccr & CCR_INT != 0 && c.csr & (CSR_COC | CSR_BLC | CSR_NDT | CSR_ERR) != 0
    }

    fn update_int(&self, ctx: &mut Ctx) {
        let on = self.ch.iter().any(|c| self.interrupting(c));
        ctx.set_signal(self.int_out, on as u32);
    }

    fn reg_read(&self, reg: u32) -> u8 {
        if reg == 0xFF {
            return self.gcr;
        }
        let c = &self.ch[(reg >> 6) as usize & 3];
        match reg & 0x3F {
            0x00 => c.csr,
            0x01 => c.cer,
            0x04 => c.dcr,
            0x05 => c.ocr,
            0x06 => c.scr,
            0x07 => c.ccr,
            0x0A => (c.mtc >> 8) as u8,
            0x0B => c.mtc as u8,
            0x0C..=0x0F => (c.mar >> (8 * (0x0F - (reg & 0x3F)))) as u8,
            0x14..=0x17 => (c.dar >> (8 * (0x17 - (reg & 0x3F)))) as u8,
            0x1A => (c.btc >> 8) as u8,
            0x1B => c.btc as u8,
            0x1C..=0x1F => (c.bar >> (8 * (0x1F - (reg & 0x3F)))) as u8,
            0x25 => c.niv,
            0x27 => c.eiv,
            0x29 => c.mfc,
            0x2D => c.cpr,
            0x31 => c.dfc,
            0x39 => c.bfc,
            _ => 0xFF,
        }
    }

    fn reg_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        if reg == 0xFF {
            self.gcr = v;
            return;
        }
        let n = (reg >> 6) as usize & 3;
        let r = reg & 0x3F;
        let c = &mut self.ch[n];
        match r {
            0x00 => {
                c.csr &= !(v & 0xF6);
                if c.csr & CSR_ERR == 0 {
                    c.cer = 0;
                }
            }
            0x04 => c.dcr = v,
            0x05 => c.ocr = v,
            0x06 => c.scr = v,
            0x07 => {
                let old = c.ccr;
                c.ccr = v & 0x7F;
                if v & CCR_SAB != 0 && c.csr & CSR_ACT != 0 {
                    c.ccr &= !CCR_SAB;
                    self.error(n, 0x11, ctx);
                } else if v & CCR_STR != 0 {
                    self.start(n, ctx);
                } else if old & CCR_HLT != 0 && v & CCR_HLT == 0 {
                    self.kick(n, ctx);
                }
            }
            0x0A => c.mtc = (c.mtc & 0x00FF) | ((v as u16) << 8),
            0x0B => c.mtc = (c.mtc & 0xFF00) | v as u16,
            0x0C..=0x0F => c.mar = put_byte(c.mar, 8 * (0x0F - r), v),
            0x14..=0x17 => c.dar = put_byte(c.dar, 8 * (0x17 - r), v),
            0x1A => c.btc = (c.btc & 0x00FF) | ((v as u16) << 8),
            0x1B => c.btc = (c.btc & 0xFF00) | v as u16,
            0x1C..=0x1F => c.bar = put_byte(c.bar, 8 * (0x1F - r), v),
            0x25 => c.niv = v,
            0x27 => c.eiv = v,
            0x29 => c.mfc = v,
            0x2D => c.cpr = v,
            0x31 => c.dfc = v,
            0x39 => c.bfc = v,
            _ => {}
        }
        self.update_int(ctx);
    }

    fn error(&mut self, n: usize, code: u8, ctx: &mut Ctx) {
        let c = &mut self.ch[n];
        c.csr = (c.csr & !CSR_ACT) | CSR_ERR | CSR_COC;
        c.cer = code;
        self.update_int(ctx);
    }

    fn rd32(&self, ctx: &mut Ctx, a: u32) -> u32 {
        (0..4).fold(0, |acc, i| (acc << 8) | ctx.read(self.space, a.wrapping_add(i)) as u32)
    }

    /// Load the next block of a chain: false when there is none.
    fn chain_next(&mut self, n: usize, ctx: &mut Ctx) -> bool {
        let c = self.ch[n];
        match (c.ocr >> 2) & 3 {
            2 => {
                // array chaining: BTC entries of (address, count) at BAR
                if c.btc == 0 {
                    return false;
                }
                let mar = self.rd32(ctx, c.bar);
                let mtc = (ctx.read(self.space, c.bar + 4) as u16) << 8 | ctx.read(self.space, c.bar + 5) as u16;
                let c = &mut self.ch[n];
                c.mar = mar;
                c.mtc = mtc;
                c.bar = c.bar.wrapping_add(6);
                c.btc -= 1;
                true
            }
            3 => {
                // linked array chaining: (address, count, next) at BAR, until next = 0
                if c.bar == 0 {
                    return false;
                }
                let mar = self.rd32(ctx, c.bar);
                let mtc = (ctx.read(self.space, c.bar + 4) as u16) << 8 | ctx.read(self.space, c.bar + 5) as u16;
                let next = self.rd32(ctx, c.bar + 6);
                let c = &mut self.ch[n];
                c.mar = mar;
                c.mtc = mtc;
                c.bar = next;
                true
            }
            _ => false,
        }
    }

    fn start(&mut self, n: usize, ctx: &mut Ctx) {
        let c = &mut self.ch[n];
        c.ccr &= !CCR_STR;
        if c.csr & CSR_ACT != 0 || c.csr & (CSR_COC | CSR_BLC | CSR_NDT | CSR_ERR) != 0 {
            // started while busy or with the status not cleared: operation timing error
            self.error(n, 0x02, ctx);
            return;
        }
        c.csr |= CSR_ACT;
        c.started = false;
        if (c.ocr >> 2) & 3 >= 2 && !self.chain_next(n, ctx) {
            self.error(n, 0x0D, ctx);
            return;
        }
        if self.ch[n].mtc == 0 {
            self.error(n, 0x0D, ctx);
            return;
        }
        self.kick(n, ctx);
    }

    /// Serve channel `n` from an event: the device asking may be in the middle of
    /// its own call (raising its request line) and cannot be read from there.
    fn kick(&mut self, n: usize, ctx: &mut Ctx) {
        if !ctx.is_scheduled(self.id, n as u32) {
            let now = ctx.now();
            ctx.schedule(self.id, n as u32, now);
        }
    }

    /// Move what the channel may move now.
    fn service(&mut self, n: usize, ctx: &mut Ctx) {
        if self.busy {
            return;
        }
        self.busy = true;
        let mut guard = 0u32;
        loop {
            let c = self.ch[n];
            if c.csr & CSR_ACT == 0 || c.ccr & CCR_HLT != 0 {
                break;
            }
            let reqg = c.ocr & 3;
            let external = reqg == 2 || (reqg == 3 && c.started);
            if external && ctx.signal(self.req[n]) == 0 {
                break;
            }
            self.transfer(n, ctx);
            guard += 1;
            if guard > 0x100_0000 {
                break;
            }
        }
        self.busy = false;
        self.update_int(ctx);
    }

    fn dev_read(&self, n: usize, addr: u32, ctx: &mut Ctx) -> u8 {
        if let Some(io) = self.dack {
            if ctx.w.iospaces[io as usize].read.get(n).is_some_and(|h| *h != IoRead::None) {
                return ctx.io_read(io, n as u32);
            }
        }
        ctx.read(self.space, addr)
    }

    fn dev_write(&self, n: usize, addr: u32, v: u8, ctx: &mut Ctx) {
        if let Some(io) = self.dack {
            if ctx.w.iospaces[io as usize].write.get(n).is_some_and(|h| *h != emu_core::io::IoWrite::None) {
                return ctx.io_write(io, n as u32, v);
            }
        }
        ctx.write(self.space, addr, v)
    }

    /// One operand.
    fn transfer(&mut self, n: usize, ctx: &mut Ctx) {
        let c = self.ch[n];
        let size = match (c.ocr >> 4) & 3 {
            1 => 2,
            2 => 4,
            _ => 1,
        };
        let dev_to_mem = c.ocr & 0x80 != 0;
        let port16 = c.dcr & 0x08 != 0;
        let dstep: u32 = if port16 { 1 } else { 2 };
        let mut dar = c.dar;
        let mut mar = c.mar;
        for i in 0..size {
            let maddr = mar.wrapping_add(i);
            let daddr = dar.wrapping_add(if port16 { i } else { i * 2 });
            if dev_to_mem {
                let v = self.dev_read(n, daddr, ctx);
                ctx.write(self.space, maddr, v);
            } else {
                let v = ctx.read(self.space, maddr);
                self.dev_write(n, daddr, v, ctx);
            }
        }
        let count = |x: u32, mode: u8, by: u32| match mode & 3 {
            1 => x.wrapping_add(by),
            2 => x.wrapping_sub(by),
            _ => x,
        };
        mar = count(mar, c.scr >> 2, size);
        dar = count(dar, c.scr, size * dstep);
        if let Some(cpu) = self.cpu {
            ctx.stall_cpu(cpu, self.cycles * size.div_ceil(2) as u64);
        }
        let ch = &mut self.ch[n];
        ch.mar = mar;
        ch.dar = dar;
        ch.mtc = ch.mtc.wrapping_sub(1);
        ch.started = true;
        if ch.mtc != 0 {
            return;
        }
        // the block is done
        if (ch.ocr >> 2) & 3 >= 2 {
            if self.chain_next(n, ctx) && self.ch[n].mtc != 0 {
                return;
            }
        } else if ch.ccr & CCR_CNT != 0 {
            // continue mode: the next block from BAR / BTC
            ch.mar = ch.bar;
            ch.mtc = ch.btc;
            ch.ccr &= !CCR_CNT;
            ch.csr |= CSR_BLC;
            if ch.mtc != 0 {
                self.update_int(ctx);
                return;
            }
        }
        let ch = &mut self.ch[n];
        ch.csr = (ch.csr & !CSR_ACT) | CSR_COC;
        ctx.set_signal(self.done_out[n], 1);
        ctx.set_signal(self.done_out[n], 0);
        self.update_int(ctx);
    }
}

impl Device for Hd63450 {
    fn reset(&mut self, ctx: &mut Ctx) {
        for n in 0..4 {
            ctx.cancel(self.id, n);
        }
        self.ch = [Chan::default(); 4];
        for c in &mut self.ch {
            c.niv = 0x0F;
            c.eiv = 0x0F;
        }
        self.gcr = 0;
        self.update_int(ctx);
    }

    fn io_regs(&self) -> u32 {
        256
    }
    fn io_read(&mut self, reg: u32, _ctx: &mut Ctx) -> u8 {
        self.reg_read(reg & 0xFF)
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        self.reg_write(reg & 0xFF, v, ctx)
    }

    fn on_signal(&mut self, input: u32, value: u32, ctx: &mut Ctx) {
        if value != 0 && input < 4 && self.ch[input as usize].csr & CSR_ACT != 0 {
            self.kick(input as usize, ctx);
        }
    }

    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        self.service(tag as usize & 3, ctx);
    }

    fn int_ack(&mut self, _ctx: &mut Ctx) -> u8 {
        // the channel priorities (CPR), then the channel number
        let mut best: Option<usize> = None;
        for n in 0..4 {
            if self.interrupting(&self.ch[n]) && best.is_none_or(|b| self.ch[n].cpr & 3 < self.ch[b].cpr & 3) {
                best = Some(n);
            }
        }
        match best {
            Some(n) if self.ch[n].csr & CSR_ERR != 0 => self.ch[n].eiv,
            Some(n) => self.ch[n].niv,
            None => 0x0F,
        }
    }

    fn query(&self, key: &str) -> Option<i64> {
        let n: usize = key.strip_prefix("ch")?.get(..1)?.parse().ok()?;
        let c = self.ch.get(n)?;
        match &key[3..] {
            ".mar" => Some(c.mar as i64),
            ".mtc" => Some(c.mtc as i64),
            ".csr" => Some(c.csr as i64),
            _ => None,
        }
    }

    fn debug_state(&self) -> String {
        let mut s = format!("GCR={:02X}", self.gcr);
        for (n, c) in self.ch.iter().enumerate() {
            s.push_str(&format!(
                "\nch{}: CSR={:02X} CER={:02X} DCR={:02X} OCR={:02X} SCR={:02X} CCR={:02X} MTC={:04X} MAR={:08X} DAR={:08X} BTC={:04X} BAR={:08X} NIV={:02X} EIV={:02X}",
                n, c.csr, c.cer, c.dcr, c.ocr, c.scr, c.ccr, c.mtc, c.mar, c.dar, c.btc, c.bar, c.niv, c.eiv
            ));
        }
        s
    }

    fn state(&mut self, s: &mut StateIo) {
        s.slice(&mut self.ch);
        s.f(&mut self.gcr);
    }
}

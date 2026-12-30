//! Intel 8237A DMA controller (4 channels) with page (bank) registers.
//!
//! regs:    0-15 = the chip's registers by A3-A0 (0 ch0 address, 1 ch0 count, 2 ch1
//!          address ... 7 ch3 count, 8 status (r) / command (w), 9 request,
//!          10 single mask, 11 mode, 12 clear byte pointer, 13 temporary (r) /
//!          master clear (w), 14 clear masks, 15 all masks),
//!          16-19 = page register of channel 0-3 (address bits 16-23),
//!          20 = what happens at the end of a page (PC-98 port 29h, w; with
//!          `carry`: bits 1-0 channel, bits 3-2: 0 wrap in the 64KB, 1 in the 1MB,
//!          3 in the 16MB)
//! inputs:  dreq0..dreq3 (request lines, active high), dack0..dack3 (0: two devices
//!          share the channel, and this one says which asks; see dack_space),
//!          below_1mb (1: address bits 23-20 stay 0)
//! outputs: tc (pulsed when a channel's count runs out: the device's terminal count)
//! params:  space (memory side), dack_space (I/O space of the device side: channel n
//!          moves its byte by reading / writing port n there, which the device binds
//!          to its DMA acknowledge register; port n + 4 while the input dack<n> is up),
//!          carry (false: register 20 is not there)
//!
//! A request is served at the next scheduler event after DREQ rises, and the
//! channel then moves bytes for as long as DREQ stays up (a device that raises it
//! again at once is drained in one go). Verify transfers only count. Addresses
//! wrap within their 64KB page, unless register 20 says otherwise.

use emu_core::io::IoId;
use emu_core::memory::SpaceId;
use emu_core::{BuildCtx, Ctx, DevId, Device, SigId, StateIo};

#[derive(Clone, Copy, Default)]
struct Chan {
    base_addr: u16,
    base_count: u16,
    addr: u16,
    count: u16,
    mode: u8,
    page: u8,
}

pub struct I8237 {
    id: DevId,
    space: SpaceId,
    dack: IoId,
    dreq: [SigId; 4],
    dack_sel: [SigId; 4],
    tc_out: SigId,
    below_1mb: SigId,
    carry: bool,
    ch: [Chan; 4],
    command: u8,
    status: u8,
    mask: u8,
    soft_req: u8,
    flip: bool,
    temp: u8,
    /// register 20's mode of each channel
    wrap: [u8; 4],
}

impl I8237 {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let dreq = [0, 1, 2, 3].map(|i| bc.input_listen(&format!("dreq{}", i), 0, i));
        Ok(I8237 {
            id: bc.id,
            space: bc.space("space")?,
            dack: bc.iospace("dack_space")?,
            dreq,
            dack_sel: [0, 1, 2, 3].map(|i| bc.input(&format!("dack{}", i), 0)),
            tc_out: bc.output("tc"),
            below_1mb: bc.input("below_1mb", 0),
            carry: bc.bool("carry", false),
            ch: [Chan::default(); 4],
            command: 0,
            status: 0,
            mask: 0x0F,
            soft_req: 0,
            flip: false,
            temp: 0,
            wrap: [0; 4],
        })
    }

    fn requesting(&self, c: usize, ctx: &Ctx) -> bool {
        (ctx.signal(self.dreq[c]) != 0 || self.soft_req & (1 << c) != 0) && self.mask & (1 << c) == 0 && self.command & 0x04 == 0
    }

    fn kick(&mut self, c: usize, ctx: &mut Ctx) {
        if self.requesting(c, ctx) && !ctx.is_scheduled(self.id, c as u32) {
            let now = ctx.now();
            ctx.schedule(self.id, c as u32, now);
        }
    }

    /// One byte on channel `c`; true when its count ran out.
    fn transfer(&mut self, c: usize, ctx: &mut Ctx) -> bool {
        let ch = self.ch[c];
        let mut phys = ((ch.page as u32) << 16) | ch.addr as u32;
        if ctx.signal(self.below_1mb) != 0 {
            phys &= 0xF_FFFF;
        }
        let port = c as u32 + if ctx.signal(self.dack_sel[c]) != 0 { 4 } else { 0 };
        match (ch.mode >> 2) & 3 {
            1 => {
                // write: device to memory
                let v = ctx.io_read(self.dack, port);
                ctx.write(self.space, phys, v);
                self.temp = v;
            }
            2 => {
                // read: memory to device
                let v = ctx.read(self.space, phys);
                ctx.io_write(self.dack, port, v);
                self.temp = v;
            }
            _ => {}
        }
        let ch = &mut self.ch[c];
        let down = ch.mode & 0x20 != 0;
        let (addr, end) = if down { ch.addr.overflowing_sub(1) } else { ch.addr.overflowing_add(1) };
        ch.addr = addr;
        if end && self.wrap[c] != 0 {
            let next = if down { ch.page.wrapping_sub(1) } else { ch.page.wrapping_add(1) };
            let m = if self.wrap[c] == 1 { 0x0F } else { 0xFF };
            ch.page = (ch.page & !m) | (next & m);
        }
        let (count, done) = ch.count.overflowing_sub(1);
        ch.count = count;
        if done {
            self.status |= 1 << c;
            self.soft_req &= !(1 << c);
            if ch.mode & 0x10 != 0 {
                ch.addr = ch.base_addr;
                ch.count = ch.base_count;
            } else {
                self.mask |= 1 << c;
            }
            ctx.set_signal(self.tc_out, 1);
            ctx.set_signal(self.tc_out, 0);
        }
        done
    }
}

impl Device for I8237 {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.command = 0;
        self.status = 0;
        self.mask = 0x0F;
        self.soft_req = 0;
        self.flip = false;
        self.wrap = [0; 4];
        for c in 0..4 {
            ctx.cancel(self.id, c);
        }
        ctx.set_signal(self.tc_out, 0);
    }

    fn io_regs(&self) -> u32 {
        21
    }

    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        match reg {
            0..=7 => {
                let ch = &self.ch[(reg >> 1) as usize];
                let v = if reg & 1 == 0 { ch.addr } else { ch.count };
                self.flip = !self.flip;
                if self.flip { v as u8 } else { (v >> 8) as u8 }
            }
            8 => {
                let mut req = 0;
                for c in 0..4 {
                    if ctx.signal(self.dreq[c]) != 0 {
                        req |= 0x10 << c;
                    }
                }
                let v = (self.status & 0x0F) | req;
                self.status &= 0xF0;
                v
            }
            13 => self.temp,
            15 => self.mask | 0xF0,
            16..=19 => self.ch[(reg - 16) as usize].page,
            _ => 0xFF,
        }
    }

    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        match reg {
            0..=7 => {
                let ch = &mut self.ch[(reg >> 1) as usize];
                let (cur, base) = if reg & 1 == 0 { (&mut ch.addr, &mut ch.base_addr) } else { (&mut ch.count, &mut ch.base_count) };
                *base = if self.flip { (*base & 0x00FF) | ((v as u16) << 8) } else { (*base & 0xFF00) | v as u16 };
                *cur = *base;
                self.flip = !self.flip;
            }
            8 => self.command = v,
            9 => {
                let c = (v & 3) as usize;
                if v & 4 != 0 {
                    self.soft_req |= 1 << c;
                    self.kick(c, ctx);
                } else {
                    self.soft_req &= !(1 << c);
                }
            }
            10 => {
                let c = (v & 3) as usize;
                if v & 4 != 0 {
                    self.mask |= 1 << c;
                } else {
                    self.mask &= !(1 << c);
                    self.kick(c, ctx);
                }
            }
            11 => self.ch[(v & 3) as usize].mode = v,
            12 => self.flip = false,
            13 => {
                self.command = 0;
                self.status = 0;
                self.mask = 0x0F;
                self.soft_req = 0;
                self.flip = false;
            }
            14 => {
                self.mask = 0;
                for c in 0..4 {
                    self.kick(c, ctx);
                }
            }
            15 => {
                self.mask = v & 0x0F;
                for c in 0..4 {
                    self.kick(c, ctx);
                }
            }
            16..=19 => self.ch[(reg - 16) as usize].page = v,
            20 if self.carry => self.wrap[(v & 3) as usize] = v >> 2 & 3,
            _ => {}
        }
    }

    fn on_signal(&mut self, input: u32, value: u32, ctx: &mut Ctx) {
        if value != 0 {
            self.kick(input as usize, ctx);
        }
    }

    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        let c = tag as usize;
        // a bound on one burst, in case a device keeps its request up for ever
        for _ in 0..0x10000 {
            if !self.requesting(c, ctx) {
                break;
            }
            if self.transfer(c, ctx) {
                break;
            }
        }
    }

    fn query(&self, key: &str) -> Option<i64> {
        let (c, what) = key.split_once('.')?;
        let c: usize = c.strip_prefix("ch")?.parse().ok()?;
        let ch = self.ch.get(c)?;
        match what {
            "addr" => Some(((ch.page as i64) << 16) | ch.addr as i64),
            "count" => Some(ch.count as i64),
            "mode" => Some(ch.mode as i64),
            _ => None,
        }
    }

    fn debug_state(&self) -> String {
        let mut s = format!("cmd={:02X} status={:02X} mask={:X}", self.command, self.status, self.mask);
        for (i, c) in self.ch.iter().enumerate() {
            s.push_str(&format!(" | ch{} {:02X}:{:04X} n={:04X} mode={:02X}", i, c.page, c.addr, c.count, c.mode));
        }
        s
    }

    fn state(&mut self, s: &mut StateIo) {
        for c in self.ch.iter_mut() {
            s.f(&mut c.base_addr);
            s.f(&mut c.base_count);
            s.f(&mut c.addr);
            s.f(&mut c.count);
            s.f(&mut c.mode);
            s.f(&mut c.page);
        }
        s.f(&mut self.command);
        s.f(&mut self.status);
        s.f(&mut self.mask);
        s.f(&mut self.soft_req);
        s.f(&mut self.flip);
        s.f(&mut self.temp);
        if self.carry {
            s.f(&mut self.wrap);
        }
    }
}

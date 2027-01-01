//! Intel 8259A programmable interrupt controller (8086 mode), single or cascaded.
//!
//! regs:    0 = A0 low (ICW1, OCW2, OCW3 / IRR or ISR), 1 = A0 high (ICW2-4, OCW1 / IMR)
//! inputs:  ir0..ir7 (request lines; rising edges in edge mode, levels with LTIM)
//! outputs: int (to the CPU's INTR, or to the master's IR input for a slave)
//! params:  slaves = { "7" = "pic2" } (master: the slave controller on each cascaded
//!          input; its INTA cycle supplies the vector)
//!
//! Fully nested mode with automatic or normal EOI, specific / non-specific EOI, rotation
//! (priority rotates with the EOI'd level), the special mask mode, poll, and the special
//! fully nested mode of a master (ICW4 bit 4): a slave in service may ask again, for a
//! level above the one it has in service. A request whose line has dropped before INTA
//! still gives its vector (the chip would give IR7's: rarely relied on). Edge requests are
//! latched in IRR until acknowledged; level requests follow the line. Only a slave's
//! request goes with its line: a program that masks the slave's input just as it asks must
//! get no interrupt (it would have no slave level, and no handler would end it).

use emu_core::{BuildCtx, Ctx, DevId, Device, SigId, StateIo};

pub struct I8259 {
    ir: [SigId; 8],
    int_out: SigId,
    slaves: [Option<DevId>; 8],
    irr: u8,
    isr: u8,
    imr: u8,
    /// lines as last seen (edge detection)
    lines: u8,
    base: u8,
    icw1: u8,
    icw3: u8,
    icw4: u8,
    /// next ICW expected (2, 3, 4) or 0 when initialised
    init_step: u8,
    read_isr: bool,
    poll: bool,
    special_mask: bool,
    /// lowest priority level (rotation)
    lowest: u8,
    rotate_aeoi: bool,
    int: bool,
}

impl I8259 {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let ir = [0, 1, 2, 3, 4, 5, 6, 7].map(|i| bc.input_listen(&format!("ir{}", i), 0, i));
        let mut slaves = [None; 8];
        if let Some(t) = bc.table.get("slaves").and_then(|v| v.as_table()).cloned() {
            for (k, v) in t {
                let i: usize = k.parse().map_err(|_| format!("i8259 '{}': slaves: '{}' is not an input number", bc.name, k))?;
                let name = v.as_str().ok_or_else(|| format!("i8259 '{}': slaves: give a device name", bc.name))?;
                if i < 8 {
                    slaves[i] = Some(bc.device_named(name)?);
                }
            }
        }
        Ok(I8259 {
            ir,
            int_out: bc.output("int"),
            slaves,
            irr: 0,
            isr: 0,
            imr: 0xFF,
            lines: 0,
            base: 0,
            icw1: 0,
            icw3: 0,
            icw4: 0,
            init_step: 0,
            read_isr: false,
            poll: false,
            special_mask: false,
            lowest: 7,
            rotate_aeoi: false,
            int: false,
        })
    }

    fn level(&self) -> bool {
        self.icw1 & 0x08 != 0
    }

    /// Levels in priority order, highest first.
    fn order(&self) -> impl Iterator<Item = u8> {
        let first = (self.lowest + 1) & 7;
        (0..8).map(move |k| (first + k) & 7)
    }

    /// The request that would be served now, if any.
    fn pending(&self) -> Option<u8> {
        let req = self.irr & !self.imr;
        for l in self.order() {
            let bit = 1 << l;
            if self.isr & req & bit != 0 && self.icw4 & 0x10 != 0 && self.slaves[l as usize].is_some() {
                // special fully nested: the slave itself knows what may come now
                return Some(l);
            }
            if self.isr & bit != 0 && !self.special_mask {
                // a level in service blocks itself and everything below it
                return None;
            }
            if req & bit != 0 && (self.isr & bit == 0) {
                return Some(l);
            }
        }
        None
    }

    fn update(&mut self, ctx: &mut Ctx) {
        let v = self.init_step == 0 && self.pending().is_some();
        if v != self.int {
            self.int = v;
            ctx.set_signal(self.int_out, v as u32);
        }
    }

    fn sample(&mut self, i: u32, value: bool) {
        let bit = 1u8 << i;
        let was = self.lines & bit != 0;
        if value {
            self.lines |= bit;
        } else {
            self.lines &= !bit;
        }
        if self.level() {
            if value {
                self.irr |= bit;
            } else {
                self.irr &= !bit;
            }
        } else if value && !was {
            self.irr |= bit;
        } else if !value && self.slaves[i as usize].is_some() {
            self.irr &= !bit;
        }
    }

    /// The level being served (highest priority bit in ISR).
    fn in_service(&self) -> Option<u8> {
        self.order().find(|l| self.isr & (1 << l) != 0)
    }

    fn eoi(&mut self, level: Option<u8>, rotate: bool) {
        if let Some(l) = level.or_else(|| self.in_service()) {
            self.isr &= !(1 << l);
            if rotate {
                self.lowest = l;
            }
        }
    }

    /// INTA: mark the request in service and return its vector (or the slave's).
    fn acknowledge(&mut self, ctx: &mut Ctx) -> u8 {
        let Some(l) = self.pending() else {
            // spurious: IR7
            return self.base | 7;
        };
        let bit = 1 << l;
        if !self.level() {
            self.irr &= !bit;
        }
        if self.icw4 & 0x02 != 0 {
            // automatic EOI
            if self.rotate_aeoi {
                self.lowest = l;
            }
        } else {
            self.isr |= bit;
        }
        let vector = match self.slaves[l as usize] {
            Some(dev) if self.icw3 & bit != 0 && self.icw1 & 0x02 == 0 => ctx.int_ack(Some(dev)),
            _ => self.base | l,
        };
        self.update(ctx);
        vector
    }
}

impl Device for I8259 {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.irr = 0;
        self.isr = 0;
        self.imr = 0xFF;
        self.init_step = 0;
        self.lowest = 7;
        self.special_mask = false;
        self.lines = 0;
        for i in 0..8 {
            let v = ctx.signal(self.ir[i]) != 0;
            self.sample(i as u32, v);
        }
        self.irr = 0;
        self.int = false;
        ctx.set_signal(self.int_out, 0);
    }

    fn io_regs(&self) -> u32 {
        2
    }

    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        if self.poll {
            self.poll = false;
            return match self.pending() {
                Some(l) => {
                    self.acknowledge(ctx);
                    0x80 | l
                }
                None => 0,
            };
        }
        if reg & 1 != 0 {
            self.imr
        } else if self.read_isr {
            self.isr
        } else {
            self.irr
        }
    }

    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        if reg & 1 == 0 {
            if v & 0x10 != 0 {
                // ICW1
                self.icw1 = v;
                self.init_step = 2;
                self.imr = 0;
                self.isr = 0;
                self.irr = 0;
                self.lowest = 7;
                self.special_mask = false;
                self.read_isr = false;
                if v & 0x01 == 0 {
                    self.icw4 = 0;
                }
                self.irr = if self.level() { self.lines } else { 0 };
            } else if v & 0x08 != 0 {
                // OCW3
                if v & 0x02 != 0 {
                    self.read_isr = v & 0x01 != 0;
                }
                if v & 0x40 != 0 {
                    self.special_mask = v & 0x20 != 0;
                }
                self.poll = v & 0x04 != 0;
            } else {
                // OCW2
                let l = v & 7;
                match v >> 5 {
                    1 => self.eoi(None, false),
                    3 => self.eoi(Some(l), false),
                    5 => self.eoi(None, true),
                    4 => self.rotate_aeoi = true,
                    0 => self.rotate_aeoi = false,
                    7 => self.eoi(Some(l), true),
                    6 => self.lowest = l,
                    _ => {}
                }
            }
        } else {
            match self.init_step {
                2 => {
                    self.base = v & 0xF8;
                    self.init_step = if self.icw1 & 0x02 == 0 {
                        3
                    } else if self.icw1 & 0x01 != 0 {
                        4
                    } else {
                        0
                    };
                }
                3 => {
                    self.icw3 = v;
                    self.init_step = if self.icw1 & 0x01 != 0 { 4 } else { 0 };
                }
                4 => {
                    self.icw4 = v;
                    self.init_step = 0;
                }
                _ => self.imr = v,
            }
        }
        self.update(ctx);
    }

    fn on_signal(&mut self, input: u32, value: u32, ctx: &mut Ctx) {
        self.sample(input, value != 0);
        self.update(ctx);
    }

    fn int_ack(&mut self, ctx: &mut Ctx) -> u8 {
        self.acknowledge(ctx)
    }

    fn query(&self, key: &str) -> Option<i64> {
        match key {
            "irr" => Some(self.irr as i64),
            "isr" => Some(self.isr as i64),
            "imr" => Some(self.imr as i64),
            "base" => Some(self.base as i64),
            _ => None,
        }
    }

    fn debug_state(&self) -> String {
        format!("IRR={:02X} ISR={:02X} IMR={:02X} base={:02X} int={}", self.irr, self.isr, self.imr, self.base, self.int)
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.irr);
        s.f(&mut self.isr);
        s.f(&mut self.imr);
        s.f(&mut self.lines);
        s.f(&mut self.base);
        s.f(&mut self.icw1);
        s.f(&mut self.icw3);
        s.f(&mut self.icw4);
        s.f(&mut self.init_step);
        s.f(&mut self.read_isr);
        s.f(&mut self.poll);
        s.f(&mut self.special_mask);
        s.f(&mut self.lowest);
        s.f(&mut self.rotate_aeoi);
        s.f(&mut self.int);
    }
}

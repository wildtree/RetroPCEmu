//! Zilog Z80 PIO: two 8-bit ports with Z80 mode 2 interrupts.
//!
//! Modes 0 (output), 1 (input) and 3 (bit control, with the AND/OR interrupt
//! logic) are emulated; the handshake lines (/ASTB, /BSTB, ARDY, BRDY) are not
//! wired, so modes 0-2 raise no interrupts. Port A has priority over port B.
//! Name the PIO as the CPU's `int_ack` device so it puts its vector on the bus;
//! when it has no request it answers FFh.
//!
//! regs:    0 = port A data, 1 = port B data, 2 = port A control, 3 = port B control
//!          (map the ports to match the board's wiring of B/A and C/D)
//! inputs:  pa, pb (levels on the pins; default FFh)
//! outputs: pa_out, pb_out (the output register; input bits read as 1), int

use emu_core::state::StateField;
use emu_core::{BuildCtx, Ctx, Device, SigId, StateIo};

#[derive(Clone, Default)]
struct Port {
    mode: u8,
    /// mode 3: 1 = input
    dir: u8,
    out: u8,
    vector: u8,
    int_enable: bool,
    and_logic: bool,
    active_high: bool,
    /// mode 3: 0 = the bit takes part in the interrupt logic
    mask: u8,
    /// next control byte is the I/O direction / interrupt mask
    expect_dir: bool,
    expect_mask: bool,
    matched: bool,
    pending: bool,
}

impl StateField for Port {
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.mode);
        s.f(&mut self.dir);
        s.f(&mut self.out);
        s.f(&mut self.vector);
        s.f(&mut self.int_enable);
        s.f(&mut self.and_logic);
        s.f(&mut self.active_high);
        s.f(&mut self.mask);
        s.f(&mut self.expect_dir);
        s.f(&mut self.expect_mask);
        s.f(&mut self.matched);
        s.f(&mut self.pending);
    }
}

pub struct Z80Pio {
    ports: [Port; 2],
    pin_in: [SigId; 2],
    pin_out: [SigId; 2],
    int: SigId,
}

impl Z80Pio {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(Z80Pio {
            ports: Default::default(),
            pin_in: [bc.input_listen("pa", 0xFF, 0), bc.input_listen("pb", 0xFF, 1)],
            pin_out: [bc.output("pa_out"), bc.output("pb_out")],
            int: bc.output("int"),
        })
    }

    fn read_data(&self, p: usize, ctx: &Ctx) -> u8 {
        let port = &self.ports[p];
        let pins = ctx.signal(self.pin_in[p]) as u8;
        match port.mode {
            0 => port.out,
            3 => (pins & port.dir) | (port.out & !port.dir),
            _ => pins,
        }
    }

    fn drive(&mut self, p: usize, ctx: &mut Ctx) {
        let port = &self.ports[p];
        let v = match port.mode {
            0 | 2 => port.out,
            3 => port.out | port.dir,
            _ => 0xFF,
        };
        ctx.set_signal(self.pin_out[p], v as u32);
    }

    /// Mode 3 interrupt logic: a request when the condition becomes true.
    fn check(&mut self, p: usize, ctx: &mut Ctx) {
        let pins = ctx.signal(self.pin_in[p]) as u8;
        let port = &mut self.ports[p];
        let watched = port.dir & !port.mask;
        let now = if port.mode != 3 || watched == 0 {
            false
        } else {
            let level = if port.active_high { pins } else { !pins } & watched;
            if port.and_logic { level == watched } else { level != 0 }
        };
        if now && !port.matched && port.int_enable {
            port.pending = true;
        }
        port.matched = now;
        self.update_int(ctx);
    }

    fn update_int(&mut self, ctx: &mut Ctx) {
        let on = self.ports.iter().any(|p| p.pending && p.int_enable);
        ctx.set_signal(self.int, on as u32);
    }

    fn control(&mut self, p: usize, v: u8, ctx: &mut Ctx) {
        let port = &mut self.ports[p];
        if port.expect_dir {
            port.expect_dir = false;
            port.dir = v;
        } else if port.expect_mask {
            port.expect_mask = false;
            port.mask = v;
        } else if v & 1 == 0 {
            port.vector = v;
        } else if v & 0x0F == 0x0F {
            port.mode = v >> 6;
            port.expect_dir = port.mode == 3;
        } else if v & 0x0F == 0x07 {
            port.int_enable = v & 0x80 != 0;
            port.and_logic = v & 0x40 != 0;
            port.active_high = v & 0x20 != 0;
            port.expect_mask = v & 0x10 != 0;
            if v & 0x10 != 0 {
                port.pending = false;
            }
        } else if v & 0x0F == 0x03 {
            port.int_enable = v & 0x80 != 0;
        }
        self.drive(p, ctx);
        self.check(p, ctx);
    }
}

impl Device for Z80Pio {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.ports = Default::default();
        for p in 0..2 {
            self.ports[p].mode = 1;
            self.drive(p, ctx);
        }
        self.update_int(ctx);
    }
    fn io_regs(&self) -> u32 {
        4
    }
    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        match reg & 3 {
            r @ 0..=1 => self.read_data(r as usize, ctx),
            // control registers read back nothing meaningful
            _ => 0xFF,
        }
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        match reg & 3 {
            r @ 0..=1 => {
                let p = r as usize;
                self.ports[p].out = v;
                self.drive(p, ctx);
            }
            r => self.control(r as usize - 2, v, ctx),
        }
    }
    fn on_signal(&mut self, input: u32, _value: u32, ctx: &mut Ctx) {
        self.check(input as usize & 1, ctx);
    }
    fn int_ack(&mut self, ctx: &mut Ctx) -> u8 {
        let Some(p) = (0..2).find(|&p| self.ports[p].pending && self.ports[p].int_enable) else { return 0xFF };
        self.ports[p].pending = false;
        self.update_int(ctx);
        self.ports[p].vector
    }
    fn debug_state(&self) -> String {
        self.ports
            .iter()
            .zip(["A", "B"])
            .map(|(p, n)| format!("{}: mode {} dir {:02X} out {:02X} vec {:02X} int {} mask {:02X} pending {}", n, p.mode, p.dir, p.out, p.vector, p.int_enable as u8, p.mask, p.pending as u8))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.ports);
    }
}

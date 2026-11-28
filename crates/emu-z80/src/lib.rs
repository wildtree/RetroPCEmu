//! Z80 CPU module.
//!
//! ```toml
//! [[device]]
//! name = "maincpu"
//! type = "z80"
//! clock = "cpu"
//! space = "main"          # memory address space
//! iospace = "main_io"     # I/O space
//! int_ack = "intc"        # device answering interrupt acknowledge (optional)
//! int_vector = 0xFF       # data bus value on acknowledge when no int_ack device
//! m1_wait = 0             # extra cycles per opcode fetch (or inputs.m1_wait: an expression)
//! trace = false           # keep the last 4096 PCs (shown by --dump)
//! trace_freeze_pc = -1    # with trace: stop recording at the first fetch from this
//! trace_freeze_after = 0  #   address after this many seconds (keeps the path into a crash)
//! inputs = { int = "main_int", nmi = 0 }
//! ```

pub mod z80;

use emu_core::io::IoId;
use emu_core::memory::SpaceId;
use emu_core::{BuildCtx, Ctx, DevId, Device, Registry, SigId};
use z80::{Z80, Z80Bus};

pub fn register(reg: &mut Registry) {
    reg.add("z80", "Zilog Z80 CPU", |bc| Ok(Box::new(Z80Device::new(bc)?)));
}

pub struct Z80Device {
    pub core: Z80,
    space: SpaceId,
    io: IoId,
    int: SigId,
    nmi: SigId,
    ack: Option<DevId>,
    int_vector: u8,
    reset_pc: u16,
    trace: Vec<u16>,
    trace_pos: usize,
    freeze_pc: i64,
    freeze_after: emu_core::Time,
    frozen: Option<(emu_core::Time, z80::Z80)>,
    /// `inputs.m1_wait`: M1 wait states from a signal (overrides the param)
    m1_wait_in: Option<SigId>,
}

impl Z80Device {
    fn new(bc: &mut BuildCtx) -> Result<Z80Device, String> {
        let mut core = Z80::new();
        core.m1_wait = bc.int("m1_wait", 0) as u8;
        Ok(Z80Device {
            core,
            space: bc.space("space")?,
            io: bc.iospace("iospace")?,
            int: bc.input("int", 0),
            nmi: bc.input("nmi", 0),
            ack: bc.device("int_ack")?,
            int_vector: bc.int("int_vector", 0xFF) as u8,
            reset_pc: bc.int("reset_pc", 0) as u16,
            trace: if bc.bool("trace", false) { vec![0; bc.int("trace_len", 4096).max(64) as usize] } else { vec![] },
            trace_pos: 0,
            freeze_pc: bc.int("trace_freeze_pc", -1),
            freeze_after: (bc.float("trace_freeze_after", 0.0) * emu_core::SEC as f64) as emu_core::Time,
            frozen: None,
            m1_wait_in: if bc.has_input("m1_wait") { Some(bc.input_listen("m1_wait", 0, 0)) } else { None },
        })
    }
}

struct Bus<'x, 'a> {
    ctx: &'x mut Ctx<'a>,
    space: SpaceId,
    io: IoId,
    int: SigId,
    nmi: SigId,
    ack: Option<DevId>,
    int_vector: u8,
}

impl Z80Bus for Bus<'_, '_> {
    #[inline]
    fn read(&mut self, addr: u16) -> u8 {
        self.ctx.read(self.space, addr as u32)
    }
    #[inline]
    fn write(&mut self, addr: u16, v: u8) {
        self.ctx.write(self.space, addr as u32, v)
    }
    fn input(&mut self, port: u16, cycles: u64) -> u8 {
        self.ctx.sync_cycles(cycles);
        self.ctx.io_read(self.io, port as u32)
    }
    fn output(&mut self, port: u16, v: u8, cycles: u64) {
        self.ctx.sync_cycles(cycles);
        self.ctx.io_write(self.io, port as u32, v)
    }
    fn int_ack(&mut self, cycles: u64) -> u8 {
        self.ctx.sync_cycles(cycles);
        if self.ack.is_none() {
            return self.int_vector;
        }
        self.ctx.int_ack(self.ack)
    }
    #[inline]
    fn int_line(&self) -> bool {
        self.ctx.signal(self.int) != 0
    }
    #[inline]
    fn nmi_line(&self) -> bool {
        self.ctx.signal(self.nmi) != 0
    }
    #[inline]
    fn limit(&self) -> u64 {
        self.ctx.limit()
    }
    #[inline]
    fn take_wait(&mut self) -> u32 {
        std::mem::take(&mut self.ctx.wait)
    }
    #[inline]
    fn sync(&mut self, cycles: u64) {
        self.ctx.sync_cycles(cycles);
    }
}

impl Device for Z80Device {
    fn reset(&mut self, ctx: &mut Ctx) {
        let c = self.core.cycles;
        let w = self.core.m1_wait;
        self.core.reset();
        self.core.cycles = c;
        self.core.m1_wait = w;
        self.core.pc = self.reset_pc;
        if let Some(s) = self.m1_wait_in {
            self.core.m1_wait = ctx.signal(s) as u8;
        }
    }

    fn on_signal(&mut self, _input: u32, value: u32, _ctx: &mut Ctx) {
        self.core.m1_wait = value as u8;
    }

    fn is_cpu(&self) -> bool {
        true
    }

    fn cycles(&self) -> u64 {
        self.core.cycles
    }

    fn run(&mut self, ctx: &mut Ctx) {
        if let Some(r) = &ctx.run {
            self.core.cycles = r.cycles;
        }
        ctx.wait = 0;
        let mut bus = Bus { ctx, space: self.space, io: self.io, int: self.int, nmi: self.nmi, ack: self.ack, int_vector: self.int_vector };
        if self.trace.is_empty() {
            self.core.run(&mut bus);
        } else {
            while self.core.cycles < bus.limit() {
                if self.frozen.is_none() {
                    if self.core.pc as i64 == self.freeze_pc && bus.ctx.now() >= self.freeze_after {
                        self.frozen = Some((bus.ctx.now(), self.core.clone()));
                    }
                    self.trace[self.trace_pos] = self.core.pc;
                    self.trace_pos = (self.trace_pos + 1) % self.trace.len();
                }
                let lim = self.core.cycles + 1;
                // single-step through the normal path so interrupts are honoured
                let saved = bus.ctx.run.as_ref().map(|r| r.limit).unwrap_or(0);
                if let Some(r) = &mut bus.ctx.run {
                    r.limit = lim.min(saved);
                }
                self.core.run(&mut bus);
                if let Some(r) = &mut bus.ctx.run {
                    if r.limit == lim.min(saved) {
                        r.limit = saved;
                    }
                }
            }
        }
        let c = self.core.cycles;
        ctx.sync_cycles(c);
    }

    fn query(&self, key: &str) -> Option<i64> {
        match key {
            "pc" => Some(self.core.pc as i64),
            "sp" => Some(self.core.sp as i64),
            "halted" => Some(self.core.halted as i64),
            _ => None,
        }
    }

    fn debug_state(&self) -> String {
        let z = &self.core;
        let mut s = format!(
            "PC={:04X} SP={:04X} AF={:04X} BC={:04X} DE={:04X} HL={:04X} IX={:04X} IY={:04X} I={:02X} IM={} IFF={} {}",
            z.pc,
            z.sp,
            z.af(),
            z.bc(),
            z.de(),
            z.hl(),
            z.ix,
            z.iy,
            z.i,
            z.im,
            z.iff1 as u8,
            if z.halted { "HALT" } else { "" }
        );
        if !self.trace.is_empty() {
            let n = if let Some((t, z)) = &self.frozen {
                s.push_str(&format!(
                    "\nfrozen at {:.6}s: PC={:04X} SP={:04X} AF={:04X} BC={:04X} DE={:04X} HL={:04X} IX={:04X} IY={:04X}",
                    *t as f64 / emu_core::SEC as f64,
                    z.pc,
                    z.sp,
                    z.af(),
                    z.bc(),
                    z.de(),
                    z.hl(),
                    z.ix,
                    z.iy
                ));
                self.trace.len()
            } else {
                32
            };
            s.push_str("\nrecent PCs:");
            for k in 0..n {
                let i = (self.trace_pos + self.trace.len() - n + k) % self.trace.len();
                s.push_str(&format!(" {:04X}", self.trace[i]));
            }
        }
        s
    }
}

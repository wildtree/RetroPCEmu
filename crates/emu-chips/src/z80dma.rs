//! Zilog Z80 DMA (Z8410): one channel between two ports (memory or I/O), transfer,
//! search and search-transfer, byte / continuous / burst modes, auto restart, and
//! IM2 interrupts (end of block, match, ready) with "status affects vector".
//!
//! regs:    0 = the DMA's one port (write: WR0-WR6 and their following bytes;
//!          read: the read sequence of RR0-RR6 chosen by the read mask)
//! params:  space (the memory space it reads and writes), iospace (its I/O space),
//!          cpu (held off the bus while bytes move); the clock domain is the DMA
//!          clock (the CPU clock)
//! inputs:  rdy (the RDY pin's level: WR5 bit 3 says which level is active; "force
//!          ready" (B3h) also makes it ready)
//! outputs: int
//!
//! A byte takes the source port's cycle length plus the destination's (memory 3,
//! I/O 4 unless WR1 / WR2 give a timing byte); the CPU is held for that long. In
//! byte mode the bus goes back to the CPU between bytes. As on Zilog's part, a block
//! length of n moves n + 1 bytes.

use emu_core::io::IoId;
use emu_core::memory::SpaceId;
use emu_core::state::StateField;
use emu_core::{state_enum, BuildCtx, ClockId, Ctx, DevId, Device, SigId, StateIo};

const EV_RUN: u32 = 0;

/// Bytes moved per event at most in continuous / burst mode (the rest follows).
const CHUNK: u32 = 256;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Follow {
    #[default]
    ALow,
    AHigh,
    LenLow,
    LenHigh,
    ATiming,
    BTiming,
    Mask,
    Match,
    BLow,
    BHigh,
    IntCtrl,
    Pulse,
    Vector,
    ReadMask,
}

state_enum!(Follow {
    Follow::ALow,
    Follow::AHigh,
    Follow::LenLow,
    Follow::LenHigh,
    Follow::ATiming,
    Follow::BTiming,
    Follow::Mask,
    Follow::Match,
    Follow::BLow,
    Follow::BHigh,
    Follow::IntCtrl,
    Follow::Pulse,
    Follow::Vector,
    Follow::ReadMask,
});

impl StateField for Port {
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.io);
        s.f(&mut self.step);
        s.f(&mut self.cycles);
        s.f(&mut self.start);
        s.f(&mut self.counter);
    }
}

#[derive(Clone, Copy, Default)]
struct Port {
    io: bool,
    /// 0 decrement, 1 increment, 2 fixed
    step: u8,
    /// cycles per access
    cycles: u32,
    start: u16,
    counter: u16,
}

impl Port {
    fn advance(&mut self) {
        match self.step {
            0 => self.counter = self.counter.wrapping_sub(1),
            1 => self.counter = self.counter.wrapping_add(1),
            _ => {}
        }
    }
    fn default_cycles(&self) -> u32 {
        if self.io {
            4
        } else {
            3
        }
    }
}

pub struct Z80Dma {
    id: DevId,
    clock: ClockId,
    space: SpaceId,
    iospace: IoId,
    cpu: Option<DevId>,
    rdy: SigId,
    int: SigId,
    follow: Vec<Follow>,
    /// WR0 bits 1-0: 1 transfer, 2 search, 3 search-transfer
    op: u8,
    /// A -> B
    a_to_b: bool,
    a: Port,
    b: Port,
    a_timed: bool,
    b_timed: bool,
    len: u16,
    count: u16,
    mask: u8,
    match_byte: u8,
    stop_on_match: bool,
    /// 0 byte, 1 continuous, 2 burst
    mode: u8,
    int_ctrl: u8,
    vector: u8,
    int_enabled: bool,
    rdy_high: bool,
    auto_restart: bool,
    enabled: bool,
    force_ready: bool,
    /// status flags
    occurred: bool,
    matched: bool,
    end_of_block: bool,
    /// interrupt pending, and its cause for the vector (0 ready, 1 match, 2 end of block, 3 both)
    pending: bool,
    cause: u8,
    read_mask: u8,
    reads: Vec<u8>,
}

impl Z80Dma {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let mut d = Z80Dma {
            id: bc.id,
            clock: bc.clock()?,
            space: bc.space("space")?,
            iospace: bc.iospace("iospace")?,
            cpu: bc.device("cpu")?,
            rdy: bc.input_listen("rdy", 0, 0),
            int: bc.output("int"),
            follow: vec![],
            op: 1,
            a_to_b: true,
            a: Port::default(),
            b: Port::default(),
            a_timed: false,
            b_timed: false,
            len: 0,
            count: 0,
            mask: 0,
            match_byte: 0,
            stop_on_match: false,
            mode: 0,
            int_ctrl: 0,
            vector: 0,
            int_enabled: false,
            rdy_high: false,
            auto_restart: false,
            enabled: false,
            force_ready: false,
            occurred: false,
            matched: false,
            end_of_block: false,
            pending: false,
            cause: 0,
            read_mask: 0x7F,
            reads: vec![],
        };
        d.reset_ports();
        Ok(d)
    }

    fn reset_ports(&mut self) {
        self.a_timed = false;
        self.b_timed = false;
        self.a.cycles = self.a.default_cycles();
        self.b.cycles = self.b.default_cycles();
    }

    fn ready(&self, ctx: &Ctx) -> bool {
        self.force_ready || (ctx.signal(self.rdy) != 0) == self.rdy_high
    }

    fn status(&self, ctx: &Ctx) -> u8 {
        (self.occurred as u8) | (self.ready(ctx) as u8) << 1 | (!self.pending as u8) << 3 | (!self.matched as u8) << 4 | (!self.end_of_block as u8) << 5
    }

    fn update_int(&self, ctx: &mut Ctx) {
        ctx.set_signal(self.int, self.pending as u32);
    }

    fn interrupt(&mut self, cause: u8, ctx: &mut Ctx) {
        if self.int_enabled {
            self.pending = true;
            self.cause = cause;
            self.update_int(ctx);
        }
    }

    /// The registers to read in turn (the read mask's RR0-RR6).
    fn start_read_sequence(&mut self, ctx: &Ctx) {
        // the byte counter holds one less than the number of bytes moved: it is 0
        // while the first byte moves and has reached the block length when the
        // last one has gone (a block is the block length plus one byte long)
        let counted = self.count.saturating_sub(1);
        let regs = [
            self.status(ctx),
            counted as u8,
            (counted >> 8) as u8,
            self.a.counter as u8,
            (self.a.counter >> 8) as u8,
            self.b.counter as u8,
            (self.b.counter >> 8) as u8,
        ];
        self.reads = (0..7).filter(|i| self.read_mask & (1 << i) != 0).map(|i| regs[i]).collect();
        self.reads.reverse();
    }

    fn load(&mut self) {
        self.a.counter = self.a.start;
        self.b.counter = self.b.start;
        self.count = 0;
    }

    fn command(&mut self, v: u8, ctx: &mut Ctx) {
        match v {
            0xC3 => {
                // reset
                self.enabled = false;
                self.force_ready = false;
                self.auto_restart = false;
                self.pending = false;
                self.int_enabled = false;
                self.reset_ports();
                self.follow.clear();
                self.update_int(ctx);
                ctx.cancel(self.id, EV_RUN);
            }
            0xC7 => {
                self.a_timed = false;
                self.a.cycles = self.a.default_cycles();
            }
            0xCB => {
                self.b_timed = false;
                self.b.cycles = self.b.default_cycles();
            }
            0xCF => {
                // load also ends a force ready (as on Zilog's part): a program that
                // forced one transfer and then sets up the next to wait on RDY gets
                // a DMA that waits
                self.force_ready = false;
                self.load();
                self.end_of_block = false;
                self.matched = false;
            }
            0xD3 => {
                // continue: the counter starts again, the addresses carry on
                self.count = 0;
                self.end_of_block = false;
                self.matched = false;
            }
            0xAF => self.int_enabled = false,
            0xAB => self.int_enabled = true,
            0xA3 => {
                // reset and disable interrupts: a force ready ends too
                self.force_ready = false;
                self.int_enabled = false;
                self.pending = false;
                self.update_int(ctx);
            }
            0xB7 => self.int_enabled = true,
            0xBF => {
                self.reads = vec![self.status(ctx)];
            }
            0x8B => {
                self.matched = false;
                self.end_of_block = false;
            }
            0xA7 => self.start_read_sequence(ctx),
            0xB3 => {
                self.force_ready = true;
                self.kick(ctx);
            }
            0x87 => {
                self.enabled = true;
                self.kick(ctx);
            }
            0x83 => {
                self.enabled = false;
                ctx.cancel(self.id, EV_RUN);
            }
            0xBB => self.follow.push(Follow::ReadMask),
            _ => {}
        }
    }

    fn write_follow(&mut self, f: Follow, v: u8) {
        match f {
            Follow::ALow => self.a.start = (self.a.start & 0xFF00) | v as u16,
            Follow::AHigh => self.a.start = (self.a.start & 0x00FF) | (v as u16) << 8,
            Follow::LenLow => self.len = (self.len & 0xFF00) | v as u16,
            Follow::LenHigh => self.len = (self.len & 0x00FF) | (v as u16) << 8,
            Follow::BLow => self.b.start = (self.b.start & 0xFF00) | v as u16,
            Follow::BHigh => self.b.start = (self.b.start & 0x00FF) | (v as u16) << 8,
            Follow::ATiming => {
                self.a_timed = true;
                self.a.cycles = 4 - (v as u32 & 3).min(2);
            }
            Follow::BTiming => {
                self.b_timed = true;
                self.b.cycles = 4 - (v as u32 & 3).min(2);
            }
            Follow::Mask => self.mask = v,
            Follow::Match => self.match_byte = v,
            Follow::IntCtrl => {
                self.int_ctrl = v;
                // pulse control byte, then the vector
                let mut more = vec![];
                if v & 0x08 != 0 {
                    more.push(Follow::Pulse);
                }
                if v & 0x10 != 0 {
                    more.push(Follow::Vector);
                }
                for (i, m) in more.into_iter().enumerate() {
                    self.follow.insert(i, m);
                }
            }
            Follow::Pulse => {}
            Follow::Vector => self.vector = v,
            Follow::ReadMask => {
                self.read_mask = v & 0x7F;
            }
        }
    }

    fn write_base(&mut self, v: u8, ctx: &mut Ctx) {
        let push = |f: &mut Vec<Follow>, on: bool, x: Follow| {
            if on {
                f.push(x);
            }
        };
        if v & 0x80 == 0 {
            if v & 3 != 0 {
                // WR0
                self.op = v & 3;
                self.a_to_b = v & 4 != 0;
                push(&mut self.follow, v & 0x08 != 0, Follow::ALow);
                push(&mut self.follow, v & 0x10 != 0, Follow::AHigh);
                push(&mut self.follow, v & 0x20 != 0, Follow::LenLow);
                push(&mut self.follow, v & 0x40 != 0, Follow::LenHigh);
            } else {
                // WR1 (bit 2 set) / WR2: port A / B
                let a = v & 4 != 0;
                let p = if a { &mut self.a } else { &mut self.b };
                p.io = v & 0x08 != 0;
                p.step = match (v >> 4) & 3 {
                    0 => 0,
                    1 => 1,
                    _ => 2,
                };
                let timed = if a { self.a_timed } else { self.b_timed };
                if !timed {
                    p.cycles = p.default_cycles();
                }
                push(&mut self.follow, v & 0x40 != 0, if a { Follow::ATiming } else { Follow::BTiming });
            }
            return;
        }
        match v & 3 {
            0 => {
                // WR3
                self.stop_on_match = v & 0x04 != 0;
                push(&mut self.follow, v & 0x08 != 0, Follow::Mask);
                push(&mut self.follow, v & 0x10 != 0, Follow::Match);
                if v & 0x20 != 0 {
                    self.int_enabled = true;
                }
                if v & 0x40 != 0 {
                    self.enabled = true;
                    self.kick(ctx);
                }
            }
            1 => {
                // WR4
                self.mode = (v >> 5) & 3;
                push(&mut self.follow, v & 0x04 != 0, Follow::BLow);
                push(&mut self.follow, v & 0x08 != 0, Follow::BHigh);
                push(&mut self.follow, v & 0x10 != 0, Follow::IntCtrl);
            }
            2 if v & 0xC7 == 0x82 => {
                // WR5
                self.rdy_high = v & 0x08 != 0;
                self.auto_restart = v & 0x20 != 0;
                self.kick(ctx);
            }
            3 => self.command(v, ctx),
            _ => {}
        }
    }

    /// Start moving bytes when it can.
    fn kick(&mut self, ctx: &mut Ctx) {
        if self.enabled && self.ready(ctx) && !ctx.is_scheduled(self.id, EV_RUN) {
            self.run(ctx);
        }
    }

    fn access(&mut self, a: bool, write: Option<u8>, ctx: &mut Ctx) -> u8 {
        let p = if a { self.a } else { self.b };
        let addr = p.counter as u32;
        match (p.io, write) {
            (false, None) => ctx.read(self.space, addr),
            (false, Some(v)) => {
                ctx.write(self.space, addr, v);
                v
            }
            (true, None) => ctx.io_read(self.iospace, addr),
            (true, Some(v)) => {
                ctx.io_write(self.iospace, addr, v);
                v
            }
        }
    }

    /// One byte: (cycles, the block is over).
    fn byte(&mut self, ctx: &mut Ctx) -> (u32, bool) {
        let src_a = self.a_to_b;
        let v = self.access(src_a, None, ctx);
        let mut cycles = if src_a { self.a.cycles } else { self.b.cycles };
        if self.op & 1 != 0 {
            self.access(!src_a, Some(v), ctx);
            cycles += if src_a { self.b.cycles } else { self.a.cycles };
        }
        // the source always moves on, the destination when written
        if src_a || self.op & 1 != 0 {
            self.a.advance();
        }
        if !src_a || self.op & 1 != 0 {
            self.b.advance();
        }
        self.occurred = true;
        let mut over = false;
        if self.op & 2 != 0 && (v | self.mask) == (self.match_byte | self.mask) {
            self.matched = true;
            if self.int_ctrl & 1 != 0 {
                self.interrupt(1, ctx);
            }
            if self.stop_on_match {
                over = true;
            }
        }
        let done = self.count == self.len;
        self.count = self.count.wrapping_add(1);
        if done {
            self.end_of_block = true;
            if self.int_ctrl & 2 != 0 {
                self.interrupt(if self.matched { 3 } else { 2 }, ctx);
            }
            if self.auto_restart {
                self.load();
            } else {
                over = true;
            }
        }
        (cycles, over)
    }

    fn run(&mut self, ctx: &mut Ctx) {
        let mut cycles = 0u64;
        let mut n = 0;
        let mut stopped = false;
        while self.enabled && self.ready(ctx) {
            let (c, over) = self.byte(ctx);
            cycles += c as u64;
            n += 1;
            if over {
                self.enabled = false;
                stopped = true;
                break;
            }
            if self.mode == 0 || n >= CHUNK {
                break;
            }
        }
        if cycles > 0 {
            if let Some(cpu) = self.cpu {
                ctx.stall_cpu(cpu, cycles);
            }
        }
        if !stopped && self.enabled && self.ready(ctx) {
            // byte mode: the CPU gets the bus back for a while
            let mul = if self.mode == 0 { 2 } else { 1 };
            let t = ctx.clock_freq(self.clock).cycles_to_time(cycles.max(1) * mul);
            ctx.schedule_in(self.id, EV_RUN, t);
        }
    }
}

impl Device for Z80Dma {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.command(0xC3, ctx);
        self.read_mask = 0x7F;
        self.reads.clear();
        self.occurred = false;
        self.matched = false;
        self.end_of_block = false;
    }
    fn io_regs(&self) -> u32 {
        1
    }
    fn io_read(&mut self, _reg: u32, ctx: &mut Ctx) -> u8 {
        if self.reads.is_empty() {
            self.start_read_sequence(ctx);
        }
        self.reads.pop().unwrap_or(0xFF)
    }
    fn io_write(&mut self, _reg: u32, v: u8, ctx: &mut Ctx) {
        if !self.follow.is_empty() {
            let f = self.follow.remove(0);
            self.write_follow(f, v);
        } else {
            self.write_base(v, ctx);
        }
    }
    fn int_ack(&mut self, ctx: &mut Ctx) -> u8 {
        let v = if self.int_ctrl & 0x20 != 0 { (self.vector & 0xF9) | self.cause << 1 } else { self.vector };
        self.pending = false;
        self.update_int(ctx);
        v
    }
    fn on_signal(&mut self, _input: u32, _value: u32, ctx: &mut Ctx) {
        // RDY changed: move bytes after the device that changed it is done
        if self.enabled && self.ready(ctx) && !ctx.is_scheduled(self.id, EV_RUN) {
            ctx.schedule_in(self.id, EV_RUN, 0);
        }
    }
    fn on_event(&mut self, _tag: u32, ctx: &mut Ctx) {
        self.run(ctx);
    }
    fn query(&self, key: &str) -> Option<i64> {
        match key {
            "enabled" => Some(self.enabled as i64),
            "count" => Some(self.count as i64),
            "a" => Some(self.a.counter as i64),
            "b" => Some(self.b.counter as i64),
            _ => None,
        }
    }
    fn debug_state(&self) -> String {
        format!(
            "op={} {} A={}{:04X} B={}{:04X} len={:04X} count={:04X} mode={} en={} int={:02X}{}",
            self.op,
            if self.a_to_b { "A>B" } else { "B>A" },
            if self.a.io { "io:" } else { "" },
            self.a.counter,
            if self.b.io { "io:" } else { "" },
            self.b.counter,
            self.len,
            self.count,
            self.mode,
            self.enabled,
            self.int_ctrl,
            if self.pending { "*" } else { "" }
        )
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.follow);
        s.f(&mut self.op);
        s.f(&mut self.a_to_b);
        s.f(&mut self.a);
        s.f(&mut self.b);
        s.f(&mut self.a_timed);
        s.f(&mut self.b_timed);
        s.f(&mut self.len);
        s.f(&mut self.count);
        s.f(&mut self.mask);
        s.f(&mut self.match_byte);
        s.f(&mut self.stop_on_match);
        s.f(&mut self.mode);
        s.f(&mut self.int_ctrl);
        s.f(&mut self.vector);
        s.f(&mut self.int_enabled);
        s.f(&mut self.rdy_high);
        s.f(&mut self.auto_restart);
        s.f(&mut self.enabled);
        s.f(&mut self.force_ready);
        s.f(&mut self.occurred);
        s.f(&mut self.matched);
        s.f(&mut self.end_of_block);
        s.f(&mut self.pending);
        s.f(&mut self.cause);
        s.f(&mut self.read_mask);
        s.f(&mut self.reads);
    }
}

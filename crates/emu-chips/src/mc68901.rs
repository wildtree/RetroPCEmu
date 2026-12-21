//! Motorola MC68901 multi-function peripheral (MFP): eight general purpose I/O
//! lines with edge interrupts, four timers, a USART (byte level) and sixteen
//! prioritized, vectored interrupt channels.
//!
//! regs:    0 GPDR, 1 AER, 2 DDR, 3 IERA, 4 IERB, 5 IPRA, 6 IPRB, 7 ISRA, 8 ISRB,
//!          9 IMRA, 10 IMRB, 11 VR, 12 TACR, 13 TBCR, 14 TCDCR, 15 TADR, 16 TBDR,
//!          17 TCDR, 18 TDDR, 19 SCR, 20 UCR, 21 RSR, 22 TSR, 23 UDR
//! inputs:  gpip0-gpip7 (the lines' levels; an interrupt on the edge AER picks),
//!          tai, tbi (timer A / B event inputs: count edges in the event count
//!          mode; AER bits 4 / 3 pick the edge as the chip does), rx (a byte
//!          arrives at the USART each time the value changes: the low 8 bits)
//! outputs: int (an unmasked channel is pending above the ones in service),
//!          tx (the USART sends a byte: bits 8 and up count the bytes, bits 7-0
//!          the byte), rx_ready (the receiver is enabled and its buffer empty),
//!          tao, tbo, tco, tdo (the timers' outputs, toggling at each time-out)
//! params:  clock_hz (the timer clock, 4000000)
//!
//! Channels, 15 highest: 15 GPIP7, 14 GPIP6, 13 timer A, 12 receive buffer
//! full, 11 receive error, 10 transmit buffer empty, 9 transmit error, 8 timer
//! B, 7 GPIP5, 6 GPIP4, 5 timer C, 4 timer D, 3-0 GPIP3-0. The acknowledge
//! (`int_ack`) answers VR bits 7-4 with the channel number and, in the software
//! end-of-interrupt mode (VR bit 3), sets the channel's in-service bit. Timers in
//! the delay mode count the clock divided by 4, 10, 16, 50, 64, 100 or 200 from
//! their data register (0 = 256) down; a time-out reloads the counter. The
//! timers' events are scheduled only while their interrupt is enabled; their
//! counters are worked out from the time when read. The pulse width modes run as
//! the delay mode. The USART moves whole bytes: what is written to UDR goes to
//! `tx` at once (the buffer is empty again right away).

use emu_core::{BuildCtx, Ctx, DevId, Device, SigId, StateIo, Time, SEC};

const PRESCALE: [u64; 8] = [0, 4, 10, 16, 50, 64, 100, 200];

/// Interrupt channel of each timer (A, B, C, D) and its GPIP line for events.
const TIMER_CH: [u32; 4] = [13, 8, 5, 4];
const CH_RX_FULL: u32 = 12;
const CH_RX_ERR: u32 = 11;
const CH_TX_EMPTY: u32 = 10;

/// The channel of GPIP line n.
fn gpip_ch(n: u32) -> u32 {
    match n {
        0..=3 => n,
        4 | 5 => n + 2,
        _ => n + 8,
    }
}

#[derive(Clone, Copy, Default)]
struct Timer {
    ctrl: u8,
    data: u8,
    /// event count mode: the counter
    count: u8,
    /// delay mode: when the counter was last loaded
    start: Time,
    /// the time-out being waited for (scheduled)
    next: Time,
    out: bool,
}

impl emu_core::state::StateField for Timer {
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.ctrl);
        s.f(&mut self.data);
        s.f(&mut self.count);
        s.f(&mut self.start);
        s.f(&mut self.next);
        s.f(&mut self.out);
    }
}

pub struct Mc68901 {
    id: DevId,
    gpip_in: [SigId; 8],
    tai: SigId,
    tbi: SigId,
    int_out: SigId,
    tx_out: SigId,
    rx_ready_out: SigId,
    t_out: [SigId; 4],
    clock: u64,
    gpdr: u8,
    aer: u8,
    ddr: u8,
    /// the input lines as last seen
    pins: u8,
    ier: u16,
    ipr: u16,
    isr: u16,
    imr: u16,
    vr: u8,
    timers: [Timer; 4],
    scr: u8,
    ucr: u8,
    rsr: u8,
    tsr: u8,
    udr_rx: u8,
    tx_count: u32,
    tai_level: bool,
    tbi_level: bool,
}

impl Mc68901 {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let gpip_in = [0, 1, 2, 3, 4, 5, 6, 7].map(|n| bc.input_listen(&format!("gpip{}", n), 0, n));
        let tai = bc.input_listen("tai", 0, 8);
        let tbi = bc.input_listen("tbi", 0, 9);
        bc.input_listen("rx", 0, 10);
        Ok(Mc68901 {
            id: bc.id,
            gpip_in,
            tai,
            tbi,
            int_out: bc.output("int"),
            tx_out: bc.output("tx"),
            rx_ready_out: bc.output("rx_ready"),
            t_out: [bc.output("tao"), bc.output("tbo"), bc.output("tco"), bc.output("tdo")],
            clock: bc.int("clock_hz", 4_000_000).max(1) as u64,
            gpdr: 0,
            aer: 0,
            ddr: 0,
            pins: 0,
            ier: 0,
            ipr: 0,
            isr: 0,
            imr: 0,
            vr: 0,
            timers: [Timer::default(); 4],
            scr: 0,
            ucr: 0,
            rsr: 0,
            tsr: 0x80,
            udr_rx: 0,
            tx_count: 0,
            tai_level: false,
            tbi_level: false,
        })
    }

    /// The highest channel that may interrupt now.
    fn active(&self) -> Option<u32> {
        let req = self.ipr & self.imr;
        if req == 0 {
            return None;
        }
        let top = 15 - req.leading_zeros();
        // in the software end-of-interrupt mode a channel in service holds off
        // itself and the ones below it
        if self.vr & 0x08 != 0 && self.isr != 0 && 15 - self.isr.leading_zeros() >= top {
            return None;
        }
        Some(top)
    }

    fn update_int(&self, ctx: &mut Ctx) {
        ctx.set_signal(self.int_out, self.active().is_some() as u32);
    }

    fn request(&mut self, ch: u32, ctx: &mut Ctx) {
        if self.ier & (1 << ch) != 0 {
            self.ipr |= 1 << ch;
            self.update_int(ctx);
        }
    }

    fn update_rx_ready(&self, ctx: &mut Ctx) {
        ctx.set_signal(self.rx_ready_out, (self.rsr & 0x01 != 0 && self.rsr & 0x80 == 0) as u32);
    }

    // ---- timers

    fn mode(&self, t: usize) -> u8 {
        let c = match t {
            0 => self.timers[0].ctrl & 15,
            1 => self.timers[1].ctrl & 15,
            2 => (self.timers[2].ctrl >> 4) & 7,
            _ => self.timers[3].ctrl & 7,
        };
        // C and D have only the delay mode
        if t >= 2 { c & 7 } else { c }
    }

    /// Delay (and pulse width) mode: the clock period of one count.
    fn tick(&self, t: usize) -> Option<Time> {
        let m = self.mode(t);
        if m == 0 || m == 8 {
            return None;
        }
        Some(SEC * PRESCALE[(m & 7) as usize] / self.clock)
    }

    fn reload(&self, t: usize) -> u64 {
        if self.timers[t].data == 0 { 256 } else { self.timers[t].data as u64 }
    }

    /// (Re)start timer `t`'s delay-mode count from its data register now.
    fn start_timer(&mut self, t: usize, ctx: &mut Ctx) {
        let now = ctx.now();
        self.timers[t].start = now;
        self.schedule_timer(t, ctx);
    }

    fn schedule_timer(&mut self, t: usize, ctx: &mut Ctx) {
        let tag = t as u32;
        ctx.cancel(self.id, tag);
        let Some(tick) = self.tick(t) else { return };
        if self.ier & (1 << TIMER_CH[t]) == 0 {
            return;
        }
        let period = tick * self.reload(t);
        let now = ctx.now();
        let st = self.timers[t].start;
        let k = if now > st { (now - st) / period + 1 } else { 1 };
        let next = st + k * period;
        self.timers[t].next = next;
        ctx.schedule(self.id, tag, next);
    }

    fn counter(&self, t: usize, now: Time) -> u8 {
        let m = self.mode(t);
        if m == 8 {
            return self.timers[t].count;
        }
        let Some(tick) = self.tick(t) else { return self.timers[t].count };
        let r = self.reload(t);
        let ticks = now.saturating_sub(self.timers[t].start) / tick;
        (r - ticks % r) as u8
    }

    fn timeout(&mut self, t: usize, ctx: &mut Ctx) {
        self.timers[t].out = !self.timers[t].out;
        ctx.set_signal(self.t_out[t], self.timers[t].out as u32);
        self.request(TIMER_CH[t], ctx);
    }

    fn event_edge(&mut self, t: usize, ctx: &mut Ctx) {
        if self.mode(t) != 8 {
            return;
        }
        let c = self.timers[t].count;
        if c == 1 {
            self.timers[t].count = self.timers[t].data;
            self.timeout(t, ctx);
        } else {
            self.timers[t].count = c.wrapping_sub(1);
        }
    }

    fn write_ctrl(&mut self, t: usize, v: u8, ctx: &mut Ctx) {
        // a timer that stops keeps its counter; one that starts loads it
        let now = ctx.now();
        let was = self.mode(t);
        if was != 0 && was != 8 {
            self.timers[t].count = self.counter(t, now);
        }
        match t {
            0 | 1 => self.timers[t].ctrl = v & 0x1F,
            _ => {
                // TCDCR holds both C (bits 6-4) and D (bits 2-0)
                self.timers[2].ctrl = v & 0x77;
                self.timers[3].ctrl = v & 0x77;
            }
        }
        if t >= 2 {
            for k in 2..4 {
                self.restart_if_mode_changed(k, ctx);
            }
        } else {
            if v & 0x10 != 0 {
                // reset the output
                self.timers[t].out = false;
                ctx.set_signal(self.t_out[t], 0);
            }
            if was != self.mode(t) {
                self.restart_if_mode_changed(t, ctx);
            }
        }
    }

    fn restart_if_mode_changed(&mut self, t: usize, ctx: &mut Ctx) {
        let m = self.mode(t);
        if m == 0 || m == 8 {
            ctx.cancel(self.id, t as u32);
            return;
        }
        // keep a running timer's phase when the other half of TCDCR was written
        if ctx.is_scheduled(self.id, t as u32) {
            self.schedule_timer(t, ctx);
            return;
        }
        self.start_timer(t, ctx);
    }

    fn write_data(&mut self, t: usize, v: u8) {
        self.timers[t].data = v;
        let m = self.mode(t);
        if m == 0 || m == 8 {
            // a stopped timer loads its counter too
            self.timers[t].count = v;
        }
    }

    fn reg_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        match reg {
            0 => (self.gpdr & self.ddr) | (self.pins & !self.ddr),
            1 => self.aer,
            2 => self.ddr,
            3 => (self.ier >> 8) as u8,
            4 => self.ier as u8,
            5 => (self.ipr >> 8) as u8,
            6 => self.ipr as u8,
            7 => (self.isr >> 8) as u8,
            8 => self.isr as u8,
            9 => (self.imr >> 8) as u8,
            10 => self.imr as u8,
            11 => self.vr,
            12 => self.timers[0].ctrl,
            13 => self.timers[1].ctrl,
            14 => self.timers[2].ctrl,
            15..=18 => {
                let now = ctx.now();
                self.counter((reg - 15) as usize, now)
            }
            19 => self.scr,
            20 => self.ucr,
            21 => self.rsr,
            22 => self.tsr,
            23 => {
                // reading the data empties the buffer and clears the errors
                self.rsr &= !0xC0;
                self.update_rx_ready(ctx);
                self.udr_rx
            }
            _ => 0xFF,
        }
    }

    fn reg_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        let hi = |x: u16, v: u8| (x & 0x00FF) | ((v as u16) << 8);
        let lo = |x: u16, v: u8| (x & 0xFF00) | v as u16;
        match reg {
            0 => self.gpdr = v,
            1 => self.aer = v,
            2 => self.ddr = v,
            3 | 4 => {
                self.ier = if reg == 3 { hi(self.ier, v) } else { lo(self.ier, v) };
                // a disabled channel loses its pending request
                self.ipr &= self.ier;
                for t in 0..4 {
                    if ctx.is_scheduled(self.id, t as u32) != (self.ier & (1 << TIMER_CH[t]) != 0) {
                        self.schedule_timer(t, ctx);
                    }
                }
            }
            // pending and in-service bits are cleared by writing 0s
            5 => self.ipr &= hi(0x00FF, v),
            6 => self.ipr &= lo(0xFF00, v),
            7 => self.isr &= hi(0x00FF, v),
            8 => self.isr &= lo(0xFF00, v),
            9 => self.imr = hi(self.imr, v),
            10 => self.imr = lo(self.imr, v),
            11 => {
                self.vr = v;
                if v & 0x08 == 0 {
                    self.isr = 0;
                }
            }
            12 => self.write_ctrl(0, v, ctx),
            13 => self.write_ctrl(1, v, ctx),
            14 => self.write_ctrl(2, v, ctx),
            15..=18 => self.write_data((reg - 15) as usize, v),
            19 => self.scr = v,
            20 => self.ucr = v,
            21 => {
                self.rsr = (self.rsr & 0xFE) | (v & 0x01);
                self.update_rx_ready(ctx);
            }
            22 => self.tsr = (self.tsr & 0xFE) | (v & 0x01) | 0x80,
            23 => {
                self.tx_count = self.tx_count.wrapping_add(1);
                ctx.set_signal(self.tx_out, (self.tx_count << 8) | v as u32);
                self.tsr |= 0x80;
                self.request(CH_TX_EMPTY, ctx);
            }
            _ => {}
        }
        self.update_int(ctx);
    }

    fn gpip_changed(&mut self, n: u32, level: bool, ctx: &mut Ctx) {
        let m = 1u8 << n;
        let old = self.pins & m != 0;
        if old == level {
            return;
        }
        self.pins = (self.pins & !m) | if level { m } else { 0 };
        // AER bit 1: the rising edge; 0: the falling one
        let rising = self.aer & m != 0;
        if level == rising && self.ddr & m == 0 {
            self.request(gpip_ch(n), ctx);
        }
    }
}

impl Device for Mc68901 {
    fn reset(&mut self, ctx: &mut Ctx) {
        for t in 0..4 {
            ctx.cancel(self.id, t as u32);
        }
        self.gpdr = 0;
        self.aer = 0;
        self.ddr = 0;
        self.ier = 0;
        self.ipr = 0;
        self.isr = 0;
        self.imr = 0;
        self.vr = 0;
        self.timers = [Timer::default(); 4];
        self.scr = 0;
        self.ucr = 0;
        self.rsr = 0;
        self.tsr = 0x80;
        self.pins = 0;
        for n in 0..8 {
            if ctx.signal(self.gpip_in[n]) != 0 {
                self.pins |= 1 << n;
            }
        }
        self.tai_level = ctx.signal(self.tai) != 0;
        self.tbi_level = ctx.signal(self.tbi) != 0;
        self.update_int(ctx);
        self.update_rx_ready(ctx);
    }

    fn io_regs(&self) -> u32 {
        24
    }
    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        self.reg_read(reg, ctx)
    }
    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        self.reg_write(reg, v, ctx)
    }

    fn on_signal(&mut self, input: u32, value: u32, ctx: &mut Ctx) {
        match input {
            0..=7 => self.gpip_changed(input, value != 0, ctx),
            8 | 9 => {
                let level = value != 0;
                let (prev, bit, t) = if input == 8 { (&mut self.tai_level, 4, 0) } else { (&mut self.tbi_level, 3, 1) };
                if *prev == level {
                    return;
                }
                *prev = level;
                let rising = self.aer & (1 << bit) != 0;
                if level == rising {
                    self.event_edge(t, ctx);
                }
            }
            10 => {
                if self.rsr & 0x01 == 0 {
                    return;
                }
                if self.rsr & 0x80 != 0 {
                    // overrun
                    self.rsr |= 0x40;
                    self.request(CH_RX_ERR, ctx);
                    return;
                }
                self.udr_rx = value as u8;
                self.rsr |= 0x80;
                self.update_rx_ready(ctx);
                self.request(CH_RX_FULL, ctx);
            }
            _ => {}
        }
    }

    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        let t = tag as usize;
        if t >= 4 {
            return;
        }
        self.timeout(t, ctx);
        self.schedule_timer(t, ctx);
    }

    fn int_ack(&mut self, ctx: &mut Ctx) -> u8 {
        let Some(ch) = self.active() else {
            // nothing pending any more: the spurious interrupt vector
            return 24;
        };
        self.ipr &= !(1 << ch);
        if self.vr & 0x08 != 0 {
            self.isr |= 1 << ch;
        }
        self.update_int(ctx);
        (self.vr & 0xF0) | ch as u8
    }

    fn debug_state(&self) -> String {
        format!(
            "IER={:04X} IPR={:04X} ISR={:04X} IMR={:04X} VR={:02X} GPIP={:02X} AER={:02X} DDR={:02X} TACR={:02X} TBCR={:02X} TCDCR={:02X} data={:02X?} RSR={:02X} TSR={:02X}",
            self.ier,
            self.ipr,
            self.isr,
            self.imr,
            self.vr,
            self.pins,
            self.aer,
            self.ddr,
            self.timers[0].ctrl,
            self.timers[1].ctrl,
            self.timers[2].ctrl,
            self.timers.map(|t| t.data),
            self.rsr,
            self.tsr
        )
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.gpdr);
        s.f(&mut self.aer);
        s.f(&mut self.ddr);
        s.f(&mut self.pins);
        s.f(&mut self.ier);
        s.f(&mut self.ipr);
        s.f(&mut self.isr);
        s.f(&mut self.imr);
        s.f(&mut self.vr);
        s.slice(&mut self.timers);
        s.f(&mut self.scr);
        s.f(&mut self.ucr);
        s.f(&mut self.rsr);
        s.f(&mut self.tsr);
        s.f(&mut self.udr_rx);
        s.f(&mut self.tx_count);
        s.f(&mut self.tai_level);
        s.f(&mut self.tbi_level);
    }
}

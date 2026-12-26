//! The connector of a serial port (RS-232C), between a UART and the host.

use emu_core::serial::{SerialFormat, SerialIn, SerialOut, SerialPlug};
use emu_core::{BuildCtx, Ctx, DevId, Device, SigId, StateIo, Time, MS};

/// A serial port: what the UART sends goes to the host's plug (`Machine::serial_ports`),
/// and what comes in from there reaches the UART one character at a time, at the
/// machine's own speed. Nothing plugged in: nothing arrives, and what is sent is gone.
///
/// inputs:  txd (from the UART: changes once per character, low 8 bits = data),
///          rate (bits per second), format (the UART's: `SerialFormat::pack`),
///          select (the UART is on this port; default 1), hold (non-zero while the UART
///          still has the last character), rts, dtr, brk (1 = on)
/// outputs: rxd (to the UART, like txd), cts, dsr (1 = on; on too with nothing plugged
///          in, as nothing would be sent otherwise), cd (off with nothing plugged in),
///          plugged (something is plugged in)
/// params:  label, label_ja
pub struct SerialPort {
    id: DevId,
    plug: usize,
    rate: SigId,
    format: SigId,
    select: SigId,
    hold: SigId,
    rts: SigId,
    dtr: SigId,
    brk: SigId,
    rxd: SigId,
    cts: SigId,
    dsr: SigId,
    cd: SigId,
    plugged: SigId,
    seq: u32,
    /// a character is coming in: its event is scheduled
    busy: bool,
    /// since when a character has waited for the UART to be read
    waiting: Option<Time>,
    /// the machine sent XOFF, and the plug obeys it
    stopped: bool,
}

const IN_TXD: u32 = 0;
const EV_CHAR: u32 = 0;
const XON: u8 = 0x11;
const XOFF: u8 = 0x13;
/// How long a character waits for the one before it to be read. The host hands over
/// characters in lumps, and a program busy for a moment is spared losing them; one that
/// does not read at all has them run over each other in the UART, as on the real one.
const PATIENCE: Time = 200 * MS;

impl SerialPort {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let plug = bc.w.serial.len();
        let label = bc.str("label").unwrap_or("RS-232C").to_string();
        let label_ja = bc.str("label_ja").unwrap_or(&label).to_string();
        bc.w.serial.push(SerialPlug {
            dev: bc.id,
            name: bc.name.to_string(),
            label,
            label_ja,
            connected: false,
            lines_in: SerialIn::default(),
            xon_xoff: false,
            rx: Default::default(),
            tx: vec![],
            format: SerialFormat::default(),
            lines_out: SerialOut::default(),
        });
        bc.input_listen("txd", 0, IN_TXD);
        Ok(SerialPort {
            id: bc.id,
            plug,
            rate: bc.input_listen("rate", 0, 1),
            format: bc.input_listen("format", 0, 1),
            select: bc.input_listen("select", 1, 1),
            hold: bc.input("hold", 0),
            rts: bc.input_listen("rts", 1, 1),
            dtr: bc.input_listen("dtr", 1, 1),
            brk: bc.input_listen("brk", 0, 1),
            rxd: bc.output("rxd"),
            cts: bc.output("cts"),
            dsr: bc.output("dsr"),
            cd: bc.output("cd"),
            plugged: bc.output("plugged"),
            seq: 0,
            busy: false,
            waiting: None,
            stopped: false,
        })
    }

    /// The machine's side of the plug, and the other side's lines.
    fn update(&mut self, ctx: &mut Ctx) {
        let on = ctx.signal(self.select) != 0;
        let line = |ctx: &Ctx, s: SigId| on && ctx.signal(s) != 0;
        let out = SerialOut { rts: line(ctx, self.rts), dtr: line(ctx, self.dtr), brk: line(ctx, self.brk) };
        let format = SerialFormat::unpack(ctx.signal(self.format), ctx.signal(self.rate));
        let p = &mut ctx.w.serial[self.plug];
        p.lines_out = out;
        if on {
            p.format = format;
        } else {
            // the UART is listening to something else: gone, as on the real one
            p.rx.clear();
        }
        let (plugged, l) = (p.connected, p.lines_in);
        ctx.set_signal(self.cts, (!plugged || l.cts) as u32);
        ctx.set_signal(self.dsr, (!plugged || l.dsr) as u32);
        ctx.set_signal(self.cd, (plugged && l.cd) as u32);
        ctx.set_signal(self.plugged, plugged as u32);
    }

    /// The next character starts to come in.
    fn next(&mut self, ctx: &mut Ctx) {
        let p = &ctx.w.serial[self.plug];
        if !self.busy && !self.stopped && !p.rx.is_empty() {
            self.busy = true;
            let d = p.format.char_time();
            ctx.schedule_in(self.id, EV_CHAR, d.max(1));
        }
    }
}

impl Device for SerialPort {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.busy = false;
        self.waiting = None;
        self.stopped = false;
        ctx.w.serial[self.plug].rx.clear();
        self.update(ctx);
    }
    fn on_signal(&mut self, input: u32, value: u32, ctx: &mut Ctx) {
        if input != IN_TXD {
            return self.update(ctx);
        }
        let on = ctx.signal(self.select) != 0;
        let p = &mut ctx.w.serial[self.plug];
        match value as u8 {
            _ if !on || !p.connected => {}
            c @ (XON | XOFF) if p.xon_xoff => {
                self.stopped = c == XOFF;
                self.next(ctx);
            }
            c => p.tx.push(c),
        }
    }
    fn on_event(&mut self, _tag: u32, ctx: &mut Ctx) {
        self.busy = false;
        if ctx.signal(self.hold) != 0 {
            let now = ctx.now();
            let since = *self.waiting.get_or_insert(now);
            if now.saturating_sub(since) < PATIENCE {
                return self.next(ctx);
            }
        } else {
            self.waiting = None;
        }
        if let Some(c) = ctx.w.serial[self.plug].rx.pop_front() {
            self.seq = self.seq.wrapping_add(1);
            ctx.set_signal(self.rxd, (self.seq << 8) | c as u32);
            self.next(ctx);
        }
    }
    fn serial_event(&mut self, ctx: &mut Ctx) {
        let p = &ctx.w.serial[self.plug];
        self.stopped &= p.connected && p.xon_xoff;
        self.update(ctx);
        self.next(ctx);
    }
    fn debug_state(&self) -> String {
        format!("busy={} waiting={}", self.busy, self.waiting.is_some())
    }

    /// The host's side (what is plugged in, characters on their way) is not the
    /// machine's: a snapshot leaves it as it is.
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.seq);
        s.f(&mut self.busy);
        s.f(&mut self.waiting);
        s.f(&mut self.stopped);
    }
}

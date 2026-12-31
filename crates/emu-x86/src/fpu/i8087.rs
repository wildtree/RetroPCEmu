//! The 8087 next to an 8086 or V30.
//!
//! It watches the CPU's instructions and takes the escapes (D8h-DFh). The CPU goes on at
//! once, so programs put a WAIT before each of them: it stands still while the 8087's
//! BUSY is active. Here an operation is done at once and only the time it takes is kept
//! (`until`); WAIT, and an escape that finds the 8087 still at work, wait for its end.
//!
//! An exception that is not masked keeps BUSY active until it is cleared, and (with the
//! interrupt enable mask clear) raises INT. WAIT can be interrupted: the handler returns
//! to it.
//!
//! What it does otherwise than the 387 and the 486: the control word starts as 03FFh; one
//! infinity without a sign (projective) unless bit 12 is set; any NaN in a calculation is
//! invalid; no stack fault bit; FENI and FDISI; the address of the last instruction is
//! that of its escape, without prefixes. FPREM1, FSIN, FCOS, FSINCOS, FUCOM and FSTSW AX
//! are not there: nothing happens. Where its results are undefined (FPTAN and F2XM1
//! outside of their range), the right ones are given. Not done: its unnormal numbers
//! (what is left of a denormal one is made normal, as by the later ones).
//!
//! The times are the middle of the ranges Intel gives for each instruction; what the
//! transfers of the operands take from the CPU's bus is not counted.

use super::float::F80;
use super::*;
use crate::x86::X86Bus;

/// The control word after FINIT: all masked, 64 bits, nearest, projective infinity.
pub(super) const INIT_CW: u16 = 0x3FF;
/// Interrupt enable mask (1: no interrupts).
const IEM: u16 = 0x80;

#[derive(Clone)]
pub struct I8087 {
    pub fpu: Fpu,
    /// the CPU's cycle at which it is through
    until: u64,
    /// the INT line
    int: bool,
}

impl Default for I8087 {
    fn default() -> Self {
        I8087 { fpu: Fpu { old: true, cw: INIT_CW, ..Fpu::default() }, until: 0, int: false }
    }
}

fn get<B: X86Bus>(b: &mut B, at: u32, n: u32) -> u128 {
    (0..n).fold(0, |v, i| v | (b.read(at + i & 0xF_FFFF) as u128) << (8 * i))
}
fn put<B: X86Bus>(b: &mut B, at: u32, v: u128, n: u32) {
    for i in 0..n {
        b.write(at + i & 0xF_FFFF, (v >> (8 * i)) as u8);
    }
}

impl I8087 {
    pub fn state(&mut self, s: &mut emu_core::StateIo) {
        self.fpu.state(s);
        s.f(&mut self.until);
        s.f(&mut self.int);
    }

    /// The cycles WAIT still has to stand still, seen at `now`: None when it goes on.
    pub(crate) fn busy(&self, now: u64) -> Option<u64> {
        if self.until > now {
            Some(self.until - now)
        } else if self.fpu.pending() {
            Some(5)
        } else {
            None
        }
    }

    /// An escape: `op` and its ModR/M byte, where `op` is and (with one) its operand.
    /// Returns the cycles the CPU has to wait before it.
    pub(crate) fn esc<B: X86Bus>(&mut self, b: &mut B, op: u8, m: u8, at: u32, ea: u32, now: u64) -> u32 {
        let k = (m >> 3) & 7;
        let reg = m >= 0xC0;
        // what the bus unit does by itself, also while a calculation goes on
        let now_op = match (op, k) {
            (0xDB, 4) if reg => {
                match m & 7 {
                    0 => self.fpu.cw &= !IEM,
                    1 => self.fpu.cw |= IEM,
                    2 => self.fpu.sw &= !(0x3F | ES | BUSY),
                    3 => {
                        self.fpu.init();
                        self.until = 0;
                    }
                    _ => {}
                }
                true
            }
            (0xD9, 7) if !reg => {
                put(b, ea, self.fpu.cw as u128, 2);
                true
            }
            (0xDD, 7) if !reg => {
                let busy = if self.until > now { BUSY } else { 0 };
                put(b, ea, (self.fpu.status() | busy) as u128, 2);
                true
            }
            _ => false,
        };
        let mut wait = 0;
        if now_op {
            self.until = self.until.max(now + if reg { 5 } else { 15 });
        } else {
            wait = self.until.saturating_sub(now) as u32;
            let n = if reg { self.registers(op, m, at) } else { self.memory(b, op, k, m, at, ea) };
            self.until = now + (wait + n) as u64;
        }
        let int = self.fpu.pending() && self.fpu.cw & IEM == 0;
        if int != self.int {
            self.int = int;
            b.fpu_int(int);
        }
        wait
    }

    fn note(&mut self, op: u8, m: u8, at: u32) {
        self.fpu.ip = at;
        self.fpu.op = (op as u16 & 7) << 8 | m as u16;
    }

    /// Without an operand in memory; the clocks.
    fn registers(&mut self, op: u8, m: u8, at: u32) -> u32 {
        // the ones of the 387
        if matches!((op, m), (0xD9, 0xF5 | 0xFB | 0xFE | 0xFF) | (0xDD, 0xE0..=0xEF) | (0xDA, _) | (0xDF, 0xE0..=0xFF)) {
            return 0;
        }
        let short = |v: F80| v.m.trailing_zeros() >= 40;
        let short = short(self.fpu.st(0)) || short(self.fpu.st(m & 7));
        if self.fpu.register_op(op, m).is_none() {
            return 0;
        }
        self.note(op, m, at);
        let k = (m >> 3) & 7;
        let pop = if op == 0xDE { 5 } else { 0 };
        match (op, k) {
            (0xD9, 0) => 20,
            (0xD9 | 0xDD | 0xDF, 1) => 12,
            (0xD9, 2) => 13,
            (0xD9, 4..=7) => match m {
                0xE0 | 0xE1 => 15,
                0xE4 => 42,
                0xE5 => 17,
                0xE8 | 0xEA => 18,
                0xE9 | 0xEB => 19,
                0xEC => 21,
                0xED => 20,
                0xEE => 14,
                0xF0 => 500,
                0xF1 => 950,
                0xF2 => 450,
                0xF3 => 650,
                0xF4 => 50,
                0xF6 | 0xF7 => 9,
                0xF8 => 125,
                0xF9 => 850,
                0xFA => 183,
                0xFC => 45,
                _ => 35,
            },
            (0xDD | 0xDF, 0) => 11,
            (0xDD | 0xD9 | 0xDF, _) => if k == 2 && op == 0xDD { 18 } else { 20 },
            (0xDE, 3) => 50,
            (_, 2) => 45 + pop,
            (_, 3) => 47,
            (_, 1) => (if short { 97 } else { 138 }) + pop,
            (_, 6 | 7) => 198 + pop,
            _ => 85 + pop,
        }
    }

    fn memory<B: X86Bus>(&mut self, b: &mut B, op: u8, k: u8, m: u8, at: u32, ea: u32) -> u32 {
        match (op, k) {
            (0xD9, 4) => {
                self.load_env(b, ea);
                40
            }
            (0xD9, 5) => {
                self.fpu.cw = get(b, ea, 2) as u16 & 0x1FBF | 0x40;
                self.fpu.summary();
                10
            }
            (0xD9, 6) => {
                self.store_env(b, ea);
                self.fpu.cw |= 0x3F;
                self.fpu.summary();
                45
            }
            (0xDD, 4) => {
                self.load_env(b, ea);
                for i in 0..8 {
                    let n = self.fpu.at(i);
                    self.fpu.r[n] = F80::from_bits(get(b, ea + 14 + i as u32 * 10, 10));
                }
                202
            }
            (0xDD, 6) => {
                self.store_env(b, ea);
                for i in 0..8 {
                    put(b, ea + 14 + i as u32 * 10, self.fpu.st(i).bits(), 10);
                }
                self.fpu.init();
                202
            }
            (0xD9 | 0xDB | 0xDD | 0xDF, 1) | (0xDB, 4 | 6) | (0xDD, 5) => 0,
            _ => {
                let n = mem_reads(op, k);
                let mut short = false;
                if n != 0 {
                    let v = get(b, ea, n);
                    short = op == 0xDC && v as u32 & 0x1FFF_FFFF == 0;
                    self.fpu.mem_in(op, k, v);
                } else {
                    let o = self.fpu.mem_out(op, k);
                    if o.store {
                        put(b, ea, o.v, o.n);
                    }
                    self.fpu.mem_stored(&o);
                }
                self.note(op, m, at);
                self.fpu.dp = ea;
                clocks(op, k, short)
            }
        }
    }

    /// Seven words, with addresses of 20 bits.
    fn store_env<B: X86Bus>(&mut self, b: &mut B, ea: u32) {
        let f = &self.fpu;
        let high = |a: u32| (a >> 4 & 0xF000) as u16;
        let v = [f.cw, f.status(), f.tags(), f.ip as u16, high(f.ip) | f.op, f.dp as u16, high(f.dp)];
        for (i, v) in v.into_iter().enumerate() {
            put(b, ea + i as u32 * 2, v as u128, 2);
        }
    }
    fn load_env<B: X86Bus>(&mut self, b: &mut B, ea: u32) {
        let v: [u16; 7] = std::array::from_fn(|i| get(b, ea + i as u32 * 2, 2) as u16);
        let addr = |lo: u16, hi: u16| lo as u32 | (hi as u32 & 0xF000) << 4;
        let f = &mut self.fpu;
        f.cw = v[0] & 0x1FBF | 0x40;
        f.set_tags(v[2]);
        f.set_status(v[1]);
        f.ip = addr(v[3], v[4]);
        f.op = v[4] & 0x7FF;
        f.dp = addr(v[5], v[6]);
    }
}

/// The clocks with an operand in memory: 32 bit real, 32 bit integer, 64 bit real, 16 bit
/// integer (`short`: a 64 bit one that would do in 32).
fn clocks(op: u8, k: u8, short: bool) -> u32 {
    let kind = (op >> 1 & 3) as usize;
    if op & 1 == 0 {
        return match k {
            1 if short => 120,
            1 => [118, 136, 161, 130][kind],
            2 => [65, 85, 70, 80][kind],
            3 => [68, 87, 72, 82][kind],
            6 => [220, 236, 225, 230][kind],
            7 => [221, 237, 226, 230][kind],
            _ => [105, 125, 110, 120][kind],
        };
    }
    match (op, k) {
        (_, 0) => [43, 56, 46, 50][kind],
        (0xDB, 5) => 57,
        (0xDB, 7) => 55,
        (0xDF, 4) => 300,
        (0xDF, 5) => 64,
        (0xDF, 6) => 530,
        (0xDF, 7) => 100,
        (_, 2) => [87, 88, 100, 86][kind],
        _ => [89, 90, 102, 88][kind],
    }
}

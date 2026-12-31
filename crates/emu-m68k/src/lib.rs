//! Motorola MC68000 and MC68030 CPU modules (the MC68030: see dev030.rs).
//!
//! ```toml
//! [[device]]
//! name = "cpu"
//! type = "mc68000"
//! clock = "cpu"
//! space = "main"           # memory address space (24 bits)
//! reset_base = 0xFF0000    # where the reset vectors are read (0 by default)
//! bus_error = true         # an access to an address no map rule covers (neither
//!                          # for reading nor for writing) is a bus error
//! int_ack = { "6" = "mfp", "5" = "scc" }   # devices answering the acknowledge of
//!                          # a level with a vector; the other levels autovector
//! inputs = { irq1 = "...", irq2 = ..., irq7 = "nmi" }   # level n is requested
//!                          # while irqN is not 0; 7 is taken on its rising edge
//! outputs = { reset = "reset_out" }   # 1 during the RESET instruction
//! ```
//!
//! The debugger sees the 24-bit address of the PC; DOS calls (line F) and IOCS
//! calls (TRAP) count as calls for stepping over them.

pub mod alu;
pub mod dev030;
pub mod dis;
pub mod m68030;
pub mod m68k;

use emu_core::debug::{CpuDebug, Insn, Reg};
use emu_core::memory::{SpaceId, PAGE_MEM, PAGE_NONE};
use emu_core::{BuildCtx, Ctx, DevId, Device, Registry, SigId, StateIo};
use m68k::{M68k, M68kBus};
use std::cell::Cell;

pub fn register(reg: &mut Registry) {
    reg.add("mc68000", "Motorola MC68000 CPU", |bc| Ok(Box::new(M68kDevice::new(bc)?)));
    reg.add("mc68030", "Motorola MC68030 / MC68EC030 CPU (no MMU; an MC68882 as an option)", |bc| Ok(Box::new(dev030::M68030Device::new(bc)?)));
}

/// How a processor of the family is connected: the same for all of them.
pub(crate) struct Wires {
    pub space: SpaceId,
    irq: [SigId; 7],
    ack: [Option<DevId>; 8],
    bus_error: bool,
    reset_out: SigId,
}

impl Wires {
    fn new(bc: &mut BuildCtx) -> Result<Wires, String> {
        let mut ack = [None; 8];
        if let Some(t) = bc.table.get("int_ack").and_then(|v| v.as_table()).cloned() {
            for (k, v) in t {
                let level: usize = k.parse().map_err(|_| format!("device '{}': int_ack: '{}' is not a level", bc.name, k))?;
                if !(1..=7).contains(&level) {
                    return Err(format!("device '{}': int_ack: level {} is not 1-7", bc.name, level));
                }
                let name = v.as_str().ok_or_else(|| format!("device '{}': int_ack: give a device name", bc.name))?;
                ack[level] = Some(bc.device_named(name)?);
            }
        }
        let irq = [1, 2, 3, 4, 5, 6, 7].map(|n| bc.input(&format!("irq{}", n), 0));
        Ok(Wires { space: bc.space("space")?, irq, ack, bus_error: bc.bool("bus_error", false), reset_out: bc.output("reset") })
    }

    fn bus<'x, 'a>(&'x self, ctx: &'x mut Ctx<'a>) -> Bus<'x, 'a> {
        Bus { ctx, space: self.space, irq: &self.irq, ack: &self.ack, check_berr: self.bus_error, berr: false, touched: true, ipl: Cell::new(IPL_UNKNOWN), reset_out: self.reset_out }
    }
}

pub struct M68kDevice {
    pub core: M68k,
    wires: Wires,
}

impl M68kDevice {
    fn new(bc: &mut BuildCtx) -> Result<M68kDevice, String> {
        let mut core = M68k::new();
        core.reset_base = bc.int("reset_base", 0) as u32;
        Ok(M68kDevice { core, wires: Wires::new(bc)? })
    }
}

struct Bus<'x, 'a> {
    ctx: &'x mut Ctx<'a>,
    space: SpaceId,
    irq: &'x [SigId; 7],
    ack: &'x [Option<DevId>; 8],
    check_berr: bool,
    berr: bool,
    /// a device was asked, or memory has changed
    touched: bool,
    /// the interrupt lines as they are, or IPL_UNKNOWN: while a CPU runs, only its own
    /// accesses to devices change them
    ipl: Cell<u8>,
    reset_out: SigId,
}

const IPL_UNKNOWN: u8 = 0xFF;

impl Bus<'_, '_> {
    /// Where `n` bytes at `addr` are, if that is plain memory (to read, or to write) with
    /// no waits, holds or watchpoints.
    #[inline(always)]
    fn plain(&self, addr: u32, n: u32, write: bool) -> Option<usize> {
        let sp = &self.ctx.w.spaces[self.space as usize];
        let a = addr & sp.addr_mask;
        let (page, low) = ((a >> sp.page_bits) as usize, a & ((1 << sp.page_bits) - 1));
        let pg = if write { sp.wpages[page] } else { sp.rpages[page] };
        let ok = pg.kind == PAGE_MEM && pg.wait == 0 && pg.hold == 0 && !sp.watched && sp.bus_wait_val == 0 && sp.bus_hold == 0 && low + n <= 1 << sp.page_bits;
        ok.then_some((pg.base + low) as usize)
    }
    #[inline(always)]
    fn get<const N: usize>(&self, at: usize) -> [u8; N] {
        self.ctx.w.mem.data[at..at + N].try_into().unwrap()
    }
    #[inline(always)]
    fn put<const N: usize>(&mut self, at: usize, v: [u8; N]) {
        let d = &mut self.ctx.w.mem.data[at..at + N];
        self.touched |= *d != v;
        d.copy_from_slice(&v);
    }
    /// Something else than plain memory is accessed.
    #[inline]
    fn device(&mut self) {
        self.touched = true;
        self.ipl.set(IPL_UNKNOWN);
    }
    /// Nothing at all answers at this address.
    #[cold]
    fn nothing_there(&self, addr: u32) -> bool {
        let sp = &self.ctx.w.spaces[self.space as usize];
        let p = ((addr & sp.addr_mask) >> sp.page_bits) as usize;
        sp.rpages[p].kind == PAGE_NONE && sp.wpages[p].kind == PAGE_NONE
    }
}

impl M68kBus for Bus<'_, '_> {
    #[inline]
    fn read8(&mut self, addr: u32) -> u8 {
        if let Some(at) = self.plain(addr, 1, false) {
            return self.ctx.w.mem.data[at];
        }
        if self.check_berr && self.nothing_there(addr) {
            self.berr = true;
        }
        self.device();
        self.ctx.read(self.space, addr)
    }
    #[inline]
    fn write8(&mut self, addr: u32, v: u8) {
        if let Some(at) = self.plain(addr, 1, true) {
            return self.put(at, [v]);
        }
        if self.check_berr && self.nothing_there(addr) {
            self.berr = true;
        }
        self.device();
        self.ctx.write(self.space, addr, v)
    }
    #[inline]
    fn read16(&mut self, addr: u32) -> u16 {
        if let Some(at) = self.plain(addr, 2, false) {
            return u16::from_be_bytes(self.get(at));
        }
        u16::from_be_bytes([self.read8(addr), self.read8(addr | 1)])
    }
    #[inline]
    fn write16(&mut self, addr: u32, v: u16) {
        if let Some(at) = self.plain(addr, 2, true) {
            return self.put(at, v.to_be_bytes());
        }
        self.write8(addr, (v >> 8) as u8);
        self.write8(addr | 1, v as u8);
    }
    #[inline]
    fn read32(&mut self, addr: u32) -> u32 {
        if let Some(at) = self.plain(addr, 4, false) {
            return u32::from_be_bytes(self.get(at));
        }
        ((self.read16(addr) as u32) << 16) | self.read16(addr.wrapping_add(2)) as u32
    }
    #[inline]
    fn write32(&mut self, addr: u32, v: u32) {
        if let Some(at) = self.plain(addr, 4, true) {
            return self.put(at, v.to_be_bytes());
        }
        self.write16(addr, (v >> 16) as u16);
        self.write16(addr.wrapping_add(2), v as u16);
    }
    #[inline]
    fn take_bus_error(&mut self) -> bool {
        std::mem::take(&mut self.berr)
    }
    #[inline]
    fn ipl(&self) -> u8 {
        if self.ipl.get() == IPL_UNKNOWN {
            self.ipl.set((0..7).rev().find(|l| self.ctx.signal(self.irq[*l]) != 0).map_or(0, |l| l as u8 + 1));
        }
        self.ipl.get()
    }
    #[inline]
    fn touched(&mut self) -> bool {
        std::mem::take(&mut self.touched)
    }
    fn int_ack(&mut self, level: u8, cycles: u64) -> Option<u8> {
        self.device();
        self.ctx.sync_cycles(cycles);
        let dev = self.ack[level as usize & 7]?;
        Some(self.ctx.int_ack(Some(dev)))
    }
    fn reset_devices(&mut self) {
        self.device();
        self.ctx.set_signal(self.reset_out, 1);
        self.ctx.set_signal(self.reset_out, 0);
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

impl Device for M68kDevice {
    fn reset(&mut self, ctx: &mut Ctx) {
        let mut core = std::mem::take(&mut self.core);
        let mut bus = self.wires.bus(ctx);
        core.reset(&mut bus);
        self.core = core;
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
        let dbg = ctx.dbg_active();
        let mut core = std::mem::take(&mut self.core);
        {
            let mut bus = self.wires.bus(ctx);
            if !dbg {
                core.run(&mut bus);
            } else {
                while core.cycles < bus.limit() {
                    if bus.ctx.dbg_insn(core.pc & core.addr_mask, core.a[7]) {
                        break;
                    }
                    core.step(&mut bus);
                    if bus.ctx.dbg_stopped() {
                        break;
                    }
                }
            }
        }
        let c = core.cycles;
        self.core = core;
        ctx.sync_cycles(c);
    }

    fn query(&self, key: &str) -> Option<i64> {
        let c = &self.core;
        match key {
            "pc" => Some((c.pc & c.addr_mask) as i64),
            "sp" => Some(c.a[7] as i64),
            "sr" => Some(c.sr as i64),
            "stopped" => Some(c.stopped as i64),
            "halted" => Some(c.halted as i64),
            _ => {
                let (k, n) = key.split_at(1);
                let n: usize = n.parse().ok().filter(|n| *n < 8)?;
                match k {
                    "d" => Some(c.d[n] as i64),
                    "a" => Some(c.a[n] as i64),
                    _ => None,
                }
            }
        }
    }

    fn cpu_debug(&self) -> Option<&dyn CpuDebug> {
        Some(self)
    }

    fn cpu_debug_mut(&mut self) -> Option<&mut dyn CpuDebug> {
        Some(self)
    }

    fn state(&mut self, s: &mut StateIo) {
        self.core.state(s);
    }

    fn debug_state(&self) -> String {
        let c = &self.core;
        let mut s = String::new();
        for i in 0..8 {
            s.push_str(&format!("D{}={:08X} ", i, c.d[i]));
        }
        s.push('\n');
        for i in 0..8 {
            s.push_str(&format!("A{}={:08X} ", i, c.a[i]));
        }
        s.push_str(&format!(
            "\nPC={:06X} SR={:04X} USP={:08X} SSP={:08X}{}{}",
            c.pc & c.addr_mask,
            c.sr,
            c.usp(),
            c.ssp(),
            if c.stopped { " STOP" } else { "" },
            if c.halted { " HALT" } else { "" }
        ));
        s
    }
}

const DREGS: [&str; 8] = ["D0", "D1", "D2", "D3", "D4", "D5", "D6", "D7"];
const AREGS: [&str; 8] = ["A0", "A1", "A2", "A3", "A4", "A5", "A6", "A7"];

impl CpuDebug for M68kDevice {
    fn arch(&self) -> &'static str {
        "68000"
    }
    fn addr_bits(&self) -> u32 {
        24
    }
    fn space(&self) -> SpaceId {
        self.wires.space
    }
    fn regs(&self) -> Vec<Reg> {
        let c = &self.core;
        let mut v = vec![Reg::pc("PC", c.pc & c.addr_mask, 32)];
        for i in 0..8 {
            v.push(Reg::new(DREGS[i], c.d[i], 32));
        }
        for i in 0..7 {
            v.push(Reg::new(AREGS[i], c.a[i], 32));
        }
        v.push(Reg::sp("A7", c.a[7], 32));
        v.push(Reg::new("USP", c.usp(), 32));
        v.push(Reg::new("SSP", c.ssp(), 32));
        v.push(Reg::flags("SR", c.sr as u32, 16, "T-S--III---XNZVC"));
        v
    }
    fn set_reg(&mut self, name: &str, v: u32) -> bool {
        let c = &mut self.core;
        if let Some(i) = DREGS.iter().position(|r| *r == name) {
            c.d[i] = v;
        } else if let Some(i) = AREGS.iter().position(|r| *r == name) {
            c.a[i] = v;
        } else {
            match name {
                "PC" => c.pc = v & c.addr_mask,
                "SR" => c.set_sr(v as u16),
                "USP" => {
                    if c.supervisor() {
                        c.other_sp = v
                    } else {
                        c.a[7] = v
                    }
                }
                "SSP" => {
                    if c.supervisor() {
                        c.a[7] = v
                    } else {
                        c.other_sp = v
                    }
                }
                _ => return false,
            }
        }
        true
    }
    fn pc(&self) -> u32 {
        self.core.pc & self.core.addr_mask
    }
    fn sp(&self) -> u32 {
        self.core.a[7]
    }
    fn halted(&self) -> bool {
        self.core.stopped || self.core.halted
    }
    fn disasm(&self, addr: u32, rd: &mut dyn FnMut(u32) -> u8) -> Insn {
        dis::disasm(addr, rd)
    }
    fn max_insn_len(&self) -> u32 {
        10
    }
    fn stack_width(&self) -> u32 {
        4
    }
    fn big_endian(&self) -> bool {
        true
    }
}

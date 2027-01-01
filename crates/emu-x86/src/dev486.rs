//! The 486 as a device.
//!
//! ```toml
//! [[device]]
//! name = "cpu"
//! type = "i486sx"         # or "i486dx", with the FPU
//! clock = "cpu"
//! space = "main"          # physical memory, usually 24 bits of it
//! iospace = "io"          # I/O space (16 bits)
//! int_ack = "pic"         # device answering INTA with the vector number
//! int_vector = 0xFF       # vector when there is no int_ack device
//! reset_port = 0xF0       # a write to this port resets the CPU alone (PC-98)
//! fpu_port = 0xF8         # i486dx: a write tells the FPU to go on after an error
//! chip_id = 0x0435        # what DX is after a reset (0433h, i486: 0423h)
//! fill_port = 0x43D       # bit 2 there: a data read has filled a line of the cache
//! top_rom = 0x20000       # what the top of the 4GB shows of the first megabyte's end
//! top_map = 0x1F00000     # instead: where in the space the last megabyte of the 4GB is
//! trace = false           # keep the last 4096 PCs (shown by --dump)
//! inputs = { intr = "pic_int", nmi = 0, a20 = 1, reset = 0 }
//! outputs = { ferr = "fpu_error" }   # i486dx: an FPU error while CR0.NE = 0
//! ```
//!
//! `intr` is a level (taken while IF = 1), `nmi` is taken on its rising edge, `a20`
//! is the address line's gate, the rising edge of `reset` resets the CPU alone. The CPU starts at FFFFFFF0h: physical addresses past
//! the end of the space are open bus, except for the last `top_rom` bytes of the 4GB,
//! which are those below 100000h. The internal cache is not emulated, but for what
//! `fill_port` tells of it (see [`Fills`]). The debugger sees linear addresses.

use crate::dis486;
use crate::i486::*;
use emu_core::debug::{CpuDebug, Insn, Reg};
use emu_core::io::IoId;
use emu_core::memory::{PAGE_MEM, SpaceId};
use emu_core::{BuildCtx, Ctx, DevId, Device, SigId, StateIo};

#[derive(Clone, Copy)]
struct Wires {
    space: SpaceId,
    io: IoId,
    intr: SigId,
    nmi: SigId,
    a20: SigId,
    ack: Option<DevId>,
    int_vector: u8,
    reset_port: Option<u16>,
    fpu_port: Option<u16>,
    fill_port: Option<u16>,
    /// the FERR# pin
    ferr: Option<SigId>,
    /// highest physical address in the space
    last: u32,
    /// first address of the ROM at the top of the 4GB, and where its megabyte is
    top: u32,
    top_map: u32,
}

impl Wires {
    /// A physical address in the space, or None for open bus.
    #[inline]
    fn place(&self, a: u32) -> Option<u32> {
        if a <= self.last {
            Some(a)
        } else if a | 0x10_0000 >= self.top {
            // (also with A20 closed, as it is after a reset of the machine)
            Some(self.top_map | a & 0xF_FFFF)
        } else {
            None
        }
    }
}

/// The lines of the internal cache, only as far as a port of the PC-98 can tell: its bit 2
/// is 1 if a data read has filled a line since the port was read last. The start-up test
/// reads the port around every load of 8KB, and wants a fill with the first 32 bits of
/// each 16 bytes and none with the others. So the lines are followed only for a few data
/// reads after an access to the port, from an empty cache. (Not part of a saved state.)
struct Fills {
    /// data reads left to follow
    left: u32,
    filled: bool,
    /// the line number + 1 in each of the 512 places
    lines: Box<[u32; 512]>,
}

const FOLLOW: u32 = 16;

impl Fills {
    fn new() -> Fills {
        Fills { left: 0, filled: false, lines: Box::new([0; 512]) }
    }
    #[inline(never)]
    fn data_read(&mut self, addr: u32) {
        self.left -= 1;
        let line = (addr >> 4) + 1;
        let place = &mut self.lines[(addr >> 4 & 511) as usize];
        self.filled |= *place != line;
        *place = line;
    }
    fn port_read(&mut self) -> bool {
        if self.left == 0 {
            self.lines.fill(0);
            self.filled = false;
        }
        self.left = FOLLOW;
        std::mem::take(&mut self.filled)
    }
}

pub struct I486Device {
    pub core: I486,
    w: Wires,
    fills: Fills,
    trace: Vec<u32>,
    trace_pos: usize,
}

impl I486Device {
    pub fn new(bc: &mut BuildCtx, fpu: bool) -> Result<I486Device, String> {
        let space = bc.space("space")?;
        let top_map = bc.int("top_map", 0) as u32;
        let top_rom = if top_map != 0 { 0x10_0000 } else { bc.int("top_rom", 0x2_0000).clamp(0x10, 0x10_0000) as u32 };
        let port = bc.int("reset_port", -1);
        let fpu_port = bc.int("fpu_port", -1);
        let fill_port = bc.int("fill_port", -1);
        bc.input_listen("reset", 0, 0);
        let mut core = I486::new();
        core.has_fpu = fpu;
        core.chip_id = u16::try_from(bc.int("chip_id", -1)).ok();
        core.reset();
        Ok(I486Device {
            core,
            w: Wires {
                space,
                io: bc.iospace("iospace")?,
                intr: bc.input("intr", 0),
                nmi: bc.input("nmi", 0),
                a20: bc.input("a20", 1),
                ack: bc.device("int_ack")?,
                int_vector: bc.int("int_vector", 0xFF) as u8,
                reset_port: if port >= 0 { Some(port as u16) } else { None },
                fpu_port: if fpu_port >= 0 && fpu { Some(fpu_port as u16) } else { None },
                fill_port: u16::try_from(fill_port).ok(),
                ferr: if fpu { Some(bc.output("ferr")) } else { None },
                last: if top_map != 0 { (top_map & !0xF_FFFF) - 1 } else { bc.w.spaces[space as usize].addr_mask },
                top: 0u32.wrapping_sub(top_rom),
                top_map: top_map & !0xF_FFFF & bc.w.spaces[space as usize].addr_mask,
            },
            fills: Fills::new(),
            trace: if bc.bool("trace", false) { vec![0; bc.int("trace_len", 4096).max(64) as usize] } else { vec![] },
            trace_pos: 0,
        })
    }
}

struct Bus<'x, 'a> {
    ctx: &'x mut Ctx<'a>,
    w: Wires,
    fills: &'x mut Fills,
    reset: bool,
    /// a write to the port that acknowledges an FPU error
    ignne: bool,
    /// something was written or done with a device
    touched: bool,
    /// something was done with a device
    acted: bool,
    /// The 256 bytes of plain memory the code was read from last, and some of those read
    /// and written last. Known until a device is used, which may change the memory map.
    code: Known,
    reads: [Known; KNOWN],
    writes: [Known; KNOWN],
}

const KNOWN: usize = 16;

/// 256 bytes of plain memory without waits: their address (1: none) and where they are.
#[derive(Clone, Copy)]
struct Known {
    page: u32,
    at: u32,
}
const UNKNOWN: Known = Known { page: 1, at: 0 };

impl Known {
    /// Where the `n` bytes at `addr` are, if here.
    #[inline(always)]
    fn find(&self, addr: u32, n: u32) -> Option<usize> {
        let off = addr & 0xFF;
        (addr & !0xFF == self.page && off + n <= 0x100).then(|| (self.at + off) as usize)
    }
}

#[inline(always)]
fn slot(addr: u32) -> usize {
    (addr >> 8) as usize % KNOWN
}

impl Bus<'_, '_> {
    #[inline(always)]
    fn act(&mut self) {
        self.touched = true;
        self.acted = true;
        self.code = UNKNOWN;
        self.reads = [UNKNOWN; KNOWN];
        self.writes = [UNKNOWN; KNOWN];
    }

    // a page not known yet, a device, memory with waits, open bus
    #[inline(never)]
    fn read_new(&mut self, addr: u32, n: u32) -> u32 {
        let Some(a) = self.w.place(addr) else { return mask(n) };
        // plain memory with no waits, holds or watchpoints: all bytes at once
        let sp = &self.ctx.w.spaces[self.w.space as usize];
        let off = a & ((1 << sp.page_bits) - 1);
        let pg = sp.rpages[(a >> sp.page_bits) as usize];
        if pg.kind == PAGE_MEM && pg.wait == 0 && pg.hold == 0 && !sp.watched && sp.bus_wait_val == 0 && sp.bus_hold == 0 && off + n <= 1 << sp.page_bits {
            if sp.page_bits >= 8 {
                self.reads[slot(addr)] = Known { page: addr & !0xFF, at: pg.base + (off & !0xFF) };
            }
            return load(&self.ctx.w.mem.data[(pg.base + off) as usize..], n);
        }
        self.act();
        // devices have words at even addresses and 32 bits at multiples of 4 whole
        if n == 4 && a & 3 == 0 {
            return self.ctx.read32(self.w.space, a);
        }
        let (mut v, mut i) = (0, 0);
        while i < n {
            if (a + i) & 1 == 0 && n - i >= 2 {
                v |= (self.ctx.read16(self.w.space, a + i) as u32) << (i * 8);
                i += 2;
            } else {
                v |= (self.ctx.read(self.w.space, a + i) as u32) << (i * 8);
                i += 1;
            }
        }
        v
    }
    #[inline(never)]
    fn write_new(&mut self, addr: u32, v: u32, n: u32) {
        let Some(a) = self.w.place(addr) else { return };
        let sp = &self.ctx.w.spaces[self.w.space as usize];
        let off = a & ((1 << sp.page_bits) - 1);
        let pg = sp.wpages[(a >> sp.page_bits) as usize];
        if pg.kind == PAGE_MEM && pg.wait == 0 && pg.hold == 0 && !sp.watched && sp.bus_wait_val == 0 && sp.bus_hold == 0 && off + n <= 1 << sp.page_bits {
            if sp.page_bits >= 8 {
                self.writes[slot(addr)] = Known { page: addr & !0xFF, at: pg.base + (off & !0xFF) };
            }
            return store(&mut self.ctx.w.mem.data[(pg.base + off) as usize..], v, n);
        }
        self.act();
        if n == 4 && a & 3 == 0 {
            return self.ctx.write32(self.w.space, a, v);
        }
        let mut i = 0;
        while i < n {
            if (a + i) & 1 == 0 && n - i >= 2 {
                self.ctx.write16(self.w.space, a + i, (v >> (i * 8)) as u16);
                i += 2;
            } else {
                self.ctx.write(self.w.space, a + i, (v >> (i * 8)) as u8);
                i += 1;
            }
        }
    }
    #[inline(never)]
    fn code_new(&mut self, addr: u32) -> Option<u64> {
        let a = self.w.place(addr)?;
        let sp = &self.ctx.w.spaces[self.w.space as usize];
        let off = a & ((1 << sp.page_bits) - 1);
        let pg = sp.rpages[(a >> sp.page_bits) as usize];
        if pg.kind == PAGE_MEM && pg.wait == 0 && pg.hold == 0 && !sp.watched && sp.bus_wait_val == 0 && sp.bus_hold == 0 && off + 8 <= 1 << sp.page_bits {
            if sp.page_bits >= 8 {
                self.code = Known { page: addr & !0xFF, at: pg.base + (off & !0xFF) };
            }
            let at = (pg.base + off) as usize;
            return Some(u64::from_le_bytes(self.ctx.w.mem.data[at..at + 8].try_into().unwrap()));
        }
        None
    }
}

#[inline(always)]
fn load(d: &[u8], n: u32) -> u32 {
    match n {
        1 => d[0] as u32,
        2 => u16::from_le_bytes([d[0], d[1]]) as u32,
        _ => u32::from_le_bytes([d[0], d[1], d[2], d[3]]),
    }
}
#[inline(always)]
fn store(d: &mut [u8], v: u32, n: u32) {
    match n {
        1 => d[0] = v as u8,
        2 => d[..2].copy_from_slice(&(v as u16).to_le_bytes()),
        _ => d[..4].copy_from_slice(&v.to_le_bytes()),
    }
}

impl Bus486 for Bus<'_, '_> {
    #[inline(always)]
    fn data_read(&mut self, addr: u32, cached: bool) {
        if self.fills.left != 0 && cached {
            self.touched = true;
            self.fills.data_read(addr);
        }
    }
    #[inline(always)]
    fn read(&mut self, addr: u32, n: u32) -> u32 {
        if let Some(at) = self.reads[slot(addr)].find(addr, n) {
            return load(&self.ctx.w.mem.data[at..at + n as usize], n);
        }
        self.read_new(addr, n)
    }
    #[inline(always)]
    fn write(&mut self, addr: u32, v: u32, n: u32) {
        self.touched = true;
        if let Some(at) = self.writes[slot(addr)].find(addr, n) {
            return store(&mut self.ctx.w.mem.data[at..at + n as usize], v, n);
        }
        self.write_new(addr, v, n);
    }
    #[inline(always)]
    fn code(&mut self, addr: u32) -> Option<u64> {
        if let Some(at) = self.code.find(addr, 8) {
            return Some(u64::from_le_bytes(self.ctx.w.mem.data[at..at + 8].try_into().unwrap()));
        }
        self.code_new(addr)
    }
    #[inline(always)]
    fn touched(&mut self) -> bool {
        std::mem::take(&mut self.touched)
    }
    #[inline(always)]
    fn acted(&mut self) -> bool {
        std::mem::take(&mut self.acted)
    }
    fn io_read(&mut self, port: u16, cycles: u64) -> u8 {
        self.act();
        self.ctx.sync_cycles(cycles);
        let v = self.ctx.io_read(self.w.io, port as u32);
        if self.w.fill_port == Some(port) {
            return v & !4 | (self.fills.port_read() as u8) << 2;
        }
        v
    }
    fn io_write(&mut self, port: u16, v: u8, cycles: u64) {
        self.act();
        self.ctx.sync_cycles(cycles);
        self.ctx.io_write(self.w.io, port as u32, v);
        if self.w.reset_port == Some(port) {
            self.reset = true;
        }
        if self.w.fpu_port == Some(port) {
            self.ignne = true;
        }
    }
    fn take_ignne(&mut self) -> bool {
        std::mem::take(&mut self.ignne)
    }
    fn ferr(&mut self, on: bool) {
        if let Some(s) = self.w.ferr {
            self.act();
            self.ctx.set_signal(s, on as u32);
        }
    }
    fn int_ack(&mut self, cycles: u64) -> u8 {
        self.act();
        self.ctx.sync_cycles(cycles);
        if self.w.ack.is_none() {
            return self.w.int_vector;
        }
        self.ctx.int_ack(self.w.ack)
    }
    #[inline]
    fn intr_line(&self) -> bool {
        self.ctx.signal(self.w.intr) != 0
    }
    #[inline]
    fn nmi_line(&self) -> bool {
        self.ctx.signal(self.w.nmi) != 0
    }
    #[inline]
    fn a20_line(&self) -> bool {
        self.ctx.signal(self.w.a20) != 0
    }
    #[inline]
    fn take_reset(&mut self) -> bool {
        std::mem::take(&mut self.reset)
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

impl Device for I486Device {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.core.reset();
        self.core.clear_ferr();
        if let Some(s) = self.w.ferr {
            ctx.set_signal(s, 0);
        }
    }

    fn on_signal(&mut self, _input: u32, value: u32, _ctx: &mut Ctx) {
        if value != 0 {
            self.core.reset();
        }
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
        let mut bus = Bus { ctx, w: self.w, fills: &mut self.fills, reset: false, ignne: false, touched: true, acted: false, code: UNKNOWN, reads: [UNKNOWN; KNOWN], writes: [UNKNOWN; KNOWN] };
        if self.trace.is_empty() && !dbg {
            self.core.run(&mut bus);
        } else {
            while self.core.cycles < bus.limit() {
                if dbg && bus.ctx.dbg_insn(self.core.pc(), self.core.sp()) {
                    break;
                }
                if !self.trace.is_empty() {
                    self.trace[self.trace_pos] = self.core.pc();
                    self.trace_pos = (self.trace_pos + 1) % self.trace.len();
                }
                self.core.step(&mut bus);
                if dbg && bus.ctx.dbg_stopped() {
                    break;
                }
            }
        }
        // the last instruction of the slice may have asked for it
        if bus.take_reset() {
            self.core.reset();
        }
        let c = self.core.cycles;
        ctx.sync_cycles(c);
    }

    fn query(&self, key: &str) -> Option<i64> {
        let c = &self.core;
        match key {
            "pc" => Some(c.pc() as i64),
            "ip" | "eip" => Some(c.eip as i64),
            "cs" => Some(c.seg[CS].sel as i64),
            "sp" | "esp" => Some(c.r[ESP] as i64),
            "halted" => Some(c.halted as i64),
            "cr0" => Some(c.cr0 as i64),
            "cpl" => Some(c.cpl as i64),
            _ => None,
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
        let g = |i: usize| c.seg[i].sel;
        let mut s = format!(
            "EAX={:08X} EBX={:08X} ECX={:08X} EDX={:08X} ESP={:08X} EBP={:08X} ESI={:08X} EDI={:08X} CS={:04X} DS={:04X} ES={:04X} SS={:04X} FS={:04X} GS={:04X} EIP={:08X} F={:08X} CR0={:08X} CR3={:08X} CPL={}{}{}",
            c.r[0], c.r[3], c.r[1], c.r[2], c.r[4], c.r[5], c.r[6], c.r[7], g(CS), g(DS), g(ES), g(SS), g(FS), g(GS), c.eip, c.flags_word(), c.cr0, c.cr3, c.cpl,
            if c.halted { " HLT" } else { "" },
            if c.shutdown { " SHUTDOWN" } else { "" }
        );
        if c.has_fpu {
            s.push_str("\nFPU ");
            s.push_str(&c.fpu.shown());
        }
        if !self.trace.is_empty() {
            s.push_str("\nrecent PCs:");
            let n = 32.min(self.trace.len());
            for k in 0..n {
                let i = (self.trace_pos + self.trace.len() - n + k) % self.trace.len();
                s.push_str(&format!(" {:05X}", self.trace[i]));
            }
        }
        s
    }
}

const REGS: [&str; 8] = ["EAX", "ECX", "EDX", "EBX", "ESP", "EBP", "ESI", "EDI"];
const SREGS: [&str; 6] = ["ES", "CS", "SS", "DS", "FS", "GS"];

impl CpuDebug for I486Device {
    fn arch(&self) -> &'static str {
        "486"
    }

    fn addr_bits(&self) -> u32 {
        32
    }

    fn space(&self) -> SpaceId {
        self.w.space
    }

    fn iospace(&self) -> Option<IoId> {
        Some(self.w.io)
    }

    fn regs(&self) -> Vec<Reg> {
        let c = &self.core;
        let mut v = vec![Reg::pc("PC", c.pc(), 32)];
        for i in [EAX, EBX, ECX, EDX] {
            v.push(Reg::new(REGS[i], c.r[i], 32));
        }
        v.push(Reg::sp("ESP", c.r[ESP], 32));
        for i in [EBP, ESI, EDI] {
            v.push(Reg::new(REGS[i], c.r[i], 32));
        }
        for i in [CS, DS, ES, SS, FS, GS] {
            v.push(Reg::new(SREGS[i], c.seg[i].sel as u32, 16));
        }
        v.push(Reg::new("EIP", c.eip, 32));
        v.push(Reg::flags("F", c.flags_word() & 0x3FFFF, 18, "VR-NPPODITSZ-A-P-C"));
        v.push(Reg::new("CR0", c.cr0, 32));
        v.push(Reg::new("CR2", c.cr2, 32));
        v.push(Reg::new("CR3", c.cr3, 32));
        v
    }

    /// (The segment registers, the control registers and the mode bits of the flags
    /// are only shown: changing them would need the descriptors.)
    fn set_reg(&mut self, name: &str, v: u32) -> bool {
        let c = &mut self.core;
        if let Some(i) = REGS.iter().position(|r| *r == name) {
            c.r[i] = v;
            return true;
        }
        match name {
            "EIP" => c.eip = v,
            "PC" => c.eip = v.wrapping_sub(c.seg[CS].base),
            "F" => {
                let m = ARITH | TF | IF | DF;
                c.eflags = (c.eflags & !m) | (v & m);
            }
            _ => return false,
        }
        true
    }

    fn pc(&self) -> u32 {
        self.core.pc()
    }

    fn sp(&self) -> u32 {
        self.core.sp()
    }

    fn halted(&self) -> bool {
        self.core.halted
    }

    fn disasm(&self, addr: u32, rd: &mut dyn FnMut(u32) -> u8) -> Insn {
        // the bytes are at linear addresses, `rd` reads the space
        let w = self.w;
        let mut phys = |a: u32| w.place(a).map(&mut *rd).unwrap_or(0xFF);
        let core = &self.core;
        dis486::disasm(addr, core.seg[CS].big, !core.prot(), &mut |a| match core.probe(a, &mut phys) {
            Some(p) => phys(p),
            None => 0xFF,
        })
    }

    fn max_insn_len(&self) -> u32 {
        15
    }

    fn stack_width(&self) -> u32 {
        if self.core.seg[SS].big { 4 } else { 2 }
    }
}

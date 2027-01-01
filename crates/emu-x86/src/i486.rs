//! Intel 486 interpreter core, generic over the bus.
//!
//! The 486's whole integer instruction set with 16 and 32 bit operands and
//! addresses: real mode, protected mode (segments with their limits and rights,
//! gates, privilege levels, 16 and 32 bit task switches), paging with the 486's
//! write protect bit, and virtual 8086 mode. The FPU ([`crate::fpu`]) is there with
//! `has_fpu` (486DX); without it (486SX) the x87 escapes do nothing (FNSTSW AX leaves
//! AX alone, which is how software finds out). CPUID is an invalid opcode, as on the chips of 1993.
//!
//! An instruction that faults leaves the registers as they were. A REP string
//! instruction runs until the limit or an interrupt, then steps back to its first
//! prefix. Not emulated: the hardware breakpoints of the debug registers (they only
//! hold their values), alignment checks (#AC), the cache (its test registers hold
//! their values). Cycle counts are the 486's with every access hitting the cache.

use crate::fpu::{Fpu, WAIT_FERR};
use crate::i486_sys::Desc;

pub trait Bus486 {
    /// `n` (1, 2 or 4) bytes at a physical address, little endian; they never cross
    /// a 4KB page.
    fn read(&mut self, addr: u32, n: u32) -> u32;
    /// A program's data is about to be read there (not code, nor the CPU's own tables).
    /// `cached`: the internal cache is on.
    #[inline(always)]
    fn data_read(&mut self, _addr: u32, _cached: bool) {}
    /// (Only the low `n` bytes of `v` count.)
    fn write(&mut self, addr: u32, v: u32, n: u32);
    /// The 8 bytes of code there, if that is plain memory without waits (they never cross
    /// a 4KB page).
    #[inline(always)]
    fn code(&mut self, _addr: u32) -> Option<u64> {
        None
    }
    /// Whether anything but reads of plain memory happened since the last call: a write, a
    /// port, a device. (A bus that cannot tell says so always.)
    #[inline(always)]
    fn touched(&mut self) -> bool {
        true
    }
    /// Whether something other than plain memory was used since the last call (a port, a
    /// device, an interrupt line): only then can the lines, the limit, the waits and a
    /// RESET have changed. (A bus that cannot tell says so always.)
    #[inline(always)]
    fn acted(&mut self) -> bool {
        true
    }
    fn io_read(&mut self, port: u16, cycles: u64) -> u8;
    fn io_write(&mut self, port: u16, v: u8, cycles: u64);
    /// Interrupt acknowledge: the vector number on the data bus.
    fn int_ack(&mut self, cycles: u64) -> u8;
    fn intr_line(&self) -> bool;
    /// NMI (taken on its rising edge).
    fn nmi_line(&self) -> bool;
    /// The A20 gate lets address line 20 through (re-read every instruction).
    fn a20_line(&self) -> bool {
        true
    }
    /// Something asked for a RESET of the CPU (looked at before every instruction).
    fn take_reset(&mut self) -> bool {
        false
    }
    /// Stop executing once `cycles >= limit()`; re-read every instruction.
    fn limit(&self) -> u64;
    /// Extra wait states accumulated by bus accesses since the last call.
    fn take_wait(&mut self) -> u32 {
        0
    }
    /// Whether something acknowledged the FPU's error (looked at after an OUT).
    fn take_ignne(&mut self) -> bool {
        false
    }
    /// The FERR# pin changed (an FPU error with CR0.NE = 0).
    fn ferr(&mut self, _on: bool) {}
    #[inline]
    fn sync(&mut self, _cycles: u64) {}
}

pub const CF: u32 = 0x0001;
pub const PF: u32 = 0x0004;
pub const AF: u32 = 0x0010;
pub const ZF: u32 = 0x0040;
pub const SF: u32 = 0x0080;
pub const TF: u32 = 0x0100;
pub const IF: u32 = 0x0200;
pub const DF: u32 = 0x0400;
pub const OF: u32 = 0x0800;
pub const IOPL: u32 = 0x3000;
pub const NT: u32 = 0x4000;
pub const RF: u32 = 0x1_0000;
pub const VM: u32 = 0x2_0000;
pub const AC: u32 = 0x4_0000;
pub const ARITH: u32 = CF | PF | AF | ZF | SF | OF;

pub const EAX: usize = 0;
pub const ECX: usize = 1;
pub const EDX: usize = 2;
pub const EBX: usize = 3;
pub const ESP: usize = 4;
pub const EBP: usize = 5;
pub const ESI: usize = 6;
pub const EDI: usize = 7;

pub const ES: usize = 0;
pub const CS: usize = 1;
pub const SS: usize = 2;
pub const DS: usize = 3;
pub const FS: usize = 4;
pub const GS: usize = 5;

pub const CR0_PE: u32 = 1;
pub const CR0_MP: u32 = 2;
pub const CR0_EM: u32 = 4;
pub const CR0_TS: u32 = 8;
pub const CR0_NE: u32 = 0x20;
pub const CR0_WP: u32 = 0x1_0000;
pub const CR0_CD: u32 = 0x4000_0000;
pub const CR0_PG: u32 = 0x8000_0000;
/// PE MP EM TS NE WP AM NW CD PG; ET (bit 4) is always 1.
const CR0_BITS: u32 = 0xE005_002F;

/// An exception: vector, whether it has an error code, the code (packed so that a
/// `Result<u32, Fault>` goes in registers).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Fault(u32);

pub type R<T> = Result<T, Fault>;

impl Fault {
    pub const fn plain(vec: u8) -> Fault {
        Fault(vec as u32)
    }
    pub const fn code(vec: u8, err: u16) -> Fault {
        Fault(vec as u32 | 0x100 | (err as u32) << 16)
    }
    pub fn vec(self) -> u8 {
        self.0 as u8
    }
    pub fn err(self) -> Option<u16> {
        if self.0 & 0x100 != 0 { Some((self.0 >> 16) as u16) } else { None }
    }
}

impl std::fmt::Debug for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.err() {
            Some(e) => write!(f, "#{}({:04X})", self.vec(), e),
            None => write!(f, "#{}", self.vec()),
        }
    }
}

pub const DE: Fault = Fault::plain(0);
pub const UD: Fault = Fault::plain(6);
pub const NM: Fault = Fault::plain(7);
pub fn gp(e: u16) -> Fault {
    Fault::code(13, e)
}

/// A segment register with what the CPU keeps of its descriptor.
#[derive(Clone, Copy, Default, Debug)]
pub struct Seg {
    pub sel: u16,
    pub base: u32,
    pub limit: u32,
    /// P DPL S TYPE
    pub access: u8,
    /// the D / B bit: 32 bit code, a 32 bit stack
    pub big: bool,
    /// Offsets `lo..=hi` may be used (from the limit and its direction) ...
    pub lo: u32,
    pub hi: u32,
    /// ... for reading and writing (both false: a null selector).
    pub r: bool,
    pub w: bool,
}

impl Seg {
    /// A real mode segment as RESET leaves it.
    pub fn real(sel: u16) -> Seg {
        Seg { sel, base: (sel as u32) << 4, limit: 0xFFFF, access: 0x93, big: false, lo: 0, hi: 0xFFFF, r: true, w: true }
    }
    pub fn dpl(&self) -> u8 {
        (self.access >> 5) & 3
    }
    pub fn state(&mut self, s: &mut emu_core::StateIo) {
        s.f(&mut self.sel);
        s.f(&mut self.base);
        s.f(&mut self.limit);
        s.f(&mut self.access);
        s.f(&mut self.big);
        s.f(&mut self.lo);
        s.f(&mut self.hi);
        s.f(&mut self.r);
        s.f(&mut self.w);
    }
}

#[derive(Clone, Copy)]
struct Tlb {
    /// linear page, or !0
    tag: u32,
    phys: u32,
    user: bool,
    write: bool,
    dirty: bool,
}

const TLB_NONE: Tlb = Tlb { tag: !0, phys: 0, user: false, write: false, dirty: false };
const TLB_SIZE: usize = 256;

const NOSEG: u8 = 0xFF;

pub(crate) const fn mask(n: u32) -> u32 {
    match n {
        1 => 0xFF,
        2 => 0xFFFF,
        _ => 0xFFFF_FFFF,
    }
}
const fn sign(n: u32) -> u32 {
    1 << (n * 8 - 1)
}
/// Sign-extend an `n` byte value.
fn sx(v: u32, n: u32) -> u32 {
    match n {
        1 => v as u8 as i8 as u32,
        2 => v as u16 as i16 as u32,
        _ => v,
    }
}

/// Cycles of the opcodes with a register operand (the memory forms add their own).
const CYCLES: [u8; 256] = [
    1, 1, 1, 1, 1, 1, 3, 3, 1, 1, 1, 1, 1, 1, 3, 1, // 00
    1, 1, 1, 1, 1, 1, 3, 3, 1, 1, 1, 1, 1, 1, 3, 3, // 10
    1, 1, 1, 1, 1, 1, 1, 2, 1, 1, 1, 1, 1, 1, 1, 2, // 20
    1, 1, 1, 1, 1, 1, 1, 3, 1, 1, 1, 1, 1, 1, 1, 3, // 30
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, // 40
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, // 50
    11, 9, 7, 9, 1, 1, 1, 1, 1, 13, 1, 13, 17, 17, 17, 17, // 60
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, // 70
    1, 1, 1, 1, 1, 1, 3, 3, 1, 1, 1, 1, 3, 1, 3, 4, // 80
    1, 3, 3, 3, 3, 3, 3, 3, 3, 3, 18, 1, 4, 9, 2, 3, // 90
    1, 1, 1, 1, 7, 7, 8, 8, 1, 1, 5, 5, 5, 5, 6, 6, // A0
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, // B0
    2, 2, 5, 5, 6, 6, 1, 1, 14, 5, 13, 13, 26, 30, 3, 15, // C0
    3, 3, 3, 3, 15, 14, 2, 4, 1, 1, 1, 1, 1, 1, 1, 1, // D0
    7, 7, 6, 5, 14, 14, 16, 16, 3, 3, 17, 3, 14, 14, 16, 16, // E0
    1, 23, 1, 1, 4, 2, 1, 1, 2, 2, 5, 5, 2, 2, 1, 1, // F0
];

/// The registers at the start of a loop, and when that was. A program that waits goes round
/// a few instructions that only read memory. If one lap has changed no register and nothing
/// outside of the CPU, so will all the next ones, until something else happens: they need
/// not be executed (see [`I486::looped`]).
#[derive(Clone, Default)]
struct Lap {
    /// false: something happened since that cannot be repeated for nothing
    still: bool,
    r: [u32; 8],
    eip: u32,
    eflags: u32,
    /// selector, base and end of each segment
    seg: [(u16, u32, u32); 6],
    cycles: u64,
}

#[derive(Clone)]
pub struct I486 {
    /// EAX, ECX, EDX, EBX, ESP, EBP, ESI, EDI
    pub r: [u32; 8],
    pub eip: u32,
    pub eflags: u32,
    /// ES, CS, SS, DS, FS, GS
    pub seg: [Seg; 6],
    pub ldtr: Seg,
    pub tr: Seg,
    pub gdt: (u32, u16),
    pub idt: (u32, u16),
    pub cr0: u32,
    pub cr2: u32,
    pub cr3: u32,
    pub dr: [u32; 8],
    pub tregs: [u32; 8],
    pub cpl: u8,
    pub cycles: u64,
    pub halted: bool,
    /// A triple fault stopped the CPU: only RESET (or an NMI) gets it out.
    pub shutdown: bool,
    nmi_prev: bool,
    nmi_pending: bool,
    /// an NMI is being served: the next waits for IRET
    nmi_masked: bool,
    /// MOV SS, POP SS and STI hold interrupts off for one instruction
    inhibit: bool,
    /// no single step trap after this instruction
    skip_trap: bool,
    a20_mask: u32,
    tlb: Vec<Tlb>,
    /// the page EIP is in: linear page number (!0: none), physical address
    code_page: u32,
    code_phys: u32,
    /// the next `ahead` bytes of code, fetched with the opcode
    window: u64,
    ahead: u32,
    /// the last time round a loop
    lap: Lap,
    /// an instruction may have changed what `Lap` does not hold (the FPU, CR0 and the like)
    hidden: bool,
    // the current instruction
    pub(crate) o32: bool,
    pub(crate) a32: bool,
    segov: u8,
    rep: u8,
    pub(crate) modrm: u8,
    pub(crate) ea_seg: usize,
    pub(crate) ea: u32,
    pub(crate) cyc: u32,
    /// What a fault restores: ESP, EIP and the flags. Instructions leave the other
    /// registers alone until nothing can fail any more.
    undo: (u32, u32, u32),
    /// The 486DX has it, the 486SX not.
    pub has_fpu: bool,
    pub fpu: Fpu,
    /// the FERR# pin as the bus knows it
    pub(crate) ferr_was: bool,
    /// The IGNNE# pin: the FPU goes on in spite of an error (until that is cleared).
    pub ignne: bool,
    /// What DX is after a reset, for another chip than those two.
    pub chip_id: Option<u16>,
}

impl Default for I486 {
    fn default() -> Self {
        I486::new()
    }
}

impl I486 {
    pub fn new() -> I486 {
        let mut c = I486 {
            r: [0; 8],
            eip: 0,
            eflags: 2,
            seg: [Seg::real(0); 6],
            ldtr: Seg::default(),
            tr: Seg::default(),
            gdt: (0, 0xFFFF),
            idt: (0, 0x3FF),
            cr0: 0,
            cr2: 0,
            cr3: 0,
            dr: [0; 8],
            tregs: [0; 8],
            cpl: 0,
            cycles: 0,
            halted: false,
            shutdown: false,
            nmi_prev: false,
            nmi_pending: false,
            nmi_masked: false,
            inhibit: false,
            skip_trap: false,
            a20_mask: !0,
            tlb: vec![TLB_NONE; TLB_SIZE],
            code_page: !0,
            code_phys: 0,
            window: 0,
            ahead: 0,
            lap: Lap::default(),
            hidden: false,
            o32: false,
            a32: false,
            segov: NOSEG,
            rep: 0,
            modrm: 0,
            ea_seg: DS,
            ea: 0,
            cyc: 0,
            undo: (0, 0, 2),
            has_fpu: false,
            fpu: Fpu::default(),
            ferr_was: false,
            ignne: false,
            chip_id: None,
        };
        c.reset();
        c
    }

    /// RESET: FFFFFFF0h, real mode, DX tells the chip (a 486SX or a 486DX2).
    pub fn reset(&mut self) {
        self.r = [0; 8];
        self.r[EDX] = self.chip_id.unwrap_or(if self.has_fpu { 0x0433 } else { 0x0423 }) as u32;
        self.fpu = Fpu::default();
        self.ignne = false;
        self.eflags = 2;
        self.eip = 0xFFF0;
        self.seg = [Seg::real(0); 6];
        self.seg[CS] = Seg { base: 0xFFFF_0000, ..Seg::real(0xF000) };
        self.ldtr = Seg { limit: 0xFFFF, access: 0x82, ..Seg::default() };
        self.tr = Seg { limit: 0xFFFF, access: 0x8B, ..Seg::default() };
        self.gdt = (0, 0xFFFF);
        self.idt = (0, 0x3FF);
        self.cr0 = 0x6000_0010;
        self.cr2 = 0;
        self.cr3 = 0;
        self.dr = [0, 0, 0, 0, 0xFFFF_1FF0, 0x400, 0xFFFF_1FF0, 0x400];
        self.cpl = 0;
        self.halted = false;
        self.shutdown = false;
        self.nmi_prev = false;
        self.nmi_pending = false;
        self.nmi_masked = false;
        self.inhibit = false;
        self.flush_tlb();
    }

    pub fn state(&mut self, s: &mut emu_core::StateIo) {
        s.slice(&mut self.r);
        s.f(&mut self.eip);
        s.f(&mut self.eflags);
        for g in self.seg.iter_mut().chain([&mut self.ldtr, &mut self.tr]) {
            g.state(s);
        }
        s.f(&mut self.gdt.0);
        s.f(&mut self.gdt.1);
        s.f(&mut self.idt.0);
        s.f(&mut self.idt.1);
        s.f(&mut self.cr0);
        s.f(&mut self.cr2);
        s.f(&mut self.cr3);
        s.slice(&mut self.dr);
        s.slice(&mut self.tregs);
        s.f(&mut self.cpl);
        s.f(&mut self.cycles);
        s.f(&mut self.halted);
        s.f(&mut self.shutdown);
        s.f(&mut self.nmi_prev);
        s.f(&mut self.nmi_pending);
        s.f(&mut self.nmi_masked);
        s.f(&mut self.inhibit);
        s.f(&mut self.a20_mask);
        if self.has_fpu {
            self.fpu.state(s);
            s.f(&mut self.ferr_was);
            s.f(&mut self.ignne);
        }
        if s.loading() {
            self.flush_tlb();
        }
    }

    // ------------------------------------------------------------- modes

    #[inline]
    pub fn v86(&self) -> bool {
        self.eflags & VM != 0
    }
    /// Protected mode, and not virtual 8086 mode.
    #[inline]
    pub fn prot(&self) -> bool {
        self.cr0 & CR0_PE != 0 && self.eflags & VM == 0
    }
    #[inline]
    pub(crate) fn iopl(&self) -> u8 {
        ((self.eflags & IOPL) >> 12) as u8
    }
    /// The linear address of CS:EIP.
    pub fn pc(&self) -> u32 {
        self.seg[CS].base.wrapping_add(self.eip)
    }
    /// The linear address of SS:ESP.
    pub fn sp(&self) -> u32 {
        let sp = if self.seg[SS].big { self.r[ESP] } else { self.r[ESP] & 0xFFFF };
        self.seg[SS].base.wrapping_add(sp)
    }
    pub fn flags_word(&self) -> u32 {
        self.eflags | 2
    }

    #[inline(always)]
    pub(crate) fn f(&self, m: u32) -> bool {
        self.eflags & m != 0
    }
    #[inline(always)]
    pub(crate) fn setf(&mut self, m: u32, on: bool) {
        if on {
            self.eflags |= m
        } else {
            self.eflags &= !m
        }
    }

    /// From here on a fault goes back to the state as it is now.
    #[inline(always)]
    pub(crate) fn commit(&mut self) {
        self.undo = (self.r[ESP], self.eip, self.eflags);
    }
    pub(crate) fn rollback(&mut self) {
        (self.r[ESP], self.eip, self.eflags) = self.undo;
        self.flush_code();
    }
    pub(crate) fn start_eip(&self) -> u32 {
        self.undo.1
    }
    pub(crate) fn no_trap(&mut self) {
        self.skip_trap = true;
    }
    pub(crate) fn add_cycles(&mut self, n: u32) {
        self.cyc += n;
    }

    // ------------------------------------------------------------- registers

    #[inline(always)]
    fn get(&self, i: u8, n: u32) -> u32 {
        match n {
            1 => {
                let r = self.r[(i & 3) as usize];
                if i & 4 != 0 { (r >> 8) & 0xFF } else { r & 0xFF }
            }
            2 => self.r[(i & 7) as usize] & 0xFFFF,
            _ => self.r[(i & 7) as usize],
        }
    }
    #[inline(always)]
    pub(crate) fn set(&mut self, i: u8, n: u32, v: u32) {
        match n {
            1 => {
                let r = &mut self.r[(i & 3) as usize];
                if i & 4 != 0 {
                    *r = (*r & !0xFF00) | (v & 0xFF) << 8
                } else {
                    *r = (*r & !0xFF) | (v & 0xFF)
                }
            }
            2 => {
                let r = &mut self.r[(i & 7) as usize];
                *r = (*r & !0xFFFF) | (v & 0xFFFF)
            }
            _ => self.r[(i & 7) as usize] = v,
        }
    }
    /// The operand size without a byte form: 2 or 4.
    #[inline(always)]
    fn osz(&self) -> u32 {
        if self.o32 { 4 } else { 2 }
    }

    // ------------------------------------------------------------- paging

    pub fn flush_tlb(&mut self) {
        self.tlb.fill(TLB_NONE);
        self.code_page = !0;
    }
    pub(crate) fn flush_code(&mut self) {
        self.code_page = !0;
    }

    /// Linear to physical, for the current level or (`user` false) the CPU itself.
    #[inline(always)]
    fn translate<B: Bus486>(&mut self, b: &mut B, lin: u32, write: bool, user: bool) -> R<u32> {
        if self.cr0 & CR0_PG == 0 {
            return Ok(lin & self.a20_mask);
        }
        let e = self.tlb[(lin >> 12) as usize & (TLB_SIZE - 1)];
        if e.tag == lin >> 12 && (!user || e.user) && (!write || (e.dirty && (e.write || (!user && self.cr0 & CR0_WP == 0)))) {
            return Ok(e.phys | (lin & 0xFFF));
        }
        self.walk(b, lin, write, user)
    }

    #[cold]
    #[inline(never)]
    fn walk<B: Bus486>(&mut self, b: &mut B, lin: u32, write: bool, user: bool) -> R<u32> {
        let a20 = self.a20_mask;
        let pf = |c: &mut I486, present: bool| {
            c.cr2 = lin;
            Fault::code(14, present as u16 | (write as u16) << 1 | (user as u16) << 2)
        };
        let pde_at = ((self.cr3 & !0xFFF) | ((lin >> 22) << 2)) & a20;
        let pde = b.read(pde_at, 4);
        if pde & 1 == 0 {
            return Err(pf(self, false));
        }
        let pte_at = ((pde & !0xFFF) | ((lin >> 10) & 0xFFC)) & a20;
        let pte = b.read(pte_at, 4);
        if pte & 1 == 0 {
            return Err(pf(self, false));
        }
        let rights = pde & pte;
        let (us, rw) = (rights & 4 != 0, rights & 2 != 0);
        if (user && !us) || (write && !rw && (user || self.cr0 & CR0_WP != 0)) {
            return Err(pf(self, true));
        }
        if pde & 0x20 == 0 {
            b.write(pde_at, pde | 0x20, 4);
        }
        let new = pte | 0x20 | if write { 0x40 } else { 0 };
        if new != pte {
            b.write(pte_at, new, 4);
        }
        let phys = (pte & !0xFFF) & a20;
        self.tlb[(lin >> 12) as usize & (TLB_SIZE - 1)] = Tlb { tag: lin >> 12, phys, user: us, write: rw, dirty: new & 0x40 != 0 };
        self.cyc += 10;
        Ok(phys | (lin & 0xFFF))
    }

    /// The physical address of a linear one for the debugger: no faults, no side
    /// effects.
    pub fn probe(&self, lin: u32, rd: &mut dyn FnMut(u32) -> u8) -> Option<u32> {
        let mut rd32 = |a: u32| u32::from_le_bytes([rd(a), rd(a + 1), rd(a + 2), rd(a + 3)]);
        if self.cr0 & CR0_PG == 0 {
            return Some(lin & self.a20_mask);
        }
        let pde = rd32(((self.cr3 & !0xFFF) | ((lin >> 22) << 2)) & self.a20_mask);
        if pde & 1 == 0 {
            return None;
        }
        let pte = rd32(((pde & !0xFFF) | ((lin >> 10) & 0xFFC)) & self.a20_mask);
        if pte & 1 == 0 {
            return None;
        }
        Some(((pte & !0xFFF) | (lin & 0xFFF)) & self.a20_mask)
    }

    #[inline(always)]
    pub(crate) fn lin_read<B: Bus486>(&mut self, b: &mut B, lin: u32, n: u32, user: bool) -> R<u32> {
        if (lin & 0xFFF) + n <= 0x1000 {
            let p = self.translate(b, lin, false, user)?;
            b.data_read(p, self.cr0 & CR0_CD == 0);
            return Ok(b.read(p, n));
        }
        self.read_across(b, lin, n, user)
    }
    /// A read across the end of a page.
    #[cold]
    #[inline(never)]
    fn read_across<B: Bus486>(&mut self, b: &mut B, lin: u32, n: u32, user: bool) -> R<u32> {
        let mut v = 0;
        for i in 0..n {
            let p = self.translate(b, lin.wrapping_add(i), false, user)?;
            v |= b.read(p, 1) << (i * 8);
        }
        Ok(v)
    }
    #[inline(always)]
    pub(crate) fn lin_write<B: Bus486>(&mut self, b: &mut B, lin: u32, v: u32, n: u32, user: bool) -> R<()> {
        if (lin & 0xFFF) + n <= 0x1000 {
            let p = self.translate(b, lin, true, user)?;
            b.write(p, v, n);
            return Ok(());
        }
        self.write_across(b, lin, v, n, user)
    }
    #[cold]
    #[inline(never)]
    fn write_across<B: Bus486>(&mut self, b: &mut B, lin: u32, v: u32, n: u32, user: bool) -> R<()> {
        // both pages before the first byte
        self.translate(b, lin, true, user)?;
        self.translate(b, lin.wrapping_add(n - 1), true, user)?;
        for i in 0..n {
            let p = self.translate(b, lin.wrapping_add(i), true, user)?;
            b.write(p, (v >> (i * 8)) & 0xFF, 1);
        }
        Ok(())
    }

    // ------------------------------------------------------------- segments

    #[inline(always)]
    fn seg_lin(&self, s: usize, off: u32, n: u32, write: bool) -> R<u32> {
        let g = &self.seg[s];
        let last = off.wrapping_add(n - 1);
        if off < g.lo || last > g.hi || last < off || !(if write { g.w } else { g.r }) {
            return Err(Fault::code(if s == SS { 12 } else { 13 }, 0));
        }
        Ok(g.base.wrapping_add(off))
    }
    #[inline]
    pub(crate) fn rd<B: Bus486>(&mut self, b: &mut B, s: usize, off: u32, n: u32) -> R<u32> {
        let lin = self.seg_lin(s, off, n, false)?;
        self.lin_read(b, lin, n, self.cpl == 3)
    }
    #[inline]
    pub(crate) fn wr<B: Bus486>(&mut self, b: &mut B, s: usize, off: u32, v: u32, n: u32) -> R<()> {
        let lin = self.seg_lin(s, off, n, true)?;
        self.lin_write(b, lin, v, n, self.cpl == 3)
    }

    #[inline(always)]
    fn fetch<B: Bus486>(&mut self, b: &mut B, n: u32) -> R<u32> {
        if n <= self.ahead {
            let v = self.window as u32 & mask(n);
            self.window >>= n * 8;
            self.ahead -= n;
            self.eip = self.eip.wrapping_add(n);
            return Ok(v);
        }
        self.fetch_more(b, n)
    }
    /// Get the code at EIP ready for `fetch`, where that is simple.
    #[inline(always)]
    fn look_ahead<B: Bus486>(&mut self, b: &mut B) {
        self.ahead = 0;
        let g = &self.seg[CS];
        let lin = g.base.wrapping_add(self.eip);
        if lin >> 12 == self.code_page && lin & 0xFFF <= 0xFF8 && self.eip <= g.hi && g.hi - self.eip >= 7 {
            if let Some(v) = b.code(self.code_phys | (lin & 0xFFF)) {
                self.window = v;
                self.ahead = 8;
            }
        }
    }
    /// Without `look_ahead`, or past what it got.
    #[inline(never)]
    fn fetch_more<B: Bus486>(&mut self, b: &mut B, n: u32) -> R<u32> {
        self.ahead = 0;
        let g = &self.seg[CS];
        let last = self.eip.wrapping_add(n - 1);
        let lin = g.base.wrapping_add(self.eip);
        if last <= g.hi && last >= self.eip && lin >> 12 == self.code_page && (lin & 0xFFF) + n <= 0x1000 {
            self.eip = self.eip.wrapping_add(n);
            return Ok(b.read(self.code_phys | (lin & 0xFFF), n));
        }
        self.fetch_slow(b, n)
    }
    /// Past the segment's limit, on another page than the last byte, or on two.
    #[cold]
    #[inline(never)]
    fn fetch_slow<B: Bus486>(&mut self, b: &mut B, n: u32) -> R<u32> {
        let g = &self.seg[CS];
        let last = self.eip.wrapping_add(n - 1);
        if last > g.hi || last < self.eip {
            return Err(gp(0));
        }
        let lin = g.base.wrapping_add(self.eip);
        let v = if (lin & 0xFFF) + n <= 0x1000 {
            let p = self.translate(b, lin, false, self.cpl == 3)?;
            self.code_page = lin >> 12;
            self.code_phys = p & !0xFFF;
            b.read(p, n)
        } else {
            self.read_across(b, lin, n, self.cpl == 3)?
        };
        self.eip = self.eip.wrapping_add(n);
        Ok(v)
    }
    #[inline(always)]
    fn fetch8<B: Bus486>(&mut self, b: &mut B) -> R<u8> {
        Ok(self.fetch(b, 1)? as u8)
    }
    /// A signed byte, sign-extended.
    #[inline(always)]
    fn fetch_s8<B: Bus486>(&mut self, b: &mut B) -> R<u32> {
        Ok(self.fetch(b, 1)? as u8 as i8 as u32)
    }

    pub(crate) fn push<B: Bus486>(&mut self, b: &mut B, v: u32, n: u32) -> R<()> {
        if self.seg[SS].big {
            let sp = self.r[ESP].wrapping_sub(n);
            self.wr(b, SS, sp, v, n)?;
            self.r[ESP] = sp;
        } else {
            let sp = self.r[ESP].wrapping_sub(n) & 0xFFFF;
            self.wr(b, SS, sp, v, n)?;
            self.set(ESP as u8, 2, sp);
        }
        Ok(())
    }
    pub(crate) fn pop<B: Bus486>(&mut self, b: &mut B, n: u32) -> R<u32> {
        let v = self.stack_at(b, 0, n)?;
        self.add_sp(n);
        Ok(v)
    }
    /// `n` bytes at SS:ESP + `off`.
    pub(crate) fn stack_at<B: Bus486>(&mut self, b: &mut B, off: u32, n: u32) -> R<u32> {
        let sp = self.r[ESP].wrapping_add(off);
        let sp = if self.seg[SS].big { sp } else { sp & 0xFFFF };
        self.rd(b, SS, sp, n)
    }
    pub(crate) fn add_sp(&mut self, n: u32) {
        let sp = self.r[ESP].wrapping_add(n);
        self.set(ESP as u8, if self.seg[SS].big { 4 } else { 2 }, sp);
    }

    // ------------------------------------------------------------- ModR/M

    fn decode<B: Bus486>(&mut self, b: &mut B) -> R<()> {
        let m = self.fetch8(b)?;
        self.modrm = m;
        if m >= 0xC0 {
            return Ok(());
        }
        let (md, rm) = (m >> 6, m & 7);
        let mut stack = false;
        let off;
        if self.a32 {
            let mut base;
            if rm == 4 {
                let sib = self.fetch8(b)?;
                let i = (sib >> 3) & 7;
                let index = if i == 4 { 0 } else { self.r[i as usize] << (sib >> 6) };
                base = if sib & 7 == 5 && md == 0 {
                    self.fetch(b, 4)?
                } else {
                    stack = matches!(sib & 7, 4 | 5);
                    self.r[(sib & 7) as usize]
                };
                base = base.wrapping_add(index);
                self.cyc += 1;
            } else if rm == 5 && md == 0 {
                base = self.fetch(b, 4)?;
            } else {
                stack = rm == 5;
                base = self.r[rm as usize];
            }
            off = match md {
                1 => base.wrapping_add(self.fetch_s8(b)?),
                2 => base.wrapping_add(self.fetch(b, 4)?),
                _ => base,
            };
        } else {
            let r = &self.r;
            let base = match rm {
                0 => r[EBX].wrapping_add(r[ESI]),
                1 => r[EBX].wrapping_add(r[EDI]),
                2 => r[EBP].wrapping_add(r[ESI]),
                3 => r[EBP].wrapping_add(r[EDI]),
                4 => r[ESI],
                5 => r[EDI],
                6 if md == 0 => self.fetch(b, 2)?,
                6 => r[EBP],
                _ => r[EBX],
            };
            stack = matches!(rm, 2 | 3) || (rm == 6 && md != 0);
            off = match md {
                1 => base.wrapping_add(self.fetch_s8(b)?),
                2 => base.wrapping_add(self.fetch(b, 2)?),
                _ => base,
            } & 0xFFFF;
        }
        self.ea = off;
        self.ea_seg = if self.segov != NOSEG {
            self.segov as usize
        } else if stack {
            SS
        } else {
            DS
        };
        Ok(())
    }
    #[inline(always)]
    fn reg(&self) -> u8 {
        (self.modrm >> 3) & 7
    }
    #[inline(always)]
    fn is_reg(&self) -> bool {
        self.modrm >= 0xC0
    }
    #[inline]
    fn rm<B: Bus486>(&mut self, b: &mut B, n: u32) -> R<u32> {
        if self.is_reg() {
            Ok(self.get(self.modrm & 7, n))
        } else {
            self.rd(b, self.ea_seg, self.ea, n)
        }
    }
    #[inline]
    fn set_rm<B: Bus486>(&mut self, b: &mut B, n: u32, v: u32) -> R<()> {
        if self.is_reg() {
            self.set(self.modrm & 7, n, v);
            Ok(())
        } else {
            self.wr(b, self.ea_seg, self.ea, v, n)
        }
    }
    /// The memory operand `off` bytes on (far pointers, descriptor tables).
    pub(crate) fn mem_at<B: Bus486>(&mut self, b: &mut B, off: u32, n: u32) -> R<u32> {
        if self.is_reg() {
            return Err(UD);
        }
        let ea = self.ea.wrapping_add(off);
        self.rd(b, self.ea_seg, if self.a32 { ea } else { ea & 0xFFFF }, n)
    }
    /// Extra cycles of a memory operand that is read (1) or read and written (2).
    #[inline(always)]
    fn mc(&mut self, n: u32) {
        if !self.is_reg() {
            self.cyc += n;
        }
    }
    #[inline]
    fn dseg(&self) -> usize {
        if self.segov != NOSEG { self.segov as usize } else { DS }
    }

    // ------------------------------------------------------------- ALU

    /// ZF, SF and PF of an `n` byte result.
    #[inline(always)]
    fn szp_bits(r: u32, n: u32) -> u32 {
        let p = r ^ (r >> 4);
        ((r & mask(n) == 0) as u32) << 6 | (r >> (n * 8 - 1) & 1) << 7 | (0x9669 >> (p & 15) & 1) << 2
    }
    #[inline]
    fn szp(&mut self, r: u32, n: u32) {
        self.eflags = (self.eflags & !(ZF | SF | PF)) | Self::szp_bits(r, n);
    }
    #[inline]
    fn add(&mut self, a: u32, b: u32, c: u32, n: u32) -> u32 {
        let wide = a as u64 + b as u64 + c as u64;
        let r = wide as u32;
        let top = n * 8 - 1;
        let f = (wide >> (top + 1)) as u32 & CF | ((r ^ a) & (r ^ b)) >> top << 11 & OF | (a ^ b ^ r) & AF;
        self.eflags = (self.eflags & !ARITH) | f | Self::szp_bits(r, n);
        r & mask(n)
    }
    #[inline]
    fn sub(&mut self, a: u32, b: u32, c: u32, n: u32) -> u32 {
        let r = a.wrapping_sub(b).wrapping_sub(c) & mask(n);
        let top = n * 8 - 1;
        let f = ((a as u64) < b as u64 + c as u64) as u32 | ((a ^ b) & (a ^ r)) >> top << 11 & OF | (a ^ b ^ r) & AF;
        self.eflags = (self.eflags & !ARITH) | f | Self::szp_bits(r, n);
        r
    }
    #[inline]
    fn logic(&mut self, r: u32, n: u32) -> u32 {
        self.eflags = (self.eflags & !ARITH) | Self::szp_bits(r, n);
        r
    }
    /// ADD OR ADC SBB AND SUB XOR CMP
    #[inline]
    fn alu(&mut self, op: u8, a: u32, b: u32, n: u32) -> u32 {
        let c = self.eflags & CF;
        match op & 7 {
            0 => self.add(a, b, 0, n),
            1 => self.logic(a | b, n),
            2 => self.add(a, b, c, n),
            3 => self.sub(a, b, c, n),
            4 => self.logic(a & b, n),
            5 | 7 => self.sub(a, b, 0, n),
            _ => self.logic(a ^ b, n),
        }
    }
    fn incdec(&mut self, a: u32, dec: bool, n: u32) -> u32 {
        let c = self.eflags & CF;
        let r = if dec { self.sub(a, 1, 0, n) } else { self.add(a, 1, 0, n) };
        self.eflags = (self.eflags & !CF) | c;
        r
    }

    /// ROL ROR RCL RCR SHL SHR SAL SAR.
    fn shift(&mut self, op: u8, v: u32, count: u32, n: u32) -> u32 {
        let k = count & 31;
        if k == 0 {
            return v;
        }
        let (bits, m, s) = (n * 8, mask(n), sign(n));
        match op & 7 {
            0 | 1 => {
                let k = k % bits;
                let r = match (k, op & 1) {
                    (0, _) => v,
                    (k, 0) => ((v << k) | (v >> (bits - k))) & m,
                    (k, _) => ((v >> k) | (v << (bits - k))) & m,
                };
                if op & 1 == 0 {
                    self.setf(CF, r & 1 != 0);
                    self.setf(OF, (r & s != 0) != (r & 1 != 0));
                } else {
                    self.setf(CF, r & s != 0);
                    self.setf(OF, (r ^ (r << 1)) & s != 0);
                }
                r
            }
            2 | 3 => {
                let k = k % (bits + 1);
                let mut c = self.eflags & CF;
                let mut r = v;
                for _ in 0..k {
                    if op & 1 == 0 {
                        let nc = (r & s != 0) as u32;
                        r = ((r << 1) | c) & m;
                        c = nc;
                    } else {
                        let nc = r & 1;
                        r = (r >> 1) | if c != 0 { s } else { 0 };
                        c = nc;
                    }
                }
                self.setf(CF, c != 0);
                self.setf(OF, if op & 1 == 0 { (r & s != 0) != (c != 0) } else { (r ^ (r << 1)) & s != 0 });
                self.cyc += 5 + k;
                r
            }
            4 | 6 => {
                let wide = (v as u64) << k;
                let c = wide >> bits & 1 != 0;
                let r = wide as u32 & m;
                self.setf(CF, c);
                self.setf(OF, (r & s != 0) != c);
                self.eflags &= !AF;
                self.szp(r, n);
                r
            }
            5 => {
                let r = v >> k;
                self.setf(CF, v >> (k - 1) & 1 != 0);
                self.setf(OF, k == 1 && v & s != 0);
                self.eflags &= !AF;
                self.szp(r, n);
                r
            }
            _ => {
                let sv = sx(v, n) as i32;
                let r = (sv >> k) as u32 & m;
                self.setf(CF, sv >> (k - 1) & 1 != 0);
                self.eflags &= !(OF | AF);
                self.szp(r, n);
                r
            }
        }
    }

    /// SHLD / SHRD: `v` shifted, `fill` shifted in.
    fn shift2(&mut self, left: bool, v: u32, fill: u32, count: u32, n: u32) -> u32 {
        let k = count & 31;
        if k == 0 {
            return v;
        }
        let (bits, m, s) = (n * 8, mask(n), sign(n));
        let r;
        if left {
            // v : fill : v (the last only for 16 bits by more than 16)
            let w = if n == 2 { (v as u64) << 32 | (fill as u64) << 16 | v as u64 } else { (v as u64) << 32 | fill as u64 };
            let top = if n == 2 { 48 } else { 64 };
            self.setf(CF, w >> (top - k) & 1 != 0);
            r = (w << k >> (top - bits)) as u32 & m;
        } else {
            let w = if n == 2 { (v as u64) << 32 | (fill as u64) << 16 | v as u64 } else { (fill as u64) << 32 | v as u64 };
            self.setf(CF, w >> (k - 1) & 1 != 0);
            r = (w >> k) as u32 & m;
        }
        self.setf(OF, (r ^ v) & s != 0);
        self.eflags &= !AF;
        self.szp(r, n);
        r
    }

    fn imul(&mut self, a: u32, b: u32, n: u32) -> u32 {
        let r = sx(a, n) as i32 as i64 * sx(b, n) as i32 as i64;
        let over = r != sx(r as u32 & mask(n), n) as i32 as i64;
        self.setf(CF, over);
        self.setf(OF, over);
        r as u32 & mask(n)
    }

    /// F6h / F7h: MUL IMUL DIV IDIV of the accumulator.
    fn muldiv(&mut self, op: u8, v: u32, n: u32) -> R<()> {
        let bits = n * 8;
        // the double-size accumulator: AX, DX:AX, EDX:EAX
        let acc = match n {
            1 => self.get(0, 2) as u64,
            2 => (self.get(2, 2) as u64) << 16 | self.get(0, 2) as u64,
            _ => (self.r[EDX] as u64) << 32 | self.r[EAX] as u64,
        };
        let lo = acc as u32 & mask(n);
        let (rl, rh) = match op {
            4 => {
                let r = lo as u64 * v as u64;
                let h = (r >> bits) as u32;
                self.setf(CF, h != 0);
                self.setf(OF, h != 0);
                self.cyc += 14;
                (r as u32, h)
            }
            5 => {
                let r = sx(lo, n) as i32 as i64 * sx(v, n) as i32 as i64;
                let over = r != sx(r as u32 & mask(n), n) as i32 as i64;
                self.setf(CF, over);
                self.setf(OF, over);
                self.cyc += 14;
                (r as u32, (r >> bits) as u32)
            }
            6 => {
                if v == 0 {
                    return Err(DE);
                }
                let (q, m) = (acc / v as u64, acc % v as u64);
                if q > mask(n) as u64 {
                    return Err(DE);
                }
                self.cyc += 8 + bits;
                (q as u32, m as u32)
            }
            _ => {
                let a = match n {
                    1 => acc as i16 as i64,
                    2 => acc as i32 as i64,
                    _ => acc as i64,
                };
                let d = sx(v, n) as i32 as i64;
                if d == 0 {
                    return Err(DE);
                }
                let (Some(q), Some(m)) = (a.checked_div(d), a.checked_rem(d)) else { return Err(DE) };
                if q != sx(q as u32 & mask(n), n) as i32 as i64 {
                    return Err(DE);
                }
                self.cyc += 11 + bits;
                (q as u32, m as u32)
            }
        };
        if n == 1 {
            self.set(0, 1, rl);
            self.set(4, 1, rh);
        } else {
            self.set(0, n, rl);
            self.set(2, n, rh);
        }
        Ok(())
    }

    fn bcd(&mut self, op: u8) {
        let al = self.get(0, 1);
        let (cf, af) = (self.f(CF), self.f(AF));
        match op {
            0x27 | 0x2F => {
                let mut v = al;
                let mut c = false;
                let sub = op == 0x2F;
                if al & 15 > 9 || af {
                    v = if sub { v.wrapping_sub(6) } else { v + 6 };
                    c = cf || v > 0xFF;
                    self.setf(AF, true);
                } else {
                    self.setf(AF, false);
                }
                if al > 0x99 || cf {
                    v = if sub { v.wrapping_sub(0x60) } else { v + 0x60 };
                    c = true;
                }
                self.setf(CF, c);
                self.set(0, 1, v);
                self.szp(v & 0xFF, 1);
            }
            _ => {
                let on = al & 15 > 9 || af;
                if on {
                    let ax = self.get(0, 2);
                    let ax = if op == 0x37 { ax.wrapping_add(0x106) } else { ax.wrapping_sub(0x106) };
                    self.set(0, 2, ax);
                }
                self.setf(AF, on);
                self.setf(CF, on);
                let v = self.get(0, 1) & 15;
                self.set(0, 1, v);
                self.szp(v, 1);
            }
        }
    }

    #[inline]
    fn cond(&self, cc: u8) -> bool {
        let f = self.eflags;
        let r = match (cc >> 1) & 7 {
            0 => f & OF != 0,
            1 => f & CF != 0,
            2 => f & ZF != 0,
            3 => f & (CF | ZF) != 0,
            4 => f & SF != 0,
            5 => f & PF != 0,
            6 => (f & SF != 0) != (f & OF != 0),
            _ => f & ZF != 0 || (f & SF != 0) != (f & OF != 0),
        };
        r != (cc & 1 != 0)
    }

    /// A near jump to `t` (cut to the operand size).
    #[inline]
    fn jump(&mut self, t: u32) -> R<()> {
        let t = if self.o32 { t } else { t & 0xFFFF };
        if t > self.seg[CS].hi {
            return Err(gp(0));
        }
        self.eip = t;
        Ok(())
    }

    /// The flags POPF and IRET may change at this level, for an `n` byte image.
    pub(crate) fn popf(&mut self, v: u32, n: u32, iret: bool) {
        let mut m = ARITH | TF | DF | NT;
        if n == 4 {
            m |= AC | if iret { RF } else { 0 };
        }
        if self.cr0 & CR0_PE == 0 || self.cpl == 0 {
            m |= IOPL | IF;
        } else if self.cpl <= self.iopl() {
            m |= IF;
        }
        self.eflags = (self.eflags & !m) | (v & m) | 2;
        if n == 4 && !iret {
            self.eflags &= !RF;
        }
    }

    // ------------------------------------------------------------- execution

    /// Run until `cycles >= bus.limit()`.
    pub fn run<B: Bus486>(&mut self, b: &mut B) {
        self.lap.still = false;
        while self.cycles < b.limit() {
            if self.quiet(b) {
                self.run_quiet(b);
                continue;
            }
            let at = self.eip;
            self.step(b);
            if self.eip <= at {
                self.looped(b);
            }
        }
    }

    /// Nothing but plain instructions ahead: what `step` looks at before each one is as
    /// usual.
    #[inline]
    fn quiet<B: Bus486>(&mut self, b: &mut B) -> bool {
        b.acted();
        if b.take_reset() {
            self.reset();
        }
        self.set_a20(b.a20_line());
        let nmi = b.nmi_line();
        if self.special() || self.nmi_pending || (nmi && !self.nmi_prev) || (self.f(IF) && b.intr_line()) {
            return false;
        }
        self.nmi_prev = nmi;
        true
    }

    /// The next instruction needs `step`.
    #[inline(always)]
    fn special(&self) -> bool {
        self.halted | self.shutdown | self.inhibit || self.f(TF | RF)
    }

    /// Instructions as `step` does them, without looking at the lines and the limit before
    /// each: they stay as they are until something other than plain memory is used.
    fn run_quiet<B: Bus486>(&mut self, b: &mut B) {
        let (limit, intr) = (b.limit(), b.intr_line());
        self.skip_trap = false;
        loop {
            b.sync(self.cycles);
            self.cyc = 0;
            self.commit();
            let at = self.eip;
            let done = self.exec(b);
            let acted = b.acted();
            match done {
                Ok(()) => {
                    self.cycles += self.cyc as u64;
                    if acted {
                        self.cycles += b.take_wait() as u64;
                    }
                }
                Err(f) => self.failed(b, f),
            }
            if self.eip <= at {
                self.looped(b);
            }
            if acted || done.is_err() || self.cycles >= limit || self.special() || (intr && self.f(IF)) {
                return;
            }
        }
    }

    /// An instruction ended in a fault.
    fn failed<B: Bus486>(&mut self, b: &mut B, f: Fault) {
        self.rollback();
        if f == WAIT_FERR {
            // (interrupts are looked at before the next try)
            self.tell_ferr(b);
            self.cycles += 4;
            return;
        }
        self.raise(b, f, Kind::Fault);
        self.cycles += 30 + self.cyc as u64 + b.take_wait() as u64;
    }

    /// Back at an earlier instruction: if this is the start of the last lap again, with
    /// nothing changed, skip as many laps as there is time for. (Interrupts and what other
    /// devices do come at the limit; before it, only this CPU's own accesses to devices
    /// change anything.) The rest of the time is executed as always, so that the CPU stops
    /// at the same instruction, at the same cycle.
    #[inline]
    fn looped<B: Bus486>(&mut self, b: &mut B) {
        if b.touched() || self.hidden {
            self.hidden = false;
            self.lap.still = false;
            return;
        }
        let seg = self.seg.map(|g| (g.sel, g.base, g.hi));
        let l = &self.lap;
        if l.still && l.eip == self.eip && l.r == self.r && l.eflags == self.eflags && l.seg == seg {
            let one = self.cycles - l.cycles;
            if one != 0 {
                self.cycles += b.limit().saturating_sub(self.cycles) / one * one;
            }
        }
        self.lap = Lap { still: true, r: self.r, eip: self.eip, eflags: self.eflags, seg, cycles: self.cycles };
    }

    #[inline(always)]
    fn set_a20(&mut self, on: bool) {
        let m = if on { !0 } else { !0x10_0000 };
        if m != self.a20_mask {
            self.a20_mask = m;
            self.flush_tlb();
        }
    }

    /// One instruction (a REP string instruction until the limit or an interrupt),
    /// or an interrupt entry, or (halted) idle up to the limit.
    pub fn step<B: Bus486>(&mut self, b: &mut B) {
        b.sync(self.cycles);
        if b.take_reset() {
            self.reset();
        }
        self.set_a20(b.a20_line());
        let nmi = b.nmi_line();
        if nmi && !self.nmi_prev {
            self.nmi_pending = true;
        }
        self.nmi_prev = nmi;
        self.cyc = 0;
        if !self.inhibit && (!self.shutdown || self.nmi_pending) {
            if self.nmi_pending && !self.nmi_masked {
                self.nmi_pending = false;
                self.nmi_masked = true;
                self.halted = false;
                self.shutdown = false;
                self.commit();
                self.raise(b, Fault::plain(2), Kind::External);
                self.cycles += 30 + self.cyc as u64 + b.take_wait() as u64;
                return;
            }
            if self.f(IF) && b.intr_line() {
                self.halted = false;
                let v = b.int_ack(self.cycles);
                self.commit();
                self.raise(b, Fault::plain(v), Kind::External);
                self.cycles += 30 + self.cyc as u64 + b.take_wait() as u64;
                return;
            }
        }
        if self.halted {
            self.cycles = self.cycles.max(b.limit());
            return;
        }
        self.inhibit = false;
        self.skip_trap = false;
        self.eflags &= !RF;
        let trap = self.f(TF);
        self.commit();
        match self.exec(b) {
            Ok(()) => {
                self.cycles += self.cyc as u64 + b.take_wait() as u64;
                if trap && !self.skip_trap {
                    self.dr[6] |= 0x4000;
                    self.commit();
                    self.cyc = 0;
                    self.raise(b, Fault::plain(1), Kind::Trap);
                    self.cycles += 30 + self.cyc as u64;
                }
            }
            Err(f) => self.failed(b, f),
        }
    }

    /// One instruction without interrupts or exception handlers: what it did, or the
    /// fault it would have raised (with the registers as a handler finds them). For
    /// tests.
    pub fn probe_exec<B: Bus486>(&mut self, b: &mut B) -> R<()> {
        self.commit();
        let r = self.exec(b);
        if r.is_err() {
            self.rollback();
        }
        r
    }

    /// The prefixes and the opcode.
    #[inline(always)]
    fn exec<B: Bus486>(&mut self, b: &mut B) -> R<()> {
        let big = self.seg[CS].big;
        self.o32 = big;
        self.a32 = big;
        self.segov = NOSEG;
        self.rep = 0;
        self.look_ahead(b);
        let mut count = 0;
        loop {
            let op = self.fetch8(b)?;
            match op {
                0x26 | 0x2E | 0x36 | 0x3E => self.segov = (op >> 3) & 3,
                0x64 | 0x65 => self.segov = op & 7,
                0x66 => self.o32 = !big,
                0x67 => self.a32 = !big,
                0xF0 => {}
                0xF2 | 0xF3 => self.rep = op,
                _ => {
                    self.cyc += CYCLES[op as usize] as u32;
                    return self.op(b, op);
                }
            }
            self.cyc += 1;
            count += 1;
            if count > 14 {
                return Err(gp(0));
            }
        }
    }

    fn op<B: Bus486>(&mut self, b: &mut B, op: u8) -> R<()> {
        // the operand size of the many opcodes whose bit 0 says byte or word
        let n = if op & 1 == 0 { 1 } else { self.osz() };
        let w = self.osz();
        match op {
            0x00..=0x3F if op & 7 < 6 => {
                let alu = op >> 3;
                match op & 7 {
                    0 | 1 => {
                        self.decode(b)?;
                        let a = self.rm(b, n)?;
                        let v = self.get(self.reg(), n);
                        let r = self.alu(alu, a, v, n);
                        if alu == 7 {
                            self.mc(1);
                        } else {
                            self.set_rm(b, n, r)?;
                            self.mc(2);
                        }
                    }
                    2 | 3 => {
                        self.decode(b)?;
                        let v = self.rm(b, n)?;
                        let a = self.get(self.reg(), n);
                        let r = self.alu(alu, a, v, n);
                        if alu != 7 {
                            self.set(self.reg(), n, r);
                        }
                        self.mc(1);
                    }
                    _ => {
                        let v = self.fetch(b, n)?;
                        let a = self.get(0, n);
                        let r = self.alu(alu, a, v, n);
                        if alu != 7 {
                            self.set(0, n, r);
                        }
                    }
                }
            }
            0x06 | 0x0E | 0x16 | 0x1E => {
                let v = self.seg[(op >> 3) as usize].sel as u32;
                self.push(b, v, w)?;
            }
            0x07 | 0x17 | 0x1F => self.pop_seg(b, (op >> 3) as usize)?,
            0x0F => return self.op0f(b),
            0x27 | 0x2F | 0x37 | 0x3F => self.bcd(op),
            0x40..=0x4F => {
                let r = self.get(op & 7, w);
                let r = self.incdec(r, op & 8 != 0, w);
                self.set(op & 7, w, r);
            }
            0x50..=0x57 => {
                let v = self.get(op & 7, w);
                self.push(b, v, w)?;
            }
            0x58..=0x5F => {
                let v = self.pop(b, w)?;
                self.set(op & 7, w, v);
            }
            0x60 => {
                let sp = self.r[ESP];
                for i in 0..8 {
                    let v = if i == 4 { sp } else { self.r[i] };
                    self.push(b, v, w)?;
                }
            }
            0x61 => {
                let mut v = [0; 8];
                for (i, v) in v.iter_mut().enumerate() {
                    *v = self.stack_at(b, w * (7 - i as u32), w)?;
                }
                self.add_sp(8 * w);
                for i in [0, 1, 2, 3, 5, 6, 7] {
                    self.set(i, w, v[i as usize]);
                }
            }
            0x62 => {
                self.decode(b)?;
                let lo = sx(self.mem_at(b, 0, w)?, w) as i32;
                let hi = sx(self.mem_at(b, w, w)?, w) as i32;
                let v = sx(self.get(self.reg(), w), w) as i32;
                if v < lo || v > hi {
                    return Err(Fault::plain(5));
                }
            }
            0x63 => {
                if !self.prot() {
                    return Err(UD);
                }
                self.decode(b)?;
                let d = self.rm(b, 2)?;
                let s = self.get(self.reg(), 2);
                let low = d & 3 < s & 3;
                if low {
                    self.set_rm(b, 2, (d & !3) | (s & 3))?;
                }
                self.setf(ZF, low);
            }
            0x68 => {
                let v = self.fetch(b, w)?;
                self.push(b, v, w)?;
            }
            0x6A => {
                let v = self.fetch_s8(b)?;
                self.push(b, v, w)?;
            }
            0x69 | 0x6B => {
                self.decode(b)?;
                let a = self.rm(b, w)?;
                let k = if op == 0x69 { self.fetch(b, w)? } else { self.fetch_s8(b)? & mask(w) };
                let r = self.imul(a, k, w);
                self.set(self.reg(), w, r);
            }
            0x6C..=0x6F | 0xA4..=0xA7 | 0xAA..=0xAF => return self.string(b, op),
            0x70..=0x7F => {
                let d = self.fetch_s8(b)?;
                if self.cond(op) {
                    self.cyc += 2;
                    self.jump(self.eip.wrapping_add(d))?;
                }
            }
            0x80..=0x83 => {
                self.decode(b)?;
                let k = match op {
                    0x81 => self.fetch(b, n)?,
                    _ => self.fetch_s8(b)? & mask(n),
                };
                let a = self.rm(b, n)?;
                let alu = self.reg();
                let r = self.alu(alu, a, k, n);
                if alu == 7 {
                    self.mc(1);
                } else {
                    self.set_rm(b, n, r)?;
                    self.mc(2);
                }
            }
            0x84 | 0x85 => {
                self.decode(b)?;
                let v = self.rm(b, n)? & self.get(self.reg(), n);
                self.logic(v, n);
                self.mc(1);
            }
            0x86 | 0x87 => {
                self.decode(b)?;
                let v = self.rm(b, n)?;
                let r = self.get(self.reg(), n);
                self.set_rm(b, n, r)?;
                self.set(self.reg(), n, v);
                self.mc(2);
            }
            0x88 | 0x89 => {
                self.decode(b)?;
                let v = self.get(self.reg(), n);
                self.set_rm(b, n, v)?;
            }
            0x8A | 0x8B => {
                self.decode(b)?;
                let v = self.rm(b, n)?;
                self.set(self.reg(), n, v);
            }
            0x8C => {
                self.decode(b)?;
                if self.reg() > 5 {
                    return Err(UD);
                }
                let v = self.seg[self.reg() as usize].sel as u32;
                let k = if self.is_reg() { w } else { 2 };
                self.set_rm(b, k, v)?;
            }
            0x8D => {
                self.decode(b)?;
                if self.is_reg() {
                    return Err(UD);
                }
                self.set(self.reg(), w, self.ea);
            }
            0x8E => {
                self.decode(b)?;
                let s = self.reg() as usize;
                if s == CS || s > 5 {
                    return Err(UD);
                }
                let v = self.rm(b, 2)? as u16;
                self.load_seg(b, s, v)?;
                if s == SS {
                    self.inhibit = true;
                    self.skip_trap = true;
                }
                if self.prot() {
                    self.cyc += 6;
                }
            }
            0x8F => {
                // the address is worked out with ESP already moved on
                let v = self.pop(b, w)?;
                self.decode(b)?;
                self.set_rm(b, w, v)?;
            }
            0x90..=0x97 => {
                let (a, v) = (self.get(0, w), self.get(op & 7, w));
                self.set(0, w, v);
                self.set(op & 7, w, a);
            }
            0x98 => {
                let v = sx(self.get(0, w / 2), w / 2);
                self.set(0, w, v);
            }
            0x99 => {
                let v = if self.get(0, w) & sign(w) != 0 { !0 } else { 0 };
                self.set(2, w, v);
            }
            0x9A => {
                let off = self.fetch(b, w)?;
                let sel = self.fetch(b, 2)? as u16;
                self.far(b, sel, off, true)?;
            }
            0x9B => {
                if self.cr0 & (CR0_MP | CR0_TS) == CR0_MP | CR0_TS {
                    return Err(NM);
                }
                if self.has_fpu {
                    self.fpu_wait()?;
                }
            }
            0x9C => {
                if self.v86() && self.iopl() < 3 {
                    return Err(gp(0));
                }
                let v = self.flags_word() & !(VM | RF);
                self.push(b, v, w)?;
            }
            0x9D => {
                if self.v86() && self.iopl() < 3 {
                    return Err(gp(0));
                }
                let v = self.pop(b, w)?;
                self.popf(v, w, false);
            }
            0x9E => {
                let m = CF | PF | AF | ZF | SF;
                self.eflags = (self.eflags & !m) | (self.get(4, 1) & m);
            }
            0x9F => {
                let v = self.flags_word() & 0xFF;
                self.set(4, 1, v);
            }
            0xA0..=0xA3 => {
                let off = self.fetch(b, if self.a32 { 4 } else { 2 })?;
                let s = self.dseg();
                if op & 2 == 0 {
                    let v = self.rd(b, s, off, n)?;
                    self.set(0, n, v);
                } else {
                    let v = self.get(0, n);
                    self.wr(b, s, off, v, n)?;
                }
            }
            0xA8 | 0xA9 => {
                let v = self.fetch(b, n)? & self.get(0, n);
                self.logic(v, n);
            }
            0xB0..=0xB7 => {
                let v = self.fetch(b, 1)?;
                self.set(op & 7, 1, v);
            }
            0xB8..=0xBF => {
                let v = self.fetch(b, w)?;
                self.set(op & 7, w, v);
            }
            0xC0 | 0xC1 | 0xD0..=0xD3 => {
                self.decode(b)?;
                let k = match op {
                    0xC0 | 0xC1 => self.fetch(b, 1)?,
                    0xD0 | 0xD1 => 1,
                    _ => self.get(1, 1),
                };
                let v = self.rm(b, n)?;
                let r = self.shift(self.reg(), v, k, n);
                self.set_rm(b, n, r)?;
                self.mc(1);
            }
            0xC2 | 0xC3 => {
                let k = if op == 0xC2 { self.fetch(b, 2)? } else { 0 };
                let t = self.pop(b, w)?;
                self.add_sp(k);
                self.jump(t)?;
            }
            0xC4 | 0xC5 => self.load_far(b, if op == 0xC4 { ES } else { DS })?,
            0xC6 | 0xC7 => {
                self.decode(b)?;
                let v = self.fetch(b, n)?;
                self.set_rm(b, n, v)?;
            }
            0xC8 => {
                let size = self.fetch(b, 2)?;
                let level = self.fetch8(b)? & 31;
                self.enter(b, size, level, w)?;
            }
            0xC9 => {
                let k = if self.seg[SS].big { 4 } else { 2 };
                let bp = self.get(5, k);
                self.set(4, k, bp);
                let v = self.pop(b, w)?;
                self.set(5, w, v);
            }
            0xCA | 0xCB => {
                let k = if op == 0xCA { self.fetch(b, 2)? } else { 0 };
                self.ret_far(b, k)?;
            }
            0xCC => {
                self.soft_int(b, 3)?;
            }
            0xCD => {
                let v = self.fetch8(b)?;
                if self.v86() && self.iopl() < 3 {
                    return Err(gp(0));
                }
                self.soft_int(b, v)?;
            }
            0xCE => {
                if self.f(OF) {
                    self.cyc += 25;
                    self.soft_int(b, 4)?;
                }
            }
            0xCF => {
                self.iret(b)?;
                self.nmi_masked = false;
            }
            0xD4 => {
                let k = self.fetch(b, 1)?;
                if k == 0 {
                    return Err(DE);
                }
                let al = self.get(0, 1);
                self.set(4, 1, al / k);
                self.set(0, 1, al % k);
                self.logic(al % k, 1);
            }
            0xD5 => {
                let k = self.fetch(b, 1)?;
                let r = (self.get(0, 1) + self.get(4, 1) * k) & 0xFF;
                self.set(0, 2, r);
                self.logic(r, 1);
            }
            0xD6 => {
                let v = if self.f(CF) { 0xFF } else { 0 };
                self.set(0, 1, v);
            }
            0xD7 => {
                let off = self.r[EBX].wrapping_add(self.get(0, 1));
                let v = self.rd(b, self.dseg(), if self.a32 { off } else { off & 0xFFFF }, 1)?;
                self.set(0, 1, v);
            }
            0xD8..=0xDF => {
                self.hidden = true;
                self.decode(b)?;
                if self.cr0 & (CR0_EM | CR0_TS) != 0 {
                    return Err(NM);
                }
                if self.has_fpu {
                    self.esc(b, op)?;
                    self.tell_ferr(b);
                }
            }
            0xE0..=0xE3 => {
                let d = self.fetch_s8(b)?;
                let k = if self.a32 { 4 } else { 2 };
                let c = self.get(1, k).wrapping_sub((op != 0xE3) as u32) & mask(k);
                let take = if op == 0xE3 { c == 0 } else { c != 0 && (op == 0xE2 || self.f(ZF) == (op == 0xE1)) };
                if take {
                    self.cyc += 2;
                    self.jump(self.eip.wrapping_add(d))?;
                }
                self.set(1, k, c);
            }
            0xE4 | 0xE5 | 0xEC | 0xED => {
                let port = if op & 8 == 0 { self.fetch(b, 1)? } else { self.get(2, 2) } as u16;
                let v = self.port_in(b, port, n)?;
                self.set(0, n, v);
            }
            0xE6 | 0xE7 | 0xEE | 0xEF => {
                let port = if op & 8 == 0 { self.fetch(b, 1)? } else { self.get(2, 2) } as u16;
                let v = self.get(0, n);
                self.port_out(b, port, v, n)?;
            }
            0xE8 => {
                let d = self.fetch(b, w)?;
                let ret = self.eip;
                self.jump(ret.wrapping_add(d))?;
                self.push(b, ret, w)?;
            }
            0xE9 => {
                let d = self.fetch(b, w)?;
                self.jump(self.eip.wrapping_add(d))?;
            }
            0xEA => {
                let off = self.fetch(b, w)?;
                let sel = self.fetch(b, 2)? as u16;
                self.far(b, sel, off, false)?;
            }
            0xEB => {
                let d = self.fetch_s8(b)?;
                self.jump(self.eip.wrapping_add(d))?;
            }
            0xF1 => return Err(UD),
            0xF4 => {
                if self.cpl != 0 {
                    return Err(gp(0));
                }
                self.halted = true;
            }
            0xF5 => self.eflags ^= CF,
            0xF6 | 0xF7 => {
                self.decode(b)?;
                match self.reg() {
                    0 | 1 => {
                        let k = self.fetch(b, n)?;
                        let v = self.rm(b, n)?;
                        self.logic(v & k, n);
                        self.mc(1);
                    }
                    2 => {
                        let v = self.rm(b, n)?;
                        self.set_rm(b, n, !v)?;
                        self.mc(2);
                    }
                    3 => {
                        let v = self.rm(b, n)?;
                        let r = self.sub(0, v, 0, n);
                        self.set_rm(b, n, r)?;
                        self.mc(2);
                    }
                    k => {
                        let v = self.rm(b, n)?;
                        self.muldiv(k, v, n)?;
                    }
                }
            }
            0xF8 => self.eflags &= !CF,
            0xF9 => self.eflags |= CF,
            0xFA => {
                if self.cr0 & CR0_PE != 0 && self.cpl > self.iopl() {
                    return Err(gp(0));
                }
                self.eflags &= !IF;
            }
            0xFB => {
                if self.cr0 & CR0_PE != 0 && self.cpl > self.iopl() {
                    return Err(gp(0));
                }
                if !self.f(IF) {
                    self.inhibit = true;
                }
                self.eflags |= IF;
            }
            0xFC => self.eflags &= !DF,
            0xFD => self.eflags |= DF,
            0xFE | 0xFF => {
                self.decode(b)?;
                match self.reg() {
                    k @ (0 | 1) => {
                        let v = self.rm(b, n)?;
                        let r = self.incdec(v, k == 1, n);
                        self.set_rm(b, n, r)?;
                        self.mc(2);
                    }
                    _ if op == 0xFE => return Err(UD),
                    2 => {
                        let t = self.rm(b, w)?;
                        let ret = self.eip;
                        self.jump(t)?;
                        self.push(b, ret, w)?;
                        self.cyc += 4;
                    }
                    k @ (3 | 5) => {
                        let off = self.mem_at(b, 0, w)?;
                        let sel = self.mem_at(b, w, 2)? as u16;
                        self.far(b, sel, off, k == 3)?;
                    }
                    4 => {
                        let t = self.rm(b, w)?;
                        self.jump(t)?;
                        self.cyc += 4;
                    }
                    6 => {
                        let v = self.rm(b, w)?;
                        self.push(b, v, w)?;
                        self.mc(3);
                    }
                    _ => return Err(UD),
                }
            }
            _ => return Err(UD),
        }
        Ok(())
    }

    fn pop_seg<B: Bus486>(&mut self, b: &mut B, s: usize) -> R<()> {
        let w = self.osz();
        // (only the selector is read, even with 32 bit operands)
        let v = self.stack_at(b, 0, 2)? as u16;
        let sp = self.r[ESP];
        self.load_seg(b, s, v)?;
        self.r[ESP] = sp;
        self.add_sp(w);
        if s == SS {
            self.inhibit = true;
            self.skip_trap = true;
        }
        Ok(())
    }

    /// LES LDS LSS LFS LGS.
    fn load_far<B: Bus486>(&mut self, b: &mut B, s: usize) -> R<()> {
        let w = self.osz();
        self.decode(b)?;
        let off = self.mem_at(b, 0, w)?;
        let sel = self.mem_at(b, w, 2)? as u16;
        self.load_seg(b, s, sel)?;
        self.set(self.reg(), w, off);
        if self.prot() {
            self.cyc += 6;
        }
        Ok(())
    }

    fn enter<B: Bus486>(&mut self, b: &mut B, size: u32, level: u8, w: u32) -> R<()> {
        let k = if self.seg[SS].big { 4 } else { 2 };
        let bp = self.get(5, w);
        self.push(b, bp, w)?;
        let frame = self.r[ESP];
        if level > 0 {
            let mut bp = self.get(5, k);
            for _ in 1..level {
                bp = bp.wrapping_sub(w) & mask(k);
                let v = self.rd(b, SS, bp, w)?;
                self.push(b, v, w)?;
                self.cyc += 3;
            }
            self.push(b, frame, w)?;
        }
        let sp = self.r[ESP].wrapping_sub(size);
        // the new stack pointer must be one that could be pushed at
        self.seg_lin(SS, sp & mask(k), w, true)?;
        self.set(5, w, frame);
        self.set(4, k, sp);
        Ok(())
    }

    // ------------------------------------------------------------- ports

    fn port_in<B: Bus486>(&mut self, b: &mut B, port: u16, n: u32) -> R<u32> {
        self.io_allowed(b, port, n)?;
        let mut v = 0;
        for i in 0..n {
            v |= (b.io_read(port.wrapping_add(i as u16), self.cycles) as u32) << (i * 8);
        }
        Ok(v)
    }
    fn port_out<B: Bus486>(&mut self, b: &mut B, port: u16, v: u32, n: u32) -> R<()> {
        self.io_allowed(b, port, n)?;
        for i in 0..n {
            b.io_write(port.wrapping_add(i as u16), (v >> (i * 8)) as u8, self.cycles);
        }
        if self.has_fpu && b.take_ignne() {
            self.ignne = self.fpu.pending();
            self.tell_ferr(b);
        }
        Ok(())
    }

    // ------------------------------------------------------------- strings

    fn string<B: Bus486>(&mut self, b: &mut B, op: u8) -> R<()> {
        let n = if op & 1 == 0 { 1 } else { self.osz() };
        let k = if self.a32 { 4 } else { 2 };
        let step = if self.f(DF) { n.wrapping_neg() } else { n };
        if self.rep == 0 {
            return self.string1(b, op, n, k, step);
        }
        // each element is finished before the next: a fault or an interrupt between
        // two leaves the registers where the instruction goes on
        let start = self.undo.1;
        self.cyc = match op {
            0xA4 | 0xA5 => 12,
            0xAA | 0xAB => 7,
            _ => 5,
        };
        let each = match op {
            0xA4 | 0xA5 => 3,
            0xAA..=0xAD => 4,
            0xAE | 0xAF => 5,
            0xA6 | 0xA7 => 7,
            _ => 8,
        };
        loop {
            if self.get(1, k) == 0 {
                return Ok(());
            }
            self.string1(b, op, n, k, step)?;
            let c = self.get(1, k).wrapping_sub(1) & mask(k);
            self.set(1, k, c);
            self.cyc += each;
            if matches!(op, 0xA6 | 0xA7 | 0xAE | 0xAF) && self.f(ZF) != (self.rep == 0xF3) {
                return Ok(());
            }
            if c == 0 {
                return Ok(());
            }
            self.undo.2 = self.eflags;
            let now = self.cycles + self.cyc as u64;
            b.sync(now);
            if now >= b.limit() || (self.f(IF) && b.intr_line()) || self.f(TF) || (b.nmi_line() && !self.nmi_prev) {
                self.eip = start;
                return Ok(());
            }
        }
    }

    #[inline]
    fn string1<B: Bus486>(&mut self, b: &mut B, op: u8, n: u32, k: u32, step: u32) -> R<()> {
        let (si, di) = (self.get(6, k), self.get(7, k));
        let s = self.dseg();
        let (mut use_si, mut use_di) = (false, true);
        match op {
            0x6C | 0x6D => {
                let port = self.get(2, 2) as u16;
                // the destination is checked before the port is read
                self.seg_lin(ES, di, n, true)?;
                let v = self.port_in(b, port, n)?;
                self.wr(b, ES, di, v, n)?;
            }
            0x6E | 0x6F => {
                let v = self.rd(b, s, si, n)?;
                self.port_out(b, self.get(2, 2) as u16, v, n)?;
                (use_si, use_di) = (true, false);
            }
            0xA4 | 0xA5 => {
                let v = self.rd(b, s, si, n)?;
                self.wr(b, ES, di, v, n)?;
                use_si = true;
            }
            0xA6 | 0xA7 => {
                let a = self.rd(b, s, si, n)?;
                let v = self.rd(b, ES, di, n)?;
                self.sub(a, v, 0, n);
                use_si = true;
            }
            0xAA | 0xAB => {
                let v = self.get(0, n);
                self.wr(b, ES, di, v, n)?;
            }
            0xAC | 0xAD => {
                let v = self.rd(b, s, si, n)?;
                self.set(0, n, v);
                (use_si, use_di) = (true, false);
            }
            _ => {
                let v = self.rd(b, ES, di, n)?;
                let a = self.get(0, n);
                self.sub(a, v, 0, n);
            }
        }
        if use_si {
            self.set(6, k, si.wrapping_add(step));
        }
        if use_di {
            self.set(7, k, di.wrapping_add(step));
        }
        Ok(())
    }

    // ------------------------------------------------------------- 0Fh

    fn op0f<B: Bus486>(&mut self, b: &mut B) -> R<()> {
        let op = self.fetch8(b)?;
        let n = if op & 1 == 0 { 1 } else { self.osz() };
        let w = self.osz();
        // (the system instructions change more than a loop looks at)
        self.hidden |= op < 0x40;
        match op {
            0x00 => {
                if !self.prot() {
                    return Err(UD);
                }
                self.decode(b)?;
                match self.reg() {
                    k @ (0 | 1) => {
                        let v = if k == 0 { self.ldtr.sel } else { self.tr.sel } as u32;
                        let z = if self.is_reg() { w } else { 2 };
                        self.set_rm(b, z, v)?;
                    }
                    k @ (2 | 3) => {
                        if self.cpl != 0 {
                            return Err(gp(0));
                        }
                        let v = self.rm(b, 2)? as u16;
                        if k == 2 { self.lldt(b, v)? } else { self.ltr(b, v)? }
                        self.cyc += 10;
                    }
                    k @ (4 | 5) => {
                        let v = self.rm(b, 2)? as u16;
                        let ok = self.verify(b, v, k == 5)?;
                        self.setf(ZF, ok);
                        self.cyc += 10;
                    }
                    _ => return Err(UD),
                }
            }
            0x01 => {
                self.decode(b)?;
                let k = self.reg();
                match k {
                    0 | 1 => {
                        if self.is_reg() {
                            return Err(UD);
                        }
                        let (base, limit) = if k == 0 { self.gdt } else { self.idt };
                        let at = self.ea.wrapping_add(2);
                        self.wr(b, self.ea_seg, self.ea, limit as u32, 2)?;
                        self.wr(b, self.ea_seg, if self.a32 { at } else { at & 0xFFFF }, base, 4)?;
                        self.cyc += 9;
                    }
                    2 | 3 => {
                        let limit = self.mem_at(b, 0, 2)? as u16;
                        let base = self.mem_at(b, 2, 4)?;
                        if self.cpl != 0 {
                            return Err(gp(0));
                        }
                        let t = (if self.o32 { base } else { base & 0xFF_FFFF }, limit);
                        if k == 2 {
                            self.gdt = t
                        } else {
                            self.idt = t
                        }
                        self.cyc += 10;
                    }
                    4 => {
                        let v = self.cr0;
                        let z = if self.is_reg() { w } else { 2 };
                        self.set_rm(b, z, v)?;
                    }
                    6 => {
                        if self.cpl != 0 {
                            return Err(gp(0));
                        }
                        let v = self.rm(b, 2)?;
                        // LMSW can enter protected mode but not leave it
                        let v = (self.cr0 & !0xE) | (v & 0xF);
                        self.set_cr0(v)?;
                        self.cyc += 12;
                    }
                    7 => {
                        if self.is_reg() {
                            return Err(UD);
                        }
                        if self.cpl != 0 {
                            return Err(gp(0));
                        }
                        self.flush_tlb();
                        self.cyc += 11;
                    }
                    _ => return Err(UD),
                }
            }
            0x02 | 0x03 => {
                if !self.prot() {
                    return Err(UD);
                }
                self.decode(b)?;
                let sel = self.rm(b, 2)? as u16;
                let r = self.lar_lsl(b, sel, op == 0x03)?;
                self.setf(ZF, r.is_some());
                if let Some(v) = r {
                    self.set(self.reg(), w, v);
                }
                self.cyc += 10;
            }
            0x06 => {
                if self.cpl != 0 {
                    return Err(gp(0));
                }
                self.cr0 &= !CR0_TS;
                self.cyc += 6;
            }
            0x08 | 0x09 => {
                if self.cpl != 0 {
                    return Err(gp(0));
                }
                self.cyc += 4;
            }
            0x20..=0x24 | 0x26 => self.mov_special(b, op)?,
            0x80..=0x8F => {
                let d = self.fetch(b, w)?;
                if self.cond(op) {
                    self.cyc += 2;
                    self.jump(self.eip.wrapping_add(d))?;
                }
            }
            0x90..=0x9F => {
                self.decode(b)?;
                let v = self.cond(op) as u32;
                self.set_rm(b, 1, v)?;
                self.cyc += 2;
            }
            0xA0 | 0xA8 => {
                let v = self.seg[if op == 0xA0 { FS } else { GS }].sel as u32;
                self.push(b, v, w)?;
                self.cyc += 2;
            }
            0xA1 | 0xA9 => {
                self.pop_seg(b, if op == 0xA1 { FS } else { GS })?;
                self.cyc += 2;
            }
            0xA3 | 0xAB | 0xB3 | 0xBB => {
                self.decode(b)?;
                let bit = self.get(self.reg(), w);
                self.bit(b, (op >> 3) & 3, bit, w, true)?;
            }
            0xBA => {
                self.decode(b)?;
                let bit = self.fetch(b, 1)?;
                if self.reg() < 4 {
                    return Err(UD);
                }
                self.bit(b, self.reg() & 3, bit, w, false)?;
            }
            0xA4 | 0xA5 | 0xAC | 0xAD => {
                self.decode(b)?;
                let k = if op & 1 == 0 { self.fetch(b, 1)? } else { self.get(1, 1) };
                let v = self.rm(b, w)?;
                let fill = self.get(self.reg(), w);
                let r = self.shift2(op < 0xA8, v, fill, k, w);
                self.set_rm(b, w, r)?;
                self.cyc += 2;
            }
            0xAF => {
                self.decode(b)?;
                let v = self.rm(b, w)?;
                let a = self.get(self.reg(), w);
                let r = self.imul(a, v, w);
                self.set(self.reg(), w, r);
                self.cyc += 12;
            }
            0xB0 | 0xB1 => {
                self.decode(b)?;
                let d = self.rm(b, n)?;
                let a = self.get(0, n);
                self.sub(a, d, 0, n);
                if self.f(ZF) {
                    let v = self.get(self.reg(), n);
                    self.set_rm(b, n, v)?;
                } else {
                    // the destination is written back all the same
                    self.set_rm(b, n, d)?;
                    self.set(0, n, d);
                }
                self.cyc += 6;
            }
            0xB2 => {
                self.load_far(b, SS)?;
                self.cyc += 5;
            }
            0xB4 | 0xB5 => {
                self.load_far(b, if op == 0xB4 { FS } else { GS })?;
                self.cyc += 5;
            }
            0xB6 | 0xB7 | 0xBE | 0xBF => {
                self.decode(b)?;
                let z = if op & 1 == 0 { 1 } else { 2 };
                let v = self.rm(b, z)?;
                self.set(self.reg(), w, if op & 8 != 0 { sx(v, z) } else { v });
                self.cyc += 2;
            }
            0xBC | 0xBD => {
                self.decode(b)?;
                let v = self.rm(b, w)?;
                self.setf(ZF, v == 0);
                if v != 0 {
                    let r = if op == 0xBC { v.trailing_zeros() } else { 31 - v.leading_zeros() };
                    self.set(self.reg(), w, r);
                    self.cyc += 5 + if op == 0xBC { r } else { 3 * (w * 8 - 1 - r) };
                }
            }
            0xC0 | 0xC1 => {
                self.decode(b)?;
                let d = self.rm(b, n)?;
                let s = self.get(self.reg(), n);
                let r = self.add(d, s, 0, n);
                if self.is_reg() {
                    // the sum stays when both are the same register
                    self.set(self.reg(), n, d);
                    self.set_rm(b, n, r)?;
                } else {
                    self.set_rm(b, n, r)?;
                    self.set(self.reg(), n, d);
                }
                self.cyc += 2;
            }
            0xC8..=0xCF => {
                let r = &mut self.r[(op & 7) as usize];
                // (with 16 bit operands the result is undefined; the 486 gives 0)
                *r = if self.o32 { r.swap_bytes() } else { *r & !0xFFFF };
            }
            _ => return Err(UD),
        }
        Ok(())
    }

    /// BT BTS BTR BTC. A register bit number reaches beyond a memory operand.
    fn bit<B: Bus486>(&mut self, b: &mut B, op: u8, bit: u32, w: u32, reach: bool) -> R<()> {
        let bits = w * 8;
        if reach && !self.is_reg() {
            let d = (sx(bit, w) as i32 >> (3 + w / 2)) as u32;
            self.ea = self.ea.wrapping_add(d.wrapping_mul(w));
            if !self.a32 {
                self.ea &= 0xFFFF;
            }
            self.cyc += 5;
        }
        let m = 1 << (bit & (bits - 1));
        let v = self.rm(b, w)?;
        let r = match op {
            1 => v | m,
            2 => v & !m,
            3 => v ^ m,
            _ => v,
        };
        if op != 0 {
            self.set_rm(b, w, r)?;
        }
        self.setf(CF, v & m != 0);
        self.cyc += 2;
        Ok(())
    }

    pub(crate) fn set_cr0(&mut self, v: u32) -> R<()> {
        if v & CR0_PG != 0 && v & CR0_PE == 0 {
            return Err(gp(0));
        }
        let old = self.cr0;
        self.cr0 = (v & CR0_BITS) | 0x10;
        if (old ^ self.cr0) & (CR0_PG | CR0_PE | CR0_WP) != 0 {
            self.flush_tlb();
        }
        if self.cr0 & CR0_PE == 0 {
            self.cpl = 0;
        }
        Ok(())
    }

    /// MOV to and from CR, DR and TR.
    fn mov_special<B: Bus486>(&mut self, b: &mut B, op: u8) -> R<()> {
        let m = self.fetch8(b)?;
        let (i, r) = ((m >> 3) & 7, (m & 7) as usize);
        if self.cpl != 0 {
            return Err(gp(0));
        }
        self.cyc += 8;
        match op {
            0x20 => {
                self.r[r] = match i {
                    0 => self.cr0,
                    2 => self.cr2,
                    3 => self.cr3,
                    _ => return Err(UD),
                }
            }
            0x22 => match i {
                0 => self.set_cr0(self.r[r])?,
                2 => self.cr2 = self.r[r],
                3 => {
                    self.cr3 = self.r[r];
                    self.flush_tlb();
                }
                _ => return Err(UD),
            },
            0x21 | 0x23 => {
                // DR4 and DR5 are DR6 and DR7
                let i = if i & 6 == 4 { i + 2 } else { i } as usize;
                if op == 0x21 {
                    self.r[r] = self.dr[i];
                } else {
                    self.dr[i] = match i {
                        6 => (self.r[r] & 0xE00F) | 0xFFFF_1FF0,
                        7 => (self.r[r] & 0xFFFF_2FFF) | 0x400,
                        _ => self.r[r],
                    };
                }
            }
            _ => {
                if i < 3 {
                    return Err(UD);
                }
                if op == 0x24 {
                    self.r[r] = self.tregs[i as usize];
                } else {
                    self.tregs[i as usize] = self.r[r];
                }
            }
        }
        Ok(())
    }
}

/// What brought an interrupt or exception about.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// INT n, INT3, INTO: the gate's DPL counts.
    Soft,
    /// An instruction that is started again.
    Fault,
    /// After an instruction (single step).
    Trap,
    /// INTR and NMI.
    External,
}

// (what the descriptor code needs)
impl Desc {
    pub(crate) fn seg(&self, sel: u16) -> Seg {
        let (code, down) = (self.access & 8 != 0, self.access & 0xC == 4);
        let big = self.flags & 4 != 0;
        let (lo, hi) = if down { (self.limit.wrapping_add(1), if big { !0 } else { 0xFFFF }) } else { (0, self.limit) };
        // an expand-down segment with the whole range as its limit has no offsets
        let (lo, hi) = if down && self.limit >= hi { (1, 0) } else { (lo, hi) };
        Seg { sel, base: self.base, limit: self.limit, access: self.access, big, lo, hi, r: !code || self.access & 2 != 0, w: !code && self.access & 2 != 0 }
    }
}


#[cfg(test)]
mod tests;

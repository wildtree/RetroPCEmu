//! The 486's protection: descriptors, segment loading, far transfers through gates
//! and between privilege levels, interrupts and exceptions, task switches, the I/O
//! permission bitmap.
//!
//! Everything is checked before anything is changed, so that an instruction that
//! faults can be started again: a new stack is written through a copy ([`Stack`])
//! and only then becomes SS:ESP.

use crate::i486::*;

/// A segment or system descriptor.
#[derive(Clone, Copy, Debug)]
pub struct Desc {
    pub base: u32,
    /// in bytes (the G bit applied)
    pub limit: u32,
    /// P DPL S TYPE
    pub access: u8,
    /// G D 0 AVL
    pub flags: u8,
    lo: u32,
    hi: u32,
    /// its linear address
    at: u32,
}

impl Desc {
    fn new(lo: u32, hi: u32, at: u32) -> Desc {
        let raw = (lo & 0xFFFF) | (hi & 0xF_0000);
        let flags = (hi >> 20) as u8 & 15;
        Desc {
            base: (lo >> 16) | (hi & 0xFF) << 16 | (hi & 0xFF00_0000),
            limit: if flags & 8 != 0 { raw << 12 | 0xFFF } else { raw },
            access: (hi >> 8) as u8,
            flags,
            lo,
            hi,
            at,
        }
    }
    fn present(&self) -> bool {
        self.access & 0x80 != 0
    }
    fn dpl(&self) -> u8 {
        (self.access >> 5) & 3
    }
    /// The type of a system descriptor, or 0.
    fn system(&self) -> u8 {
        if self.access & 0x10 == 0 { self.access & 15 } else { 0 }
    }
    fn code(&self) -> bool {
        self.access & 0x18 == 0x18
    }
    fn conforming(&self) -> bool {
        self.access & 0x1C == 0x1C
    }
    fn readable(&self) -> bool {
        self.access & 0x18 == 0x10 || self.access & 0x1A == 0x1A
    }
    fn writable(&self) -> bool {
        self.access & 0x1A == 0x12
    }
    // as a gate
    fn gate_sel(&self) -> u16 {
        (self.lo >> 16) as u16
    }
    fn gate_off(&self) -> u32 {
        let off = self.lo & 0xFFFF;
        if self.access & 8 != 0 { off | (self.hi & 0xFFFF_0000) } else { off }
    }
    /// 2 for a 286 gate or TSS, 4 for a 386 one.
    fn size(&self) -> u32 {
        if self.access & 8 != 0 { 4 } else { 2 }
    }
}

/// A stack that is not (yet) SS:ESP.
struct Stack {
    seg: Seg,
    sp: u32,
    user: bool,
}

impl Stack {
    fn push<B: Bus486>(&mut self, c: &mut I486, b: &mut B, v: u32, n: u32) -> R<()> {
        let sp = self.sp.wrapping_sub(n);
        let off = if self.seg.big { sp } else { sp & 0xFFFF };
        let last = off.wrapping_add(n - 1);
        if off < self.seg.lo || last > self.seg.hi || last < off || !self.seg.w {
            return Err(Fault::code(12, 0));
        }
        c.lin_write(b, self.seg.base.wrapping_add(off), v, n, self.user)?;
        self.sp = if self.seg.big { sp } else { (self.sp & !0xFFFF) | off };
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Switch {
    Jump,
    /// CALL and interrupts: the new task is nested in the old
    Nest,
    Iret,
}

fn ts(sel: u16) -> Fault {
    Fault::code(10, sel & !3)
}
fn np(sel: u16) -> Fault {
    Fault::code(11, sel & !3)
}
fn gps(sel: u16) -> Fault {
    gp(sel & !3)
}

fn v86_seg(sel: u16) -> Seg {
    Seg { access: 0xF3, ..Seg::real(sel) }
}

/// What the image of a task holds, in either kind of TSS.
struct TaskImage {
    cr3: u32,
    eip: u32,
    eflags: u32,
    r: [u32; 8],
    seg: [u16; 6],
    ldt: u16,
}

impl I486 {
    fn real(&self) -> bool {
        self.cr0 & CR0_PE == 0
    }

    // ------------------------------------------------------------- descriptors

    /// The descriptor of `sel`; outside its table: None.
    fn find_desc<B: Bus486>(&mut self, b: &mut B, sel: u16) -> R<Option<Desc>> {
        let (base, limit) = if sel & 4 != 0 { (self.ldtr.base, self.ldtr.limit) } else { (self.gdt.0, self.gdt.1 as u32) };
        if (sel | 7) as u32 > limit {
            return Ok(None);
        }
        let at = base.wrapping_add((sel & !7) as u32);
        let lo = self.lin_read(b, at, 4, false)?;
        let hi = self.lin_read(b, at.wrapping_add(4), 4, false)?;
        Ok(Some(Desc::new(lo, hi, at)))
    }
    fn desc<B: Bus486>(&mut self, b: &mut B, sel: u16, err: Fault) -> R<Desc> {
        self.find_desc(b, sel)?.ok_or(err)
    }
    /// Set the accessed bit.
    fn touch<B: Bus486>(&mut self, b: &mut B, d: &mut Desc) -> R<()> {
        if d.access & 1 == 0 {
            d.access |= 1;
            self.lin_write(b, d.at.wrapping_add(5), d.access as u32, 1, false)?;
        }
        Ok(())
    }

    /// Load a segment register other than CS.
    pub(crate) fn load_seg<B: Bus486>(&mut self, b: &mut B, s: usize, sel: u16) -> R<()> {
        if self.real() {
            // only the base changes: a limit of 4GB from protected mode stays
            self.set_real(s, sel);
            return Ok(());
        }
        if self.v86() {
            self.seg[s] = v86_seg(sel);
            return Ok(());
        }
        self.seg[s] = if s == SS { self.stack_seg(b, sel, self.cpl, gps(sel), gp(0))? } else { self.data_seg(b, s, sel)? };
        Ok(())
    }

    fn set_real(&mut self, s: usize, sel: u16) {
        let g = &mut self.seg[s];
        g.sel = sel;
        g.base = (sel as u32) << 4;
        g.access = 0x93;
        g.lo = 0;
        g.hi = g.limit;
        g.r = true;
        g.w = true;
        if s == CS {
            self.flush_code();
        }
    }

    fn data_seg<B: Bus486>(&mut self, b: &mut B, s: usize, sel: u16) -> R<Seg> {
        if sel & !3 == 0 {
            return Ok(Seg { sel, r: false, w: false, ..self.seg[s] });
        }
        let mut d = self.desc(b, sel, gps(sel))?;
        if !d.readable() || (!d.conforming() && d.dpl() < self.cpl.max(sel as u8 & 3)) {
            return Err(gps(sel));
        }
        if !d.present() {
            return Err(np(sel));
        }
        self.touch(b, &mut d)?;
        Ok(d.seg(sel))
    }

    /// A stack segment for privilege level `cpl`; `bad` is the fault for a wrong
    /// one, `null` for a null selector.
    fn stack_seg<B: Bus486>(&mut self, b: &mut B, sel: u16, cpl: u8, bad: Fault, null: Fault) -> R<Seg> {
        if sel & !3 == 0 {
            return Err(null);
        }
        let mut d = self.desc(b, sel, bad)?;
        if sel as u8 & 3 != cpl || d.dpl() != cpl || !d.writable() {
            return Err(bad);
        }
        if !d.present() {
            return Err(Fault::code(12, sel & !3));
        }
        self.touch(b, &mut d)?;
        Ok(d.seg(sel))
    }

    pub(crate) fn lldt<B: Bus486>(&mut self, b: &mut B, sel: u16) -> R<()> {
        self.ldtr = self.ldt_seg(b, sel, gps(sel))?;
        Ok(())
    }
    fn ldt_seg<B: Bus486>(&mut self, b: &mut B, sel: u16, bad: Fault) -> R<Seg> {
        if sel & !3 == 0 {
            return Ok(Seg { sel, ..Seg::default() });
        }
        if sel & 4 != 0 {
            return Err(bad);
        }
        let d = self.desc(b, sel, bad)?;
        if d.system() != 2 {
            return Err(bad);
        }
        if !d.present() {
            return Err(np(sel));
        }
        Ok(d.seg(sel))
    }

    pub(crate) fn ltr<B: Bus486>(&mut self, b: &mut B, sel: u16) -> R<()> {
        if sel & !3 == 0 {
            return Err(gp(0));
        }
        if sel & 4 != 0 {
            return Err(gps(sel));
        }
        let mut d = self.desc(b, sel, gps(sel))?;
        if !matches!(d.system(), 1 | 9) {
            return Err(gps(sel));
        }
        if !d.present() {
            return Err(np(sel));
        }
        d.access |= 2;
        self.lin_write(b, d.at.wrapping_add(5), d.access as u32, 1, false)?;
        self.tr = d.seg(sel);
        Ok(())
    }

    /// VERR / VERW.
    pub(crate) fn verify<B: Bus486>(&mut self, b: &mut B, sel: u16, write: bool) -> R<bool> {
        if sel & !3 == 0 {
            return Ok(false);
        }
        let Some(d) = self.find_desc(b, sel)? else { return Ok(false) };
        let level = d.conforming() || d.dpl() >= self.cpl.max(sel as u8 & 3);
        Ok(level && if write { d.writable() } else { d.readable() })
    }

    /// LAR / LSL: the value, or None when the selector may not be looked at.
    pub(crate) fn lar_lsl<B: Bus486>(&mut self, b: &mut B, sel: u16, lsl: bool) -> R<Option<u32>> {
        if sel & !3 == 0 {
            return Ok(None);
        }
        let Some(d) = self.find_desc(b, sel)? else { return Ok(None) };
        let kind = d.access & 0x10 != 0 || matches!(d.system(), 1 | 2 | 3 | 9 | 11) || (!lsl && matches!(d.system(), 4 | 5 | 12));
        if !kind || (!d.conforming() && d.dpl() < self.cpl.max(sel as u8 & 3)) {
            return Ok(None);
        }
        Ok(Some(if lsl { d.limit } else { d.hi & 0x00F0_FF00 }))
    }

    // ------------------------------------------------------------- far transfers

    fn set_cs(&mut self, seg: Seg, eip: u32) {
        self.seg[CS] = seg;
        self.eip = eip;
        self.flush_code();
    }

    /// The code segment `d` at level `cpl`, once its offset has been checked.
    fn code_seg<B: Bus486>(&mut self, b: &mut B, mut d: Desc, sel: u16, cpl: u8, eip: u32) -> R<Seg> {
        if !d.present() {
            return Err(np(sel));
        }
        if eip > d.limit {
            return Err(gp(0));
        }
        self.touch(b, &mut d)?;
        Ok(d.seg((sel & !3) | cpl as u16))
    }

    fn cur_stack(&self) -> Stack {
        Stack { seg: self.seg[SS], sp: self.r[ESP], user: self.cpl == 3 }
    }

    /// The stack of the more privileged level `dpl`, from the TSS.
    fn inner_stack<B: Bus486>(&mut self, b: &mut B, dpl: u8) -> R<Stack> {
        let (at, n) = if self.tr.access & 8 != 0 { (4 + 8 * dpl as u32, 4) } else { (2 + 4 * dpl as u32, 2) };
        if at + n + 1 > self.tr.limit {
            return Err(ts(self.tr.sel));
        }
        let sp = self.lin_read(b, self.tr.base.wrapping_add(at), n, false)?;
        let sel = self.lin_read(b, self.tr.base.wrapping_add(at + n), 2, false)? as u16;
        let seg = self.stack_seg(b, sel, dpl, ts(sel), ts(0))?;
        Ok(Stack { seg, sp, user: dpl == 3 })
    }

    /// JMP and CALL to `sel:off`.
    pub(crate) fn far<B: Bus486>(&mut self, b: &mut B, sel: u16, off: u32, call: bool) -> R<()> {
        let w = if self.o32 { 4 } else { 2 };
        let (old_cs, ret) = (self.seg[CS].sel as u32, self.eip);
        if !self.prot() {
            if off > if self.v86() { 0xFFFF } else { self.seg[CS].limit } {
                return Err(gp(0));
            }
            if call {
                self.push(b, old_cs, w)?;
                self.push(b, ret, w)?;
            }
            self.set_cs_real(sel, off);
            return Ok(());
        }
        if sel & !3 == 0 {
            return Err(gp(0));
        }
        let (cpl, rpl) = (self.cpl, sel as u8 & 3);
        let d = self.desc(b, sel, gps(sel))?;
        if d.code() {
            if if d.conforming() { d.dpl() > cpl } else { rpl > cpl || d.dpl() != cpl } {
                return Err(gps(sel));
            }
            let seg = self.code_seg(b, d, sel, cpl, off)?;
            if call {
                self.push(b, old_cs, w)?;
                self.push(b, ret, w)?;
            }
            self.set_cs(seg, off);
            self.add_cycles(14);
            return Ok(());
        }
        let kind = d.system();
        if !matches!(kind, 1 | 4 | 5 | 9 | 12) || d.dpl() < cpl.max(rpl) {
            return Err(gps(sel));
        }
        if !d.present() {
            return Err(np(sel));
        }
        let how = if call { Switch::Nest } else { Switch::Jump };
        match kind {
            1 | 9 => return self.switch_task(b, sel, d, how),
            5 => {
                let t = d.gate_sel();
                let d = self.tss_desc(b, t, gps(t))?;
                return self.switch_task(b, t, d, how);
            }
            _ => {}
        }
        // a call gate
        let (tsel, toff, n) = (d.gate_sel(), d.gate_off(), d.size());
        let count = d.hi & 31;
        if tsel & !3 == 0 {
            return Err(gp(0));
        }
        let t = self.desc(b, tsel, gps(tsel))?;
        if !t.code() || t.dpl() > cpl || (!call && !t.conforming() && t.dpl() != cpl) {
            return Err(gps(tsel));
        }
        self.add_cycles(30);
        if call && !t.conforming() && t.dpl() < cpl {
            let dpl = t.dpl();
            let seg = self.code_seg(b, t, tsel, dpl, toff)?;
            let mut st = self.inner_stack(b, dpl)?;
            let (ss, esp) = (self.seg[SS].sel as u32, self.r[ESP]);
            st.push(self, b, ss, n)?;
            st.push(self, b, esp, n)?;
            for i in (0..count).rev() {
                let v = self.stack_at(b, i * n, n)?;
                st.push(self, b, v, n)?;
            }
            st.push(self, b, old_cs, n)?;
            st.push(self, b, ret, n)?;
            self.seg[SS] = st.seg;
            self.r[ESP] = st.sp;
            self.cpl = dpl;
            self.set_cs(seg, toff);
        } else {
            let seg = self.code_seg(b, t, tsel, cpl, toff)?;
            if call {
                self.push(b, old_cs, n)?;
                self.push(b, ret, n)?;
            }
            self.set_cs(seg, toff);
        }
        Ok(())
    }

    fn set_cs_real(&mut self, sel: u16, eip: u32) {
        if self.v86() {
            self.seg[CS] = v86_seg(sel);
            self.flush_code();
        } else {
            self.set_real(CS, sel);
        }
        self.eip = eip;
    }

    /// RETF, with `k` bytes of arguments.
    pub(crate) fn ret_far<B: Bus486>(&mut self, b: &mut B, k: u32) -> R<()> {
        if self.prot() {
            return self.ret_prot(b, k, false);
        }
        let w = if self.o32 { 4 } else { 2 };
        let ip = self.stack_at(b, 0, w)?;
        let cs = self.stack_at(b, w, w)? as u16;
        if ip > if self.v86() { 0xFFFF } else { self.seg[CS].limit } {
            return Err(gp(0));
        }
        self.add_sp(2 * w + k);
        self.set_cs_real(cs, ip);
        Ok(())
    }

    /// The far return of protected mode, also of IRET (which has the flags between
    /// CS and the outer stack).
    fn ret_prot<B: Bus486>(&mut self, b: &mut B, k: u32, iret: bool) -> R<()> {
        let w = if self.o32 { 4 } else { 2 };
        let ip = self.stack_at(b, 0, w)?;
        let cs = self.stack_at(b, w, w)? as u16;
        let flags = if iret { self.stack_at(b, 2 * w, w)? } else { 0 };
        let frame = if iret { 3 * w } else { 2 * w + k };
        if iret && w == 4 && flags & VM != 0 && self.cpl == 0 {
            if ip > 0xFFFF {
                return Err(gp(0));
            }
            let mut v = [0; 6];
            for (i, v) in v.iter_mut().enumerate() {
                *v = self.stack_at(b, 12 + 4 * i as u32, 4)?;
            }
            self.eflags = (flags & (ARITH | TF | IF | DF | IOPL | NT | RF | VM | AC)) | 2;
            self.cpl = 3;
            self.r[ESP] = v[0];
            for (s, v) in [SS, ES, DS, FS, GS].into_iter().zip(&v[1..]) {
                self.seg[s] = v86_seg(*v as u16);
            }
            self.set_cs(v86_seg(cs), ip);
            return Ok(());
        }
        if cs & !3 == 0 {
            return Err(gp(0));
        }
        let rpl = cs as u8 & 3;
        let d = self.desc(b, cs, gps(cs))?;
        if rpl < self.cpl || !d.code() || if d.conforming() { d.dpl() > rpl } else { d.dpl() != rpl } {
            return Err(gps(cs));
        }
        let seg = self.code_seg(b, d, cs, rpl, ip)?;
        self.add_cycles(8);
        if rpl == self.cpl {
            self.add_sp(frame);
        } else {
            let sp = self.stack_at(b, frame, w)?;
            let ss = self.stack_at(b, frame + w, w)? as u16;
            let st = self.stack_seg(b, ss, rpl, gps(ss), gp(0))?;
            if iret {
                // with the rights of the level that returns
                self.popf(flags, w, true);
            }
            self.seg[SS] = st;
            self.r[ESP] = if st.big { sp } else { (self.r[ESP] & !0xFFFF) | (sp & 0xFFFF) };
            self.add_sp(if iret { 0 } else { k });
            self.cpl = rpl;
            // what the outer level may not use goes away
            for s in [ES, DS, FS, GS] {
                let g = &mut self.seg[s];
                if g.access & 0x1C != 0x1C && g.dpl() < rpl {
                    *g = Seg { sel: 0, r: false, w: false, ..*g };
                }
            }
            self.set_cs(seg, ip);
            return Ok(());
        }
        if iret {
            self.popf(flags, w, true);
        }
        self.set_cs(seg, ip);
        Ok(())
    }

    pub(crate) fn iret<B: Bus486>(&mut self, b: &mut B) -> R<()> {
        let w = if self.o32 { 4 } else { 2 };
        if self.prot() {
            if self.f(NT) {
                let link = self.lin_read(b, self.tr.base, 2, false)? as u16;
                if link & 4 != 0 {
                    return Err(ts(link));
                }
                let d = self.desc(b, link, ts(link))?;
                if !matches!(d.system(), 3 | 11) {
                    return Err(ts(link));
                }
                if !d.present() {
                    return Err(np(link));
                }
                return self.switch_task(b, link, d, Switch::Iret);
            }
            return self.ret_prot(b, 0, true);
        }
        if self.v86() && self.iopl() < 3 {
            return Err(gp(0));
        }
        let ip = self.stack_at(b, 0, w)?;
        let cs = self.stack_at(b, w, w)? as u16;
        let flags = self.stack_at(b, 2 * w, w)?;
        if ip > if self.v86() { 0xFFFF } else { self.seg[CS].limit } {
            return Err(gp(0));
        }
        self.add_sp(3 * w);
        self.popf(flags, w, true);
        self.set_cs_real(cs, ip);
        Ok(())
    }

    // ------------------------------------------------------------- interrupts

    /// INT n: a fault on the way is the instruction's own.
    pub(crate) fn soft_int<B: Bus486>(&mut self, b: &mut B, v: u8) -> R<()> {
        self.no_trap();
        self.deliver(b, Fault::plain(v), Kind::Soft)
    }

    /// Enter the handler of an interrupt or exception. A fault on the way becomes
    /// the exception instead, or a double fault, or stops the CPU.
    pub(crate) fn raise<B: Bus486>(&mut self, b: &mut B, f: Fault, kind: Kind) {
        let (mut f, mut kind) = (f, kind);
        loop {
            let Err(g) = self.deliver(b, f, kind) else { return };
            self.rollback();
            if f.vec() == 8 && kind == Kind::Fault {
                self.halted = true;
                self.shutdown = true;
                return;
            }
            // the error code says that it was an outside event (EXT)
            let g = match g.err() {
                Some(e) if (10..=13).contains(&g.vec()) => Fault::code(g.vec(), e | 1),
                _ => g,
            };
            let serious = |v: u8| matches!(v, 0 | 10..=13);
            let double = kind == Kind::Fault && ((serious(f.vec()) && serious(g.vec())) || (f.vec() == 14 && (serious(g.vec()) || g.vec() == 14)));
            f = if double { Fault::code(8, 0) } else { g };
            kind = Kind::Fault;
        }
    }

    fn deliver<B: Bus486>(&mut self, b: &mut B, f: Fault, kind: Kind) -> R<()> {
        let v = f.vec() as u32;
        if self.real() {
            if v * 4 + 3 > self.idt.1 as u32 {
                return Err(gp((v * 8 + 2) as u16));
            }
            let e = self.lin_read(b, self.idt.0.wrapping_add(v * 4), 4, false)?;
            let (flags, cs, ip) = (self.flags_word(), self.seg[CS].sel as u32, self.eip);
            self.push(b, flags, 2)?;
            self.push(b, cs, 2)?;
            self.push(b, ip, 2)?;
            self.eflags &= !(IF | TF | AC | RF);
            self.set_cs_real((e >> 16) as u16, e & 0xFFFF);
            return Ok(());
        }
        let bad = (v * 8 + 2) as u16;
        if v * 8 + 7 > self.idt.1 as u32 {
            return Err(gp(bad));
        }
        let at = self.idt.0.wrapping_add(v * 8);
        let lo = self.lin_read(b, at, 4, false)?;
        let hi = self.lin_read(b, at.wrapping_add(4), 4, false)?;
        let g = Desc::new(lo, hi, at);
        if !matches!(g.system(), 5 | 6 | 7 | 14 | 15) || (kind == Kind::Soft && g.dpl() < self.cpl) {
            return Err(gp(bad));
        }
        if !g.present() {
            return Err(Fault::code(11, bad));
        }
        let sel = g.gate_sel();
        if g.system() == 5 {
            let d = self.tss_desc(b, sel, gps(sel))?;
            let n = d.size();
            self.switch_task(b, sel, d, Switch::Nest)?;
            if let Some(e) = f.err() {
                self.push(b, e as u32, n)?;
            }
            return Ok(());
        }
        if sel & !3 == 0 {
            return Err(gp(0));
        }
        let d = self.desc(b, sel, gps(sel))?;
        let v86 = self.v86();
        if !d.code() || d.dpl() > self.cpl || (v86 && (d.conforming() || d.dpl() != 0)) {
            return Err(gps(sel));
        }
        let inner = !d.conforming() && d.dpl() < self.cpl;
        let cpl = if inner { d.dpl() } else { self.cpl };
        let (n, off) = (g.size(), g.gate_off());
        let seg = self.code_seg(b, d, sel, cpl, off)?;
        let mut st = if inner { self.inner_stack(b, cpl)? } else { self.cur_stack() };
        if inner {
            if v86 {
                for s in [GS, FS, DS, ES] {
                    let v = self.seg[s].sel as u32;
                    st.push(self, b, v, n)?;
                }
            }
            let (ss, esp) = (self.seg[SS].sel as u32, self.r[ESP]);
            st.push(self, b, ss, n)?;
            st.push(self, b, esp, n)?;
        }
        let rf = if kind == Kind::Fault { RF } else { 0 };
        let (flags, cs, ip) = (self.flags_word() | rf, self.seg[CS].sel as u32, self.eip);
        st.push(self, b, flags, n)?;
        st.push(self, b, cs, n)?;
        st.push(self, b, ip, n)?;
        if let Some(e) = f.err() {
            st.push(self, b, e as u32, n)?;
        }
        if v86 {
            for s in [GS, FS, DS, ES] {
                self.seg[s] = Seg { r: false, w: false, ..Seg::real(0) };
            }
        }
        self.seg[SS] = st.seg;
        self.r[ESP] = st.sp;
        self.cpl = cpl;
        self.eflags &= !(TF | NT | RF | VM);
        if g.access & 1 == 0 {
            self.eflags &= !IF;
        }
        self.set_cs(seg, off);
        self.add_cycles(if inner { 40 } else { 14 });
        Ok(())
    }

    // ------------------------------------------------------------- tasks

    /// The descriptor of an available TSS (which must be in the GDT).
    fn tss_desc<B: Bus486>(&mut self, b: &mut B, sel: u16, bad: Fault) -> R<Desc> {
        if sel & 4 != 0 || sel & !3 == 0 {
            return Err(bad);
        }
        let d = self.desc(b, sel, bad)?;
        if !matches!(d.system(), 1 | 9) {
            return Err(bad);
        }
        if !d.present() {
            return Err(np(sel));
        }
        Ok(d)
    }

    fn switch_task<B: Bus486>(&mut self, b: &mut B, sel: u16, d: Desc, how: Switch) -> R<()> {
        let wide = d.size() == 4;
        if d.limit < if wide { 0x67 } else { 0x2B } {
            return Err(ts(sel));
        }
        // the new task's image, while a fault can still go back to the old one
        let new = self.read_task(b, d.base, wide)?;
        let old = self.tr;
        let old_at = self.gdt.0.wrapping_add((old.sel & !7) as u32 + 5);
        let mut flags = self.flags_word();
        if how == Switch::Iret {
            flags &= !NT;
        }
        self.write_task(b, old.base, old.access & 8 != 0, flags)?;
        if how != Switch::Nest {
            let a = self.lin_read(b, old_at, 1, false)?;
            self.lin_write(b, old_at, a & !2, 1, false)?;
        }
        if how == Switch::Nest {
            self.lin_write(b, d.base, old.sel as u32, 2, false)?;
        }
        if how != Switch::Iret {
            self.lin_write(b, d.at.wrapping_add(5), d.access as u32 | 2, 1, false)?;
        }

        // from here on it is the new task that runs, and that a fault belongs to
        self.tr = Seg { access: d.access | 2, ..d.seg(sel) };
        self.cr0 |= CR0_TS;
        if wide && self.cr0 & CR0_PG != 0 && new.cr3 != self.cr3 {
            self.cr3 = new.cr3;
            self.flush_tlb();
        }
        self.r = new.r;
        self.eip = new.eip;
        self.eflags = (new.eflags & (ARITH | TF | IF | DF | IOPL | NT | RF | VM | AC)) | 2;
        if how == Switch::Nest {
            self.eflags |= NT;
        }
        self.flush_code();
        self.no_trap();
        self.add_cycles(180);
        for (g, sel) in self.seg.iter_mut().zip(new.seg) {
            *g = Seg { sel, r: false, w: false, ..Seg::real(0) };
        }
        self.ldtr = Seg { sel: new.ldt, ..Seg::default() };
        self.commit();
        self.ldtr = self.ldt_seg(b, new.ldt, ts(new.ldt))?;
        if self.v86() {
            self.cpl = 3;
            for (g, sel) in self.seg.iter_mut().zip(new.seg) {
                *g = v86_seg(sel);
            }
            return Ok(());
        }
        let cs = new.seg[CS];
        self.cpl = cs as u8 & 3;
        if cs & !3 == 0 {
            return Err(ts(0));
        }
        let c = self.desc(b, cs, ts(cs))?;
        if !c.code() || if c.conforming() { c.dpl() > self.cpl } else { c.dpl() != self.cpl } {
            return Err(ts(cs));
        }
        self.seg[SS] = self.stack_seg(b, new.seg[SS], self.cpl, ts(new.seg[SS]), ts(0))?;
        for s in [ES, DS, FS, GS] {
            self.seg[s] = self.data_seg(b, s, new.seg[s]).map_err(|e| if e.vec() == 13 { ts(new.seg[s]) } else { e })?;
        }
        self.seg[CS] = self.code_seg(b, c, cs, self.cpl, new.eip)?;
        self.flush_code();
        Ok(())
    }

    fn read_task<B: Bus486>(&mut self, b: &mut B, base: u32, wide: bool) -> R<TaskImage> {
        let mut t = TaskImage { cr3: 0, eip: 0, eflags: 0, r: [0; 8], seg: [0; 6], ldt: 0 };
        let mut get = |at: u32, n: u32| self.lin_read(b, base.wrapping_add(at), n, false);
        if wide {
            t.cr3 = get(0x1C, 4)?;
            t.eip = get(0x20, 4)?;
            t.eflags = get(0x24, 4)?;
            for (i, r) in t.r.iter_mut().enumerate() {
                *r = get(0x28 + 4 * i as u32, 4)?;
            }
            for (i, s) in t.seg.iter_mut().enumerate() {
                *s = get(0x48 + 4 * i as u32, 2)? as u16;
            }
            t.ldt = get(0x60, 2)? as u16;
        } else {
            t.eip = get(0x0E, 2)?;
            t.eflags = get(0x10, 2)?;
            for (i, r) in t.r.iter_mut().enumerate() {
                *r = get(0x12 + 2 * i as u32, 2)? | 0xFFFF_0000;
            }
            for (i, s) in t.seg[..4].iter_mut().enumerate() {
                *s = get(0x22 + 2 * i as u32, 2)? as u16;
            }
            t.ldt = get(0x2A, 2)? as u16;
        }
        Ok(t)
    }

    fn write_task<B: Bus486>(&mut self, b: &mut B, base: u32, wide: bool, flags: u32) -> R<()> {
        let (r, eip, seg) = (self.r, self.eip, self.seg);
        let (first, n, count) = if wide { (0x20, 4, 6) } else { (0x0E, 2, 4) };
        let mut at = base.wrapping_add(first);
        let mut put = |v: u32, n: u32, step: u32| {
            let e = self.lin_write(b, at, v, n, false);
            at = at.wrapping_add(step);
            e
        };
        put(eip, n, n)?;
        put(flags, n, n)?;
        for v in r {
            put(v, n, n)?;
        }
        for s in &seg[..count] {
            put(s.sel as u32, 2, n)?;
        }
        Ok(())
    }

    // ------------------------------------------------------------- ports

    /// May this code use the `n` ports from `port`?
    #[inline]
    pub(crate) fn io_allowed<B: Bus486>(&mut self, b: &mut B, port: u16, n: u32) -> R<()> {
        if self.real() || (!self.v86() && self.cpl <= self.iopl()) {
            return Ok(());
        }
        self.io_bitmap(b, port, n)
    }

    fn io_bitmap<B: Bus486>(&mut self, b: &mut B, port: u16, n: u32) -> R<()> {
        if self.tr.access & 8 == 0 || self.tr.limit < 0x67 {
            return Err(gp(0));
        }
        let map = self.lin_read(b, self.tr.base.wrapping_add(0x66), 2, false)?;
        let at = map + (port as u32 >> 3);
        if at + 1 > self.tr.limit {
            return Err(gp(0));
        }
        let bits = self.lin_read(b, self.tr.base.wrapping_add(at), 2, false)?;
        if bits >> (port & 7) & ((1 << n) - 1) != 0 {
            return Err(gp(0));
        }
        Ok(())
    }
}

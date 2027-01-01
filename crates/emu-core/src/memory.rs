//! Memory regions and address spaces.
//!
//! All RAM/ROM regions live in one arena. An address space is a page table
//! (default 256-byte pages) built from an ordered list of map rules; later rules
//! override earlier ones. Each rule can carry a `when` condition and an `offset`
//! expression, which is how bank switching is described declaratively. Rules are
//! re-evaluated only when a signal they depend on changes, so the CPU fast path is
//! just a page lookup.

use crate::expr::Expr;
use std::collections::HashMap;

pub type RegionId = u32;
pub type SpaceId = u32;

#[derive(Clone)]
pub struct Region {
    pub name: String,
    pub start: u32,
    pub size: u32,
}

#[derive(Default)]
pub struct Memory {
    pub data: Vec<u8>,
    pub regions: Vec<Region>,
    index: HashMap<String, RegionId>,
}

impl Memory {
    pub fn add_region(&mut self, name: &str, size: u32, fill: u8) -> RegionId {
        let start = self.data.len() as u32;
        self.data.resize(self.data.len() + size as usize, fill);
        let id = self.regions.len() as RegionId;
        self.regions.push(Region { name: name.to_string(), start, size });
        self.index.insert(name.to_string(), id);
        id
    }
    pub fn find(&self, name: &str) -> Option<RegionId> {
        self.index.get(name).copied()
    }
    pub fn region(&self, id: RegionId) -> &[u8] {
        let r = &self.regions[id as usize];
        &self.data[r.start as usize..(r.start + r.size) as usize]
    }
    pub fn region_mut(&mut self, id: RegionId) -> &mut [u8] {
        let r = &self.regions[id as usize];
        &mut self.data[r.start as usize..(r.start + r.size) as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// Explicitly unmapped (reads return the space's open-bus value, writes are dropped).
    None,
    Region(RegionId),
    /// Memory-mapped device handler.
    Device(u32),
    /// Forward accesses to an I/O space (memory-mapped I/O); offset = port number.
    Io(u32),
}

pub const PAGE_NONE: u8 = 0;
pub const PAGE_MEM: u8 = 1;
pub const PAGE_DEV: u8 = 2;
pub const PAGE_IO: u8 = 3;

#[derive(Clone, Copy, Debug, Default)]
pub struct Page {
    pub kind: u8,
    pub wait: u8,
    pub dev: u16,
    /// device asked before each access (`Device::bus_hold`), + 1; 0 = none
    pub hold: u16,
    /// Arena offset (PAGE_MEM) or device-local offset (PAGE_DEV) of the page start.
    pub base: u32,
}

pub struct MapRule {
    pub start: u32,
    pub end: u32, // inclusive
    pub read: Option<Target>,
    pub write: Option<Target>,
    pub offset: Expr,
    pub when: Option<Expr>,
    pub wait: Expr,
    pub hold: Option<u32>,
    // cached evaluation
    pub active: bool,
    pub off_val: u32,
    pub wait_val: u8,
}

/// A run of pages covered by the same rules.
struct Segment {
    first: u32,
    last: u32, // inclusive
    /// rule indices, in priority order
    rules: Vec<u32>,
}

pub struct Space {
    pub name: String,
    pub addr_mask: u32,
    pub page_bits: u32,
    pub unmapped: u8,
    pub rules: Vec<MapRule>,
    pub rpages: Vec<Page>,
    pub wpages: Vec<Page>,
    /// The space cut at every start and end of a rule. A bank switch finds the rules that
    /// count once for each of these, not for every page: some programs switch a hundred
    /// thousand times a second.
    segments: Vec<Segment>,
    /// wait states added to every access (`[[space]] wait`), and its current value
    pub bus_wait: Option<Expr>,
    pub bus_wait_val: u32,
    /// device asked before every access (`[[space]] hold`), + 1; while its condition
    /// holds `bus_hold` is the same number, else 0
    pub hold_dev: u16,
    pub hold_when: Option<Expr>,
    pub bus_hold: u16,
    /// The debugger has a read or write breakpoint in this space. Kept here, beside
    /// the page table, so that looking at it on every access is free.
    pub watched: bool,
}

impl Space {
    pub fn new(name: &str, addr_bits: u32, page_bits: u32, unmapped: u8) -> Space {
        let n = 1usize << (addr_bits - page_bits);
        Space {
            name: name.to_string(),
            addr_mask: ((1u64 << addr_bits) - 1) as u32,
            page_bits,
            unmapped,
            rules: vec![],
            rpages: vec![Page::default(); n],
            wpages: vec![Page::default(); n],
            segments: vec![],
            bus_wait: None,
            bus_wait_val: 0,
            hold_dev: 0,
            hold_when: None,
            bus_hold: 0,
            watched: false,
        }
    }

    /// Re-evaluate the space-wide wait and hold.
    pub fn eval_bus_wait(&mut self, sig: &[u32]) {
        self.bus_wait_val = self.bus_wait.as_ref().map(|e| e.eval(sig, &crate::expr::NO_VARS).max(0) as u32).unwrap_or(0);
        let on = self.hold_when.as_ref().is_none_or(|e| e.eval(sig, &crate::expr::NO_VARS) != 0);
        self.bus_hold = if on { self.hold_dev } else { 0 };
    }

    pub fn page_size(&self) -> u32 {
        1 << self.page_bits
    }

    pub fn add_rule(&mut self, rule: MapRule) -> Result<u32, String> {
        let ps = self.page_size();
        if rule.start % ps != 0 || (rule.end + 1) % ps != 0 || rule.end < rule.start || rule.end > self.addr_mask {
            return Err(format!(
                "space {}: map range {:#x}-{:#x} must be aligned to {:#x}-byte pages",
                self.name, rule.start, rule.end, ps
            ));
        }
        let idx = self.rules.len() as u32;
        self.rules.push(rule);
        Ok(idx)
    }

    /// Re-evaluate a rule's condition/offset; returns true if anything changed.
    pub fn eval_rule(&mut self, r: u32, sig: &[u32]) -> bool {
        let rule = &mut self.rules[r as usize];
        let vars = crate::expr::NO_VARS;
        let active = rule.when.as_ref().map(|e| e.eval(sig, &vars) != 0).unwrap_or(true);
        let off = rule.offset.eval(sig, &vars) as u32;
        let wait = rule.wait.eval(sig, &vars).clamp(0, 255) as u8;
        let changed = active != rule.active || (active && (off != rule.off_val || wait != rule.wait_val));
        rule.active = active;
        rule.off_val = off;
        rule.wait_val = wait;
        changed
    }

    pub fn rebuild_rule_pages(&mut self, r: u32, mem: &Memory) {
        let (s, e) = (self.rules[r as usize].start >> self.page_bits, self.rules[r as usize].end >> self.page_bits);
        let from = self.segments.partition_point(|g| g.last < s);
        for i in from..self.segments.len() {
            if self.segments[i].first > e {
                break;
            }
            self.rebuild_segment(i, mem);
        }
    }

    pub fn rebuild_all(&mut self, sig: &[u32], mem: &Memory) {
        self.eval_bus_wait(sig);
        for r in 0..self.rules.len() as u32 {
            self.eval_rule(r, sig);
        }
        self.cut_segments();
        for i in 0..self.segments.len() {
            self.rebuild_segment(i, mem);
        }
    }

    fn cut_segments(&mut self) {
        let pages = |r: &MapRule| (r.start >> self.page_bits, r.end >> self.page_bits);
        let mut cuts = vec![0, self.rpages.len() as u32];
        cuts.extend(self.rules.iter().flat_map(|r| [pages(r).0, pages(r).1 + 1]));
        cuts.sort_unstable();
        cuts.dedup();
        self.segments = cuts
            .windows(2)
            .map(|c| Segment {
                first: c[0],
                last: c[1] - 1,
                rules: (0..self.rules.len() as u32).filter(|&i| (pages(&self.rules[i as usize]).0..=pages(&self.rules[i as usize]).1).contains(&c[0])).collect(),
            })
            .collect();
    }

    fn rebuild_segment(&mut self, i: usize, mem: &Memory) {
        let g = &self.segments[i];
        let pages = g.first as usize..g.last as usize + 1;
        let paddr = g.first << self.page_bits;
        // the last active rule that says something wins
        let winner = |target: fn(&MapRule) -> Option<Target>| {
            g.rules.iter().rev().map(|&ri| &self.rules[ri as usize]).filter(|r| r.active).find_map(|r| target(r).map(|t| (t, r)))
        };
        let (read, write) = (winner(|r| r.read), winner(|r| r.write));
        let ps = 1u32 << self.page_bits;
        for (table, won) in [(&mut self.rpages, read), (&mut self.wpages, write)] {
            let table = &mut table[pages.clone()];
            match won {
                Some((t, rule)) => fill_pages(table, t, rule, rule.off_val.wrapping_add(paddr - rule.start), ps, mem),
                None => table.fill(Page::default()),
            }
        }
    }

    /// Side-effect-free write into whatever RAM or ROM the address lands in (the
    /// debugger's memory editor). False when the page is not plain memory.
    pub fn poke(&self, mem: &mut Memory, addr: u32, v: u8) -> bool {
        let addr = addr & self.addr_mask;
        let pg = self.wpages[(addr >> self.page_bits) as usize];
        // writes may be unmapped (ROM) where reads are not: fall back to the read page
        let pg = if pg.kind == PAGE_MEM { pg } else { self.rpages[(addr >> self.page_bits) as usize] };
        if pg.kind != PAGE_MEM {
            return false;
        }
        mem.data[(pg.base + (addr & (self.page_size() - 1))) as usize] = v;
        true
    }

    /// Side-effect-free read through the page table (for DMA-like observers and debuggers).
    /// Device-mapped pages return the open-bus value.
    pub fn peek(&self, mem: &Memory, addr: u32) -> u8 {
        let addr = addr & self.addr_mask;
        let pg = self.rpages[(addr >> self.page_bits) as usize];
        if pg.kind == PAGE_MEM {
            mem.data[(pg.base + (addr & (self.page_size() - 1))) as usize]
        } else {
            self.unmapped
        }
    }
}

/// Pages in a row that lead to `t`, the first one to its offset `rel`.
fn fill_pages(mut table: &mut [Page], t: Target, rule: &MapRule, mut rel: u32, ps: u32, mem: &Memory) {
    let (kind, dev) = match t {
        Target::None => (PAGE_NONE, 0),
        Target::Region(_) => (PAGE_MEM, 0),
        Target::Device(d) => (PAGE_DEV, d as u16),
        Target::Io(io) => (PAGE_IO, io as u16),
    };
    let page = Page { kind, wait: rule.wait_val, dev, hold: rule.hold.map(|d| d as u16 + 1).unwrap_or(0), base: 0 };
    while !table.is_empty() {
        // as far as the offset runs on: a region repeats after its end
        let (base, room) = match t {
            Target::None => (0, u64::MAX),
            Target::Region(id) => {
                let r = &mem.regions[id as usize];
                (r.start + rel % r.size, (r.size - rel % r.size) as u64)
            }
            _ => (rel, u64::MAX),
        };
        let n = room.min((1u64 << 32) - rel as u64).div_ceil(ps as u64).min(table.len() as u64) as usize;
        let (run, rest) = table.split_at_mut(n);
        let step = if kind == PAGE_NONE { 0 } else { ps };
        for (i, p) in run.iter_mut().enumerate() {
            *p = Page { base: base.wrapping_add(i as u32 * step), ..page };
        }
        rel = rel.wrapping_add(n as u32 * ps);
        table = rest;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn num(v: u32) -> Expr {
        Expr::constant(v as i64)
    }

    /// The pages made in runs are those made one by one.
    #[test]
    fn a_bank_switch_gives_every_page_its_rule() {
        let mut mem = Memory::default();
        let (a, b) = (mem.add_region("a", 0x1000, 0), mem.add_region("b", 0x300, 0));
        let mut seed = 12345u32;
        let mut rnd = |n: u32| {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            (seed >> 16) % n
        };
        for _ in 0..200 {
            let mut sp = Space::new("s", 14, 8, 0xFF);
            for _ in 0..rnd(8) {
                let (x, y) = (rnd(64), rnd(64));
                let target = |k: u32| [None, Some(Target::None), Some(Target::Region(a)), Some(Target::Region(b)), Some(Target::Device(3)), Some(Target::Io(1))][k as usize];
                let rule = MapRule {
                    start: x.min(y) << 8,
                    end: (x.max(y) << 8) + 0xFF,
                    read: target(rnd(6)),
                    write: target(rnd(6)),
                    offset: num([0, 0x100, 0x1234, 0xFFFF_FE00][rnd(4) as usize]),
                    when: None,
                    wait: num(rnd(3)),
                    hold: [None, Some(5)][rnd(2) as usize],
                    active: true,
                    off_val: 0,
                    wait_val: 0,
                };
                sp.add_rule(rule).unwrap();
            }
            sp.rebuild_all(&[], &mem);
            for _ in 0..8 {
                if !sp.rules.is_empty() {
                    let r = rnd(sp.rules.len() as u32);
                    let rule = &mut sp.rules[r as usize];
                    if rnd(2) == 0 { rule.active = !rule.active } else { rule.off_val = rnd(64) << 8 }
                    sp.rebuild_rule_pages(r, &mem);
                }
                for p in 0..64u32 {
                    let at = p << 8;
                    for write in [false, true] {
                        let mut want = Page::default();
                        for rule in sp.rules.iter().filter(|r| r.active && (r.start..=r.end).contains(&at)) {
                            let rel = rule.off_val.wrapping_add(at - rule.start);
                            let (kind, dev, base) = match if write { rule.write } else { rule.read } {
                                None => continue,
                                Some(Target::None) => (PAGE_NONE, 0, 0),
                                Some(Target::Region(id)) => (PAGE_MEM, 0, mem.regions[id as usize].start + rel % mem.regions[id as usize].size),
                                Some(Target::Device(d)) => (PAGE_DEV, d as u16, rel),
                                Some(Target::Io(d)) => (PAGE_IO, d as u16, rel),
                            };
                            want = Page { kind, dev, base, wait: rule.wait_val, hold: rule.hold.map_or(0, |h| h as u16 + 1) };
                        }
                        let got = if write { sp.wpages[p as usize] } else { sp.rpages[p as usize] };
                        assert_eq!(format!("{:?}", got), format!("{:?}", want), "page {:X} write {}", p, write);
                    }
                }
            }
        }
    }
}

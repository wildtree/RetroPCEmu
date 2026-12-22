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

pub struct Space {
    pub name: String,
    pub addr_mask: u32,
    pub page_bits: u32,
    pub unmapped: u8,
    pub rules: Vec<MapRule>,
    pub rpages: Vec<Page>,
    pub wpages: Vec<Page>,
    /// rule indices covering each page, in priority order
    page_rules: Vec<Vec<u32>>,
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
            page_rules: vec![vec![]; n],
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
        for p in (rule.start >> self.page_bits)..=(rule.end >> self.page_bits) {
            self.page_rules[p as usize].push(idx);
        }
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
        let (s, e) = (self.rules[r as usize].start, self.rules[r as usize].end);
        for p in (s >> self.page_bits)..=(e >> self.page_bits) {
            self.rebuild_page(p as usize, mem);
        }
    }

    pub fn rebuild_all(&mut self, sig: &[u32], mem: &Memory) {
        self.eval_bus_wait(sig);
        for r in 0..self.rules.len() as u32 {
            self.eval_rule(r, sig);
        }
        for p in 0..self.rpages.len() {
            self.rebuild_page(p, mem);
        }
    }

    fn rebuild_page(&mut self, p: usize, mem: &Memory) {
        let paddr = (p as u32) << self.page_bits;
        let mut rp = Page::default();
        let mut wp = Page::default();
        let mut rset = false;
        let mut wset = false;
        for &ri in self.page_rules[p].iter().rev() {
            let rule = &self.rules[ri as usize];
            if !rule.active {
                continue;
            }
            let rel = rule.off_val.wrapping_add(paddr - rule.start);
            if !rset {
                if let Some(t) = rule.read {
                    rp = make_page(t, rel, rule.wait_val, mem);
                    rp.hold = rule.hold.map(|d| d as u16 + 1).unwrap_or(0);
                    rset = true;
                }
            }
            if !wset {
                if let Some(t) = rule.write {
                    wp = make_page(t, rel, rule.wait_val, mem);
                    wp.hold = rule.hold.map(|d| d as u16 + 1).unwrap_or(0);
                    wset = true;
                }
            }
            if rset && wset {
                break;
            }
        }
        self.rpages[p] = rp;
        self.wpages[p] = wp;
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

fn make_page(t: Target, rel: u32, wait: u8, mem: &Memory) -> Page {
    match t {
        Target::None => Page { kind: PAGE_NONE, wait, dev: 0, hold: 0, base: 0 },
        Target::Region(id) => {
            let r = &mem.regions[id as usize];
            Page { kind: PAGE_MEM, wait, dev: 0, hold: 0, base: r.start + (rel % r.size) }
        }
        Target::Device(d) => Page { kind: PAGE_DEV, wait, dev: d as u16, hold: 0, base: rel },
        Target::Io(io) => Page { kind: PAGE_IO, wait, dev: io as u16, hold: 0, base: rel },
    }
}

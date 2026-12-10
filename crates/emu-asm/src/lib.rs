//! A small assembler for the Z80, the MC6809 and the 8086 / V30, enough for the replacement ROMs
//! kept as source under `machines/roms/` (assembled when the program is built).
//!
//! Syntax:
//! * one statement per line: `[label:] [mnemonic operands] [; comment]`; a line
//!   starting with `*` is a comment too
//! * `name equ expr` (or `name: equ expr`), `org expr`, `db`/`defb`/`defm`/`fcb`/`fcc`
//!   (numbers and "strings"), `dw`/`defw`/`fdb`, `ds`/`defs`/`rmb count[, fill]`,
//!   `assert expr[, "message"]`, `include "file"`, `end`; `if expr` / `else` /
//!   `endif` (nestable) assemble only one side
//! * `cpu 6809`, `cpu 8086` (or `cpu v30`; or `cpu z80`, the default) picks the instruction set; words are
//!   stored big-endian for the 6809. `setdp page` lets 6809 addresses in that page
//!   use the direct mode (`<addr` forces it, `>addr` forces extended).
//! * `pool lo, hi` declares free space, and `org auto` starts a block that is put in
//!   the first gap of the pools big enough for it, after the fixed (`org addr`)
//!   blocks; blocks may come in any order but must not overlap. If they do not all
//!   fit so in the source's order, the biggest go first, each in the smallest gap
//!   that holds it; failing that, the gaps are filled from the smallest, each with
//!   the blocks that leave the least of it. Gaps read FFh.
//! * `output lo, hi` keeps only the code in lo-hi in the output (the last one
//!   counts), so a source can include another for its labels without its code
//! * numbers: `123`, `0x7F`, `7Fh`, `$7F`, `%1010`, `0b1010`, `'A'`; `$` alone is
//!   the address of the current statement
//! * expressions: `+ - * / % & | ^ << >> ~ == != < > <= >=`, unary `-`, parentheses, `low(x)`,
//!   `high(x)`; labels are case-sensitive, mnemonics and registers are not
//! * a label starting with `.` is local to the last ordinary label
//!   (`.loop` after `read:` is `read.loop`)
//!
//! The documented Z80 instruction set is supported, including the IX/IY forms, and
//! the whole MC6809 instruction set in Motorola syntax (see `m6809.rs`), and the
//! 8086 with the 80186 / V30 additions in Intel syntax (see `x86.rs`).

use std::cell::Cell;
use std::collections::HashMap;

mod m6809;
mod x86;

/// The output of [`assemble`].
pub struct Assembled {
    /// address of the first byte (the lowest one written)
    pub origin: u16,
    pub bytes: Vec<u8>,
    pub symbols: HashMap<String, i64>,
}

/// Assemble `src`; errors name the line. `include` is not available.
pub fn assemble(src: &str) -> Result<Assembled, String> {
    assemble_with(src, &|name: &str| Err(format!("cannot include \"{}\" here", name)))
}

/// Assemble `src`, reading the files named by `include` statements with `include`.
pub fn assemble_with(src: &str, include: &dyn Fn(&str) -> Result<String, String>) -> Result<Assembled, String> {
    let mut a = Asm { pass: 1, ..Default::default() };
    a.run(src, include)?;
    // operand forms again, now that every symbol has a (rough) value: code only
    // shrinks from here, so the distances they were chosen by only shrink too
    a.pass = 2;
    a.run(src, include)?;
    let sizes = a.sizes.clone();
    a.place()?;
    a.pass = 3;
    a.run(src, include)?;
    a.pass = 4;
    a.run(src, include)?;
    if a.sizes != sizes {
        return Err("a statement changed size between passes".into());
    }
    let (origin, bytes) = a.link()?;
    Ok(Assembled { origin, bytes, symbols: a.symbols })
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Cpu {
    #[default]
    Z80,
    M6809,
    X86,
}

struct Block {
    start: i64,
    bytes: Vec<u8>,
    auto: bool,
}

/// Where `org auto` blocks sit in passes 1 and 2, before they are placed: far above 64KB, so
/// no address in them looks like a direct page or a short offset.
const PROVISIONAL: i64 = 0x100000;

#[derive(Default)]
struct Asm {
    /// 1: symbols, 2: operand forms and sizes, 3: symbols at their final places,
    /// 4: output and checks
    pass: u8,
    pc: i64,
    blocks: Vec<Block>,
    /// the block being written (None: open one at `pc` on the next byte)
    cur: Option<usize>,
    /// `org auto` blocks seen in this pass
    autos: usize,
    /// the address of each `org auto` block (worked out after pass 1)
    placed: Vec<i64>,
    pools: Vec<(i64, i64)>,
    /// `output lo, hi`: only the blocks in this range are output
    output: Option<(i64, i64)>,
    symbols: HashMap<String, i64>,
    scope: String,
    /// bytes each statement made (checked to be equal in passes 2 and 4)
    sizes: Vec<i64>,
    /// the statement being assembled
    stmt: usize,
    /// the operand form chosen in pass 2 for each statement (6809 direct / extended,
    /// offset sizes), kept in later passes so nothing moves
    forms: HashMap<usize, u8>,
    /// set when an expression used a symbol not defined yet (pass 1)
    unresolved: Cell<bool>,
    /// `setdp`: the page addresses may use the direct mode in
    dp: Option<i64>,
    cpu: Cpu,
    /// `end` seen
    done: bool,
    /// include nesting
    depth: usize,
    /// open `if`s: (this side is assembled, the enclosing ones are)
    conds: Vec<(bool, bool)>,
}

#[derive(Clone, Debug)]
enum Op {
    /// B C D E H L (HL) A as 0..7
    R8(u8),
    /// (IX+d) / (IY+d): prefix and displacement
    Idx(u8, i64),
    /// BC DE HL SP as 0..3
    R16(u8),
    /// IX / IY: prefix
    Ireg(u8),
    Af,
    AfAlt,
    I,
    R,
    IndBc,
    IndDe,
    IndSp,
    IndC,
    Mem(i64),
    Imm(i64),
    /// NZ Z NC PO PE P M (C is R8(1))
    Cond(u8),
}

fn err<T>(msg: impl Into<String>) -> Result<T, String> {
    Err(msg.into())
}

impl Asm {
    fn run(&mut self, src: &str, include: &dyn Fn(&str) -> Result<String, String>) -> Result<(), String> {
        self.pc = 0;
        self.blocks.clear();
        self.cur = None;
        self.autos = 0;
        self.pools.clear();
        self.sizes.clear();
        self.stmt = 0;
        self.scope.clear();
        self.dp = None;
        self.cpu = Cpu::Z80;
        self.conds.clear();
        self.lines(src, include)?;
        self.done = false;
        if !self.conds.is_empty() {
            return err("if without endif");
        }
        Ok(())
    }

    fn lines(&mut self, src: &str, include: &dyn Fn(&str) -> Result<String, String>) -> Result<(), String> {
        for (n, line) in src.lines().enumerate() {
            let on = self.conds.last().is_none_or(|c| c.0 && c.1);
            let r = match (self.conditional(line), include_name(line)) {
                (Some(r), _) => r,
                _ if !on => Ok(()),
                (None, Some(name)) => self.include(&name, include),
                (None, None) => self.line(line),
            };
            if let Err(e) = r {
                // an error from an included file already names its line
                return Err(if e.starts_with('"') { e } else { format!("line {}: {}\n    {}", n + 1, e, line.trim()) });
            }
            if self.done {
                break;
            }
        }
        Ok(())
    }

    fn include(&mut self, name: &str, include: &dyn Fn(&str) -> Result<String, String>) -> Result<(), String> {
        if self.depth > 8 {
            return err("includes nested too deeply");
        }
        let text = include(name)?;
        self.depth += 1;
        let r = self.lines(&text, include);
        self.depth -= 1;
        r.map_err(|e| if e.starts_with('"') { e } else { format!("\"{}\" {}", name, e) })
    }

    /// `if` / `else` / `endif`: None for any other line.
    fn conditional(&mut self, line: &str) -> Option<Result<(), String>> {
        let t = strip_comment(line).trim();
        let (w, rest) = t.split_once(char::is_whitespace).unwrap_or((t, ""));
        let outer = self.conds.last().is_none_or(|c| c.0 && c.1);
        Some(match w.to_ascii_lowercase().as_str() {
            "if" => {
                let v = if outer { self.expr(rest) } else { Ok(0) };
                v.map(|v| self.conds.push((v != 0, outer)))
            }
            "else" => match self.conds.last_mut() {
                Some(c) => {
                    c.0 = !c.0;
                    Ok(())
                }
                None => err("else without if"),
            },
            "endif" => match self.conds.pop() {
                Some(_) => Ok(()),
                None => err("endif without if"),
            },
            _ => return None,
        })
    }

    fn is_final(&self) -> bool {
        self.pass == 4
    }

    /// The operand form for this statement: `want` in passes 1 and 2 (the biggest
    /// form, `max`, when an expression in it is not resolved yet), then the same.
    fn form(&mut self, want: u8, max: u8) -> u8 {
        if self.pass <= 2 {
            let f = if self.unresolved.get() { max } else { want };
            self.forms.insert(self.stmt, f);
            f
        } else {
            self.forms.get(&self.stmt).copied().unwrap_or(max)
        }
    }

    /// Put the `org auto` blocks of pass 2 into the pools: each in the first gap that
    /// holds it, in the source's order; if they do not all fit so, the biggest first,
    /// each in the smallest gap that holds it; failing that, gap by gap ([`Asm::fill`]).
    fn place(&mut self) -> Result<(), String> {
        let n = self.blocks.iter().filter(|b| b.auto).count();
        let order: Vec<usize> = (0..n).collect();
        match self.fit(&order, false) {
            Ok(p) => self.placed = p,
            Err(_) => {
                let lens: Vec<usize> = self.blocks.iter().filter(|b| b.auto).map(|b| b.bytes.len()).collect();
                let mut big = order;
                big.sort_by(|a, b| lens[*b].cmp(&lens[*a]));
                match self.fit(&big, true) {
                    Ok(p) => self.placed = p,
                    Err(e) => self.placed = self.fill().ok_or(e)?,
                }
            }
        }
        Ok(())
    }

    /// The gaps from the smallest up, each filled with the blocks not placed yet that
    /// leave the least of it free (the most bytes that fit, a subset sum); None if
    /// some are left over. Small gaps take the small blocks, and the big ones are left
    /// for the big gaps.
    fn fill(&self) -> Option<Vec<i64>> {
        let used: Vec<(i64, i64)> = self.blocks.iter().filter(|b| !b.auto && !b.bytes.is_empty()).map(|b| (b.start, b.start + b.bytes.len() as i64)).collect();
        let lens: Vec<usize> = self.blocks.iter().filter(|b| b.auto).map(|b| b.bytes.len()).collect();
        let mut placed = vec![self.pools.first().map_or(0, |p| p.0); lens.len()];
        let mut left: Vec<usize> = (0..lens.len()).filter(|&i| lens[i] > 0).collect();
        let mut gaps = self.gaps(&used);
        gaps.sort_by_key(|g| (g.1, g.0));
        for (at, size) in gaps {
            let size = size as usize;
            // from[s]: the block that first made s bytes reachable (usize::MAX: none)
            let mut from = vec![usize::MAX; size + 1];
            let mut reach = vec![false; size + 1];
            reach[0] = true;
            for &i in &left {
                let n = lens[i];
                if n > size {
                    continue;
                }
                for s in (n..=size).rev() {
                    if reach[s - n] && !reach[s] {
                        reach[s] = true;
                        from[s] = i;
                    }
                }
            }
            let mut s = (0..=size).rev().find(|&s| reach[s]).unwrap_or(0);
            let mut a = at;
            while s > 0 {
                let i = from[s];
                placed[i] = a;
                a += lens[i] as i64;
                s -= lens[i];
                left.retain(|&j| j != i);
            }
        }
        left.is_empty().then_some(placed)
    }

    /// Where the `org auto` blocks go, placed in this order (indices among them), each
    /// in the first gap or (`best`) the smallest one that holds it.
    fn fit(&self, order: &[usize], best: bool) -> Result<Vec<i64>, String> {
        let mut used: Vec<(i64, i64)> = self.blocks.iter().filter(|b| !b.auto && !b.bytes.is_empty()).map(|b| (b.start, b.start + b.bytes.len() as i64)).collect();
        let autos: Vec<&Block> = self.blocks.iter().filter(|b| b.auto).collect();
        let mut placed = vec![0; autos.len()];
        for (k, &i) in order.iter().enumerate() {
            let b = autos[i];
            let len = b.bytes.len() as i64;
            let mut at = None;
            if best && len > 0 {
                at = self.gaps(&used).into_iter().filter(|g| g.1 >= len).min_by_key(|g| (g.1, g.0)).map(|g| g.0);
            }
            'pools: for &(lo, hi) in &self.pools {
                if best && len > 0 {
                    break;
                }
                let mut a = lo;
                loop {
                    if a + len > hi + 1 {
                        break;
                    }
                    match used.iter().filter(|(s, e)| *s < a + len && *e > a).map(|(_, e)| *e).max() {
                        Some(e) => a = e,
                        None => {
                            at = Some(a);
                            break 'pools;
                        }
                    }
                }
            }
            let Some(a) = at else {
                let left: usize = order[k..].iter().map(|&j| autos[j].bytes.len()).sum();
                let mut big: Vec<&Block> = order[k..].iter().map(|&j| autos[j]).collect();
                big.sort_by(|a, b| b.bytes.len().cmp(&a.bytes.len()));
                let big: Vec<String> = big.iter().take(8).map(|b| format!("{} {}", self.block_name(b), b.bytes.len())).collect();
                return err(format!(
                    "no room in the pools for an org auto block of {} bytes at {} ({} bytes in it and the blocks still to place, the biggest {}; free: {})",
                    len,
                    self.block_name(b),
                    left,
                    big.join(", "),
                    self.free_text(&used)
                ));
            };
            if len > 0 {
                used.push((a, a + len));
            }
            placed[i] = a;
        }
        Ok(placed)
    }

    /// The first label of a block, or its provisional address.
    fn block_name(&self, b: &Block) -> String {
        let mut names: Vec<&String> = self.symbols.iter().filter(|(k, v)| **v == b.start && !k.contains('.')).map(|(k, _)| k).collect();
        names.sort();
        names.first().map(|n| n.to_string()).unwrap_or_else(|| format!("{:X}h", b.start))
    }

    /// The pools' gaps not in `used`: start, length.
    fn gaps(&self, used: &[(i64, i64)]) -> Vec<(i64, i64)> {
        let mut gaps = Vec::new();
        for &(lo, hi) in &self.pools {
            let mut u: Vec<(i64, i64)> = used.iter().filter(|(s, e)| *e > lo && *s <= hi).copied().collect();
            u.sort();
            let mut a = lo;
            for (s, e) in u {
                if s > a {
                    gaps.push((a, s - a));
                }
                a = a.max(e);
            }
            if hi + 1 > a {
                gaps.push((a, hi + 1 - a));
            }
        }
        gaps
    }

    /// The pools' gaps not in `used`, biggest first, and their total.
    fn free_text(&self, used: &[(i64, i64)]) -> String {
        let mut gaps: Vec<i64> = self.gaps(used).iter().map(|g| g.1).collect();
        let total: i64 = gaps.iter().sum();
        gaps.sort_by(|a, b| b.cmp(a));
        let list: Vec<String> = gaps.iter().take(8).map(|g| g.to_string()).collect();
        format!("{} bytes, the biggest gaps {}", total, list.join(", "))
    }

    /// The blocks as one image, gaps filled with FFh.
    fn link(&self) -> Result<(u16, Vec<u8>), String> {
        let mut bl: Vec<&Block> = self.blocks.iter().filter(|b| !b.bytes.is_empty()).collect();
        if let Some((lo, hi)) = self.output {
            for b in &bl {
                let e = b.start + b.bytes.len() as i64;
                if b.start < lo && e > lo || b.start <= hi && e > hi + 1 {
                    return err(format!("code at {:04X}h-{:X}h crosses the output range {:04X}h-{:04X}h", b.start, e - 1, lo, hi));
                }
            }
            bl.retain(|b| b.start >= lo && b.start <= hi);
        }
        bl.sort_by_key(|b| b.start);
        let Some(first) = bl.first() else { return Ok((0, vec![])) };
        let origin = first.start;
        let mut out: Vec<u8> = vec![];
        let mut end = origin;
        for b in bl {
            let e = b.start + b.bytes.len() as i64;
            if b.start < 0 || e > 0x10000 {
                return err(format!("code at {:04X}h-{:X}h is outside 0000h-FFFFh", b.start, e - 1));
            }
            if b.start < end {
                return err(format!("code at {:04X}h overlaps the code before it (up to {:04X}h)", b.start, end - 1));
            }
            out.resize((b.start - origin) as usize, 0xFF);
            out.extend_from_slice(&b.bytes);
            end = e;
        }
        Ok((origin as u16, out))
    }

    fn open_block(&mut self, auto: bool) {
        self.blocks.push(Block { start: self.pc, bytes: vec![], auto });
        self.cur = Some(self.blocks.len() - 1);
    }

    fn line(&mut self, line: &str) -> Result<(), String> {
        let line = strip_comment(line);
        let mut rest = line.trim();
        if rest.is_empty() || rest.starts_with('*') {
            return Ok(());
        }
        self.stmt = self.sizes.len();
        self.sizes.push(0);
        // label
        let mut label = None;
        if let Some(i) = rest.find(':') {
            let name = &rest[..i];
            if is_ident(name) {
                label = Some(self.qualify(name));
                rest = rest[i + 1..].trim();
            }
        }
        let (word, args) = match rest.find(|c: char| c.is_whitespace()) {
            Some(i) => (&rest[..i], rest[i..].trim()),
            None => (rest, ""),
        };
        // `name equ expr`
        if label.is_none() && !args.is_empty() {
            let (w2, a2) = match args.find(|c: char| c.is_whitespace()) {
                Some(i) => (&args[..i], args[i..].trim()),
                None => (args, ""),
            };
            if w2.eq_ignore_ascii_case("equ") && is_ident(word) {
                let name = self.qualify(word);
                let v = self.expr(a2)?;
                return self.define(&name, v, false);
            }
        }
        if word.eq_ignore_ascii_case("equ") {
            let name = label.ok_or("equ needs a name")?;
            let v = self.expr(args)?;
            return self.define(&name, v, false);
        }
        if let Some(l) = &label {
            self.define(l, self.pc, true)?;
            // an ordinary label opens a new scope for local ones
            if !l.contains('.') {
                self.scope = l.clone();
            }
        }
        if word.is_empty() {
            return Ok(());
        }
        self.statement(&word.to_ascii_lowercase(), args)
    }

    fn qualify(&self, name: &str) -> String {
        if name.starts_with('.') { format!("{}{}", self.scope, name) } else { name.to_string() }
    }

    fn define(&mut self, name: &str, v: i64, is_label: bool) -> Result<(), String> {
        if self.pass == 1 {
            if self.symbols.insert(name.to_string(), v).is_some() {
                return err(format!("'{}' defined twice", name));
            }
        } else if self.is_final() && is_label && self.symbols.get(name) != Some(&v) {
            return err(format!("label '{}' moved between passes", name));
        } else {
            self.symbols.insert(name.to_string(), v);
        }
        Ok(())
    }

    fn emit(&mut self, b: &[u8]) {
        if self.cur.is_none() {
            self.open_block(false);
        }
        let i = self.cur.unwrap();
        self.blocks[i].bytes.extend_from_slice(b);
        self.pc += b.len() as i64;
        self.sizes[self.stmt] += b.len() as i64;
    }

    fn statement(&mut self, w: &str, args: &str) -> Result<(), String> {
        let ops = split_args(args);
        match w {
            "org" if args.eq_ignore_ascii_case("auto") => {
                self.pc = if self.pass <= 2 { PROVISIONAL + self.autos as i64 * 0x10000 } else { self.placed[self.autos] };
                self.autos += 1;
                self.open_block(true);
                Ok(())
            }
            "org" => {
                self.pc = self.expr(args)?;
                self.cur = None;
                Ok(())
            }
            "output" => {
                if ops.len() != 2 {
                    return err("output needs lo, hi");
                }
                let lo = self.expr(&ops[0])?;
                let hi = self.expr(&ops[1])?;
                self.output = Some((lo, hi));
                Ok(())
            }
            "pool" => {
                if ops.len() != 2 {
                    return err("pool needs lo, hi");
                }
                let lo = self.expr(&ops[0])?;
                let hi = self.expr(&ops[1])?;
                self.pools.push((lo, hi));
                Ok(())
            }
            "cpu" => {
                self.cpu = match args.to_ascii_lowercase().as_str() {
                    "z80" => Cpu::Z80,
                    "6809" | "m6809" | "mc6809" => Cpu::M6809,
                    "8086" | "8088" | "80186" | "186" | "v30" | "x86" => Cpu::X86,
                    _ => return err(format!("unknown cpu '{}'", args)),
                };
                Ok(())
            }
            "setdp" => {
                let v = self.expr(args)?;
                self.dp = if v < 0 { None } else { Some(v & 0xFF) };
                Ok(())
            }
            "end" => {
                self.done = true;
                Ok(())
            }
            "db" | "defb" | "defm" | "fcb" | "fcc" => {
                let mut b = vec![];
                for o in &ops {
                    if let Some(s) = string_lit(o) {
                        b.extend(s.bytes());
                    } else {
                        b.push(self.byte(o)?);
                    }
                }
                self.emit(&b);
                Ok(())
            }
            "dw" | "defw" | "fdb" => {
                let mut b = vec![];
                for o in &ops {
                    let v = self.word(o)?;
                    if self.cpu == Cpu::M6809 {
                        b.extend_from_slice(&v.to_be_bytes());
                    } else {
                        b.extend_from_slice(&v.to_le_bytes());
                    }
                }
                self.emit(&b);
                Ok(())
            }
            "ds" | "defs" | "rmb" => {
                let n = self.expr(ops.first().ok_or("ds needs a count")?)?;
                if self.is_final() && n < 0 {
                    return err("negative ds");
                }
                let fill = match ops.get(1) {
                    Some(f) => self.byte(f)?,
                    None => 0,
                };
                self.emit(&vec![fill; n.max(0) as usize]);
                Ok(())
            }
            "assert" => {
                let v = self.expr(ops.first().ok_or("assert needs a condition")?)?;
                if self.is_final() && v == 0 {
                    let msg = ops.get(1).and_then(|m| string_lit(m)).unwrap_or_else(|| "assertion failed".into());
                    return err(msg);
                }
                Ok(())
            }
            _ if self.cpu == Cpu::M6809 => {
                let b = m6809::encode(self, w, args)?;
                self.emit(&b);
                Ok(())
            }
            _ if self.cpu == Cpu::X86 => {
                let b = x86::encode(self, w, args)?;
                self.emit(&b);
                Ok(())
            }
            _ => {
                let mut parsed = vec![];
                for o in &ops {
                    parsed.push(self.operand(o)?);
                }
                let b = self.encode(w, &parsed, &ops)?;
                self.emit(&b);
                Ok(())
            }
        }
    }

    fn byte(&mut self, s: &str) -> Result<u8, String> {
        let v = self.expr(s)?;
        if self.is_final() && !(-128..=255).contains(&v) {
            return err(format!("{} does not fit in a byte", v));
        }
        Ok(v as u8)
    }

    fn word(&mut self, s: &str) -> Result<u16, String> {
        let v = self.expr(s)?;
        if self.is_final() && !(-32768..=65535).contains(&v) {
            return err(format!("{} does not fit in a word", v));
        }
        Ok(v as u16)
    }

    fn expr(&mut self, s: &str) -> Result<i64, String> {
        let toks = tokenize(s)?;
        let mut p = Parser { toks: &toks, pos: 0, asm: self };
        let v = p.expr(0)?;
        if p.pos != toks.len() {
            return err(format!("unexpected '{}' in '{}'", toks[p.pos].text(), s));
        }
        Ok(v)
    }

    fn operand(&mut self, s: &str) -> Result<Op, String> {
        let l = s.to_ascii_lowercase();
        let r8 = ["b", "c", "d", "e", "h", "l", "(hl)", "a"];
        if let Some(i) = r8.iter().position(|r| *r == l) {
            return Ok(Op::R8(i as u8));
        }
        match l.as_str() {
            "bc" => return Ok(Op::R16(0)),
            "de" => return Ok(Op::R16(1)),
            "hl" => return Ok(Op::R16(2)),
            "sp" => return Ok(Op::R16(3)),
            "ix" => return Ok(Op::Ireg(0xDD)),
            "iy" => return Ok(Op::Ireg(0xFD)),
            "af" => return Ok(Op::Af),
            "af'" => return Ok(Op::AfAlt),
            "i" => return Ok(Op::I),
            "r" => return Ok(Op::R),
            "(bc)" => return Ok(Op::IndBc),
            "(de)" => return Ok(Op::IndDe),
            "(sp)" => return Ok(Op::IndSp),
            "(c)" => return Ok(Op::IndC),
            _ => {}
        }
        let conds = ["nz", "z", "nc", "", "po", "pe", "p", "m"];
        if let Some(i) = conds.iter().position(|c| !c.is_empty() && *c == l) {
            return Ok(Op::Cond(i as u8));
        }
        if let Some(inner) = enclosed(s) {
            let il = inner.trim().to_ascii_lowercase();
            for (name, pfx) in [("ix", 0xDD), ("iy", 0xFD)] {
                if il == name {
                    return Ok(Op::Idx(pfx, 0));
                }
                if il.starts_with(name) {
                    let rest = inner.trim()[2..].trim();
                    if rest.starts_with('+') || rest.starts_with('-') {
                        let d = self.expr(&format!("0{}", rest))?;
                        if self.is_final() && !(-128..=127).contains(&d) {
                            return err(format!("index offset {} out of range", d));
                        }
                        return Ok(Op::Idx(pfx, d));
                    }
                }
            }
            return Ok(Op::Mem(self.expr(inner)?));
        }
        Ok(Op::Imm(self.expr(s)?))
    }

    fn rel(&self, target: i64, len: i64) -> Result<u8, String> {
        let d = target - (self.pc + len);
        if self.is_final() && !(-128..=127).contains(&d) {
            return err(format!("relative jump out of range ({})", d));
        }
        Ok(d as u8)
    }

    fn encode(&mut self, w: &str, o: &[Op], raw: &[String]) -> Result<Vec<u8>, String> {
        use Op::*;
        let lo = |v: i64| v as u8;
        let hi = |v: i64| (v >> 8) as u8;
        let simple: &[(&str, &[u8])] = &[
            ("nop", &[0x00]),
            ("halt", &[0x76]),
            ("di", &[0xF3]),
            ("ei", &[0xFB]),
            ("exx", &[0xD9]),
            ("daa", &[0x27]),
            ("cpl", &[0x2F]),
            ("scf", &[0x37]),
            ("ccf", &[0x3F]),
            ("rlca", &[0x07]),
            ("rrca", &[0x0F]),
            ("rla", &[0x17]),
            ("rra", &[0x1F]),
            ("neg", &[0xED, 0x44]),
            ("reti", &[0xED, 0x4D]),
            ("retn", &[0xED, 0x45]),
            ("rld", &[0xED, 0x6F]),
            ("rrd", &[0xED, 0x67]),
            ("ldi", &[0xED, 0xA0]),
            ("ldir", &[0xED, 0xB0]),
            ("ldd", &[0xED, 0xA8]),
            ("lddr", &[0xED, 0xB8]),
            ("cpi", &[0xED, 0xA1]),
            ("cpir", &[0xED, 0xB1]),
            ("cpd", &[0xED, 0xA9]),
            ("cpdr", &[0xED, 0xB9]),
            ("ini", &[0xED, 0xA2]),
            ("inir", &[0xED, 0xB2]),
            ("ind", &[0xED, 0xAA]),
            ("indr", &[0xED, 0xBA]),
            ("outi", &[0xED, 0xA3]),
            ("otir", &[0xED, 0xB3]),
            ("outd", &[0xED, 0xAB]),
            ("otdr", &[0xED, 0xBB]),
        ];
        if let Some((_, b)) = simple.iter().find(|(n, _)| *n == w) {
            if !o.is_empty() {
                return err(format!("{} takes no operands", w));
            }
            return Ok(b.to_vec());
        }
        let alu = ["add", "adc", "sub", "sbc", "and", "xor", "or", "cp"];
        let rot = ["rlc", "rrc", "rl", "rr", "sla", "sra", "sll", "srl"];
        let bad = || err(format!("bad operands for {}: {}", w, raw.join(", ")));
        let b = match (w, o) {
            ("im", [Imm(m)]) => match m {
                0 => vec![0xED, 0x46],
                1 => vec![0xED, 0x56],
                2 => vec![0xED, 0x5E],
                _ => return bad(),
            },
            ("ld", [R8(d), R8(s)]) if !(*d == 6 && *s == 6) => vec![0x40 | d << 3 | s],
            ("ld", [R8(d), Idx(p, x)]) if *d != 6 => vec![*p, 0x46 | d << 3, lo(*x)],
            ("ld", [Idx(p, x), R8(s)]) if *s != 6 => vec![*p, 0x70 | s, lo(*x)],
            ("ld", [R8(d), Imm(n)]) => vec![0x06 | d << 3, self.chk8(*n)?],
            ("ld", [Idx(p, x), Imm(n)]) => vec![*p, 0x36, lo(*x), self.chk8(*n)?],
            ("ld", [R8(7), IndBc]) => vec![0x0A],
            ("ld", [R8(7), IndDe]) => vec![0x1A],
            ("ld", [R8(7), Mem(a)]) => vec![0x3A, lo(*a), hi(*a)],
            ("ld", [IndBc, R8(7)]) => vec![0x02],
            ("ld", [IndDe, R8(7)]) => vec![0x12],
            ("ld", [Mem(a), R8(7)]) => vec![0x32, lo(*a), hi(*a)],
            ("ld", [R8(7), I]) => vec![0xED, 0x57],
            ("ld", [R8(7), R]) => vec![0xED, 0x5F],
            ("ld", [I, R8(7)]) => vec![0xED, 0x47],
            ("ld", [R, R8(7)]) => vec![0xED, 0x4F],
            ("ld", [R16(r), Imm(n)]) => vec![0x01 | r << 4, lo(*n), hi(*n)],
            ("ld", [Ireg(p), Imm(n)]) => vec![*p, 0x21, lo(*n), hi(*n)],
            ("ld", [R16(2), Mem(a)]) => vec![0x2A, lo(*a), hi(*a)],
            ("ld", [R16(r), Mem(a)]) => vec![0xED, 0x4B | r << 4, lo(*a), hi(*a)],
            ("ld", [Ireg(p), Mem(a)]) => vec![*p, 0x2A, lo(*a), hi(*a)],
            ("ld", [Mem(a), R16(2)]) => vec![0x22, lo(*a), hi(*a)],
            ("ld", [Mem(a), R16(r)]) => vec![0xED, 0x43 | r << 4, lo(*a), hi(*a)],
            ("ld", [Mem(a), Ireg(p)]) => vec![*p, 0x22, lo(*a), hi(*a)],
            ("ld", [R16(3), R16(2)]) => vec![0xF9],
            ("ld", [R16(3), Ireg(p)]) => vec![*p, 0xF9],
            ("push", [R16(r)]) if *r < 3 => vec![0xC5 | r << 4],
            ("push", [Af]) => vec![0xF5],
            ("push", [Ireg(p)]) => vec![*p, 0xE5],
            ("pop", [R16(r)]) if *r < 3 => vec![0xC1 | r << 4],
            ("pop", [Af]) => vec![0xF1],
            ("pop", [Ireg(p)]) => vec![*p, 0xE1],
            ("ex", [R16(1), R16(2)]) => vec![0xEB],
            ("ex", [Af, AfAlt]) => vec![0x08],
            ("ex", [IndSp, R16(2)]) => vec![0xE3],
            ("ex", [IndSp, Ireg(p)]) => vec![*p, 0xE3],
            ("add", [R16(2), R16(r)]) => vec![0x09 | r << 4],
            ("adc", [R16(2), R16(r)]) => vec![0xED, 0x4A | r << 4],
            ("sbc", [R16(2), R16(r)]) => vec![0xED, 0x42 | r << 4],
            ("add", [Ireg(p), R16(r)]) if *r != 2 => vec![*p, 0x09 | r << 4],
            ("add", [Ireg(p), Ireg(q)]) if p == q => vec![*p, 0x29],
            (_, [R8(7), src]) if alu.contains(&w) && !matches!(src, R16(_)) => return self.encode(w, &[src.clone()], raw),
            (_, [R8(r)]) if alu.contains(&w) => vec![0x80 | (alu.iter().position(|x| *x == w).unwrap() as u8) << 3 | r],
            (_, [Imm(n)]) if alu.contains(&w) => vec![0xC6 | (alu.iter().position(|x| *x == w).unwrap() as u8) << 3, self.chk8(*n)?],
            (_, [Idx(p, x)]) if alu.contains(&w) => vec![*p, 0x86 | (alu.iter().position(|y| *y == w).unwrap() as u8) << 3, lo(*x)],
            ("inc", [R8(r)]) => vec![0x04 | r << 3],
            ("dec", [R8(r)]) => vec![0x05 | r << 3],
            ("inc", [R16(r)]) => vec![0x03 | r << 4],
            ("dec", [R16(r)]) => vec![0x0B | r << 4],
            ("inc", [Ireg(p)]) => vec![*p, 0x23],
            ("dec", [Ireg(p)]) => vec![*p, 0x2B],
            ("inc", [Idx(p, x)]) => vec![*p, 0x34, lo(*x)],
            ("dec", [Idx(p, x)]) => vec![*p, 0x35, lo(*x)],
            (_, [R8(r)]) if rot.contains(&w) => vec![0xCB, (rot.iter().position(|x| *x == w).unwrap() as u8) << 3 | r],
            (_, [Idx(p, x)]) if rot.contains(&w) => vec![*p, 0xCB, lo(*x), (rot.iter().position(|y| *y == w).unwrap() as u8) << 3 | 6],
            ("bit" | "res" | "set", [Imm(b), target]) => {
                if !(0..=7).contains(b) {
                    return err("bit number must be 0-7");
                }
                let base = match w {
                    "bit" => 0x40,
                    "res" => 0x80,
                    _ => 0xC0,
                } | (*b as u8) << 3;
                match target {
                    R8(r) => vec![0xCB, base | r],
                    Idx(p, x) => vec![*p, 0xCB, lo(*x), base | 6],
                    _ => return bad(),
                }
            }
            ("jp", [Imm(a)]) => vec![0xC3, lo(*a), hi(*a)],
            ("jp", [R8(6)]) => vec![0xE9],
            ("jp", [Idx(p, 0)]) => vec![*p, 0xE9],
            ("jp", [c, Imm(a)]) => vec![0xC2 | self.cond(c)? << 3, lo(*a), hi(*a)],
            ("call", [Imm(a)]) => vec![0xCD, lo(*a), hi(*a)],
            ("call", [c, Imm(a)]) => vec![0xC4 | self.cond(c)? << 3, lo(*a), hi(*a)],
            ("ret", []) => vec![0xC9],
            ("ret", [c]) => vec![0xC0 | self.cond(c)? << 3],
            ("jr", [Imm(a)]) => vec![0x18, self.rel(*a, 2)?],
            ("jr", [c, Imm(a)]) => {
                let cc = self.cond(c)?;
                if cc > 3 {
                    return err("jr takes only nz, z, nc, c");
                }
                vec![0x20 | cc << 3, self.rel(*a, 2)?]
            }
            ("djnz", [Imm(a)]) => vec![0x10, self.rel(*a, 2)?],
            ("rst", [Imm(p)]) if *p & !0x38 == 0 => vec![0xC7 | *p as u8],
            ("in", [R8(7), Mem(n)]) => vec![0xDB, self.chk8(*n)?],
            ("in", [R8(r), IndC]) if *r != 6 => vec![0xED, 0x40 | r << 3],
            ("out", [Mem(n), R8(7)]) => vec![0xD3, self.chk8(*n)?],
            ("out", [IndC, R8(r)]) if *r != 6 => vec![0xED, 0x41 | r << 3],
            _ => return bad(),
        };
        Ok(b)
    }

    fn cond(&self, c: &Op) -> Result<u8, String> {
        match c {
            Op::Cond(n) => Ok(*n),
            Op::R8(1) => Ok(3),
            _ => err("expected a condition"),
        }
    }

    fn chk8(&self, n: i64) -> Result<u8, String> {
        if self.is_final() && !(-128..=255).contains(&n) {
            return err(format!("{} does not fit in a byte", n));
        }
        Ok(n as u8)
    }
}

/// `include "file"`: the file's name.
fn include_name(line: &str) -> Option<String> {
    let t = strip_comment(line).trim();
    let (w, rest) = t.split_once(char::is_whitespace)?;
    if !w.eq_ignore_ascii_case("include") {
        return None;
    }
    string_lit(rest)
}

fn strip_comment(line: &str) -> &str {
    let mut quote = None;
    for (i, c) in line.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' => quote = Some('"'),
            // 'x' is a character; af' is a register
            None if c == '\'' && line[i + 1..].chars().nth(1) == Some('\'') => quote = Some('\''),
            None if c == ';' => return &line[..i],
            None => {}
        }
    }
    line
}

fn is_ident(s: &str) -> bool {
    let mut ch = s.chars();
    matches!(ch.next(), Some(c) if c.is_ascii_alphabetic() || c == '_' || c == '.') && ch.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
}

/// Split operands at top-level commas (not inside quotes or parentheses).
fn split_args(s: &str) -> Vec<String> {
    let mut out = vec![];
    if s.trim().is_empty() {
        return out;
    }
    let mut depth = 0;
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match quote {
            Some(q) => {
                cur.push(c);
                if c == q {
                    quote = None;
                }
            }
            None => match c {
                '"' => {
                    quote = Some('"');
                    cur.push(c);
                }
                '\'' if chars.get(i + 2) == Some(&'\'') => {
                    cur.push_str(&chars[i..i + 3].iter().collect::<String>());
                    i += 2;
                }
                '(' => {
                    depth += 1;
                    cur.push(c);
                }
                ')' => {
                    depth -= 1;
                    cur.push(c);
                }
                ',' if depth == 0 => out.push(std::mem::take(&mut cur).trim().to_string()),
                _ => cur.push(c),
            },
        }
        i += 1;
    }
    out.push(cur.trim().to_string());
    out
}

/// `(...)` wrapping the whole operand: its inside.
fn enclosed(s: &str) -> Option<&str> {
    let s = s.trim();
    if !s.starts_with('(') || !s.ends_with(')') {
        return None;
    }
    let mut depth = 0;
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 && i != s.len() - 1 {
                    return None;
                }
            }
            _ => {}
        }
    }
    Some(&s[1..s.len() - 1])
}

fn string_lit(s: &str) -> Option<String> {
    let s = s.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') { Some(s[1..s.len() - 1].to_string()) } else { None }
}

#[derive(Debug, Clone)]
enum Tok {
    Num(i64),
    Id(String),
    Here,
    Sym(&'static str),
}

impl Tok {
    fn text(&self) -> String {
        match self {
            Tok::Num(n) => n.to_string(),
            Tok::Id(s) => s.clone(),
            Tok::Here => "$".into(),
            Tok::Sym(s) => s.to_string(),
        }
    }
}

fn tokenize(s: &str) -> Result<Vec<Tok>, String> {
    let c: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut out = vec![];
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch == '\'' {
            if i + 2 < c.len() && c[i + 2] == '\'' {
                out.push(Tok::Num(c[i + 1] as i64));
                i += 3;
                continue;
            }
            return err(format!("bad character literal in '{}'", s));
        }
        // "c" in an expression: one character, as 'c' ("r"|80h)
        if ch == '"' && i + 2 < c.len() && c[i + 2] == '"' {
            out.push(Tok::Num(c[i + 1] as i64));
            i += 3;
            continue;
        }
        if ch == '$' {
            let j = i + 1;
            let mut k = j;
            while k < c.len() && c[k].is_ascii_hexdigit() {
                k += 1;
            }
            if k > j {
                let t: String = c[j..k].iter().collect();
                out.push(Tok::Num(i64::from_str_radix(&t, 16).map_err(|e| e.to_string())?));
            } else {
                out.push(Tok::Here);
            }
            i = k;
            continue;
        }
        if ch == '%' && i + 1 < c.len() && (c[i + 1] == '0' || c[i + 1] == '1') && out.last().is_none_or(|t| matches!(t, Tok::Sym(_))) {
            let mut k = i + 1;
            while k < c.len() && (c[k] == '0' || c[k] == '1' || c[k] == '_') {
                k += 1;
            }
            let t: String = c[i + 1..k].iter().filter(|x| **x != '_').collect();
            out.push(Tok::Num(i64::from_str_radix(&t, 2).map_err(|e| e.to_string())?));
            i = k;
            continue;
        }
        if ch.is_ascii_digit() {
            let mut k = i;
            while k < c.len() && (c[k].is_ascii_alphanumeric() || c[k] == '_') {
                k += 1;
            }
            let t: String = c[i..k].iter().filter(|x| **x != '_').collect::<String>().to_ascii_lowercase();
            let v = if let Some(h) = t.strip_prefix("0x") {
                i64::from_str_radix(h, 16)
            } else if let Some(h) = t.strip_suffix('h') {
                // before "0b": 0Bh is hexadecimal
                i64::from_str_radix(h, 16)
            } else if let Some(b) = t.strip_prefix("0b") {
                i64::from_str_radix(b, 2)
            } else {
                t.parse::<i64>()
            }
            .map_err(|_| format!("bad number '{}'", t))?;
            out.push(Tok::Num(v));
            i = k;
            continue;
        }
        if ch.is_ascii_alphabetic() || ch == '_' || ch == '.' {
            let mut k = i;
            while k < c.len() && (c[k].is_ascii_alphanumeric() || c[k] == '_' || c[k] == '.') {
                k += 1;
            }
            out.push(Tok::Id(c[i..k].iter().collect()));
            i = k;
            continue;
        }
        let two: String = c[i..(i + 2).min(c.len())].iter().collect();
        let sym = match two.as_str() {
            "<<" => Some("<<"),
            ">>" => Some(">>"),
            "==" => Some("=="),
            "!=" => Some("!="),
            "<=" => Some("<="),
            ">=" => Some(">="),
            _ => None,
        };
        if let Some(sy) = sym {
            out.push(Tok::Sym(sy));
            i += 2;
            continue;
        }
        let one = match ch {
            '+' => "+",
            '-' => "-",
            '*' => "*",
            '/' => "/",
            '%' => "%",
            '&' => "&",
            '|' => "|",
            '^' => "^",
            '~' => "~",
            '<' => "<",
            '>' => ">",
            '(' => "(",
            ')' => ")",
            _ => return err(format!("unexpected '{}' in '{}'", ch, s)),
        };
        out.push(Tok::Sym(one));
        i += 1;
    }
    Ok(out)
}

struct Parser<'a> {
    toks: &'a [Tok],
    pos: usize,
    asm: &'a Asm,
}

impl Parser<'_> {
    fn prec(op: &str) -> Option<u8> {
        Some(match op {
            "==" | "!=" | "<" | ">" | "<=" | ">=" => 1,
            "|" => 2,
            "^" => 3,
            "&" => 4,
            "<<" | ">>" => 5,
            "+" | "-" => 6,
            "*" | "/" | "%" => 7,
            _ => return None,
        })
    }

    fn expr(&mut self, min: u8) -> Result<i64, String> {
        let mut lhs = self.unary()?;
        while let Some(Tok::Sym(op)) = self.toks.get(self.pos) {
            let Some(p) = Self::prec(op) else { break };
            if p < min {
                break;
            }
            let op = *op;
            self.pos += 1;
            let rhs = self.expr(p + 1)?;
            lhs = match op {
                "==" => (lhs == rhs) as i64,
                "!=" => (lhs != rhs) as i64,
                "<" => (lhs < rhs) as i64,
                ">" => (lhs > rhs) as i64,
                "<=" => (lhs <= rhs) as i64,
                ">=" => (lhs >= rhs) as i64,
                "|" => lhs | rhs,
                "^" => lhs ^ rhs,
                "&" => lhs & rhs,
                "<<" => lhs << (rhs & 63),
                ">>" => lhs >> (rhs & 63),
                "+" => lhs + rhs,
                "-" => lhs - rhs,
                "*" => lhs * rhs,
                "/" | "%" if rhs == 0 => {
                    if !self.asm.is_final() {
                        0
                    } else {
                        return err("division by zero");
                    }
                }
                "/" => lhs / rhs,
                _ => lhs % rhs,
            };
        }
        Ok(lhs)
    }

    fn unary(&mut self) -> Result<i64, String> {
        let t = self.toks.get(self.pos).cloned().ok_or("expression expected")?;
        self.pos += 1;
        match t {
            Tok::Num(n) => Ok(n),
            Tok::Here => Ok(self.asm.pc),
            Tok::Sym("-") => Ok(-self.unary()?),
            Tok::Sym("+") => self.unary(),
            Tok::Sym("~") => Ok(!self.unary()?),
            Tok::Sym("(") => {
                let v = self.expr(0)?;
                self.close()?;
                Ok(v)
            }
            Tok::Id(name) => {
                let l = name.to_ascii_lowercase();
                if (l == "low" || l == "high") && matches!(self.toks.get(self.pos), Some(Tok::Sym("("))) {
                    self.pos += 1;
                    let v = self.expr(0)?;
                    self.close()?;
                    return Ok(if l == "low" { v & 0xFF } else { (v >> 8) & 0xFF });
                }
                let key = if name.starts_with('.') { format!("{}{}", self.asm.scope, name) } else { name.clone() };
                match self.asm.symbols.get(&key) {
                    Some(v) => Ok(*v),
                    None if self.asm.pass == 1 => {
                        self.asm.unresolved.set(true);
                        Ok(0)
                    }
                    None => err(format!("undefined symbol '{}'", key)),
                }
            }
            Tok::Sym(s) => err(format!("unexpected '{}'", s)),
        }
    }

    fn close(&mut self) -> Result<(), String> {
        match self.toks.get(self.pos) {
            Some(Tok::Sym(")")) => {
                self.pos += 1;
                Ok(())
            }
            _ => err("')' expected"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(src: &str) -> Vec<u8> {
        match assemble(src) {
            Ok(a) => a.bytes,
            Err(e) => panic!("{}", e),
        }
    }

    #[test]
    fn encodings() {
        let cases: &[(&str, &[u8])] = &[
            ("di", &[0xF3]),
            ("ld sp,0xC000", &[0x31, 0x00, 0xC0]),
            ("xor a", &[0xAF]),
            ("out (0e6h),a", &[0xD3, 0xE6]),
            ("im 1", &[0xED, 0x56]),
            ("ld a,3bh", &[0x3E, 0x3B]),
            ("ld de,0100h", &[0x11, 0x00, 0x01]),
            ("or a", &[0xB7]),
            ("sub l", &[0x95]),
            ("ld c,a", &[0x4F]),
            ("cp c", &[0xB9]),
            ("push bc", &[0xC5]),
            ("ld a,h", &[0x7C]),
            ("ld (de),a", &[0x12]),
            ("inc de", &[0x13]),
            ("dec c", &[0x0D]),
            ("pop hl", &[0xE1]),
            ("ex af,af'", &[0x08]),
            ("in a,(0FEh)", &[0xDB, 0xFE]),
            ("and 2", &[0xE6, 0x02]),
            ("ret", &[0xC9]),
            ("jp 0100h", &[0xC3, 0x00, 0x01]),
            ("ld (ix+5),a", &[0xDD, 0x77, 0x05]),
            ("ld b,(iy-2)", &[0xFD, 0x46, 0xFE]),
            ("ld (ix),12h", &[0xDD, 0x36, 0x00, 0x12]),
            ("bit 7,(hl)", &[0xCB, 0x7E]),
            ("set 3,(ix+1)", &[0xDD, 0xCB, 0x01, 0xDE]),
            ("srl a", &[0xCB, 0x3F]),
            ("ld hl,(1234h)", &[0x2A, 0x34, 0x12]),
            ("ld (1234h),de", &[0xED, 0x53, 0x34, 0x12]),
            ("ld a,(1234h)", &[0x3A, 0x34, 0x12]),
            ("ld a,(1+2)*3", &[0x3E, 0x09]),
            ("sbc hl,de", &[0xED, 0x52]),
            ("add hl,bc", &[0x09]),
            ("add ix,sp", &[0xDD, 0x39]),
            ("in e,(c)", &[0xED, 0x58]),
            ("out (c),a", &[0xED, 0x79]),
            ("ret nz", &[0xC0]),
            ("ret c", &[0xD8]),
            ("call m,0", &[0xFC, 0x00, 0x00]),
            ("jp (hl)", &[0xE9]),
            ("rst 38h", &[0xFF]),
            ("ldir", &[0xED, 0xB0]),
            ("cp (hl)", &[0xBE]),
            ("add a,(ix+3)", &[0xDD, 0x86, 0x03]),
            ("ld a,low(1234h)", &[0x3E, 0x34]),
            ("ld a,high(1234h)", &[0x3E, 0x12]),
            ("ld a,'A'", &[0x3E, 0x41]),
            ("ld a,%101", &[0x3E, 0x05]),
            ("ld a,$1F", &[0x3E, 0x1F]),
            ("ld a,0Bh", &[0x3E, 0x0B]),
            ("ld a,0b11", &[0x3E, 0x03]),
        ];
        for (src, want) in cases {
            assert_eq!(bytes(src), *want, "{}", src);
        }
    }

    #[test]
    fn labels_jumps_and_data() {
        let src = "
            org 0C000h
        start:  ld b,3
        .loop:  djnz .loop          ; local label
                jr nz,start
                jr next
        next:   db 1, \"AB\", 'c'   ; data
                dw next, $
        count   equ 4
                ds count, 0EEh
                assert $ == 0C014h, \"size\"
        ";
        let a = assemble(src).unwrap();
        assert_eq!(a.origin, 0xC000);
        assert_eq!(a.bytes, vec![0x06, 0x03, 0x10, 0xFE, 0x20, 0xFA, 0x18, 0x00, 0x01, 0x41, 0x42, 0x63, 0x08, 0xC0, 0x0C, 0xC0, 0xEE, 0xEE, 0xEE, 0xEE][..]);
        assert_eq!(a.symbols["start.loop"], 0xC002);
    }

    #[test]
    fn errors_name_the_line() {
        let e = assemble("nop\n jr far\nfar equ 1000h").err().unwrap();
        assert!(e.starts_with("line 2:"), "{}", e);
        assert!(assemble("ld a,undefined").is_err());
        assert!(assemble("ld (hl),(hl)").is_err());
        assert!(assemble(" assert 0, \"boom\"").err().unwrap().contains("boom"));
    }

    #[test]
    fn conditional_assembly() {
        let src = "
        a equ 1
            if a
            db 1
            if a == 2
            db 2
            else
            db 3
            endif
            else
            db 4
            endif
        ";
        assert_eq!(bytes(src), vec![1, 3]);
        assert!(assemble(" if 1
 nop").is_err());
    }

    #[test]
    fn org_pads_with_ff() {
        assert_eq!(bytes("org 10h\n nop\n org 13h\n nop"), vec![0x00, 0xFF, 0xFF, 0x00]);
    }

    #[test]
    fn auto_blocks_go_in_the_pools() {
        // in the source's order while they fit so
        let a = assemble(" pool 0C000h, 0C009h\n org 0C004h\n nop\n org auto\none: db 1, 2\n org auto\ntwo: db 3\n").unwrap();
        assert_eq!((a.symbols["one"], a.symbols["two"]), (0xC000, 0xC002));
        // else the biggest first, each in the smallest gap that holds it
        let a = assemble(" pool 0C000h, 0C009h\n org 0C004h\n nop\n org auto\none: nop\n org auto\ntwo: db 1, 2, 3, 4\n org auto\nthree: db 5, 6, 7, 8\n").unwrap();
        assert_eq!((a.symbols["two"], a.symbols["three"], a.symbols["one"]), (0xC000, 0xC005, 0xC009));
        assert_eq!(a.bytes, vec![1, 2, 3, 4, 0, 5, 6, 7, 8, 0]);
        // neither in order (3 and 4 leave 2 + 1 apart) nor biggest first (4 in the 5,
        // 3 in the 6, 2 in the 3 left): the gaps filled from the smallest, 2 + 3 in
        // the 5, 2 + 4 in the 6
        let a = assemble(" pool 0C000h, 0C00Bh\n org 0C006h\n nop\n org auto\nb: db 2, 2, 2\n org auto\na: db 1, 1, 1, 1\n org auto\nc: db 3, 3\n org auto\nd: db 4, 4\n").unwrap();
        assert_eq!(a.bytes, vec![4, 4, 1, 1, 1, 1, 0x00, 3, 3, 2, 2, 2]);
        let e = assemble(" pool 0C000h, 0C003h\n org auto\none: db 1, 2, 3\n org auto\ntwo: db 4, 5\n").err().unwrap();
        assert!(e.contains("no room") && e.contains("at two"), "{}", e);
    }

    #[test]
    fn output_keeps_one_range() {
        let a = assemble("org 10h\nx: nop\n org 2000h\n output 2000h, 20FFh\n dw x\n").unwrap();
        assert_eq!((a.origin, a.bytes.clone()), (0x2000, vec![0x10, 0x00]));
        assert!(assemble("org 1FFFh\n output 2000h, 20FFh\n dw 0\n").is_err());
    }
}

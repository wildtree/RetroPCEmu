//! Tiny expression language used throughout machine definitions.
//!
//! ```text
//!   clock8m ? 7987200 : 3993600
//!   (port31 & 6) == 0 && !port71[0]
//!   port32[1:0] * 0x2000
//! ```
//! Identifiers resolve to signals (latches, switches, lines, derived values) or to
//! context variables (`data`, `port`, `old`, `addr`). `x[n]` selects one bit, `x[h:l]`
//! a bit field. Compiled to stack bytecode; dependencies are recorded so the
//! framework re-evaluates only when an input signal changes.

use crate::signal::SigId;

pub const VAR_DATA: u8 = 0;
pub const VAR_PORT: u8 = 1;
pub const VAR_OLD: u8 = 2;
pub const VAR_ADDR: u8 = 3;
/// Per-evaluation context variables. I/O expressions use the first four slots
/// (`data`, `port`, `old`, `addr`); other contexts name their own (see `compile_vars`).
pub type Vars = [i64; 8];
pub const NO_VARS: Vars = [0; 8];
pub const IO_VARS: &[&str] = &["data", "port", "old", "addr"];

pub fn var_index(name: &str) -> Option<u8> {
    match name {
        "data" => Some(VAR_DATA),
        "port" => Some(VAR_PORT),
        "old" => Some(VAR_OLD),
        "addr" => Some(VAR_ADDR),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    Const(i64),
    Sig(SigId),
    Var(u8),
    Neg,
    Not,
    BitNot,
    Bool,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    And,
    Or,
    Xor,
    Shl,
    Shr,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Bit,      // x n -> (x>>n)&1
    BitRange, // x hi lo
    Min,
    Max,
    Jz(u32),
    Jmp(u32),
    JzPush0(u32),
    JnzPush1(u32),
}

#[derive(Clone, Debug)]
pub struct Expr {
    code: Vec<Op>,
    pub deps: Vec<SigId>,
    pub src: String,
}

impl Expr {
    pub fn constant(v: i64) -> Expr {
        Expr { code: vec![Op::Const(v)], deps: vec![], src: v.to_string() }
    }

    pub fn as_const(&self) -> Option<i64> {
        match self.code.as_slice() {
            [Op::Const(v)] => Some(*v),
            _ => None,
        }
    }

    #[inline]
    pub fn eval(&self, sig: &[u32], vars: &Vars) -> i64 {
        if let [Op::Const(v)] = self.code.as_slice() {
            return *v;
        }
        let mut st = [0i64; 32];
        let mut sp = 0usize;
        let mut pc = 0usize;
        let code = &self.code;
        macro_rules! pop {
            () => {{
                sp -= 1;
                st[sp]
            }};
        }
        macro_rules! bin {
            ($f:expr) => {{
                let b = pop!();
                let a = pop!();
                st[sp] = $f(a, b);
                sp += 1;
            }};
        }
        while pc < code.len() {
            let op = code[pc];
            pc += 1;
            match op {
                Op::Const(v) => {
                    st[sp] = v;
                    sp += 1
                }
                Op::Sig(s) => {
                    st[sp] = sig[s as usize] as i64;
                    sp += 1
                }
                Op::Var(v) => {
                    st[sp] = vars[v as usize];
                    sp += 1
                }
                Op::Neg => st[sp - 1] = st[sp - 1].wrapping_neg(),
                Op::Not => st[sp - 1] = (st[sp - 1] == 0) as i64,
                Op::BitNot => st[sp - 1] = !st[sp - 1],
                Op::Bool => st[sp - 1] = (st[sp - 1] != 0) as i64,
                Op::Add => bin!(|a: i64, b: i64| a.wrapping_add(b)),
                Op::Sub => bin!(|a: i64, b: i64| a.wrapping_sub(b)),
                Op::Mul => bin!(|a: i64, b: i64| a.wrapping_mul(b)),
                Op::Div => bin!(|a: i64, b: i64| if b == 0 { 0 } else { a.wrapping_div(b) }),
                Op::Mod => bin!(|a: i64, b: i64| if b == 0 { 0 } else { a.wrapping_rem(b) }),
                Op::And => bin!(|a: i64, b: i64| a & b),
                Op::Or => bin!(|a: i64, b: i64| a | b),
                Op::Xor => bin!(|a: i64, b: i64| a ^ b),
                Op::Shl => bin!(|a: i64, b: i64| if (0..64).contains(&b) { a << b } else { 0 }),
                Op::Shr => bin!(|a: i64, b: i64| if (0..64).contains(&b) { a >> b } else { 0 }),
                Op::Eq => bin!(|a, b| (a == b) as i64),
                Op::Ne => bin!(|a, b| (a != b) as i64),
                Op::Lt => bin!(|a, b| (a < b) as i64),
                Op::Le => bin!(|a, b| (a <= b) as i64),
                Op::Gt => bin!(|a, b| (a > b) as i64),
                Op::Ge => bin!(|a, b| (a >= b) as i64),
                Op::Min => bin!(|a: i64, b: i64| a.min(b)),
                Op::Max => bin!(|a: i64, b: i64| a.max(b)),
                Op::Bit => bin!(|a: i64, b: i64| if (0..64).contains(&b) { (a >> b) & 1 } else { 0 }),
                Op::BitRange => {
                    let lo = pop!();
                    let hi = pop!();
                    let x = pop!();
                    let (lo, hi) = if lo > hi { (hi, lo) } else { (lo, hi) };
                    let w = (hi - lo + 1).clamp(0, 63);
                    st[sp] = if (0..64).contains(&lo) { (x >> lo) & ((1i64 << w) - 1) } else { 0 };
                    sp += 1;
                }
                Op::Jz(t) => {
                    if pop!() == 0 {
                        pc = t as usize
                    }
                }
                Op::Jmp(t) => pc = t as usize,
                Op::JzPush0(t) => {
                    if pop!() == 0 {
                        st[sp] = 0;
                        sp += 1;
                        pc = t as usize
                    }
                }
                Op::JnzPush1(t) => {
                    if pop!() != 0 {
                        st[sp] = 1;
                        sp += 1;
                        pc = t as usize
                    }
                }
            }
        }
        if sp == 0 { 0 } else { st[sp - 1] }
    }
}

// ---------------------------------------------------------------- parser

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(i64),
    Ident(String),
    Op(&'static str),
}

fn tokenize(s: &str) -> Result<Vec<Tok>, String> {
    const OPS: [&str; 28] = [
        "<<", ">>", "<=", ">=", "==", "!=", "&&", "||", "+", "-", "*", "/", "%", "&", "|", "^",
        "~", "!", "<", ">", "?", ":", "(", ")", "[", "]", ",", "@",
    ];
    let b = s.as_bytes();
    let mut i = 0;
    let mut out = vec![];
    while i < b.len() {
        let c = b[i] as char;
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_digit() {
            let st = i;
            while i < b.len() && ((b[i] as char).is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let t: String = s[st..i].chars().filter(|&c| c != '_').collect();
            let v = if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                i64::from_str_radix(h, 16)
            } else if let Some(h) = t.strip_prefix("0b").or_else(|| t.strip_prefix("0B")) {
                i64::from_str_radix(h, 2)
            } else {
                t.parse::<i64>()
            }
            .map_err(|_| format!("bad number '{}'", &s[st..i]))?;
            out.push(Tok::Num(v));
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let st = i;
            while i < b.len() && ((b[i] as char).is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'.') {
                i += 1;
            }
            out.push(Tok::Ident(s[st..i].to_string()));
            continue;
        }
        let mut found = false;
        for op in OPS {
            if s[i..].starts_with(op) {
                out.push(Tok::Op(op));
                i += op.len();
                found = true;
                break;
            }
        }
        if !found {
            return Err(format!("unexpected character '{}'", c));
        }
    }
    Ok(out)
}

/// What an identifier refers to.
pub enum Resolved {
    Signal(SigId),
    Var(u8),
    Const(i64),
}

struct Parser<'a> {
    toks: Vec<Tok>,
    pos: usize,
    code: Vec<Op>,
    deps: Vec<SigId>,
    resolve: &'a mut dyn FnMut(&str) -> Option<Resolved>,
}

impl Parser<'_> {
    fn peek_op(&self) -> Option<&'static str> {
        match self.toks.get(self.pos) {
            Some(Tok::Op(o)) => Some(o),
            _ => None,
        }
    }
    fn eat(&mut self, op: &str) -> bool {
        if self.peek_op() == Some(op) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn expect(&mut self, op: &str) -> Result<(), String> {
        if self.eat(op) { Ok(()) } else { Err(format!("expected '{}'", op)) }
    }
    fn emit(&mut self, op: Op) -> usize {
        self.code.push(op);
        self.code.len() - 1
    }
    fn patch(&mut self, at: usize) {
        let t = self.code.len() as u32;
        match &mut self.code[at] {
            Op::Jz(x) | Op::Jmp(x) | Op::JzPush0(x) | Op::JnzPush1(x) => *x = t,
            _ => unreachable!(),
        }
    }

    fn ternary(&mut self) -> Result<(), String> {
        self.lor()?;
        if self.eat("?") {
            let jz = self.emit(Op::Jz(0));
            self.ternary()?;
            self.expect(":")?;
            let jmp = self.emit(Op::Jmp(0));
            self.patch(jz);
            self.ternary()?;
            self.patch(jmp);
        }
        Ok(())
    }
    fn lor(&mut self) -> Result<(), String> {
        self.land()?;
        while self.eat("||") {
            let j = self.emit(Op::JnzPush1(0));
            self.land()?;
            self.emit(Op::Bool);
            self.patch(j);
        }
        Ok(())
    }
    fn land(&mut self) -> Result<(), String> {
        self.binary(0)?;
        while self.eat("&&") {
            let j = self.emit(Op::JzPush0(0));
            self.binary(0)?;
            self.emit(Op::Bool);
            self.patch(j);
        }
        Ok(())
    }
    // precedence climbing for the C-like binary operators
    fn binary(&mut self, level: usize) -> Result<(), String> {
        const LEVELS: [&[(&str, Op)]; 8] = [
            &[("|", Op::Or)],
            &[("^", Op::Xor)],
            &[("&", Op::And)],
            &[("==", Op::Eq), ("!=", Op::Ne)],
            &[("<=", Op::Le), (">=", Op::Ge), ("<", Op::Lt), (">", Op::Gt)],
            &[("<<", Op::Shl), (">>", Op::Shr)],
            &[("+", Op::Add), ("-", Op::Sub)],
            &[("*", Op::Mul), ("/", Op::Div), ("%", Op::Mod)],
        ];
        if level == LEVELS.len() {
            return self.unary();
        }
        self.binary(level + 1)?;
        'outer: loop {
            for (s, op) in LEVELS[level] {
                if self.eat(s) {
                    self.binary(level + 1)?;
                    self.emit(*op);
                    continue 'outer;
                }
            }
            break;
        }
        Ok(())
    }
    fn unary(&mut self) -> Result<(), String> {
        if self.eat("-") {
            self.unary()?;
            self.emit(Op::Neg);
        } else if self.eat("!") {
            self.unary()?;
            self.emit(Op::Not);
        } else if self.eat("~") {
            self.unary()?;
            self.emit(Op::BitNot);
        } else {
            self.postfix()?;
        }
        Ok(())
    }
    fn postfix(&mut self) -> Result<(), String> {
        self.primary()?;
        while self.eat("[") {
            self.ternary()?;
            if self.eat(":") {
                self.ternary()?;
                self.expect("]")?;
                self.emit(Op::BitRange);
            } else {
                self.expect("]")?;
                self.emit(Op::Bit);
            }
        }
        Ok(())
    }
    fn primary(&mut self) -> Result<(), String> {
        match self.toks.get(self.pos).cloned() {
            Some(Tok::Num(v)) => {
                self.pos += 1;
                self.emit(Op::Const(v));
            }
            Some(Tok::Ident(name)) => {
                self.pos += 1;
                if self.eat("(") {
                    let mut argc = 0;
                    if !self.eat(")") {
                        loop {
                            self.ternary()?;
                            argc += 1;
                            if self.eat(")") {
                                break;
                            }
                            self.expect(",")?;
                        }
                    }
                    let op = match (name.as_str(), argc) {
                        ("min", 2) => Op::Min,
                        ("max", 2) => Op::Max,
                        ("bit", 2) => Op::Bit,
                        ("bits", 3) => Op::BitRange,
                        ("bool", 1) => Op::Bool,
                        _ => return Err(format!("unknown function {}/{}", name, argc)),
                    };
                    self.emit(op);
                } else {
                    match name.as_str() {
                        "true" => {
                            self.emit(Op::Const(1));
                        }
                        "false" => {
                            self.emit(Op::Const(0));
                        }
                        _ => match (self.resolve)(&name) {
                            Some(Resolved::Signal(s)) => {
                                if !self.deps.contains(&s) {
                                    self.deps.push(s);
                                }
                                self.emit(Op::Sig(s));
                            }
                            Some(Resolved::Var(v)) => {
                                self.emit(Op::Var(v));
                            }
                            Some(Resolved::Const(c)) => {
                                self.emit(Op::Const(c));
                            }
                            None => return Err(format!("unknown name '{}'", name)),
                        },
                    }
                }
            }
            Some(Tok::Op("(")) => {
                self.pos += 1;
                self.ternary()?;
                self.expect(")")?;
            }
            t => return Err(format!("unexpected token {:?}", t)),
        }
        Ok(())
    }
}

pub fn compile(src: &str, resolve: &mut dyn FnMut(&str) -> Option<Resolved>) -> Result<Expr, String> {
    let toks = tokenize(src).map_err(|e| format!("in expression \"{}\": {}", src, e))?;
    let mut p = Parser { toks, pos: 0, code: vec![], deps: vec![], resolve };
    p.ternary().map_err(|e| format!("in expression \"{}\": {}", src, e))?;
    if p.pos != p.toks.len() {
        return Err(format!("in expression \"{}\": trailing tokens", src));
    }
    let mut e = Expr { code: p.code, deps: p.deps, src: src.to_string() };
    // fold fully-constant expressions
    if e.deps.is_empty() && !e.code.iter().any(|o| matches!(o, Op::Var(_))) {
        let v = e.eval(&[], &NO_VARS);
        e.code = vec![Op::Const(v)];
    }
    Ok(e)
}

/// Compile with a list of context variable names (slot = position in `vars`) and a
/// signal resolver.
pub fn compile_vars(src: &str, vars: &[&str], signal: &mut dyn FnMut(&str) -> Option<SigId>) -> Result<Expr, String> {
    compile(src, &mut |n| {
        if let Some(i) = vars.iter().position(|v| *v == n) {
            return Some(Resolved::Var(i as u8));
        }
        signal(n).map(Resolved::Signal)
    })
}

/// Rewrite every identifier that names a signal (not a function, not a keyword, not one
/// of `keep`) through `f`. Used to namespace reusable sub-assemblies.
pub fn rename_identifiers(src: &str, keep: &[&str], f: &dyn Fn(&str) -> String) -> String {
    let b = src.as_bytes();
    let mut out = String::with_capacity(src.len() + 16);
    let mut i = 0;
    while i < b.len() {
        let c = b[i] as char;
        if c.is_ascii_digit() {
            // numbers (including 0x.. and suffix letters) are copied verbatim
            let st = i;
            while i < b.len() && ((b[i] as char).is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push_str(&src[st..i]);
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let st = i;
            while i < b.len() && ((b[i] as char).is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'.') {
                i += 1;
            }
            let id = &src[st..i];
            let mut j = i;
            while j < b.len() && (b[j] as char).is_whitespace() {
                j += 1;
            }
            let is_call = j < b.len() && b[j] == b'(';
            if is_call || keep.contains(&id) || id == "true" || id == "false" {
                out.push_str(id);
            } else {
                out.push_str(&f(id));
            }
            continue;
        }
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// True if the string is a bare identifier (a plain signal reference).
pub fn is_identifier(s: &str) -> bool {
    let s = s.trim();
    let mut ch = s.chars();
    matches!(ch.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && ch.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ev(s: &str, sig: &[u32]) -> i64 {
        let names = ["a", "b", "c"];
        let e = compile(s, &mut |n| {
            if let Some(v) = var_index(n) {
                return Some(Resolved::Var(v));
            }
            names.iter().position(|x| *x == n).map(|i| Resolved::Signal(i as u32))
        })
        .unwrap();
        e.eval(sig, &[0x5a, 0x31, 0, 0, 0, 0, 0, 0])
    }
    #[test]
    fn basics() {
        assert_eq!(ev("1 + 2 * 3", &[]), 7);
        assert_eq!(ev("(1 + 2) * 3", &[]), 9);
        assert_eq!(ev("0x10 | 0b11", &[]), 0x13);
        assert_eq!(ev("a ? 10 : 20", &[1]), 10);
        assert_eq!(ev("a ? 10 : 20", &[0]), 20);
        assert_eq!(ev("a[2]", &[4]), 1);
        assert_eq!(ev("a[3:1]", &[0b1010]), 0b101);
        assert_eq!(ev("(a & 6) == 0 && !b[0]", &[0x01, 0xFE]), 1);
        assert_eq!(ev("(a & 6) == 0 && !b[0]", &[0x02, 0xFE]), 0);
        assert_eq!(ev("a || b", &[0, 5]), 1);
        assert_eq!(ev("data & 0x0F", &[]), 0x0a);
        assert_eq!(ev("port - 0x30", &[]), 1);
        assert_eq!(ev("1 << 4 | 1", &[]), 17);
        assert_eq!(ev("a ? b ? 1 : 2 : 3", &[1, 0]), 2);
        assert_eq!(ev("-1 & 0xFF", &[]), 255);
        assert_eq!(ev("~a & 0xFF", &[0x0F]), 0xF0);
        assert_eq!(ev("max(a, 3)", &[7]), 7);
    }
    #[test]
    fn rename() {
        let r = rename_identifiers("(a & 6) == 0 && min(b, data) + 0x1F", &["data"], &|n| format!("m.{}", n));
        assert_eq!(r, "(m.a & 6) == 0 && min(m.b, data) + 0x1F");
    }
}

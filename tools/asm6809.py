#!/usr/bin/env python3
"""A small two-pass MC6809 assembler for Motorola-style sources (such as XM7's
compatible ROM sources, written for X6809).

    python asm6809.py source.src -o out.bin [-D NAME=VALUE ...] [--from E000 --to FFFF]
                      [--encoding cp932] [--list out.lst]

Supported: labels in column 1, EQU / SET, ORG, FCB, FDB, FCC, RMB, SETDP, IF / ELSE /
ENDIF, END, comments after ';' (or a '*' line); every 6809 instruction and addressing
mode. '<' forces direct / 8-bit offsets, '>' extended / 16-bit. An operand whose value
is not known in the first pass gets the long form, and every size chosen in the first
pass is kept, as X6809 does. Unwritten bytes in the output are 00h.
"""
import argparse
import re
import sys

# ---------------------------------------------------------------- opcode tables

# general ops: (immediate / base opcode, 16-bit immediate, prefix, has immediate)
GEN = {}
for i, m in enumerate(["SUBA", "CMPA", "SBCA", None, "ANDA", "BITA", "LDA", "STA",
                       "EORA", "ADCA", "ORA", "ADDA"]):
    if m:
        GEN[m] = (0x80 + i, False, 0, m not in ("STA",))
for i, m in enumerate(["SUBB", "CMPB", "SBCB", "ADDD", "ANDB", "BITB", "LDB", "STB",
                       "EORB", "ADCB", "ORB", "ADDB", "LDD", "STD", "LDU", "STU"]):
    GEN[m] = (0xC0 + i, m in ("ADDD", "LDD", "LDU"), 0, m not in ("STB", "STD", "STU"))
GEN["SUBD"] = (0x83, True, 0, True)
GEN["CMPX"] = (0x8C, True, 0, True)
GEN["JSR"] = (0x8D, False, 0, False)
GEN["LDX"] = (0x8E, True, 0, True)
GEN["STX"] = (0x8F, False, 0, False)
GEN["CMPD"] = (0x83, True, 0x10, True)
GEN["CMPY"] = (0x8C, True, 0x10, True)
GEN["LDY"] = (0x8E, True, 0x10, True)
GEN["STY"] = (0x8F, False, 0x10, False)
GEN["LDS"] = (0xCE, True, 0x10, True)
GEN["STS"] = (0xCF, False, 0x10, False)
GEN["CMPU"] = (0x83, True, 0x11, True)
GEN["CMPS"] = (0x8C, True, 0x11, True)

# read-modify-write memory ops: direct 0x, indexed 6x, extended 7x
MEM = {"NEG": 0x0, "COM": 0x3, "LSR": 0x4, "ROR": 0x6, "ASR": 0x7, "ASL": 0x8, "LSL": 0x8,
       "ROL": 0x9, "DEC": 0xA, "INC": 0xC, "TST": 0xD, "JMP": 0xE, "CLR": 0xF}

INH = {"NOP": [0x12], "SYNC": [0x13], "DAA": [0x19], "SEX": [0x1D], "RTS": [0x39],
       "ABX": [0x3A], "RTI": [0x3B], "MUL": [0x3D], "SWI": [0x3F], "SWI2": [0x10, 0x3F],
       "SWI3": [0x11, 0x3F]}
for name, off in MEM.items():
    if name in ("JMP",):
        continue
    INH[name + "A"] = [0x40 + off]
    INH[name + "B"] = [0x50 + off]

IMM8 = {"ORCC": 0x1A, "ANDCC": 0x1C, "CWAI": 0x3C}
LEA = {"LEAX": 0x30, "LEAY": 0x31, "LEAS": 0x32, "LEAU": 0x33}
STACK = {"PSHS": 0x34, "PULS": 0x35, "PSHU": 0x36, "PULU": 0x37}
TFR = {"EXG": 0x1E, "TFR": 0x1F}

BR = {"BRA": 0x20, "BRN": 0x21, "BHI": 0x22, "BLS": 0x23, "BCC": 0x24, "BHS": 0x24,
      "BCS": 0x25, "BLO": 0x25, "BNE": 0x26, "BEQ": 0x27, "BVC": 0x28, "BVS": 0x29,
      "BPL": 0x2A, "BMI": 0x2B, "BGE": 0x2C, "BLT": 0x2D, "BGT": 0x2E, "BLE": 0x2F,
      "BSR": 0x8D}
LBR = {"LBRA": [0x16], "LBSR": [0x17]}
for name, op in BR.items():
    if name not in ("BRA", "BSR"):
        LBR["L" + name] = [0x10, op]

REG8 = {"D": 0, "X": 1, "Y": 2, "U": 3, "S": 4, "PC": 5, "A": 8, "B": 9, "CC": 10, "CCR": 10,
        "DP": 11, "DPR": 11}
IDXREG = {"X": 0x00, "Y": 0x20, "U": 0x40, "S": 0x60}
PSHBIT = {"CC": 0x01, "CCR": 0x01, "A": 0x02, "B": 0x04, "D": 0x06, "DP": 0x08, "DPR": 0x08,
          "X": 0x10, "Y": 0x20, "PC": 0x80}


class AsmError(Exception):
    pass


class Undefined(Exception):
    pass


# ---------------------------------------------------------------- expressions

TOKEN = re.compile(r"\s*(\$[0-9A-Fa-f]+|%[01]+|[0-9][0-9A-Fa-f]*[Hh]\b|[0-9]+|'.'?|"
                   r"[A-Za-z_.?@][A-Za-z0-9_.?@$]*|<<|>>|<=|>=|<>|!=|==|[-+*/()&|^~<>=!])")


class Expr:
    def __init__(self, asm, text):
        self.asm = asm
        self.toks = []
        pos = 0
        text = text.strip()
        while pos < len(text):
            m = TOKEN.match(text, pos)
            if not m or m.end() == pos:
                raise AsmError("bad expression: " + text)
            self.toks.append(m.group(1))
            pos = m.end()
        self.i = 0

    def peek(self):
        return self.toks[self.i] if self.i < len(self.toks) else None

    def take(self):
        t = self.peek()
        self.i += 1
        return t

    def value(self):
        v = self.cmp()
        if self.peek() is not None:
            raise AsmError("junk in expression: " + " ".join(self.toks))
        return v

    def cmp(self):
        v = self.orx()
        while self.peek() in ("=", "==", "<>", "!=", "<", ">", "<=", ">="):
            op = self.take()
            r = self.orx()
            v = int({"=": v == r, "==": v == r, "<>": v != r, "!=": v != r, "<": v < r,
                     ">": v > r, "<=": v <= r, ">=": v >= r}[op])
        return v

    def orx(self):
        v = self.andx()
        while self.peek() in ("|", "^"):
            op = self.take()
            r = self.andx()
            v = v | r if op == "|" else v ^ r
        return v

    def andx(self):
        v = self.shift()
        while self.peek() == "&":
            self.take()
            v &= self.shift()
        return v

    def shift(self):
        v = self.add()
        while self.peek() in ("<<", ">>"):
            op = self.take()
            r = self.add()
            v = v << r if op == "<<" else v >> r
        return v

    def add(self):
        v = self.mul()
        while self.peek() in ("+", "-"):
            op = self.take()
            r = self.mul()
            v = v + r if op == "+" else v - r
        return v

    def mul(self):
        v = self.unary()
        while self.peek() in ("*", "/"):
            op = self.take()
            r = self.unary()
            v = v * r if op == "*" else int(v / r)
        return v

    def unary(self):
        t = self.peek()
        if t == "-":
            self.take()
            return -self.unary()
        if t == "+":
            self.take()
            return self.unary()
        if t in ("~", "!"):
            self.take()
            return ~self.unary()
        return self.atom()

    def atom(self):
        t = self.take()
        if t is None:
            raise AsmError("missing operand")
        if t == "(":
            v = self.cmp()
            if self.take() != ")":
                raise AsmError("missing )")
            return v
        if t == "*":
            return self.asm.pc
        if t.startswith("$"):
            return int(t[1:], 16)
        if t.startswith("%"):
            return int(t[1:], 2)
        if t.startswith("'"):
            return ord(t[1])
        if t[0].isdigit():
            if t[-1] in "Hh" and not t.isdigit():
                return int(t[:-1], 16)
            return int(t, 10)
        return self.asm.lookup(t)


# ---------------------------------------------------------------- assembler

class Asm:
    def __init__(self, defines):
        self.defines = dict(defines)
        self.symbols = {}
        self.mem = {}
        self.forms = {}       # (line index) -> size decisions from pass 1
        self.listing = []

    def lookup(self, name):
        u = name.upper()
        if u in self.defines:
            return self.defines[u]
        if u in self.symbols:
            return self.symbols[u]
        if self.pass_no == 1:
            raise Undefined(name)
        raise AsmError("undefined symbol: " + name)

    def eval(self, text):
        return Expr(self, text).value()

    def try_eval(self, text):
        """(value, known) - in pass 1 an undefined symbol gives (0, False)."""
        try:
            return self.eval(text), True
        except Undefined:
            return 0, False

    def define(self, name, value):
        u = name.upper()
        if self.pass_no == 1 and u in self.symbols and self.symbols[u] != value:
            raise AsmError("symbol defined twice: " + name)
        self.symbols[u] = value

    def emit(self, data):
        for b in data:
            if self.pass_no == 2:
                self.mem[self.pc & 0xFFFF] = b & 0xFF
            self.pc += 1

    # -- operand helpers

    def form(self, key, default):
        """The size decision for this line: made in pass 1, kept in pass 2."""
        if self.pass_no == 1:
            self.forms[key] = default
            return default
        return self.forms[key]

    def split_force(self, text):
        text = text.strip()
        if text.startswith("<"):
            return "<", text[1:]
        if text.startswith(">"):
            return ">", text[1:]
        return "", text

    def indexed(self, operand, key):
        """Postbyte and extra bytes for an indexed operand (without brackets)."""
        ind = 0
        op = operand.strip()
        if op.startswith("[") and op.endswith("]"):
            ind = 0x10
            op = op[1:-1].strip()
        if "," not in op:
            # extended indirect [addr]
            if not ind:
                raise AsmError("not an indexed operand: " + operand)
            v = self.eval(op) if self.pass_no == 2 else self.try_eval(op)[0]
            return [0x9F, (v >> 8) & 0xFF, v & 0xFF]
        off, reg = op.rsplit(",", 1)
        off = off.strip()
        reg = reg.strip().upper()
        if reg.startswith("--") or reg.startswith("-") or reg.endswith("+"):
            if off:
                raise AsmError("offset with auto increment: " + operand)
            if reg.startswith("--"):
                return [0x83 | IDXREG[reg[2:]] | ind]
            if reg.startswith("-"):
                return [0x82 | IDXREG[reg[1:]]]
            if reg.endswith("++"):
                return [0x81 | IDXREG[reg[:-2]] | ind]
            return [0x80 | IDXREG[reg[:-1]]]
        if reg in ("PC", "PCR"):
            force, expr = self.split_force(off)
            v, known = self.try_eval(expr) if self.pass_no == 1 else (self.eval(expr), True)
            if reg == "PCR":
                # offset relative to the end of the instruction: sized below
                size = self.form(key, 8 if (force == "<" or (known and force != ">" and
                                 -128 <= v - (self.pc + self.ins_len + 2) <= 127)) else 16)
                end = self.pc + self.ins_len + (2 if size == 8 else 3)
                d = v - end
            else:
                size = self.form(key, 8 if (force == "<" or (known and force != ">" and
                                 -128 <= v <= 127)) else 16)
                d = v
            if size == 8:
                if self.pass_no == 2 and not -128 <= d <= 127:
                    raise AsmError("PC offset out of range: " + operand)
                return [0x8C | ind, d & 0xFF]
            return [0x8D | ind, (d >> 8) & 0xFF, d & 0xFF]
        r = IDXREG[reg]
        u = off.upper()
        if u == "":
            return [0x84 | r | ind]
        if u == "A":
            return [0x86 | r | ind]
        if u == "B":
            return [0x85 | r | ind]
        if u == "D":
            return [0x8B | r | ind]
        force, expr = self.split_force(off)
        v, known = self.try_eval(expr) if self.pass_no == 1 else (self.eval(expr), True)
        if force == "<":
            default = 5 if (known and -16 <= v <= 15 and not ind) else 8
        elif force == ">":
            default = 16
        elif not known:
            default = 16
        elif v == 0 and not ind:
            default = 0
        elif -16 <= v <= 15 and not ind:
            default = 5
        elif -128 <= v <= 127:
            default = 8
        else:
            default = 16
        size = self.form(key, default)
        if size == 0:
            if self.pass_no == 2 and v != 0:
                raise AsmError("offset changed: " + operand)
            return [0x84 | r | ind]
        if size == 5:
            return [r | (v & 0x1F)]
        if size == 8:
            if self.pass_no == 2 and not -128 <= v <= 127:
                raise AsmError("offset out of range: " + operand)
            return [0x88 | r | ind, v & 0xFF]
        return [0x89 | r | ind, (v >> 8) & 0xFF, v & 0xFF]

    def is_indexed(self, op):
        op = op.strip()
        return op.startswith("[") or "," in op

    def addr_mode(self, operand, key):
        """('dir' | 'ext', value) for a plain address operand."""
        force, expr = self.split_force(operand)
        v, known = self.try_eval(expr) if self.pass_no == 1 else (self.eval(expr), True)
        if force == "<":
            mode = "dir"
        elif force == ">":
            mode = "ext"
        elif known and self.dp is not None and (v >> 8) & 0xFF == self.dp:
            mode = "dir"
        else:
            mode = "ext"
        mode = self.form(key, mode)
        return mode, v

    # -- one statement

    def instruction(self, mn, operand, key):
        if mn in INH:
            self.emit(INH[mn])
            return
        if mn in IMM8:
            if not operand.startswith("#"):
                raise AsmError(mn + " needs #")
            self.emit([IMM8[mn], self.eval_or0(operand[1:])])
            return
        if mn in TFR:
            a, b = [x.strip().upper() for x in operand.split(",")]
            self.emit([TFR[mn], (REG8[a] << 4) | REG8[b]])
            return
        if mn in STACK:
            bits = 0
            other = "U" if mn in ("PSHS", "PULS") else "S"
            for r in operand.split(","):
                r = r.strip().upper()
                if r == other:
                    bits |= 0x40
                elif r in PSHBIT:
                    bits |= PSHBIT[r]
                elif r:
                    raise AsmError("bad register: " + r)
            self.emit([STACK[mn], bits])
            return
        if mn in BR:
            v = self.eval_or0(operand, self.pc + 2)
            d = v - (self.pc + 2)
            if self.pass_no == 2 and not -128 <= d <= 127:
                raise AsmError("branch out of range: " + operand)
            self.emit([BR[mn], d & 0xFF])
            return
        if mn in LBR:
            op = LBR[mn]
            v = self.eval_or0(operand, self.pc)
            d = v - (self.pc + len(op) + 2)
            self.emit(op + [(d >> 8) & 0xFF, d & 0xFF])
            return
        if mn in LEA:
            self.ins_len = 1
            self.emit([LEA[mn]] + self.indexed(operand, key))
            return
        if mn in MEM:
            base = MEM[mn]
            if self.is_indexed(operand):
                self.ins_len = 1
                self.emit([0x60 + base] + self.indexed(operand, key))
                return
            mode, v = self.addr_mode(operand, key)
            if mode == "dir":
                self.emit([base, v & 0xFF])
            else:
                self.emit([0x70 + base, (v >> 8) & 0xFF, v & 0xFF])
            return
        if mn in GEN:
            op, wide, pre, has_imm = GEN[mn]
            pfx = [pre] if pre else []
            if operand.startswith("#"):
                if not has_imm:
                    raise AsmError(mn + " has no immediate mode")
                v = self.eval_or0(operand[1:])
                self.emit(pfx + [op] + ([(v >> 8) & 0xFF, v & 0xFF] if wide else [v & 0xFF]))
                return
            if self.is_indexed(operand):
                self.ins_len = len(pfx) + 1
                self.emit(pfx + [op + 0x20] + self.indexed(operand, key))
                return
            mode, v = self.addr_mode(operand, key)
            if mode == "dir":
                self.emit(pfx + [op + 0x10, v & 0xFF])
            else:
                self.emit(pfx + [op + 0x30, (v >> 8) & 0xFF, v & 0xFF])
            return
        raise AsmError("unknown instruction: " + mn)

    def eval_or0(self, text, default=0):
        if self.pass_no == 1:
            v, known = self.try_eval(text)
            return v if known else default
        return self.eval(text)

    # -- source lines

    def split_operands(self, text):
        """Comma separated items, keeping quoted strings whole."""
        out, cur, q = [], "", None
        for ch in text:
            if q:
                cur += ch
                if ch == q:
                    q = None
            elif ch in "'\"":
                q = ch
                cur += ch
            elif ch == ",":
                out.append(cur)
                cur = ""
            else:
                cur += ch
        out.append(cur)
        return [x.strip() for x in out]

    def parse(self, raw):
        """(label, mnemonic, operand) from one source line."""
        line = raw.rstrip("\r\n").replace("\x85", "")
        if not line.strip() or line.lstrip().startswith(";") or line.startswith("*"):
            return None, None, ""
        label = None
        rest = line
        if line[0] not in " \t":
            m = re.match(r"([^\s:;]+):?", line)
            label = m.group(1)
            rest = line[m.end():]
        rest = rest.strip()
        if not rest or rest.startswith(";"):
            return label, None, ""
        m = re.match(r"(\S+)\s*", rest)
        mn = m.group(1).upper()
        rest = rest[m.end():]
        if mn in ("FCC",) and rest:
            d = rest[0]
            end = rest.find(d, 1)
            operand = rest[:end + 1] if end > 0 else rest
        else:
            # the operand ends at white space, unless it is inside quotes
            operand, q = "", None
            for ch in rest:
                if q:
                    operand += ch
                    if ch == q:
                        q = None
                    continue
                if ch in " \t;":
                    break
                if ch == "'" and (operand.endswith("#") or operand == "" or operand.endswith(",")):
                    q = None
                    operand += ch
                    continue
                operand += ch
        return label, mn, operand.strip()

    def run_pass(self, lines, pass_no):
        self.pass_no = pass_no
        self.pc = 0
        self.dp = None
        cond = []          # stack of (active, taken)
        self.entry = None
        for idx, (fname, lineno, raw) in enumerate(lines):
            try:
                label, mn, operand = self.parse(raw)
                active = all(c[0] for c in cond)
                if mn in ("IF", "IFNE", "IFEQ"):
                    v = self.eval(operand) if active else 0
                    t = bool(v) if mn != "IFEQ" else not v
                    cond.append([active and t, t])
                    continue
                if mn == "ELSE":
                    c = cond[-1]
                    outer = all(x[0] for x in cond[:-1])
                    c[0] = outer and not c[1]
                    continue
                if mn in ("ENDIF", "ENDC"):
                    cond.pop()
                    continue
                if not active:
                    continue
                start = self.pc
                if mn in ("EQU", "SET", "="):
                    v = self.eval(operand) if pass_no == 2 else self.try_eval(operand)[0]
                    if label:
                        self.symbols[label.upper()] = v
                    self.list(pass_no, v, [], raw)
                    continue
                if label:
                    self.define(label, self.pc)
                if mn is None:
                    continue
                self.ins_len = 0
                if mn == "ORG":
                    self.pc = self.eval(operand)
                elif mn == "SETDP":
                    self.dp = self.eval(operand) & 0xFF if operand else None
                    if self.dp is not None and self.dp > 0xFF:
                        self.dp >>= 8
                elif mn in ("FCB", "FCC", "FDB", "RMB", "DB", "DW", "DS"):
                    self.data(mn, operand)
                elif mn == "END":
                    if operand:
                        self.entry = self.eval_or0(operand)
                    break
                elif mn in ("OPT", "NAM", "TTL", "PAGE", "SPC", "LIST", "NOLIST"):
                    pass
                else:
                    self.instruction(mn, operand, idx)
                if pass_no == 2:
                    self.list(pass_no, start, [self.mem.get(a & 0xFFFF, 0) for a in range(start, self.pc)]
                              if mn not in ("RMB", "DS", "ORG") else [], raw)
            except AsmError as e:
                raise AsmError("%s:%d: %s\n    %s" % (fname, lineno, e, raw.rstrip()))
        if cond:
            raise AsmError("IF without ENDIF")

    def data(self, mn, operand):
        if mn in ("RMB", "DS"):
            self.pc += self.eval(operand)
            return
        if mn == "FCC":
            d = operand[0]
            text = operand[1:operand.rfind(d)] if operand.rfind(d) > 0 else operand[1:]
            self.emit(list(text.encode("cp932")))
            return
        for item in self.split_operands(operand):
            if mn in ("FCB", "DB") and len(item) >= 2 and item[0] in "\"'" and item[-1] == item[0] and len(item) != 3:
                self.emit(list(item[1:-1].encode("cp932")))
                continue
            v = self.eval_or0(item)
            if mn in ("FDB", "DW"):
                self.emit([(v >> 8) & 0xFF, v & 0xFF])
            else:
                self.emit([v & 0xFF])

    def list(self, pass_no, addr, data, raw):
        if pass_no == 2:
            hexs = " ".join("%02X" % b for b in data[:6])
            self.listing.append("%04X  %-18s %s" % (addr & 0xFFFF, hexs, raw.rstrip("\r\n")))

    def assemble(self, lines):
        self.run_pass(lines, 1)
        self.run_pass(lines, 2)


def read_lines(path, encoding):
    with open(path, "rb") as f:
        text = f.read().decode(encoding, errors="replace")
    return [(path, i + 1, l) for i, l in enumerate(text.replace("\r\n", "\n").split("\n"))]


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("source")
    ap.add_argument("-o", "--output", required=True)
    ap.add_argument("-D", "--define", action="append", default=[])
    ap.add_argument("--from", dest="start", default="0000")
    ap.add_argument("--to", dest="end", default="FFFF")
    ap.add_argument("--encoding", default="cp932")
    ap.add_argument("--list")
    a = ap.parse_args()
    defines = {}
    for d in a.define:
        k, _, v = d.partition("=")
        defines[k.upper()] = int(v, 0) if v else 1
    asm = Asm(defines)
    try:
        asm.assemble(read_lines(a.source, a.encoding))
    except AsmError as e:
        sys.exit("error: %s" % e)
    lo, hi = int(a.start, 16), int(a.end, 16)
    out = bytes(asm.mem.get(x, 0) for x in range(lo, hi + 1))
    with open(a.output, "wb") as f:
        f.write(out)
    if a.list:
        with open(a.list, "w", encoding="utf-8", newline="\n") as f:
            f.write("\n".join(asm.listing) + "\n")
            for k in sorted(asm.symbols, key=lambda s: asm.symbols[s]):
                f.write("%-10s %04X\n" % (k, asm.symbols[k] & 0xFFFF))
    print("%s: %d bytes (%04X-%04X)" % (a.output, len(out), lo, hi))


if __name__ == "__main__":
    main()

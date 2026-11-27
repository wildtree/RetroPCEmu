"""Minimal Z80 disassembler for ROM investigation.

usage: python tools/z80dis.py <rom> <load_addr_hex> <start_hex> <count>
"""
import sys

R = ["b", "c", "d", "e", "h", "l", "(hl)", "a"]
RP = ["bc", "de", "hl", "sp"]
RP2 = ["bc", "de", "hl", "af"]
CC = ["nz", "z", "nc", "c", "po", "pe", "p", "m"]
ALU = ["add a,", "adc a,", "sub ", "sbc a,", "and ", "xor ", "or ", "cp "]
ROT = ["rlc", "rrc", "rl", "rr", "sla", "sra", "sll", "srl"]


def dis(mem, base, pc):
    start = pc

    def b():
        nonlocal pc
        v = mem[pc - base] if 0 <= pc - base < len(mem) else 0
        pc += 1
        return v

    def w():
        lo = b()
        return lo | (b() << 8)

    op = b()
    idx = None
    if op in (0xDD, 0xFD):
        idx = "ix" if op == 0xDD else "iy"
        op = b()

    def r(i, d=None):
        if idx and i == 6:
            return "(%s%+d)" % (idx, d)
        if idx and i in (4, 5):
            return idx + ("h" if i == 4 else "l")
        return R[i]

    def hl():
        return idx or "hl"

    x, y, z = op >> 6, (op >> 3) & 7, op & 7; p, q = y >> 1, y & 1
    if op == 0xCB:
        d = None
        if idx:
            d = b()
            d = d - 256 if d > 127 else d
        o = b()
        x, y, z = o >> 6, (o >> 3) & 7, o & 7
        t = "(%s%+d)" % (idx, d) if idx else R[z]
        s = [ROT[y] + " " + t, "bit %d,%s" % (y, t), "res %d,%s" % (y, t), "set %d,%s" % (y, t)][x]
    elif op == 0xED:
        o = b()
        x, y, z = o >> 6, (o >> 3) & 7, o & 7; p, q = y >> 1, y & 1
        if x == 1:
            if z == 0:
                s = "in %s,(c)" % (R[y] if y != 6 else "f")
            elif z == 1:
                s = "out (c),%s" % (R[y] if y != 6 else "0")
            elif z == 2:
                s = ("sbc hl," if q == 0 else "adc hl,") + RP[p]
            elif z == 3:
                s = ("ld (%04xh),%s" % (w(), RP[p])) if q == 0 else ("ld %s,(%04xh)" % (RP[p], w()))
            elif z == 4:
                s = "neg"
            elif z == 5:
                s = "reti" if y == 1 else "retn"
            elif z == 6:
                s = "im %s" % ["0", "0/1", "1", "2", "0", "0/1", "1", "2"][y]
            else:
                s = ["ld i,a", "ld r,a", "ld a,i", "ld a,r", "rrd", "rld", "nop", "nop"][y]
        elif x == 2 and z <= 3 and y >= 4:
            s = [["ldi", "cpi", "ini", "outi"], ["ldd", "cpd", "ind", "outd"], ["ldir", "cpir", "inir", "otir"], ["lddr", "cpdr", "indr", "otdr"]][y - 4][z]
        else:
            s = "db 0edh,%02xh" % o
    else:
        def disp():
            v = b()
            return v - 256 if v > 127 else v

        if x == 0:
            if z == 0:
                if y == 0:
                    s = "nop"
                elif y == 1:
                    s = "ex af,af'"
                else:
                    d = disp()
                    tgt = (pc + d) & 0xFFFF
                    s = ("djnz %04xh" % tgt) if y == 2 else ("jr %04xh" % tgt) if y == 3 else ("jr %s,%04xh" % (CC[y - 4], tgt))
            elif z == 1:
                s = ("ld %s,%04xh" % (RP[p] if p != 2 else hl(), w())) if q == 0 else ("add %s,%s" % (hl(), RP[p] if p != 2 else hl()))
            elif z == 2:
                tbl = ["ld (bc),a", "ld a,(bc)", "ld (de),a", "ld a,(de)"]
                if y < 4:
                    s = tbl[y]
                elif y == 4:
                    s = "ld (%04xh),%s" % (w(), hl())
                elif y == 5:
                    s = "ld %s,(%04xh)" % (hl(), w())
                elif y == 6:
                    s = "ld (%04xh),a" % w()
                else:
                    s = "ld a,(%04xh)" % w()
            elif z == 3:
                s = ("inc " if q == 0 else "dec ") + (RP[p] if p != 2 else hl())
            elif z in (4, 5):
                d = disp() if (idx and y == 6) else None
                s = ("inc " if z == 4 else "dec ") + r(y, d)
            elif z == 6:
                d = disp() if (idx and y == 6) else None
                s = "ld %s,%02xh" % (r(y, d), b())
            else:
                s = ["rlca", "rrca", "rla", "rra", "daa", "cpl", "scf", "ccf"][y]
        elif x == 1:
            if op == 0x76:
                s = "halt"
            else:
                d = disp() if (idx and (y == 6 or z == 6)) else None
                a = R[y] if (idx and z == 6) else r(y, d)
                c = R[z] if (idx and y == 6) else r(z, d)
                s = "ld %s,%s" % (a, c)
        elif x == 2:
            d = disp() if (idx and z == 6) else None
            s = ALU[y] + r(z, d)
        else:
            if z == 0:
                s = "ret " + CC[y]
            elif z == 1:
                s = ("pop " + (RP2[p] if p != 2 else hl())) if q == 0 else ["ret", "exx", "jp (%s)" % hl(), "ld sp,%s" % hl()][p]
            elif z == 2:
                s = "jp %s,%04xh" % (CC[y], w())
            elif z == 3:
                if y == 0:
                    s = "jp %04xh" % w()
                elif y == 2:
                    s = "out (%02xh),a" % b()
                elif y == 3:
                    s = "in a,(%02xh)" % b()
                else:
                    s = ["", "", "", "", "ex (sp),%s" % hl(), "ex de,hl", "di", "ei"][y]
            elif z == 4:
                s = "call %s,%04xh" % (CC[y], w())
            elif z == 5:
                s = ("push " + (RP2[p] if p != 2 else hl())) if q == 0 else "call %04xh" % w()
            elif z == 6:
                s = ALU[y] + "%02xh" % b()
            else:
                s = "rst %02xh" % (y * 8)
    raw = " ".join("%02x" % (mem[a - base] if 0 <= a - base < len(mem) else 0) for a in range(start, pc))
    return pc, "%04x  %-12s %s" % (start, raw, s)


if __name__ == "__main__":
    data = open(sys.argv[1], "rb").read()
    base = int(sys.argv[2], 16)
    pc = int(sys.argv[3], 16)
    for _ in range(int(sys.argv[4])):
        pc, line = dis(data, base, pc)
        print(line)

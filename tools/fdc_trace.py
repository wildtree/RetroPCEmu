"""Reconstruct uPD765 command/result sequences from an emu --trace-io log.

usage: python tools/fdc_trace.py trace.txt [space_prefix]   (default prefix: disk.io)
Prints each command with its parameters, the number of data bytes transferred,
the result bytes and whether TC (port F8 read) was issued.
"""
import re
import sys

NAMES = {0x02: "READ DIAG", 0x03: "SPECIFY", 0x04: "SENSE DRIVE", 0x05: "WRITE", 0x06: "READ", 0x07: "RECAL",
         0x08: "SENSE INT", 0x09: "WRITE DEL", 0x0A: "READ ID", 0x0C: "READ DEL", 0x0D: "FORMAT", 0x0F: "SEEK"}
LEN = {0x02: 9, 0x03: 3, 0x04: 2, 0x05: 9, 0x06: 9, 0x07: 2, 0x08: 1, 0x09: 9, 0x0A: 2, 0x0C: 9, 0x0D: 6, 0x0F: 3}
RES = {0x02: 7, 0x04: 1, 0x05: 7, 0x06: 7, 0x08: 2, 0x09: 7, 0x0A: 7, 0x0C: 7, 0x0D: 7}

prefix = sys.argv[2] if len(sys.argv) > 2 else "disk.io"
pat = re.compile(r"\[\s*(\d+)\]\s+(OUT|IN)\s+" + re.escape(prefix) + r":([0-9A-F]+)\s+(<-|->)\s+([0-9A-F]{2})")
events = []
for line in open(sys.argv[1], encoding="utf-8", errors="replace"):
    m = pat.search(line)
    if not m:
        continue
    port = int(m.group(3), 16) & 0xFF
    events.append((int(m.group(1)), m.group(2), port, int(m.group(5), 16)))

i = 0
n = 0
while i < len(events):
    t, d, p, v = events[i]
    if d == "OUT" and p == 0xFB:
        c = v & 0x1F
        need = LEN.get(c, 1)
        cmd = [v]
        i += 1
        while len(cmd) < need and i < len(events):
            if events[i][1] == "OUT" and events[i][2] == 0xFB:
                cmd.append(events[i][3])
            i += 1
        data = 0
        tc = False
        res = []
        while i < len(events) and not (events[i][1] == "OUT" and events[i][2] == 0xFB and len(res) >= RES.get(c, 0)):
            _, d2, p2, v2 = events[i]
            if d2 == "IN" and p2 == 0xFB:
                res.append(v2)
            elif d2 == "OUT" and p2 == 0xFB:
                data += 1
            elif d2 == "IN" and p2 == 0xF8:
                tc = True
            i += 1
        nres = RES.get(c, 0)
        if c in (0x06, 0x0C, 0x02):
            data = len(res) - nres
            res = res[-nres:]
        name = NAMES.get(c, "??")
        print("%9.3fs %-11s %s%s%s -> %s" % (t / 1e9, name, " ".join("%02X" % x for x in cmd),
              "  data=%d" % data if data else "", "  TC" if tc else "", " ".join("%02X" % x for x in res)))
        n += 1
    else:
        i += 1

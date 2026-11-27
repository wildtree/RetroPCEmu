"""List the sectors of a D88 image: python tools/d88list.py disk.d88 [first_track last_track]

For each track: C H R N, data length, density, deleted mark and FDC status byte
as stored in the image (protections often hide in these).
"""
import struct
import sys

d = open(sys.argv[1], 'rb').read()
first = int(sys.argv[2]) if len(sys.argv) > 2 else 0
last = int(sys.argv[3]) if len(sys.argv) > 3 else 3
print("name=%r protect=%02X type=%02X size=%d" % (d[:16].rstrip(b'\0'), d[0x1A], d[0x1B], struct.unpack_from('<I', d, 0x1C)[0]))
for t in range(first, last + 1):
    p = struct.unpack_from('<I', d, 0x20 + 4 * t)[0]
    if p == 0:
        print("track %d: unformatted" % t)
        continue
    n = struct.unpack_from('<H', d, p + 4)[0]
    secs = []
    for _ in range(n):
        c, h, r, sz = d[p], d[p + 1], d[p + 2], d[p + 3]
        dens, dele, st = d[p + 6], d[p + 7], d[p + 8]
        ln = struct.unpack_from('<H', d, p + 14)[0]
        flags = ("" if dens == 0 else " FM") + (" DEL" if dele else "") + (" st=%02X" % st if st else "")
        secs.append("%02X%02X%02X%02X/%d%s" % (c, h, r, sz, ln, flags))
        p += 16 + ln
    print("track %d (%d sectors): %s" % (t, n, " ".join(secs)))

"""Extract a sector from a D88 image: python tools/d88sec.py disk.d88 track R [out.bin]"""
import struct, sys
d = open(sys.argv[1], 'rb').read()
t, r = int(sys.argv[2]), int(sys.argv[3])
p = struct.unpack_from('<I', d, 0x20 + 4 * t)[0]
n = struct.unpack_from('<H', d, p + 4)[0]
for _ in range(n):
    ln = struct.unpack_from('<H', d, p + 14)[0]
    if d[p + 2] == r:
        data = d[p + 16:p + 16 + ln]
        if len(sys.argv) > 4:
            open(sys.argv[4], 'wb').write(data)
        else:
            sys.stdout.write(data.hex())
        break
    p += 16 + ln

"""Draws the emu icon (32x32 pixel art: an 80s Japanese PC with its CRT showing
EMU and a cursor) and writes every format the packages use to packaging/icons:

  emu.svg              scalable (one rect per pixel run)
  emu-<n>.png          16 ... 512
  emu.ico              Windows (16 ... 256, PNG-compressed)
  emu-64.rgba          raw 64x64 RGBA for the desktop window icon

Standard library only:  python tools/make_icons.py
"""
import os
import struct
import zlib

W = H = 32
PAL = {
    'K': (0x2a, 0x24, 0x1e),  # outline
    'B': (0xe6, 0xdb, 0xc0),  # beige case
    'h': (0xf8, 0xf2, 0xe2),  # case highlight
    'b': (0xbf, 0xb0, 0x8c),  # case shadow
    'd': (0x8c, 0x7f, 0x63),  # deep shadow / vents
    'S': (0x0b, 0x26, 0x19),  # screen
    's': (0x0f, 0x31, 0x20),  # scanline
    'r': (0x1d, 0x4d, 0x34),  # glass reflection
    'G': (0x72, 0xff, 0xa6),  # phosphor
    'R': (0xff, 0x46, 0x36),  # power LED
    'k': (0xd2, 0xc6, 0xa8),  # key tops
    'D': (0x5e, 0x55, 0x45),  # key gaps
    'F': (0x3f, 0x8f, 0xa8),  # function keys
}

px = [['.'] * W for _ in range(H)]


def put(x, y, c):
    if 0 <= x < W and 0 <= y < H:
        px[y][x] = c


def rect(x0, y0, x1, y1, c):
    for y in range(y0, y1 + 1):
        for x in range(x0, x1 + 1):
            put(x, y, c)


def frame(x0, y0, x1, y1, c):
    for x in range(x0, x1 + 1):
        put(x, y0, c)
        put(x, y1, c)
    for y in range(y0, y1 + 1):
        put(x0, y, c)
        put(x1, y, c)


def round_corners(x0, y0, x1, y1, outer, inner):
    for (cx, cy, dx, dy) in [(x0, y0, 1, 1), (x1, y0, -1, 1), (x0, y1, 1, -1), (x1, y1, -1, -1)]:
        put(cx, cy, outer)
        put(cx + dx, cy + dy, inner)


# ---- monitor
rect(3, 1, 28, 21, 'B')
for x in range(4, 28):
    put(x, 2, 'h')
for y in range(2, 21):
    put(4, y, 'h')
for x in range(4, 28):
    put(x, 20, 'b')
for y in range(3, 21):
    put(27, y, 'b')
frame(3, 1, 28, 21, 'K')
round_corners(3, 1, 28, 21, '.', 'K')

# screen: dark frame, scanlines, rounded CRT corners
frame(6, 4, 25, 17, 'K')
for y in range(5, 17):
    for x in range(7, 25):
        put(x, y, 's' if y % 2 == 0 else 'S')
for (x, y) in [(7, 5), (24, 5), (7, 16), (24, 16)]:
    put(x, y, 'K')
# glass reflection in the upper left
for (x, y) in [(8, 6), (9, 6), (10, 6), (8, 7), (8, 8)]:
    put(x, y, 'r')

# "EMU" in a 3x5 / 5x5 pixel font
GLYPHS = {
    'E': ['###', '#..', '##.', '#..', '###'],
    'M': ['#...#', '##.##', '#.#.#', '#...#', '#...#'],
    'U': ['#.#', '#.#', '#.#', '#.#', '###'],
}
x = 10
ty = 7
for ch in 'EMU':
    g = GLYPHS[ch]
    for gy, row in enumerate(g):
        for gx, c in enumerate(row):
            if c == '#':
                put(x + gx, ty + gy, 'G')
    x += len(g[0]) + 1
# prompt line: ">" and a block cursor
put(10, 13, 'G')
put(11, 14, 'G')
put(10, 15, 'G')
rect(13, 13, 14, 15, 'G')

# chin: vents and the power LED
for xx in range(7, 14, 2):
    put(xx, 19, 'd')
put(24, 19, 'R')
put(25, 19, 'R')

# ---- neck
rect(12, 22, 19, 23, 'b')
put(12, 22, 'K')
put(19, 22, 'K')
put(12, 23, 'K')
put(19, 23, 'K')
rect(13, 22, 18, 22, 'd')

# ---- keyboard
rect(1, 24, 30, 30, 'B')
for xx in range(2, 30):
    put(xx, 25, 'h')
frame(1, 24, 30, 30, 'K')
round_corners(1, 24, 30, 30, '.', 'K')
# function keys, then two rows of keys and a space bar
for xx in range(3, 29):
    put(xx, 26, 'D' if xx % 2 == 0 else ('F' if xx < 13 else 'k'))
for xx in range(2, 30):
    put(xx, 27, 'b')
for xx in range(3, 29):
    put(xx, 28, 'D' if xx % 2 == 1 else 'k')
for xx in range(2, 30):
    put(xx, 29, 'b')
rect(10, 29, 21, 29, 'k')
put(9, 29, 'D')
put(22, 29, 'D')


# ------------------------------------------------------------------ output

def rgba(c):
    return (0, 0, 0, 0) if c == '.' else PAL[c] + (255,)


BASE = [[rgba(c) for c in row] for row in px]


def scaled(n):
    """n x n image: nearest-neighbour up to a multiple of 32, then box-filtered
    down, so the pixels stay square at every size."""
    k = -(-n // W)
    while (W * k) % n:
        k += 1
    big = W * k
    f = big // n
    out = []
    for y in range(n):
        row = []
        for x in range(n):
            acc = [0, 0, 0, 0]
            for sy in range(y * f, y * f + f):
                for sx in range(x * f, x * f + f):
                    p = BASE[sy * W // big][sx * W // big]
                    a = p[3]
                    acc[0] += p[0] * a
                    acc[1] += p[1] * a
                    acc[2] += p[2] * a
                    acc[3] += a
            a = acc[3]
            if a == 0:
                row.append((0, 0, 0, 0))
            else:
                row.append((acc[0] // a, acc[1] // a, acc[2] // a, a // (f * f)))
        out.append(row)
    return out


def png(img):
    n_h = len(img)
    n_w = len(img[0])
    raw = b''.join(b'\x00' + bytes(v for p in row for v in p) for row in img)

    def chunk(t, d):
        return struct.pack('>I', len(d)) + t + d + struct.pack('>I', zlib.crc32(t + d) & 0xffffffff)

    return (b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', n_w, n_h, 8, 6, 0, 0, 0))
            + chunk(b'IDAT', zlib.compress(raw, 9)) + chunk(b'IEND', b''))


def ico(sizes):
    imgs = [png(scaled(n)) for n in sizes]
    head = struct.pack('<HHH', 0, 1, len(imgs))
    off = 6 + 16 * len(imgs)
    dirs = b''
    for n, d in zip(sizes, imgs):
        dirs += struct.pack('<BBBBHHII', n % 256, n % 256, 0, 0, 1, 32, len(d), off)
        off += len(d)
    return head + dirs + b''.join(imgs)


def svg():
    parts = []
    for y, row in enumerate(px):
        x = 0
        while x < W:
            c = row[x]
            if c == '.':
                x += 1
                continue
            x1 = x
            while x1 + 1 < W and row[x1 + 1] == c:
                x1 += 1
            r, g, b = PAL[c]
            parts.append(f'<rect x="{x}" y="{y}" width="{x1 - x + 1}" height="1" fill="#{r:02x}{g:02x}{b:02x}"/>')
            x = x1 + 1
    return ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32" shape-rendering="crispEdges">\n'
            + '\n'.join(parts) + '\n</svg>\n')


def main():
    root = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'packaging', 'icons')
    os.makedirs(root, exist_ok=True)
    with open(os.path.join(root, 'emu.svg'), 'w', newline='\n') as f:
        f.write(svg())
    for n in [16, 24, 32, 48, 64, 128, 192, 256, 512]:
        with open(os.path.join(root, f'emu-{n}.png'), 'wb') as f:
            f.write(png(scaled(n)))
    with open(os.path.join(root, 'emu.ico'), 'wb') as f:
        f.write(ico([16, 24, 32, 48, 64, 128, 256]))
    with open(os.path.join(root, 'emu-64.rgba'), 'wb') as f:
        f.write(bytes(v for row in scaled(64) for p in row for v in p))
    print('\n'.join(''.join(r) for r in px))


if __name__ == '__main__':
    main()

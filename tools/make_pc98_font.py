"""Build a PC-9801 FONT.ROM image from the free-font ROMs of the PC-8801 IPL set.

usage: python tools/make_pc98_font.py [--src machines/roms/pc8801fh-ipl] [--out machines/roms/pc98]

Reads font.rom, kanji1.rom and kanji2.rom (made by tools/make_font_roms.py from
Misaki Gothic and Shinonome, see machines/roms/pc8801fh-ipl/FONTS.txt) and writes
FONT.ROM, 46800h bytes, in the layout the emulator's pc98_video reads (the one
PC-9801 emulators use):

  0000h  8x8 characters, 256 x 8 bytes
  0800h  8x16 characters, 256 x 16 bytes
  1800h  16x16 characters: JIS row j1 (21h-7Ch), column j2 (21h-7Eh) at
         ((j1 - 21h) * 96 + (j2 - 21h)) * 32: 16 bytes of the left half, then
         16 of the right

Filled: JIS rows 21h-28h and the level-1 and level-2 kanji (30h-74h) from the
16x16 font; rows 29h and 2Ah, the PC-9801's half-width characters, from the 8x16
characters (29h: ASCII 21h-7Eh, 2Ah: kana A1h-DFh), left half only. NEC's own
rows (2Bh-2Fh, 79h-7Ch) are left blank. The control codes' names (01h-1Bh) and
arrows (1Ch-1Fh) are drawn below.
"""

import argparse
import os

from make_font_roms import CONTROL, control_name

SIZE = 0x46800

# 5x7 letters for the control-code names of the 8x16 characters
SMALL = {
    "A": ".###. #...# #...# ##### #...# #...# #...#",
    "B": "####. #...# #...# ####. #...# #...# ####.",
    "C": ".###. #...# #.... #.... #.... #...# .###.",
    "D": "####. #...# #...# #...# #...# #...# ####.",
    "E": "##### #.... #.... ####. #.... #.... #####",
    "F": "##### #.... #.... ####. #.... #.... #....",
    "H": "#...# #...# #...# ##### #...# #...# #...#",
    "I": ".###. ..#.. ..#.. ..#.. ..#.. ..#.. .###.",
    "K": "#...# #..#. #.#.. ##... #.#.. #..#. #...#",
    "L": "#.... #.... #.... #.... #.... #.... #####",
    "M": "#...# ##.## #.#.# #.#.# #...# #...# #...#",
    "N": "#...# #...# ##..# #.#.# #..## #...# #...#",
    "O": ".###. #...# #...# #...# #...# #...# .###.",
    "Q": ".###. #...# #...# #...# #.#.# #..#. .##.#",
    "R": "####. #...# #...# ####. #.#.. #..#. #...#",
    "S": ".###. #...# #.... .###. ....# #...# .###.",
    "T": "##### ..#.. ..#.. ..#.. ..#.. ..#.. ..#..",
    "X": "#...# #...# .#.#. ..#.. .#.#. #...# #...#",
    "1": "..#.. .##.. ..#.. ..#.. ..#.. ..#.. .###.",
    "2": ".###. #...# ....# ...#. ..#.. .#... #####",
    "3": ".###. #...# ....# ..##. ....# #...# .###.",
    "4": "...#. ..##. .#.#. #..#. ##### ...#. ...#.",
}


def control_name_16(name):
    """Two 5x7 letters in 8x16: the first up-left, the second down-right."""
    g = bytearray(16)
    for ch, x, y in ((name[0], 0, 0), (name[1], 2, 8)):
        for r, row in enumerate(SMALL[ch].split()):
            g[y + r] = int(row.replace(".", "0").replace("#", "1"), 2) << (3 - x)
    return bytes(g)


def arrows_16():
    """1Ch-1Fh: right, left, up, down."""
    def bits(rows, top):
        g = bytearray(16)
        for r, row in enumerate(rows):
            g[top + r] = int(row.replace(".", "0").replace("#", "1").ljust(8, "0"), 2)
        return bytes(g)
    right = "...#.... ....#... .....#.. #######. .....#.. ....#... ...#....".split()
    up = "...#.... ..###... .#.#.#.. #..#..#.".split() + ["...#...."] * 8
    return [bits(right, 4), bits([r[6::-1] for r in right], 4), bits(up, 2), bits(up[::-1], 2)]


def pc88_cell(j1, j2):
    """Cell of JIS j1 j2 in the PC-8801 kanji ROMs (see tools/make_font_roms.py)."""
    if 0x30 <= j1 <= 0x4F:
        return (j2 >> 5) * 0x400 + (j1 & 0x1F) * 0x20 + (j2 & 0x1F)
    if 0x50 <= j1 <= 0x6F:
        return (j2 >> 5) * 0x400 + ((j1 - 0x50) & 0x1F) * 0x20 + (j2 & 0x1F)
    return (j2 >> 5) * 0x100 + (j1 & 0x07) * 0x20 + (j2 & 0x1F)


def cell(j1, j2):
    return 0x1800 + ((j1 - 0x21) * 96 + (j2 - 0x21)) * 32


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--src", default="machines/roms/pc8801fh-ipl")
    ap.add_argument("--out", default="machines/roms/pc98")
    a = ap.parse_args()
    rd = lambda n: open(os.path.join(a.src, n), "rb").read()
    font, k1, k2 = rd("font.rom"), rd("kanji1.rom"), rd("kanji2.rom")
    out = bytearray(SIZE)
    f8 = bytearray(font)
    f16 = bytearray(k1[:0x1000])
    f16[0x800:0x810] = bytes(14) + b"\xFF\xFF"    # the lowest block, empty on the PC-8801
    # the control codes' names, as in N88-BASIC(86)'s function key labels, and arrows
    for c, name in enumerate(CONTROL, 1):
        f8[c * 8:c * 8 + 8] = bytes(control_name(name))
        f16[c * 16:c * 16 + 16] = control_name_16(name)
    f16[0x1C * 16:0x20 * 16] = b"".join(arrows_16())
    out[0:0x800] = f8
    out[0x800:0x1800] = f16
    for j1 in list(range(0x21, 0x29)) + list(range(0x30, 0x75)):
        rom = k1 if j1 < 0x50 else k2
        for j2 in range(0x21, 0x7F):
            at = pc88_cell(j1, j2) * 32
            g = rom[at:at + 32]
            # the PC-8801 ROM has (left, right) per line; FONT.ROM all left, then all right
            o = cell(j1, j2)
            out[o:o + 16] = g[0::2]
            out[o + 16:o + 32] = g[1::2]
    for j2 in range(0x21, 0x7F):
        o = cell(0x29, j2)
        out[o:o + 16] = f16[j2 * 16:j2 * 16 + 16]
        if j2 <= 0x5F:
            o = cell(0x2A, j2)
            c = j2 + 0x80
            out[o:o + 16] = f16[c * 16:c * 16 + 16]
    os.makedirs(a.out, exist_ok=True)
    with open(os.path.join(a.out, "FONT.ROM"), "wb") as f:
        f.write(out)
    print("wrote FONT.ROM to", a.out)


if __name__ == "__main__":
    main()

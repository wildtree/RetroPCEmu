"""Build Sharp X1 font ROM images from the free-font ROMs of the PC-8801 IPL set.

usage: python tools/make_x1_fonts.py [--src machines/roms/pc8801fh-ipl] [--out machines/roms/x1]

Reads font.rom, kanji1.rom and kanji2.rom (made by tools/make_font_roms.py from
Misaki Gothic and Shinonome, see machines/roms/pc8801fh-ipl/FONTS.txt) and writes,
in the layouts X1 emulators use:

  FNT0808.X1   2KB: the 8x8 character generator, 8 bytes per character
  FNT0816.X1   4KB: 8x16 characters, 16 bytes per character
  FNT1616.X1   4AC00h bytes: the 16x16 kanji ROM in shift-JIS order, three runs
               8140h-84BFh, 8890h-9FFFh, E040h-EAAFh; 32 bytes per code point
               (16 rows of left byte, right byte); unused codes are blank

The X1's graphic characters (7Fh-9Fh, E0h-FFh) are in the X1's own order, after the
Unicode table of its character set by Rebecca Bettencourt
(https://www.kreativekorp.com/charset/encoding/x-sharpx1/); the shapes are the
PC-8801 set's, and drawn here where that has none.
"""

import argparse
import os


def sjis_to_jis(s1, s2):
    if not (0x40 <= s2 <= 0xFC) or s2 == 0x7F:
        return None
    if s1 >= 0xE0:
        s1 -= 0x40
    j1 = (s1 - 0x81) * 2 + 0x21
    if s2 >= 0x9F:
        return j1 + 1, s2 - 0x7E
    return j1, s2 - 0x1F - (1 if s2 >= 0x80 else 0)


def pc88_cell(j1, j2):
    """Cell of JIS j1 j2 in the PC-8801 kanji ROMs (see tools/make_font_roms.py)."""
    if 0x30 <= j1 <= 0x4F:
        return (j2 >> 5) * 0x400 + (j1 & 0x1F) * 0x20 + (j2 & 0x1F)
    if 0x50 <= j1 <= 0x6F:
        return (j2 >> 5) * 0x400 + ((j1 - 0x50) & 0x1F) * 0x20 + (j2 & 0x1F)
    return (j2 >> 5) * 0x100 + (j1 & 0x07) * 0x20 + (j2 & 0x1F)


RUNS = [(0x8140, 0x84C0), (0x8890, 0xA000), (0xE040, 0xEAB0)]


def kanji_x1(k1, k2):
    out = bytearray()
    for lo, hi in RUNS:
        for s in range(lo, hi):
            jis = sjis_to_jis(s >> 8, s & 0xFF)
            glyph = bytes(32)
            if jis:
                j1, j2 = jis
                if 0x21 <= j1 <= 0x28 or 0x30 <= j1 <= 0x74:
                    rom = k1 if j1 < 0x50 else k2
                    at = pc88_cell(j1, j2) * 32
                    glyph = rom[at:at + 32]
            out += glyph
    assert len(out) == 0x4AC00, hex(len(out))
    return out


# X1 code -> the PC-8801 code with that character
SAME = {0x8F: 0xEE, 0x90: 0x95, 0x91: 0x96, 0x92: 0x90, 0x93: 0x91, 0x94: 0x92, 0x95: 0x93,
        0x96: 0x8F, 0x97: 0x99, 0x98: 0x9B, 0x99: 0x9A, 0x9A: 0x98, 0x9B: 0x9D, 0x9C: 0x9E,
        0x9D: 0x9F, 0x9E: 0x9C, 0x9F: 0xEF, 0xE0: 0xEC, 0xE1: 0xED, 0xE2: 0xE8, 0xE3: 0xE9,
        0xE4: 0xEA, 0xE5: 0xEB, 0xE6: 0xE4, 0xE7: 0xE5, 0xE8: 0xF0, 0xF6: 0xF3, 0xF7: 0xF4,
        0xF8: 0xF5, 0xF9: 0xF6, 0xFA: 0xF7, 0xFB: 0xF2, 0xFC: 0xF1}
DRAWN = {
    0x7F: "........ ........ #######. .#..#... .#..#... .#..#... .#...##. ........",   # pi
    0xE9: "####.... ####.... ####.... ####.... ........ ........ ........ ........",   # quadrants
    0xEA: "........ ........ ........ ........ ####.... ####.... ####.... ####....",
    0xEB: "....#### ....#### ....#### ....#### ........ ........ ........ ........",
    0xEC: "........ ........ ........ ........ ....#### ....#### ....#### ....####",
    0xED: "....#### ....#### ....#### ....#### ####.... ####.... ####.... ####....",
    0xEE: "####.... ####.... ####.... ####.... ....#### ....#### ....#### ....####",
    0xEF: "........ .######. .#....#. .#....#. .#....#. .#....#. .######. ........",   # square
    0xF0: "#.#.#.#. .#.#.#.# #.#.#.#. .#.#.#.# #.#.#.#. .#.#.#.# #.#.#.#. .#.#.#.#",   # shade
    0xF1: "...#.... ...#.... .#####.. ...#.... ...#.... ...#.... #######. ........",   # earth
    0xF2: "...#.... ..#.#... .#####.. #..#..#. .#####.. .#.#.#.. #######. ........",   # gold
    0xF3: "...#.... ...#.... #######. ..###... .#.#.#.. #..#..#. ...#.... ........",   # wood
    0xF4: "...#.... ...#..#. ####.#.. ..##.... .#.##... #..#.##. ..##.... ........",   # water
    0xF5: "...#.... .#.#..#. .#.#.#.. #..#.... ..#.#... .#...#.. #.....#. ........",   # fire
    0xFD: "...#.... ...#.... ...#.... ..#.#... ..#.#... .#...#.. #.....#. ........",   # person
    0xFE: ".#.#.... .#.#.... .######. #..#.... .#####.. ...#.... #######. ........",   # life
    0xFF: "#######. ........ #######. ...#.... ...#.... ...#.... ...#.... ........",   # post
}


def x1_graphics(src, h):
    """The PC-8801 set `src` (h bytes a character) with the X1's graphic characters."""
    f = bytearray(src)
    for c, s in SAME.items():
        f[c * h:c * h + h] = src[s * h:s * h + h]
    for c, rows in DRAWN.items():
        g = [int(r.replace(".", "0").replace("#", "1"), 2) for r in rows.split()]
        f[c * h:c * h + h] = bytes(b for b in g for _ in range(h // 8))
    return f


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--src", default="machines/roms/pc8801fh-ipl")
    ap.add_argument("--out", default="machines/roms/x1")
    a = ap.parse_args()
    rd = lambda n: open(os.path.join(a.src, n), "rb").read()
    font, k1, k2 = rd("font.rom"), rd("kanji1.rom"), rd("kanji2.rom")
    f8 = x1_graphics(font, 8)
    # 01h-1Bh are control-code names on the PC-8801; the X1 has none there
    for c in range(0x01, 0x1C):
        f8[c * 8:c * 8 + 8] = bytes(8)
    os.makedirs(a.out, exist_ok=True)
    with open(os.path.join(a.out, "FNT0808.X1"), "wb") as f:
        f.write(f8)
    f16 = x1_graphics(k1[:0x1000], 16)
    f16[0x800:0x810] = bytes(14) + b"\xFF\xFF"    # the lowest block, empty on the PC-8801
    for c in range(0x01, 0x1C):
        f16[c * 16:c * 16 + 16] = bytes(16)
    with open(os.path.join(a.out, "FNT0816.X1"), "wb") as f:
        f.write(f16)
    with open(os.path.join(a.out, "FNT1616.X1"), "wb") as f:
        f.write(kanji_x1(k1, k2))
    print("wrote FNT0808.X1, FNT0816.X1, FNT1616.X1 to", a.out)


if __name__ == "__main__":
    main()

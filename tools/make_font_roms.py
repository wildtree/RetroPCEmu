"""Build PC-8801 / PC-8001 style font ROM images from free bitmap fonts.

usage: python tools/make_font_roms.py --misaki misaki_gothic.bdf \
           --k16 shnmk16.bdf --a16 shnm8x16r.bdf --out <dir>

Writes into <dir>:
  font.rom    2KB: the 8x8 character generator (256 characters)
  kanji1.rom  128KB: 8x16 characters at 0000h, the 8x8 ones at 1000h, JIS rows
              21h-28h (symbols, kana, ...) and the level-1 kanji (30h-4Fh)
  kanji2.rom  128KB: the level-2 kanji (50h-74h)

Glyphs come from:
  * Misaki Gothic (美咲ゴシック, 8x8, by Num Kadoma; free to use, modify and
    redistribute: https://littlelimit.net/misaki.htm): the 8x8 characters, from
    its full-width forms
  * Shinonome (東雲フォント, 16x16 and 8x16, public domain:
    http://openlab.ring.gr.jp/efont/shinonome/): kanji ROM glyphs
  * this script: the block, line and card symbols and the control-code names of
    the PC-8001/8801 character set, which neither font has

Kanji ROM layout (a 16x16 glyph is 32 bytes: 16 rows of left byte, right byte),
for JIS code j1 j2:
  j1 30h-4Fh        cell = (j2 >> 5) * 400h + (j1 & 1Fh) * 20h + (j2 & 1Fh)
  j1 50h-6Fh        cell = (j2 >> 5) * 400h + ((j1 - 50h) & 1Fh) * 20h + (j2 & 1Fh)
  j1 21h-28h, 70h-  cell = (j2 >> 5) * 100h + (j1 & 07h) * 20h + (j2 & 1Fh)
  (kanji1 for j1 < 50h, kanji2 from 50h; the byte address is cell * 32). Rows 28h
  and 74h are not in NEC's ROMs; they are put where the pattern would have them.
"""

import argparse
import os
import unicodedata


def load_bdf(path):
    """{encoding: [row bits as int, MSB = left]} on the font's cell, and (w, h)."""
    glyphs = {}
    fbb = None
    with open(path, encoding="latin-1") as f:
        lines = iter(f.read().splitlines())
    for line in lines:
        if line.startswith("FONTBOUNDINGBOX"):
            fbb = [int(x) for x in line.split()[1:]]
        elif line.startswith("STARTCHAR"):
            enc = None
            bbx = None
            for line in lines:
                if line.startswith("ENCODING"):
                    enc = int(line.split()[1])
                elif line.startswith("BBX"):
                    bbx = [int(x) for x in line.split()[1:]]
                elif line.startswith("BITMAP"):
                    break
            rows = []
            for line in lines:
                if line.startswith("ENDCHAR"):
                    break
                rows.append(line.strip())
            fw, fh, fx, fy = fbb
            w, h, x, y = bbx
            cell = [0] * fh
            top = (fh + fy) - (h + y)
            left = x - fx
            for i, hexrow in enumerate(rows):
                bits = int(hexrow, 16)
                nbits = len(hexrow) * 4
                r = top + i
                if not 0 <= r < fh:
                    continue
                for px in range(w):
                    if bits >> (nbits - 1 - px) & 1 and 0 <= left + px < fw:
                        cell[r] |= 1 << (fw - 1 - left - px)
            if enc is not None and enc >= 0:
                glyphs[enc] = cell
    return glyphs, (fbb[0], fbb[1])


# ---------------------------------------------------------------- drawn glyphs

def pic(*rows):
    """Rows drawn with '#' into ints (8 wide)."""
    return [int(r.replace(".", "0").replace("#", "1").ljust(8, "0"), 2) for r in rows]


# 3x5 letters for the control-code names (two letters to a character)
MINI = {
    "A": ["###", "#.#", "###", "#.#", "#.#"], "B": ["##.", "#.#", "##.", "#.#", "##."],
    "C": ["###", "#..", "#..", "#..", "###"], "D": ["##.", "#.#", "#.#", "#.#", "##."],
    "E": ["###", "#..", "##.", "#..", "###"], "F": ["###", "#..", "##.", "#..", "#.."],
    "H": ["#.#", "#.#", "###", "#.#", "#.#"],
    "I": ["###", ".#.", ".#.", ".#.", "###"], "K": ["#.#", "#.#", "##.", "#.#", "#.#"],
    "L": ["#..", "#..", "#..", "#..", "###"], "M": ["#.#", "###", "###", "#.#", "#.#"],
    "N": ["##.", "#.#", "#.#", "#.#", "#.#"], "O": ["###", "#.#", "#.#", "#.#", "###"],
    "Q": ["###", "#.#", "#.#", "###", "..#"], "R": ["##.", "#.#", "##.", "#.#", "#.#"],
    "S": ["###", "#..", "###", "..#", "###"], "T": ["###", ".#.", ".#.", ".#.", ".#."],
    "X": ["#.#", "#.#", ".#.", "#.#", "#.#"], "1": [".#.", "##.", ".#.", ".#.", "###"],
    "2": ["##.", "..#", ".#.", "#..", "###"], "3": ["##.", "..#", ".#.", "..#", "##."],
    "4": ["#.#", "#.#", "###", "..#", "..#"],
}
CONTROL = ["SH", "SX", "EX", "ET", "EQ", "AK", "BL", "BS", "HT", "LF", "HM", "CL", "CR", "SO",
           "SI", "DE", "D1", "D2", "D3", "D4", "NK", "SN", "EB", "CN", "EM", "SB", "EC"]


def control_name(name):
    """Two small letters, the first up-left, the second down-right."""
    g = [0] * 8
    for i, ch in enumerate(name):
        for r, row in enumerate(MINI[ch]):
            bits = int(row.replace(".", "0").replace("#", "1"), 2)
            g[r + (0 if i == 0 else 3)] |= bits << (5 if i == 0 else 1)
    return g


def blocks_8(h):
    """Character n of 80h-9Fh as an 8 x h glyph (block elements and box drawing)."""
    def lower(n):        # 80h-87h: bottom (n+1)/8 filled
        return [0xFF if r >= h - ((n + 1) * h) // 8 else 0 for r in range(h)]

    def left(n):         # 88h-8Eh: left n/8 filled
        return [(0xFF << (8 - n)) & 0xFF] * h
    mid = h // 2
    v = 0x08            # the vertical line's column
    def box(up, down, lft, rgt):
        g = [0] * h
        for r in range(h):
            if (up and r <= mid) or (down and r >= mid):
                g[r] |= v
        if lft:
            g[mid] |= 0xF8
        if rgt:
            g[mid] |= 0x0F
        return g
    def arc(corner):     # rounded corners: the line turns one dot early
        g = [0] * h
        for r in range(h):
            if (corner in ("dr", "dl") and r > mid) or (corner in ("ur", "ul") and r < mid):
                g[r] |= v
        g[mid] |= 0x07 if corner in ("dr", "ur") else 0xF0
        return g
    table = {}
    for n in range(8):
        table[0x80 + n] = lower(n)
    for n in range(1, 8):
        table[0x87 + n] = left(n)
    table[0x8F] = box(1, 1, 1, 1)                         # ┼
    table[0x90] = box(1, 0, 1, 1)                         # ┴
    table[0x91] = box(0, 1, 1, 1)                         # ┬
    table[0x92] = box(1, 1, 1, 0)                         # ┤
    table[0x93] = box(1, 1, 0, 1)                         # ├
    table[0x94] = [0xFF] + [0] * (h - 1)                  # ▔
    table[0x95] = box(0, 0, 1, 1)                         # ─
    table[0x96] = box(1, 1, 0, 0)                         # │
    table[0x97] = [0x01] * h                              # ▕
    table[0x98] = box(0, 1, 0, 1)                         # ┌
    table[0x99] = box(0, 1, 1, 0)                         # ┐
    table[0x9A] = box(1, 0, 0, 1)                         # └
    table[0x9B] = box(1, 0, 1, 0)                         # ┘
    table[0x9C] = arc("dr")                               # ╭
    table[0x9D] = arc("dl")                               # ╮
    table[0x9E] = arc("ur")                               # ╰
    table[0x9F] = arc("ul")                               # ╯
    return table


def symbols_8x8():
    """E0h-F0h drawn here (the kanji F1h-F7h come from the 8x8 font)."""
    s = {}
    s[0xE0] = pic("........", "........", "########", "........", "........", "########", "........", "........")  # ═
    s[0xE1] = pic("....#...", "....#...", "....####", "....#...", "....#...", "....####", "....#...", "....#...")  # ╞
    s[0xE2] = pic("....#...", "....#...", "########", "....#...", "....#...", "########", "....#...", "....#...")  # ╪
    s[0xE3] = pic("....#...", "....#...", "#####...", "....#...", "....#...", "#####...", "....#...", "....#...")  # ╡
    s[0xE4] = [(0xFF >> (7 - r)) & 0xFF for r in range(8)]                    # ◢
    s[0xE5] = [(0xFF << (7 - r)) & 0xFF for r in range(8)]                    # ◣
    s[0xE6] = [(0xFF << r) & 0xFF for r in range(8)]                          # ◤
    s[0xE7] = [0xFF >> r for r in range(8)]                                   # ◥
    s[0xE8] = pic("...#....", "..###...", ".#####..", "#######.", "#######.", ".#.#.#..", "...#....", "..###...")  # ♠
    s[0xE9] = pic(".##.##..", "#######.", "#######.", "#######.", ".#####..", "..###...", "...#....", "........")  # ♥
    s[0xEA] = pic("...#....", "..###...", ".#####..", "#######.", ".#####..", "..###...", "...#....", "........")  # ♦
    s[0xEB] = pic("..###...", "..###...", "##.#.##.", "#######.", "##.#.##.", "...#....", "..###...", "........")  # ♣
    s[0xEC] = pic("..###...", ".#####..", "#######.", "#######.", "#######.", ".#####..", "..###...", "........")  # ●
    s[0xED] = pic("..###...", ".#...#..", "#.....#.", "#.....#.", "#.....#.", ".#...#..", "..###...", "........")  # ○
    s[0xEE] = [0x01 << r for r in range(8)]                                   # ╱
    s[0xEF] = [0x80 >> r for r in range(8)]                                   # ╲
    s[0xF0] = [(0x01 << r) | (0x80 >> r) for r in range(8)]                   # ╳
    return s


def stretch(g8):
    """An 8x8 glyph doubled in height (for the 8x16 set)."""
    out = []
    for r in g8:
        out += [r, r]
    return out


def half_kana_to_full(c):
    """JIS X 0201 A1h-DFh -> the full-width character to draw it with."""
    if c == 0xDE:
        return 0x309B
    if c == 0xDF:
        return 0x309C
    return ord(unicodedata.normalize("NFKC", chr(0xFF61 + c - 0xA1)))


def ascii_to_full(c):
    if c == 0x5C:
        return 0xFFE5      # ¥
    if c == 0x7E:
        return 0xFFE3      # ￣
    return 0xFF01 + c - 0x21


def jis_to_unicode(j1, j2):
    try:
        return ord(bytes([j1 | 0x80, j2 | 0x80]).decode("euc_jp"))
    except UnicodeDecodeError:
        return None


def font8(misaki):
    """The 256 8x8 characters."""
    g = [[0] * 8 for _ in range(256)]
    for i, name in enumerate(CONTROL):
        g[1 + i] = control_name(name)
    for c, u in ((0x1C, 0x2192), (0x1D, 0x2190), (0x1E, 0x2191), (0x1F, 0x2193)):
        g[c] = misaki[u]
    for c in range(0x21, 0x7F):
        if c != 0x60:      # no backquote in this character set
            g[c] = misaki[ascii_to_full(c)]
    for c, v in blocks_8(8).items():
        g[c] = v
    for c in range(0xA1, 0xE0):
        g[c] = misaki[half_kana_to_full(c)]
    for c, v in symbols_8x8().items():
        g[c] = v
    for c, ch in zip(range(0xF1, 0xF8), "円年月日時分秒"):
        g[c] = misaki[ord(ch)]
    return g


def font8x16(a16, g8):
    g = [[0] * 16 for _ in range(256)]
    for c in list(range(0x21, 0x7F)) + list(range(0xA1, 0xE0)):
        if c != 0x60 and c in a16:
            g[c] = a16[c]
    for c, v in blocks_8(16).items():
        if c != 0x80:      # empty in this set, as in NEC's
            g[c] = v
    for c in range(0xE0, 0xF8):
        g[c] = stretch(g8[c])
    return g


def cell_of(j1, j2):
    if 0x30 <= j1 <= 0x4F:
        return (j2 >> 5) * 0x400 + (j1 & 0x1F) * 0x20 + (j2 & 0x1F)
    if 0x50 <= j1 <= 0x6F:
        return (j2 >> 5) * 0x400 + ((j1 - 0x50) & 0x1F) * 0x20 + (j2 & 0x1F)
    return (j2 >> 5) * 0x100 + (j1 & 0x07) * 0x20 + (j2 & 0x1F)


def kanji_roms(k16, g8, g16):
    roms = [bytearray(0x20000), bytearray(0x20000)]
    k1 = roms[0]
    for c in range(256):
        k1[c * 16:c * 16 + 16] = bytes(g16[c])
        k1[0x1000 + c * 8:0x1000 + c * 8 + 8] = bytes(g8[c])
    for code, rows in k16.items():
        j1, j2 = code >> 8, code & 0xFF
        if not (0x21 <= j2 <= 0x7E) or not (0x21 <= j1 <= 0x28 or 0x30 <= j1 <= 0x74):
            continue
        rom = roms[0] if j1 < 0x50 else roms[1]
        at = cell_of(j1, j2) * 32
        for r, bits in enumerate(rows[:16]):
            rom[at + r * 2] = bits >> 8
            rom[at + r * 2 + 1] = bits & 0xFF
    return roms


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--misaki", required=True, help="misaki_gothic.bdf (8x8, Unicode)")
    ap.add_argument("--k16", required=True, help="shnmk16.bdf (16x16, JIS X 0208)")
    ap.add_argument("--a16", required=True, help="shnm8x16r.bdf (8x16, JIS X 0201)")
    ap.add_argument("--out", required=True, help="folder to write font.rom, kanji1.rom, kanji2.rom")
    a = ap.parse_args()
    misaki, size = load_bdf(a.misaki)
    assert size == (8, 8), size
    k16, size = load_bdf(a.k16)
    assert size == (16, 16), size
    a16, size = load_bdf(a.a16)
    assert size == (8, 16), size
    g8 = font8(misaki)
    g16 = font8x16(a16, g8)
    k1, k2 = kanji_roms(k16, g8, g16)
    os.makedirs(a.out, exist_ok=True)
    with open(os.path.join(a.out, "font.rom"), "wb") as f:
        f.write(bytes(b for g in g8 for b in g))
    with open(os.path.join(a.out, "kanji1.rom"), "wb") as f:
        f.write(k1)
    with open(os.path.join(a.out, "kanji2.rom"), "wb") as f:
        f.write(k2)
    print("wrote font.rom, kanji1.rom, kanji2.rom to", a.out)


if __name__ == "__main__":
    main()

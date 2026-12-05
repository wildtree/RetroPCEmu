"""Build the font data of the FM-7's replacement ROMs (machines/roms/fm7) from free
bitmap fonts.

usage: python tools/make_fm7_roms.py --misaki misaki_gothic.bdf --k16 shnmk16.bdf
           --out machines/roms/fm7

Writes into <out>:
  font8.inc   the sub system ROM's 8x8 character generator (D800h-DFFFh: 256
              characters of 8 bytes, top row first), as assembler source that
              subsys_c.asm includes
  KANJI.ROM   the kanji ROM card (JIS level 1 and the non-kanji rows, 16x16),
              128KB in the layout below

The FM-7 character set is the PC-8001's (JIS X 0201 with the same block, line and
card symbols), so the glyphs are those of tools/make_font_roms.py, with the FM-7's
own differences: a backquote at 60h, DEL's name at 7Fh, the upper-half
triangles at E6h/E7h the other way round, the kanji / symbols
〒市区町村人 at F8h-FDh and a checker pattern at FEh.

Kanji ROM layout (FM-7 system specification 1.17): the address written to
FD20h/FD21h is a 12-bit character number and a 4-bit row; FD22h reads the
row's left byte and FD23h its right byte, so the file holds a character as 32
bytes (16 rows of left byte, right byte) at number * 32. For JIS code j1 j2,
with g = j2 >> 5 (1: 21h-3Fh, 2: 40h-5Fh, 3: 60h-7Eh):
  j1 21h-27h    number = (0, 200h, 100h)[g-1] + (j1 & 07h) * 20h + (j2 & 1Fh)
  j1 30h-4Fh    number = (g + 1 + 3 * ((j1 >> 4) - 3)) * 200h
                         + (j1 & 0Fh) * 20h + (j2 & 1Fh)
Number 0 is the space. Row 28h (the box drawing characters) is not in the ROM.

Glyphs come from:
  * Misaki Gothic (美咲ゴシック, 8x8, by Num Kadoma; free to use, modify and
    redistribute: https://littlelimit.net/misaki.htm): letters, digits, kana,
    〒 and the kanji, from its full-width forms
  * Shinonome (東雲フォント) 0.9.11, shnmk16.bdf, by The Electronic Font Open
    Laboratory (public domain): the kanji ROM
  * tools/make_font_roms.py and this script: the block, line, card and
    control-code symbols, which the font does not have
"""

import argparse
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import make_font_roms as pc  # noqa: E402


def font8(misaki):
    g = pc.font8(misaki)
    g[0x60] = misaki[0xFF40]                                  # `
    g[0x7F] = pc.control_name("DL")                           # DEL
    g[0xE6], g[0xE7] = g[0xE7], g[0xE6]                       # E6h upper right, E7h upper left
    for c, ch in zip(range(0xF8, 0xFE), "〒市区町村人"):
        g[c] = misaki[ord(ch)]
    g[0xFE] = [0xAA, 0x55] * 4                                # checker
    return g


def kanji_number(j1, j2):
    """The kanji ROM's character number for JIS j1 j2, or None if it has none."""
    if not 0x21 <= j2 <= 0x7E:
        return None
    g = j2 >> 5
    if 0x21 <= j1 <= 0x27:
        return (0, 0x200, 0x100)[g - 1] + (j1 & 0x07) * 0x20 + (j2 & 0x1F)
    if 0x30 <= j1 <= 0x4F:
        return (g + 1 + 3 * ((j1 >> 4) - 3)) * 0x200 + (j1 & 0x0F) * 0x20 + (j2 & 0x1F)
    return None


def kanji_rom(k16):
    rom = bytearray(0x20000)
    for code, rows in k16.items():
        n = kanji_number(code >> 8, code & 0xFF)
        if n is None:
            continue
        for r, bits in enumerate(rows[:16]):
            rom[n * 32 + r * 2] = bits >> 8
            rom[n * 32 + r * 2 + 1] = bits & 0xFF
    return rom


def write_inc(path, glyphs):
    out = ["; FM-7 sub system 8x8 font (D800h-DFFFh), made by tools/make_fm7_roms.py",
           "; from Misaki Gothic and drawn symbols: see FONTS.txt. Do not edit.", ""]
    for c, rows in enumerate(glyphs):
        out.append("        fcb " + ",".join("%03Xh" % b for b in rows) + "   ; %02Xh" % c)
    with open(path, "wb") as f:
        f.write(("\n".join(out) + "\n").encode("ascii"))


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--misaki", required=True, help="misaki_gothic.bdf (8x8, Unicode)")
    ap.add_argument("--k16", required=True, help="shnmk16.bdf (16x16, JIS X 0208)")
    ap.add_argument("--out", required=True, help="folder to write font8.inc and KANJI.ROM")
    a = ap.parse_args()
    misaki, size = pc.load_bdf(a.misaki)
    assert size == (8, 8), size
    os.makedirs(a.out, exist_ok=True)
    k16, size = pc.load_bdf(a.k16)
    assert size == (16, 16), size
    write_inc(os.path.join(a.out, "font8.inc"), font8(misaki))
    with open(os.path.join(a.out, "KANJI.ROM"), "wb") as f:
        f.write(kanji_rom(k16))
    print("wrote font8.inc and KANJI.ROM to", a.out)


if __name__ == "__main__":
    main()

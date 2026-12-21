"""Build a stand-in for the X68000's character generator ROM (CGROM, 768KB at
F00000h-FBFFFFh) from free fonts.

usage: python tools/make_x68k_cgrom.py --kh <folder of KH-Dot-*.ttf> \
           --pc98 machines/roms/pc98/FONT.ROM --out machines/roms/x68000 \
           [--preview preview.png]

Needs Pillow (its FreeType renders the fonts' own bitmaps at their pixel sizes).

Layout (offsets from F00000h; a glyph is stored row by row, top row first,
each row in whole bytes, most significant bit = leftmost dot):
  000000h  16x16 full-width characters (32 bytes)
  03A000h  8x8 half-width characters (256 x 8 bytes)
  03A800h  8x16 half-width characters (256 x 16 bytes)
  03B800h  6x12 half-width characters (256 x 12 bytes, the left 6 bits of a byte)
  03D000h  12x24 half-width characters (256 x 48 bytes, the left 12 bits of a word)
  040000h  24x24 full-width characters (72 bytes)
A full-width character with JIS code j1 j2 is glyph number
  (j1 - 21h) * 94 + (j2 - 21h)       for j1 = 21h-28h
  (j1 - 21h - 7) * 94 + (j2 - 21h)   for j1 = 30h-74h (rows 29h-2Fh are not there)

Half-width codes: 20h-7Eh ASCII but 5Ch the yen sign and 7Eh the overline;
80h backslash (the slash mirrored: the fonts draw U+005C as the yen sign), 81h
tilde, 82h broken bar (the vertical bar with a gap); 86h-9Fh and E0h-FDh hiragana in the
places of the katakana A6h-BFh and C0h-DDh (this script narrows the full-width
hiragana for them); A1h-DFh katakana. The 8x16 "$" loses the ends of its bar, so
that one above another does not join.

Glyphs:
  * KH Dot Font (KHドットフォント) 1.00.20150527, SIL Open Font License 1.1:
    KH-Dot-Kodenmachou-16 / -12 (16 and 12 dots), KH-Dot-Hibiya-24 (24 dots);
    a character the face lacks comes from the other faces of that size.
  * machines/roms/pc98/FONT.ROM (from Misaki Gothic): the 8x8 characters.
  * this script: the box-drawing characters (JIS row 28h) a face lacks.
"""

import argparse
import os

from PIL import Image, ImageDraw, ImageFont

KANJI16 = 0x00000
ANK8 = 0x3A000
ANK16 = 0x3A800
ANK12 = 0x3B800
ANK24 = 0x3D000
KANJI24 = 0x40000
SIZE = 0xC0000

FACES = {
    16: ["Kodenmachou-16", "Kagurazaka-16", "Dougenzaka-16", "Hatchoubori-16", "Akihabara-16", "Kabutochou-16", "Ningyouchou-16"],
    12: ["Kodenmachou-12", "Kagurazaka-12", "Dougenzaka-12"],
    24: ["Hibiya-24"],
}

# JIS X 0208 and Windows map a few characters to different code points
ALT = {0x2016: 0x2225, 0x2212: 0xFF0D, 0x301C: 0xFF5E, 0x00A2: 0xFFE0, 0x00A3: 0xFFE1, 0x00AC: 0xFFE2, 0x2014: 0x2015}
ALT.update({v: k for k, v in list(ALT.items())})


def jis_rows():
    return list(range(0x21, 0x29)) + list(range(0x30, 0x75))


def glyph_index(j1, j2):
    return ((j1 - 0x21) if j1 < 0x30 else (j1 - 0x21 - 7)) * 94 + (j2 - 0x21)


def jis_char(j1, j2):
    try:
        return bytes([0x80 | j1, 0x80 | j2]).decode("euc_jp")
    except UnicodeDecodeError:
        return None


class Face:
    def __init__(self, path, size):
        self.size = size
        self.font = ImageFont.truetype(path, size)
        # where the em box starts in a rendering at (0, 0): the fonts' full-width
        # black square fills it
        self.dy = -self.raw(chr(0x25A0)).getbbox()[1] if size == 12 else 0
        self.notdef = self.raw(chr(0xE000)).tobytes()

    def raw(self, ch):
        im = Image.new("1", (self.size * 2, self.size * 2), 0)
        ImageDraw.Draw(im).text((0, 0), ch, font=self.font, fill=1)
        return im

    def render(self, ch, w):
        """Rows of `w` dots (ints, bit w-1 = leftmost), or None if the face lacks it."""
        im = self.raw(ch)
        if im.tobytes() == self.notdef:
            return None
        if ch.strip() and im.getbbox() is None:
            return None
        rows = []
        for y in range(self.size):
            sy = y - self.dy
            bits = 0
            for x in range(w):
                bits = (bits << 1) | (1 if 0 <= sy < im.height and im.getpixel((x, sy)) else 0)
            rows.append(bits)
        return rows


def find(faces, ch, w):
    for code in [ord(ch)] + ([ALT[ord(ch)]] if ord(ch) in ALT else []):
        for f in faces:
            g = f.render(chr(code), w)
            if g is not None:
                return g
    return None


def box_drawing(ch, n):
    """JIS row 28h (box drawing, light and heavy) on an n x n cell."""
    import unicodedata

    name = unicodedata.name(ch, "")
    if not name.startswith("BOX DRAWINGS"):
        return None
    words = name.split()[2:]
    arms = {}
    i = 0
    # e.g. "LIGHT DOWN AND RIGHT", "HEAVY VERTICAL AND LEFT LIGHT", "LIGHT HORIZONTAL"
    weight = "LIGHT"
    pending = []
    for wd in words:
        if wd in ("LIGHT", "HEAVY"):
            for p in pending:
                arms[p] = wd
            pending = []
            weight = wd
        elif wd == "VERTICAL":
            pending += ["UP", "DOWN"]
        elif wd == "HORIZONTAL":
            pending += ["LEFT", "RIGHT"]
        elif wd in ("UP", "DOWN", "LEFT", "RIGHT"):
            pending.append(wd)
    for p in pending:
        arms[p] = weight
    grid = [[0] * n for _ in range(n)]
    c = n // 2 - 1

    def put(x, y):
        if 0 <= x < n and 0 <= y < n:
            grid[y][x] = 1

    for arm, wt in arms.items():
        t = 2 if wt == "HEAVY" else 1
        if n >= 24:
            t += 1
        for k in range(t):
            o = c + k - (t - 1) // 2
            if arm == "UP":
                for y in range(0, c + 1 + t // 2):
                    put(o, y)
            if arm == "DOWN":
                for y in range(c - (t - 1) // 2, n):
                    put(o, y)
            if arm == "LEFT":
                for x in range(0, c + 1 + t // 2):
                    put(x, o)
            if arm == "RIGHT":
                for x in range(c - (t - 1) // 2, n):
                    put(x, o)
    return [int("".join(map(str, r)), 2) for r in grid]


def narrow(rows, w):
    """Halve a full-width glyph of 2w dots across (a dot where either of a pair is)."""
    out = []
    for r in rows:
        b = 0
        for x in range(w):
            pair = (r >> (2 * w - 2 - 2 * x)) & 3
            b = (b << 1) | (1 if pair else 0)
        out.append(b)
    return out


def store(rom, off, rows, w):
    nb = (w + 7) // 8
    for y, r in enumerate(rows):
        v = r << (nb * 8 - w)
        rom[off + y * nb: off + (y + 1) * nb] = v.to_bytes(nb, "big")


HIRA = "をぁぃぅぇぉゃゅょっーあいうえおかきくけこさしすせそ" + "たちつてとなにぬねのはひふへほまみむめもやゆよらりるれろわん"


def ank_char(code):
    if 0x21 <= code <= 0x7E:
        return {0x5C: "\u00A5", 0x7E: "\u203E"}.get(code, chr(code))
    if code == 0x20:
        return " "
    if 0xA1 <= code <= 0xDF:
        return chr(0xFF61 + code - 0xA1)
    return None


def hira_char(code):
    if 0x86 <= code <= 0x9F:
        return HIRA[code - 0x86]
    if 0xE0 <= code <= 0xFD:
        return HIRA[26 + code - 0xE0]
    return None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--kh", required=True)
    ap.add_argument("--pc98", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--preview")
    a = ap.parse_args()
    faces = {n: [Face(os.path.join(a.kh, "KH-Dot-%s.ttf" % f), n) for f in names] for n, names in FACES.items()}
    rom = bytearray(SIZE)
    missing = {16: 0, 24: 0}

    # full-width
    for j1 in jis_rows():
        for j2 in range(0x21, 0x7F):
            ch = jis_char(j1, j2)
            if ch is None:
                continue
            i = glyph_index(j1, j2)
            for n, base in ((16, KANJI16), (24, KANJI24)):
                g = find(faces[n], ch, n) or box_drawing(ch, n)
                if g is None:
                    missing[n] += 1
                    continue
                store(rom, base + i * n * n // 8, g, n)

    # half-width
    pc98 = open(a.pc98, "rb").read()
    for code in range(256):
        ch = ank_char(code)
        hira = hira_char(code)
        for n, w, base in ((16, 8, ANK16), (12, 6, ANK12), (24, 12, ANK24)):
            g = None
            if code == 0x80:
                # the fonts draw U+005C as a yen sign: mirror the slash
                g = [int(format(r, "0%db" % w)[::-1], 2) for r in find(faces[n], "/", w)]
            elif code == 0x81:
                full = find(faces[n], "\uFF5E", 2 * w)
                g = find(faces[n], "~", w) or (narrow(full, w) if full else None)
            elif code == 0x82:
                # the broken bar: the vertical bar with a gap in the middle
                g = list(find(faces[n], "|", w))
                for y in range(n // 2 - 1, n // 2 + 1):
                    g[y] = 0
            elif ch is not None:
                g = find(faces[n], ch, w)
                if ch == "$" and g[0] and g[-1]:
                    # its bar fills the 16-dot cell: in a column of "$" (SWITCH.X's
                    # palette table) the bars would join into one line
                    g = [0] + g[1:-1] + [0]
            elif hira is not None:
                full = find(faces[n], hira, 2 * w)
                g = narrow(full, w) if full else None
            if g is not None:
                store(rom, base + code * n * ((w + 7) // 8), g, w)
        # 8x8: the PC-98 font's, where the two character sets agree
        if 0x20 <= code <= 0x7E or 0xA1 <= code <= 0xDF:
            rom[ANK8 + code * 8: ANK8 + code * 8 + 8] = pc98[code * 8: code * 8 + 8]

    os.makedirs(a.out, exist_ok=True)
    with open(os.path.join(a.out, "cgrom.rom"), "wb") as f:
        f.write(rom)
    print("missing: 16x16 %d, 24x24 %d" % (missing[16], missing[24]))

    if a.preview:
        # rows 21h-28h, 30h-31h of both sizes and the half-width sets
        rows = [r for r in jis_rows() if r < 0x32]
        img = Image.new("1", (94 * 24 + 8, len(rows) * 2 * 26 + 2 * (8 + 16 + 12 + 24) + 40), 0)
        px = img.load()

        def blit(off, w, h, x0, y0):
            nb = (w + 7) // 8
            for y in range(h):
                v = int.from_bytes(rom[off + y * nb: off + (y + 1) * nb], "big")
                for x in range(w):
                    if v >> (nb * 8 - 1 - x) & 1:
                        px[x0 + x, y0 + y] = 1

        y = 4
        for r in rows:
            for c in range(94):
                blit(KANJI16 + glyph_index(r, 0x21 + c) * 32, 16, 16, 4 + c * 24, y)
            y += 26
        for r in rows:
            for c in range(94):
                blit(KANJI24 + glyph_index(r, 0x21 + c) * 72, 24, 24, 4 + c * 24, y)
            y += 26
        for base, w, h in ((ANK8, 8, 8), (ANK16, 8, 16), (ANK12, 6, 12), (ANK24, 12, 24)):
            nb = (w + 7) // 8
            for code in range(256):
                blit(base + code * h * nb, w, h, 4 + (code % 128) * (w + 2), y + (code // 128) * (h + 1))
            y += 2 * h + 4
        img.save(a.preview)


if __name__ == "__main__":
    main()

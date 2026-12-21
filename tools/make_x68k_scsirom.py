#!/usr/bin/env python3
"""Make stand-in X68000 SCSI ROMs from a Human68k 3.02 system disk.

    python tools/make_x68k_scsirom.py HUMAN302.XDF [OUTDIR]

writes SCSIINROM.DAT (the SCSI inside the XVI and later models: 8KB at FC0000h)
and SCSIEXROM.DAT (the CZ-6BS1 board: 8KB at EA0000h, the ROM from EA0020h) to
OUTDIR (default: the current folder). Put them with the IPL ROM, in
<data dir>/X68000 XVI/ROM. The disk image may be an XDF (the raw 2HD sectors) or
FORMAT.X itself.

A SCSI ROM holds a boot routine and the SCSI IOCS (_SCSIDRV, IOCS call $F5).
The IOCS here is SHARP's: the copy that Human68k 3.02's FORMAT.X carries in the
SCSI driver it writes to hard disks (5944 bytes), taken from the user's own disk
and never stored in this repository. The boot routine, the initialisation and
the device installer around it are this emulator's own (x68k_scsirom.s, its
assembled bytes below), not SHARP's ROM.
"""

import struct
import sys
import zlib
from pathlib import Path

# x68k_scsirom.s, assembled and linked at 0 (see its head): the ROM's first
# 400h bytes, the zeros at the end left out
BOOT = bytes.fromhex(
    "0000008000000080000000800000008000000080000000800000008000000080"
    "000000f853435349494e00005343534920524f4d2028526574726f5043456d75"
    "207374616e642d696e2920312e30300000000000000000000000000000000000"
    "00000000000000000000000053435349000001e20000053848756d616e36386b"
    "708e4e4f028000ffffff41faff749088e4880c80000000086400005a28006100"
    "005843f82000610000d06600004874007608eaab722170f54e4f4a8066000036"
    "0c91583638536600002c0ca94353493100046600002041e904000c1000606600"
    "0014303c00ff22d851c8fffc43f8200070004ed170ff4e7548e7804243fa043a"
    "21c907d42c7a042e0c39005600ed006f672e13fc003100e8e00d7007bdfc00e9"
    "60206702700f13c000ed0070423900ed007113fc005600ed006f423900e8e00d"
    "1d7c00900003103900ed0070020000071d400001422e0005422e0011422e0017"
    "422e0019422e001b422e001d1d7c001000034cdf42014e7548e751007e137224"
    "70f54e4f4a80671e0c80ffffffff674a0c800000000266087612722c70f54e4f"
    "51cfffdc6034722570f54e4f4a80662a202900047a000c800000010067147a01"
    "0c8000000200670a7a020c8000000400660870004cdf008a4e7570ff4cdf008a"
    "4e7548e7dffe24497eff708e4e4f028000ffffff41fafe0a9088e4880c800000"
    "000864042e0060084a4266046100feea2c02780038060c440008640000da1039"
    "00ed007002000007b800670000c4224a6100ff46660000ba74007640eaab7221"
    "70f54e4f4a80660000a80c92583638536600009e0caa43534931000466000092"
    "0caa5836384b0800660000860caa015343480c0e6600007a484641ea0810720e"
    "0c9048756d6166240ca86e36386b0004661a0828000000086612b847620e650a"
    "4a28000866045246600a524641e8001051c9ffce484641ea0c00224a323c0cff"
    "22d851c9fffc200a204ad1a80006d1a8000a72ffb2906706d190205060ec2206"
    "484111410016240652424cdf7ffb4e7552466000ff1e74ff4cdf7ffb4e75"
)
# the long words holding absolute addresses (the ROM's base is added)
RELOCS = [0x00, 0x04, 0x08, 0x0C, 0x10, 0x14, 0x18, 0x1C, 0x20, 0x70, 0x74]
IOCS_OFF = 0x400
IOCS_LEN = 5944
# the IOCS's SPC base (a long word in it) and its check with that word as 0
IOCS_SPC = 0x134
IOCS_CRC = 0x59378101
IOCS_HEAD = bytes.fromhex("48e7080070f5720a4e4f0c800000000464366100")


def xdf_file(img: bytes, path: str) -> bytes:
    """A file from a Human68k 2HD disk (1024-byte sectors: FAT at 1, the root at 5-10)."""
    ss = 1024
    fat = img[ss : ss * 3]

    def chain(c):
        while 2 <= c < 0xFF8:
            yield c
            o = c * 3 // 2
            v = fat[o] | fat[o + 1] << 8
            c = v >> 4 if c & 1 else v & 0xFFF

    def read(c, size):
        return b"".join(img[(9 + x) * ss : (10 + x) * ss] for x in chain(c))[:size]

    data = img[5 * ss : 11 * ss]
    parts = path.upper().split("\\")
    for k, p in enumerate(parts):
        for i in range(0, len(data), 32):
            e = data[i : i + 32]
            if len(e) < 32 or e[0] == 0:
                break
            if e[0] == 0xE5:
                continue
            name = e[:8].rstrip(b" ").decode("ascii", "replace")
            ext = e[8:11].rstrip(b" ").decode("ascii", "replace")
            full = name + ("." + ext if ext else "")
            if full.upper() == p:
                cl = struct.unpack("<H", e[26:28])[0]
                size = struct.unpack("<I", e[28:32])[0]
                if k == len(parts) - 1:
                    return read(cl, size)
                data = read(cl, 1 << 20)
                break
        else:
            raise SystemExit(f"{path}: not on the disk")
    raise SystemExit(f"{path}: not on the disk")


def iocs_from(data: bytes) -> bytes:
    i = data.find(IOCS_HEAD)
    if i < 0 or len(data) < i + IOCS_LEN:
        raise SystemExit("no SCSI IOCS found: give Human68k 3.02's system disk (or its FORMAT.X)")
    block = bytearray(data[i : i + IOCS_LEN])
    block[IOCS_SPC : IOCS_SPC + 4] = bytes(4)
    if zlib.crc32(bytes(block)) != IOCS_CRC:
        raise SystemExit("the SCSI IOCS found is not the one this tool knows (Human68k 3.02's FORMAT.X)")
    return bytes(block)


def make(iocs: bytes, base: int, label: bytes, spc: int, at: int) -> bytes:
    rom = bytearray(BOOT[:IOCS_OFF].ljust(IOCS_OFF, b"\0"))
    for r in RELOCS:
        v = struct.unpack(">I", rom[r : r + 4])[0]
        rom[r : r + 4] = struct.pack(">I", v + base)
    rom[0x24:0x2A] = label
    rom += iocs
    rom[IOCS_OFF + IOCS_SPC : IOCS_OFF + IOCS_SPC + 4] = struct.pack(">I", spc)
    out = bytearray(b"\xff" * 0x2000)
    out[at : at + len(rom)] = rom
    return bytes(out)


def main():
    if len(sys.argv) < 2:
        raise SystemExit(__doc__)
    src = Path(sys.argv[1]).read_bytes()
    out = Path(sys.argv[2]) if len(sys.argv) > 2 else Path(".")
    data = src if src[:2] == b"HU" else xdf_file(src, "BIN\\FORMAT.X")
    iocs = iocs_from(data)
    (out / "SCSIINROM.DAT").write_bytes(make(iocs, 0xFC0000, b"SCSIIN", 0xE96020, 0))
    (out / "SCSIEXROM.DAT").write_bytes(make(iocs, 0xEA0020, b"SCSIEX", 0xEA0000, 0x20))
    print(f"wrote {out / 'SCSIINROM.DAT'} and {out / 'SCSIEXROM.DAT'}")


if __name__ == "__main__":
    main()

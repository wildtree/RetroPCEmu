//! The PC-98 ROM dump disk: a 1.44MB FAT12 image that boots on a PC-9801 / PC-9821
//! (machines/roms/pc98/romdump.asm) and saves the machine's ROMs into its own files.
//! The files are laid out here from the table in the dumper, each in consecutive
//! sectors with its final size, so the dumper only writes sectors.

use crate::builtin_file;

const SECTOR: usize = 512;
const SECTORS: usize = 2880;
const RESERVED: usize = 33;
const FAT_SECTORS: usize = 9;
const ROOT_ENTRIES: usize = 224;
const DATA_LBA: usize = RESERVED + 2 * FAT_SECTORS + ROOT_ENTRIES * 32 / SECTOR;

const README: &str = "\
PC-98 ROM dump disk (made by the emu project's pc98_romdisk)

Boot a PC-9801 / PC-9821 from this disk (1.44MB). It writes the files below
on this disk, then stops: take the disk out and turn the machine off. Each file
is written before the next step starts, and RESULT.TXT after every step (the
addresses, OK or ERROR with the BIOS's code, and a 16-bit sum of each file).

  RESULT.TXT    what happened
  WORKAREA.BIN  0000:0000-05FF: the vectors and the BIOS work area
  MEMSW.BIN     A3FE0h-A3FFFh: the memory switches
  BIOS.ROM      E8000h-FFFFFh as the CPU sees it. A 386 or later PC-9821 may run
                its BIOS from shadow RAM: then this is that copy.
  SOUND.ROM     CC000h-CFFFFh: the sound BIOS
  FONT.ROM      the character generator, read through ports A1h/A3h/A5h/A9h, in
                the FONT.ROM layout: 0000h 8x8 (not readable, zero), 0800h 8x16
                ANK, 1800h 16x16 for JIS rows 21h-7Ch (left half, right half)
  EXTROM.BIN    C0000h-DFFFFh: expansion ROMs (sound, IDE, the 9821's own BIOS)
  BANK0-7.BIN   386 or later only: the ROM's 32KB banks, selected by port 043Fh
                (E0h + 2n) and read at FFFF8000h. Bank 4 is ITF, 5 N88-BASIC(86),
                6 and 7 the BIOS (F0000h, F8000h). The bank that was shown before
                is selected again at the end.

The files have their final sizes from the start; one that was not reached holds
zeros.
";

/// One file of the dumper's table.
struct Entry {
    name: [u8; 11],
    size: usize,
    lba: usize,
    sectors: usize,
}

/// The table at "ROMDUMP1" in the dumper.
fn entries(code: &[u8]) -> Vec<Entry> {
    let at = code.windows(8).position(|w| w == b"ROMDUMP1").expect("the file table") + 8;
    let w = |o: usize| u16::from_le_bytes([code[o], code[o + 1]]) as usize;
    let n = w(at);
    (0..n)
        .map(|i| {
            let e = at + 2 + i * 19;
            Entry { name: code[e..e + 11].try_into().unwrap(), size: w(e + 11) | w(e + 13) << 16, lba: w(e + 15), sectors: w(e + 17) }
        })
        .collect()
}

/// The disk image, 1474560 bytes (raw, sector after sector).
pub fn pc98_romdump_disk() -> Vec<u8> {
    let code = builtin_file("roms/pc98/romdump.rom").expect("romdump.asm is built in");
    assert!(code.len() <= RESERVED * SECTOR, "the dumper fits in the reserved sectors");
    let mut img = vec![0u8; SECTORS * SECTOR];
    img[..code.len()].copy_from_slice(code);

    let mut fat = vec![0u8; FAT_SECTORS * SECTOR];
    let mut set = |n: usize, v: u16| {
        let o = n * 3 / 2;
        if n & 1 == 0 {
            fat[o] = v as u8;
            fat[o + 1] = (fat[o + 1] & 0xF0) | (v >> 8) as u8 & 0x0F;
        } else {
            fat[o] = (fat[o] & 0x0F) | (v << 4) as u8;
            fat[o + 1] = (v >> 4) as u8;
        }
    };
    set(0, 0xFF0);
    set(1, 0xFFF);

    let mut dir = vec![0u8; ROOT_ENTRIES * 32];
    // the volume label
    dir[..11].copy_from_slice(b"ROMDUMP    ");
    dir[11] = 0x08;
    // 2026-12-10 00:00
    let date: u16 = ((2026 - 1980) << 9) | (12 << 5) | 10;
    let mut next = DATA_LBA;
    for (i, e) in entries(code).iter().enumerate() {
        assert_eq!(e.lba, next, "{}: the files follow each other", String::from_utf8_lossy(&e.name));
        next += e.sectors;
        let (size, text): (usize, Option<Vec<u8>>) = match &e.name {
            b"README  TXT" => {
                let t = README.replace('\n', "\r\n").into_bytes();
                (t.len(), Some(t))
            }
            b"RESULT  TXT" => {
                let mut t = vec![b' '; e.size];
                let msg = b"The dumper has not run yet.\r\n";
                t[..msg.len()].copy_from_slice(msg);
                t[e.size - 2..].copy_from_slice(b"\r\n");
                (e.size, Some(t))
            }
            _ => (e.size, None),
        };
        assert!(size <= e.sectors * SECTOR);
        if let Some(t) = text {
            img[e.lba * SECTOR..e.lba * SECTOR + t.len()].copy_from_slice(&t);
        }
        let first = e.lba - DATA_LBA + 2;
        let clusters = size.div_ceil(SECTOR).max(1);
        for c in 0..clusters {
            set(first + c, if c + 1 == clusters { 0xFFF } else { (first + c + 1) as u16 });
        }
        let d = &mut dir[(i + 1) * 32..(i + 2) * 32];
        d[..11].copy_from_slice(&e.name);
        d[11] = 0x20;
        d[24..26].copy_from_slice(&date.to_le_bytes());
        d[26..28].copy_from_slice(&(first as u16).to_le_bytes());
        d[28..32].copy_from_slice(&(size as u32).to_le_bytes());
    }
    assert!(next <= SECTORS);
    for f in 0..2 {
        let o = (RESERVED + f * FAT_SECTORS) * SECTOR;
        img[o..o + fat.len()].copy_from_slice(&fat);
    }
    let o = (RESERVED + 2 * FAT_SECTORS) * SECTOR;
    img[o..o + dir.len()].copy_from_slice(&dir);
    img
}

/// The files of an image the dumper has run on: (8.3 name, contents), read through
/// the FAT as a PC would.
pub fn pc98_romdump_files(img: &[u8]) -> Vec<(String, Vec<u8>)> {
    let fat = &img[RESERVED * SECTOR..(RESERVED + FAT_SECTORS) * SECTOR];
    let get = |n: usize| -> usize {
        let o = n * 3 / 2;
        let v = u16::from_le_bytes([fat[o], fat[o + 1]]);
        (if n & 1 == 0 { v & 0xFFF } else { v >> 4 }) as usize
    };
    let dir = &img[(RESERVED + 2 * FAT_SECTORS) * SECTOR..DATA_LBA * SECTOR];
    let mut out = vec![];
    for d in dir.chunks(32) {
        if d[0] == 0 {
            break;
        }
        if d[11] & 0x18 != 0 {
            continue;
        }
        let name = format!("{}.{}", String::from_utf8_lossy(&d[..8]).trim_end(), String::from_utf8_lossy(&d[8..11]).trim_end());
        let size = u32::from_le_bytes(d[28..32].try_into().unwrap()) as usize;
        let mut c = u16::from_le_bytes([d[26], d[27]]) as usize;
        let mut data = vec![];
        while (2..0xFF0).contains(&c) && data.len() < size {
            let o = (DATA_LBA + c - 2) * SECTOR;
            data.extend_from_slice(&img[o..o + SECTOR]);
            c = get(c);
        }
        data.truncate(size);
        out.push((name, data));
    }
    out
}

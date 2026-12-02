//! The PC-8801FH-IPL machine and its built-in replacement ROMs
//! (machines/roms/pc8801fh-ipl): they need no ROM files, so these always run.
//! A test disk's boot sector drives the disk unit through the documented
//! commands and leaves what it got in memory.

use emu_modules::emu_core::{self, FileSystem, Machine, StdFs, SEC};
use std::path::PathBuf;

/// The stock files from the source tree, the ROMs from the built-in set only (no
/// user ROMs can stand in).
struct BuiltinRoms(StdFs);

impl FileSystem for BuiltinRoms {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        self.0.read(path)
    }
    fn read_rom(&self, _machine: &str, rom_dir: &str, file: &str) -> Result<Vec<u8>, String> {
        emu_modules::builtin_file(&format!("{}/{}", rom_dir, file)).map(|d| d.to_vec()).ok_or_else(|| format!("{}: not built in", file))
    }
}

fn machine() -> Machine {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let fs = BuiltinRoms(StdFs::new(root.join("machines")));
    emu_core::build("pc8801fh_ipl.toml", &fs, &emu_modules::registry()).expect("machine builds")
}

/// Contents of a sector on the test disk: different for every byte of every sector.
fn pattern(track: usize, sector: usize, i: usize) -> u8 {
    (track * 17 + sector * 3 + i) as u8
}

/// A 2D disk (80 tracks of 16 x 256-byte sectors) with `ipl` from track 0 sector 1 on.
fn d88(ipl: &[u8]) -> Vec<u8> {
    let mut tracks = vec![];
    for t in 0..80usize {
        let mut tr = vec![];
        for s in 1..=16usize {
            let mut hdr = [0u8; 16];
            hdr[0] = (t / 2) as u8;
            hdr[1] = (t % 2) as u8;
            hdr[2] = s as u8;
            hdr[3] = 1;
            hdr[4] = 16;
            hdr[14] = 0x00;
            hdr[15] = 0x01; // 256 bytes
            tr.extend_from_slice(&hdr);
            let mut data: Vec<u8> = (0..256).map(|i| pattern(t, s, i)).collect();
            if t == 0 && (s - 1) * 256 < ipl.len() {
                let part = &ipl[(s - 1) * 256..(s * 256).min(ipl.len())];
                data.fill(0);
                data[..part.len()].copy_from_slice(part);
            }
            tr.extend_from_slice(&data);
        }
        tracks.push(tr);
    }
    let mut out = vec![0u8; 0x2B0];
    out[..4].copy_from_slice(b"TEST");
    let mut off = 0x2B0u32;
    for (i, t) in tracks.iter().enumerate() {
        out[0x20 + i * 4..0x24 + i * 4].copy_from_slice(&off.to_le_bytes());
        off += t.len() as u32;
    }
    out[0x1C..0x20].copy_from_slice(&off.to_le_bytes());
    for t in &tracks {
        out.extend_from_slice(t);
    }
    out
}

/// Sector data of a D88 image (track, sector 1-16).
fn sector(img: &[u8], track: usize, sec: usize) -> Vec<u8> {
    let mut o = u32::from_le_bytes(img[0x20 + track * 4..0x24 + track * 4].try_into().unwrap()) as usize;
    loop {
        let size = u16::from_le_bytes([img[o + 14], img[o + 15]]) as usize;
        if img[o + 2] as usize == sec {
            return img[o + 16..o + 16 + size].to_vec();
        }
        o += 16 + size;
    }
}

/// Host side of the handshake, as a boot program would have it.
const HOST_IO: &str = "
cmd:    push af
        ld a,0Fh            ; ATN
        out (0FFh),a
.rfd:   in a,(0FEh)
        and 2
        jr z,.rfd
        ld a,0Eh
        out (0FFh),a
        pop af
        jr put
dat:    push af
.rfd:   in a,(0FEh)
        and 2
        jr z,.rfd
        pop af
put:    out (0FDh),a
        ld a,09h            ; DAV
        out (0FFh),a
.dac:   in a,(0FEh)
        and 4
        jr z,.dac
        ld a,08h
        out (0FFh),a
.ndac:  in a,(0FEh)
        and 4
        jr nz,.ndac
        ret
get:    ld a,0Bh            ; RFD
        out (0FFh),a
.dav:   in a,(0FEh)
        and 1
        jr z,.dav
        ld a,0Ah
        out (0FFh),a
        in a,(0FCh)
        push af
        ld a,0Dh            ; DAC
        out (0FFh),a
.ndav:  in a,(0FEh)
        and 1
        jr nz,.ndav
        ld a,0Ch
        out (0FFh),a
        pop af
        ret
getn:   call get            ; BC bytes to HL
        ld (hl),a
        inc hl
        dec bc
        ld a,b
        or c
        jr nz,getn
        ret
fget2:  ld a,0Bh            ; two bytes per handshake, to HL
        out (0FFh),a
.dav:   in a,(0FEh)
        and 1
        jr z,.dav
        ld a,0Ah
        out (0FFh),a
        in a,(0FCh)
        ld (hl),a
        inc hl
        ld a,0Dh
        out (0FFh),a
.ndav:  in a,(0FEh)
        and 1
        jr nz,.ndav
        in a,(0FCh)
        ld (hl),a
        inc hl
        ld a,0Ch
        out (0FFh),a
        ret
";

const BOOT: &str = "
        org 0C000h              ; the boot sector: load the rest (2 sectors) to C100h
        di
        ld sp,0C000h
        ld a,02h
        call cmd
        ld hl,s_rest
        ld b,4
.r:     ld a,(hl)
        inc hl
        call dat
        djnz .r
        ld a,03h
        call cmd
        ld hl,0C100h
        ld bc,512
        call getn
        jp main
s_rest: db 2, 0, 0, 2
include_host_io
        assert $ <= 0C100h, \"boot sector too long\"
        org 0C100h
main:   ld hl,s_read            ; three sectors from track 0 sector 15: runs into track 1
        call seq
        ld de,0B000h            ; status
        call status
        ld a,03h
        call cmd
        ld hl,0A000h
        ld bc,768
        call getn
        call status             ; (B001h)
        ld hl,s_write           ; track 2 sector 5 (cylinder 1, head 0)
        call seq
        ld b,0
.w:     ld a,b
        xor 5Ah
        call dat
        inc b
        jr nz,.w
        call status             ; (B002h)
        ld hl,s_readback        ; ... read back two bytes per handshake
        call seq
        ld a,12h
        call cmd
        ld hl,9000h
        ld b,128
.f:     call fget2
        djnz .f
        ld hl,s_upload          ; a program for the unit's CPU, run there
        call seq
        ld hl,s_fetch           ; what it stored
        call seq
        call get
        ld (de),a               ; (B003h)
        inc de
        ld a,07h                ; drive status
        call cmd
        call get
        ld (de),a               ; (B004h)
        ld a,0AAh
        ld (0B0FFh),a
.halt:  jr .halt
status: ld a,06h                ; result status to (DE), DE+1
        call cmd
        call get
        ld (de),a
        inc de
        ret
seq:    ld a,(hl)               ; command, count, parameters...; 0 ends
        inc hl
        or a
        ret z
        call cmd
        ld b,(hl)
        inc hl
.p:     ld a,(hl)
        inc hl
        call dat
        djnz .p
        jr seq
s_read:     db 02h, 4, 3, 0, 0, 15, 0
s_write:    db 01h, 4, 1, 0, 2, 5, 0
s_readback: db 02h, 4, 1, 0, 2, 5, 0
s_upload:   db 0Ch, 10, 61h, 0, 0, 6, 3Eh, 77h, 32h, 00h, 70h, 0C9h
            db 0Dh, 2, 61h, 0, 0
s_fetch:    db 0Bh, 4, 70h, 0, 0, 1, 0
";

fn boot_program() -> Vec<u8> {
    let a = emu_asm::assemble(&BOOT.replace("include_host_io", HOST_IO)).expect("test program assembles");
    assert!(a.bytes.len() <= 3 * 256, "boot program is {} bytes", a.bytes.len());
    a.bytes
}

fn peek(m: &Machine, a: u32) -> u8 {
    m.peek("main", a).unwrap()
}

#[test]
fn boots_a_disk_and_serves_the_disk_commands() {
    let mut m = machine();
    m.insert_media("fdd0", d88(&boot_program()), "test.d88").unwrap();
    m.run_for(3 * SEC);
    assert_eq!(peek(&m, 0xB0FF), 0xAA, "the boot program did not finish");
    assert_eq!(peek(&m, 0xB000), 0xC0, "status after a read: done, data in the buffer");
    assert_eq!(peek(&m, 0xB001), 0x80, "status after sending the data");
    let want: Vec<u8> = [(0, 15), (0, 16), (1, 1)].iter().flat_map(|&(t, s)| (0..256).map(move |i| pattern(t, s, i))).collect();
    let got: Vec<u8> = (0..768).map(|i| peek(&m, 0xA000 + i)).collect();
    assert_eq!(got, want, "sectors read across the end of track 0");
    assert_eq!(peek(&m, 0xB002), 0x80, "status after a write");
    let written: Vec<u8> = (0..256).map(|i| i as u8 ^ 0x5A).collect();
    let fast: Vec<u8> = (0..256).map(|i| peek(&m, 0x9000 + i)).collect();
    assert_eq!(fast, written, "fast transfer of the sector written");
    assert_eq!(peek(&m, 0xB003), 0x77, "program run in the disk unit");
    assert_eq!(peek(&m, 0xB004), 0x1F, "drive status: a disk in drive 1");
    // the write went to cylinder 1 head 0 (the ROM set both drives double-sided)
    let img = m.save_media("fdd0").unwrap();
    assert_eq!(sector(&img, 2, 5), written);
    assert_eq!(sector(&img, 2, 6), (0..256).map(|i| pattern(2, 6, i)).collect::<Vec<_>>());
}

#[test]
fn waits_for_a_disk_then_boots() {
    let mut m = machine();
    m.run_for(2 * SEC);
    let line: String = (0..40).map(|i| peek(&m, 0xF3C8 + i) as char).collect();
    assert!(line.starts_with("Insert a boot disk"), "{:?}", line);
    m.insert_media("fdd0", d88(&boot_program()), "test.d88").unwrap();
    m.run_for(4 * SEC);
    assert_eq!(peek(&m, 0xB0FF), 0xAA, "did not boot once the disk was in");
}

#[test]
fn fonts_are_built_in() {
    let mut m = machine();
    // the text font: 'A' has ink
    assert!((0..8).any(|r| m.peek("cgfont", 0x41 * 8 + r).unwrap() != 0), "no 8x8 font");
    // the kanji ROM through its ports: JIS 3021h (亜) is cell 601h, 16 rows of 2 bytes
    let rom = emu_modules::builtin_file("roms/pc8801fh-ipl/kanji1.rom").unwrap();
    let mut got = vec![];
    for row in 0..16u32 {
        let addr = 0x601 * 16 + row;
        m.io_write("main_io", 0xE8, addr as u8).unwrap();
        m.io_write("main_io", 0xE9, (addr >> 8) as u8).unwrap();
        got.push(m.io_read("main_io", 0xE9).unwrap());
        got.push(m.io_read("main_io", 0xE8).unwrap());
    }
    assert_eq!(got, rom[0x601 * 32..0x602 * 32]);
    assert!(got.iter().any(|&b| b != 0), "亜 is blank");
}

/// Port 32h bit 4 (TMODE) swaps what the CPU sees at F000h-FFFFh between the
/// high-speed text V-RAM and main RAM, but the picture keeps coming from the text
/// V-RAM either way. LSX-Dodgers flips the bit around every screen write and goes
/// on using those 4KB as ordinary RAM; while the DMA followed the bit, the screen
/// showed its Z80 code.
#[test]
fn the_text_dma_does_not_follow_port_32h_bit_4() {
    let mut m = machine();
    m.run_for(2 * SEC); // the IPL has asked for a disk by now
    assert_eq!(peek(&m, 0xF3C8), b'I', "the message is in the text V-RAM");
    let before: Vec<u32> = m.screen(0).unwrap().pixels.to_vec();

    // main RAM in its place, written through with something that is not text
    m.io_write("main_io", 0x32, 0x10).unwrap();
    for i in 0..40 {
        m.mem_write("main", 0xF3C8 + i, 0xC3).unwrap();
    }
    assert_eq!(peek(&m, 0xF3C8), 0xC3, "the CPU sees main RAM at F000h-FFFFh");
    assert_eq!(m.peek("textdma", 0xF3C8).unwrap(), b'I', "the DMA still fetches the text V-RAM");

    // ... so the picture does not change
    m.run_for(SEC / 30);
    assert!(m.screen(0).unwrap().pixels.iter().eq(before.iter()), "the screen followed the CPU's view");
}

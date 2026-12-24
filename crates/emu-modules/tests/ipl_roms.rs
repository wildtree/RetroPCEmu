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

/// A script has SHIFT (row 08h bit 6, active low) and CAPS (row 0Ah bit 7) set for the
/// character it types next, whatever the keys are doing, is told when that changed
/// something, and the keys have them back afterwards.
#[test]
fn char_ahead_sets_shift_and_caps_and_gives_them_back() {
    let mut m = machine();
    let state = |m: &mut Machine| (m.io_read("main_io", 0x08).unwrap() & 0x40 == 0, m.io_read("main_io", 0x0A).unwrap() & 0x80 == 0);
    let (shift, caps) = (emu_core::key_code("ShiftLeft").unwrap(), emu_core::key_code("CapsLock").unwrap());
    for held in [(false, false), (true, false), (false, true), (true, true)] {
        m.key_event(shift, held.0);
        m.key_event(caps, held.1);
        assert_eq!(state(&mut m), held);
        // CAPS makes a capital, not SHIFT, and is nothing to the other characters
        for (c, want) in [('A', (false, true)), ('B', (false, true)), ('a', (false, false)), ('!', (true, held.1)), ('"', (true, held.1)), ('1', (false, held.1)), ('@', (false, held.1))] {
            let was = state(&mut m);
            assert_eq!(m.char_ahead(Some(c)), was != want, "{:?} after {:?}", c, was);
            assert_eq!(state(&mut m), want, "{:?}, keys held: {:?}", c, held);
        }
        m.char_ahead(None);
        assert_eq!(state(&mut m), held, "the keys have them back");
        assert!(!m.char_ahead(None));
    }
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
    assert_eq!(peek(&m, 0xB004), 0x3F, "drive status: both drives are there, drive 2 empty or not");
    // the write went to cylinder 1 head 0 (the ROM set both drives double-sided)
    let img = m.save_media("fdd0").unwrap();
    assert_eq!(sector(&img, 2, 5), written);
    assert_eq!(sector(&img, 2, 6), (0..256).map(|i| pattern(2, 6, i)).collect::<Vec<_>>());
}

/// The disk unit's uPD765 (no ROM involved: the unit's CPU is not run). RECALIBRATE
/// ends normally on a drive with no disk in it, since the head finds track 0 all the
/// same; only a drive that is not there fails (abnormal end, equipment check). NEC's
/// disk ROM counts drives this way at INITIALIZE (one SENSE INTERRUPT STATUS after
/// each RECALIBRATE, ST0 must be 20h + drive), and N88-BASIC (PEEK(&HEC7D)) and
/// programs such as XFILES go by that count.
#[test]
fn an_empty_drive_is_still_a_drive() {
    let mut m = machine();
    // a disk put in: its ready change must not come before the seek ends below
    m.insert_media("fdd0", d88(&boot_program()), "test.d88").unwrap();
    let out = |m: &mut Machine, v: u8| {
        assert_eq!(m.io_read("disk.io", 0xFA).unwrap() & 0xC0, 0x80, "FDC not ready for a byte");
        m.io_write("disk.io", 0xFB, v).unwrap();
    };
    let st0_after_recalibrate = |m: &mut Machine, drive: u8| {
        out(m, 0x07);
        out(m, drive);
        out(m, 0x08); // SENSE INTERRUPT STATUS
        let st0 = m.io_read("disk.io", 0xFB).unwrap();
        let pcn = m.io_read("disk.io", 0xFB).unwrap();
        assert_eq!(pcn, 0, "drive {}: head not at track 0", drive);
        st0
    };
    assert_eq!(st0_after_recalibrate(&mut m, 0), 0x20, "drive 1, a disk in");
    assert_eq!(st0_after_recalibrate(&mut m, 1), 0x21, "drive 2, empty");
    assert_eq!(st0_after_recalibrate(&mut m, 2) & 0xF0, 0x70, "drive 3 is not there");
    // reading the empty drive still fails: not ready
    for b in [0x46, 0x01, 0, 0, 1, 1, 1, 0x1B, 0xFF] {
        out(&mut m, b);
    }
    let st0 = m.io_read("disk.io", 0xFB).unwrap();
    assert_eq!(st0, 0x49, "READ DATA on the empty drive: abnormal end, not ready");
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

/// Colour of the pixel at (x, y) of the machine's screen.
fn pixel(m: &Machine, x: usize, y: usize) -> u32 {
    let f = m.screen(0).expect("a screen");
    f.pixels[y * f.width as usize + x] & 0xFF_FFFF
}

/// Port 6Fh (FH and later) keeps the RS-232C baud rate. Nothing is attached to
/// the serial port, but software reads the register back.
#[test]
fn the_baud_rate_register_reads_back() {
    let mut m = machine();
    m.io_write("main_io", 0x6F, 0x25).unwrap();
    assert_eq!(m.io_read("main_io", 0x6F), Some(0x05), "only the low four bits are the rate");
}

/// The FH's keyboard holds row 0Eh bit 7 low for good, which is how software
/// tells it from the keyboard without the 0Ch-0Eh rows.
#[test]
fn the_keyboard_grounds_row_0eh_bit_7() {
    let mut m = machine();
    assert_eq!(m.io_read("main_io", 0x0E).unwrap() & 0x80, 0, "row 0Eh bit 7 is not grounded");
    // the other bits of the row are the four RETURN / SHIFT keys, all released
    assert_eq!(m.io_read("main_io", 0x0E).unwrap() & 0x0F, 0x0F);
    // ... and a row of the older part of the matrix is untouched
    assert_eq!(m.io_read("main_io", 0x00), Some(0xFF));
}

/// Expansion RAM boards (ports E2h/E3h): 32KB banks over 0000h-7FFFh, four to a
/// card, with reading and writing switched separately.
#[test]
fn expansion_ram_banks_over_the_rom() {
    let mut m = machine();
    assert_eq!(m.io_read("main_io", 0xE2), Some(0xFF), "no card: nothing answers E2h");
    let rom = m.peek("main", 0x0000).unwrap();

    m.set_switch("exram_cards", 4).unwrap();
    // write-only: the CPU still reads the ROM while it fills the card
    m.io_write("main_io", 0xE3, 0x00).unwrap();
    m.io_write("main_io", 0xE2, 0x10).unwrap();
    m.mem_write("main", 0x0000, 0xA5).unwrap();
    assert_eq!(m.peek("main", 0x0000), Some(rom), "the read still comes from the ROM");
    assert_eq!(m.io_read("main_io", 0xE2), Some(0xEE | 0x01), "the status reads the other way round");

    // read it back through the card
    m.io_write("main_io", 0xE2, 0x11).unwrap();
    assert_eq!(m.peek("main", 0x0000), Some(0xA5));
    assert_eq!(m.io_read("main_io", 0xE2), Some(0xEE));

    // a different bank is a different 32KB, and the first one survives
    m.io_write("main_io", 0xE3, 0x01).unwrap();
    assert_eq!(m.peek("main", 0x0000), Some(0x00), "bank 1 is not bank 0");
    m.mem_write("main", 0x0000, 0x5A).unwrap();
    m.io_write("main_io", 0xE3, 0x00).unwrap();
    assert_eq!(m.peek("main", 0x0000), Some(0xA5));
    // ... and so is a different card
    m.io_write("main_io", 0xE3, 0x04).unwrap();
    assert_eq!(m.peek("main", 0x0000), Some(0x00), "card 1 bank 0 is its own 32KB");

    // cards that are not fitted are not there at all
    m.set_switch("exram_cards", 1).unwrap();
    assert_eq!(m.peek("main", 0x0000), Some(rom), "card 1 with one card fitted");
    m.io_write("main_io", 0xE3, 0x00).unwrap();
    assert_eq!(m.peek("main", 0x0000), Some(0xA5));
    m.set_switch("exram_cards", 0).unwrap();
    assert_eq!(m.peek("main", 0x0000), Some(rom), "no cards at all");
}

/// Port 52h bits 6-4 are the colour shown where nothing is drawn, unless a
/// colour graphics mode is on, when palette entry 0 is.
#[test]
fn the_background_colour_fills_what_is_not_drawn() {
    let mut m = machine();
    m.run_for(2 * SEC); // the IPL is asking for a disk, over an empty screen
    let p31 = m.signal_value("port31").unwrap_or(0);
    m.io_write("main_io", 0x31, (p31 & !0x10) as u8).unwrap(); // monochrome: no colour graphics
    m.io_write("main_io", 0x52, 0x10).unwrap(); // background blue (bit 4 = B)
    m.run_for(SEC / 30);
    assert_eq!(pixel(&m, 320, 380), 0x0000FF, "the backdrop does not follow port 52h");
    m.io_write("main_io", 0x52, 0x60).unwrap(); // G and R: yellow
    m.run_for(SEC / 30);
    assert_eq!(pixel(&m, 320, 380), 0xFFFF00);

    // in a colour graphics mode the backdrop is palette entry 0 instead
    m.io_write("main_io", 0x31, (p31 | 0x10) as u8).unwrap();
    let p32 = m.signal_value("port32").unwrap_or(0);
    m.io_write("main_io", 0x32, (p32 & !0x20) as u8).unwrap(); // the IPL left the palette analog
    m.io_write("main_io", 0x54, 0x01).unwrap(); // digital palette 0 = blue
    m.run_for(SEC / 30);
    assert_eq!(pixel(&m, 320, 380), 0x0000FF);
}

/// In analog palette mode a write with bit 7 set goes to the border colour, not
/// to the palette entry the port stands for.
#[test]
fn an_analog_border_write_leaves_the_palette_alone() {
    let mut m = machine();
    m.run_for(2 * SEC);
    let p31 = m.signal_value("port31").unwrap_or(0);
    m.io_write("main_io", 0x31, (p31 | 0x10) as u8).unwrap(); // colour graphics: backdrop = palette 0
    m.io_write("main_io", 0x32, 0x20).unwrap(); // analog palette mode (PMODE)
    m.io_write("main_io", 0x54, 0x07).unwrap(); // entry 0: blue at full
    m.io_write("main_io", 0x54, 0x40).unwrap(); // and no green
    m.run_for(SEC / 30);
    assert_eq!(pixel(&m, 320, 380), 0x0000FF);
    m.io_write("main_io", 0x54, 0xBF).unwrap(); // bit 7: the border, white-ish
    m.run_for(SEC / 30);
    assert_eq!(pixel(&m, 320, 380), 0x0000FF, "a border write changed palette entry 0");
}

/// Does any pixel of the top of the screen have this colour?
fn screen_has(m: &Machine, rgb: u32) -> bool {
    let f = m.screen(0).expect("a screen");
    f.pixels[..640 * 40].iter().any(|p| p & 0xFF_FFFF == rgb)
}

/// Port 30h bit 1 is the text screen's colour switch: set, every character comes
/// out white whatever its attribute asks for.
#[test]
fn a_monochrome_text_screen_ignores_the_attribute_colours() {
    let mut m = machine();
    m.run_for(2 * SEC); // "Insert a boot disk in drive 1" is on the screen

    // the IPL leaves the CRTC in its black-and-white attribute mode: put it in the
    // colour one (the fifth parameter's bit 6), keeping the rest of its setup
    m.io_write("main_io", 0x51, 0x00).unwrap(); // reset
    for p in [0xCE, 0x93, 0x69, 0xBE, 0x53] {
        m.io_write("main_io", 0x50, p).unwrap();
    }
    m.io_write("main_io", 0x51, 0x20).unwrap(); // display on
    // row 0's first attribute pair: from column 0, colour 2 (red)
    m.mem_write("main", 0xF418, 0x00).unwrap();
    m.mem_write("main", 0xF419, 0x08 | (2 << 5)).unwrap();

    let p30 = m.signal_value("port30").unwrap_or(0);
    m.io_write("main_io", 0x30, (p30 & !0x02) as u8).unwrap(); // colour text
    m.run_for(SEC / 30);
    assert!(screen_has(&m, 0xFF0000), "the attribute's colour is not on the screen");

    m.io_write("main_io", 0x30, (p30 | 0x02) as u8).unwrap(); // monochrome text
    m.run_for(SEC / 30);
    assert!(!screen_has(&m, 0xFF0000), "a monochrome text screen still showed a colour");
    assert!(screen_has(&m, 0xFFFFFF), "... and the message went with it");
}

/// A copy of the definition, as a site puts one up for a single game (SHIBA88),
/// with `[machine] keyboard = "pad"`: the soft keyboard is the gamepad alone.
struct PadOnly(BuiltinRoms);

impl FileSystem for PadOnly {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        let data = self.0.read(path)?;
        if path != "pc8801fh_ipl.toml" {
            return Ok(data);
        }
        let text = String::from_utf8(data).unwrap();
        assert!(text.contains("keyboard = \"pc88_keyboard.toml\""));
        Ok(text.replacen("keyboard = \"pc88_keyboard.toml\"", "keyboard = \"pad\"", 1).into_bytes())
    }
    fn read_rom(&self, machine: &str, rom_dir: &str, file: &str) -> Result<Vec<u8>, String> {
        self.0.read_rom(machine, rom_dir, file)
    }
}

#[test]
fn a_definition_can_have_the_gamepad_alone_for_a_soft_keyboard() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let fs = PadOnly(BuiltinRoms(StdFs::new(root.join("machines"))));
    let m = emu_core::build("pc8801fh_ipl.toml", &fs, &emu_modules::registry()).expect("machine builds");
    let k = m.keyboard().expect("a soft keyboard");
    assert!(k.pad_only && k.page.is_empty());
    // and the stock one still has its keys, with the way to the pad
    let stock = machine();
    let k = stock.keyboard().unwrap();
    assert!(!k.pad_only);
    assert!(k.page[0].rows.iter().flatten().any(|key| key.full().goto == "pad"));
}

/// PC-8001 games often steer with the ten-key's 5 / 1 2 3. The assignment for
/// them reaches the machine's ten-key row.
#[test]
fn the_ten_key_1235_assignment_reaches_the_keyboard() {
    let mut m = machine();
    let g = m.gamepad_keys().iter().find(|g| g.up == "Numpad5").cloned().expect("a 1235 assignment");
    assert_eq!((g.down.as_str(), g.left.as_str(), g.right.as_str()), ("Numpad2", "Numpad1", "Numpad3"));
    assert!(m.gamepad_keys().iter().position(|g| g.up == "Numpad5") == Some(m.gamepad_keys().len() - 1), "added last");
    for (key, bit) in [(&g.up, 5), (&g.down, 2), (&g.left, 1), (&g.right, 3)] {
        let code = emu_core::host::key_code(key).unwrap();
        m.key_event(code, true);
        assert_eq!(m.io_read("main_io", 0x00).unwrap() & (1 << bit), 0, "{} is not row 0 bit {}", key, bit);
        m.key_event(code, false);
        assert_eq!(m.io_read("main_io", 0x00), Some(0xFF));
    }
}

/// The PC-8801's joystick port has no SELECT / START: on a gamepad (the
/// on-screen one too) they press ESC and P, and the joystick sees only the rest.
#[test]
fn select_and_start_press_esc_and_p_on_a_joystick_without_them() {
    use emu_core::host::{PAD_B0, PAD_SELECT, PAD_START};
    let mut m = machine();
    let row = |m: &mut Machine, r: u32| m.io_read("main_io", r).unwrap();
    m.pad(0, PAD_SELECT);
    assert_eq!(row(&mut m, 0x09) & 0x80, 0, "SELECT holds ESC (row 9 bit 7)");
    m.pad(0, PAD_SELECT | PAD_START | PAD_B0);
    assert_eq!((row(&mut m, 0x09) & 0x80, row(&mut m, 0x04) & 0x01), (0, 0), "START holds P (row 4 bit 0)");
    m.pad(0, PAD_B0);
    assert_eq!((row(&mut m, 0x09) & 0x80, row(&mut m, 0x04) & 0x01), (0x80, 0x01), "both let go");
    m.pad(0, 0);
}

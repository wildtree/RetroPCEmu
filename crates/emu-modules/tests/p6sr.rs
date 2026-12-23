//! The PC-6001mkIISR / PC-6601SR parts on their own (no ROMs needed): the memory
//! controller, the SR screen, the SR interrupt registers of the sub-CPU part and
//! the PC-6031SR commands.

use emu_modules::emu_core::{self, Machine, MemFs, MS, US};

const DEF: &str = r#"
[machine]
name = "sr test"

[[region]]
name = "sysrom1"
size = 0x10000
file = "s1.rom"

[[region]]
name = "sysrom2"
size = 0x10000
file = "s2.rom"

[[region]]
name = "cgrom"
size = 0x4000
file = "cg.rom"

[[region]]
name = "ram"
size = 0x10000

[[region]]
name = "exram"
size = 0x10000

[[space]]
name = "main"

[[iospace]]
name = "io"
mask = 0xFF

[[latch]]
name = "portF0"
reset = 0x71

[[latch]]
name = "portF1"
reset = 0xDD

[[latch]]
name = "portF2"
reset = 0x50

[[latch]]
name = "portF8"
reset = 0x43

[[latch]]
name = "portB0"
reset = 0x00

[[latch]]
name = "portC0"

[[latch]]
name = "portC1"
reset = 0x06

[[latch]]
name = "portC8"
reset = 0x0C

[[latch]]
name = "portC9"

[[latch]]
name = "portCE"

[[latch]]
name = "cgsw"

[[io]]
space = "io"
port = 0xF0
latch = "portF0"

[[io]]
space = "io"
port = 0xF1
latch = "portF1"

[[io]]
space = "io"
port = 0xF2
latch = "portF2"

[[io]]
space = "io"
port = 0xF8
latch = "portF8"

[[io]]
space = "io"
port = 0xB0
latch = "portB0"

[[io]]
space = "io"
port = 0xC0
latch = "portC0"

[[io]]
space = "io"
port = 0xC1
latch = "portC1"

[[io]]
space = "io"
port = 0xC8
latch = "portC8"

[[io]]
space = "io"
port = 0xC9
latch = "portC9"

[[io]]
space = "io"
port = 0xCE
latch = "portCE"

[[io]]
space = "io"
port = 0x10
latch = "cgsw"

[[map]]
space = "main"
range = [0x0000, 0xFFFF]
read = "@mem"
write = "@mem"
offset = "0"

[[device]]
name = "mem"
type = "p6sr_memory"
sysrom1 = "sysrom1"
sysrom2 = "sysrom2"
cgrom = "cgrom"
ram = "ram"
exram = "exram"
io = [{ space = "io", base = 0x60, reg = 0, count = 16 }, { space = "io", base = 0xC2, reg = 16, count = 2 }]
inputs = { sr = "!portC8[0]", f0 = "portF0", f1 = "portF1", f2 = "portF2", f8 = "portF8", cg_on = "cgsw", cg_sel = "portC1[1]", bitmap = "!portC8[3]", gvram_y = "portCE", gvram_page = "portC8[4]" }

[[device]]
name = "sub"
type = "p6_sub"
sr = 1
io = [{ space = "io", base = 0x90, count = 4 }, { space = "io", base = 0xB8, reg = 4, count = 8 }, { space = "io", base = 0xFA, reg = 12, count = 2 }]
inputs = { timer_on = "!portB0[0]", timer_div = 0x7F, sr_mode = "!portC8[0]", vrtc = "vblank" }
outputs = { int = "int" }

[[device]]
name = "disk"
type = "pc6031"
drives = 1
sr = 1
io = [{ space = "io", base = 0xD0, count = 4 }]

[[device]]
name = "timing"
type = "video_timing"
inputs = { line_hz = 15700, lines = 262, vblank_lines = 62 }
outputs = { vblank = "vblank", hblank = "hblank" }

[[device]]
name = "video"
type = "p6sr_video"
ram = "ram"
font = "cgrom"
io = { space = "io", base = 0x40, count = 4 }
inputs = { sr = "!portC8[0]", c0 = "portC0", c1 = "portC1", c8 = "portC8", c9 = "portC9", base = 0xC000 }

[[device]]
name = "screen"
type = "screen"
width = 640
height = 240
inputs = { vsync = "vblank" }
layers = [{ device = "video" }]
"#;

/// ROM images whose bytes tell where they come from: SYSTEMROM1 page n reads 10h+n,
/// SYSTEMROM2 page n 20h+n, the CG ROM's 8KB halves 30h / 31h (the CG ROM also
/// carries a test glyph: character 1 of the 20-line font is a full block).
fn machine() -> Machine {
    let mut fs = MemFs::default();
    fs.files.insert("t.toml".into(), DEF.as_bytes().to_vec());
    fs.files.insert("s1.rom".into(), (0..0x10000).map(|i| 0x10 + (i >> 13) as u8).collect());
    fs.files.insert("s2.rom".into(), (0..0x10000).map(|i| 0x20 + (i >> 13) as u8).collect());
    let mut cg: Vec<u8> = (0..0x4000).map(|i| 0x30 + (i >> 13) as u8).collect();
    for r in 0..16 {
        cg[0x2000 + 16 + r] = 0xFF;
    }
    fs.files.insert("cg.rom".into(), cg);
    let mut m = emu_core::build("t.toml", &fs, &emu_modules::registry()).expect("builds");
    m.reset();
    m
}

fn rd(m: &mut Machine, a: u32) -> u8 {
    m.mem_read("main", a).unwrap()
}

fn wr(m: &mut Machine, a: u32, v: u8) {
    m.mem_write("main", a, v).unwrap();
}

#[test]
fn sr_banks_at_reset_and_from_ports_60h_6fh() {
    let mut m = machine();
    // reset: SR BASIC (SYSTEMROM1 pages 4-7) in 0000h-7FFFh, RAM above
    assert_eq!([rd(&mut m, 0x0000), rd(&mut m, 0x2000), rd(&mut m, 0x6000)], [0x14, 0x15, 0x17]);
    wr(&mut m, 0x9000, 0x55);
    assert_eq!(rd(&mut m, 0x9000), 0x55);
    // writes to 0000h go to RAM under the ROM
    wr(&mut m, 0x0010, 0xAA);
    assert_eq!(rd(&mut m, 0x0010), 0x14);
    m.io_write("io", 0x60, 0x00);
    assert_eq!(rd(&mut m, 0x0010), 0xAA, "RAM page 0 in window 0");
    // every kind of source
    for (v, want) in [(0xF2u8, 0x11u8), (0xE8, 0x24), (0xE0, 0x20), (0xD2, 0x31), (0xD0, 0x30), (0x70, 0xFF)] {
        m.io_write("io", 0x61, v);
        assert_eq!(rd(&mut m, 0x2000), want, "bank value {:02X}", v);
    }
    assert_eq!(m.io_read("io", 0x61), Some(0x70), "bank registers read back");
    // external RAM, page 3, written through window 7
    m.io_write("io", 0x6F, 0x26);
    wr(&mut m, 0xE001, 0x77);
    m.io_write("io", 0x67, 0x26);
    assert_eq!(rd(&mut m, 0xE001), 0x77);
    m.io_write("io", 0x67, 0x0E);
    assert_ne!(rd(&mut m, 0xE001), 0x77, "internal RAM is another place");
}

#[test]
fn compatible_mode_uses_f0h_f2h_and_the_cg_window() {
    let mut m = machine();
    m.io_write("io", 0xC8, 0x0D); // C8h bit 0: mkII mode
    // F0h = 71h: 0000h-3FFFh BASIC (SYSTEMROM1 pages 0-1), 4000h-7FFFh cartridge
    assert_eq!([rd(&mut m, 0x0000), rd(&mut m, 0x2000), rd(&mut m, 0x4000)], [0x10, 0x11, 0xFF]);
    // F0h = 22h: the kanji ROM (C2h bit 0), its upper half (bit 1) -> SYSTEMROM2 6, 7
    m.io_write("io", 0xF0, 0x22);
    assert_eq!([rd(&mut m, 0x0000), rd(&mut m, 0x2000)], [0x26, 0x27]);
    m.io_write("io", 0xC2, 0x00); // voice ROM: 4000h-FFFFh windows see SYSTEMROM2 2, 3
    assert_eq!([rd(&mut m, 0x4000), rd(&mut m, 0x6000), rd(&mut m, 0x0000)], [0x22, 0x23, 0x20]);
    // F2h: writes to 0000h-3FFFh go to internal RAM, read through F0h = DDh
    m.io_write("io", 0xF2, 0x51);
    wr(&mut m, 0x0100, 0x42);
    m.io_write("io", 0xF0, 0xDD);
    assert_eq!(rd(&mut m, 0x0100), 0x42);
    // the CG ROM at 6000h (F8h = 43h) while the 8255 asks for it: C1h bit 1 = N60 font
    m.io_write("io", 0x10, 1);
    m.io_write("io", 0xC1, 0x02);
    assert_eq!(rd(&mut m, 0x6000), 0x30);
    m.io_write("io", 0xC1, 0x00);
    assert_eq!(rd(&mut m, 0x6000), 0x31);
}

#[test]
fn sr_bitmap_window_reaches_the_graphic_vram_as_pixels() {
    let mut m = machine();
    m.io_write("io", 0xC8, 0x00); // SR mode, bitmap
    m.io_write("io", 0x60, 0x00);
    m.io_write("io", 0x68, 0x00);
    m.io_write("io", 0xCE, 0); // line 0
    wr(&mut m, 0x0000, 0x05); // pixels 0 and 1 share a byte
    wr(&mut m, 0x0001, 0x0A);
    assert_eq!([rd(&mut m, 0x0000), rd(&mut m, 0x0001)], [0x05, 0x0A]);
    // in RAM: the first byte of the SR layout (1A00h)
    m.io_write("io", 0xC8, 0x08); // text mode: window 0 is plain RAM page 0 again
    assert_eq!(rd(&mut m, 0x1A00), 0xA5);
}

/// Colour of a 640x240 screen pixel (RGB).
fn pixel(m: &Machine, x: usize, y: usize) -> u32 {
    let f = m.screen(0).unwrap();
    f.pixels[y * f.width as usize + x] & 0xFFFFFF
}

#[test]
fn sr_text_and_bitmap_screens() {
    let mut m = machine();
    // SR text, 40 columns x 20 lines at 0000h: cell 0 = character 1 (a block) in
    // colour 15 on 0, cell 1 = character 0 (blank) of the upper font half on 1
    m.io_write("io", 0x68, 0x00);
    for (a, v) in [(0u32, 1u8), (1, 0x0F), (2, 0), (3, 0x92)] {
        wr(&mut m, a, v);
    }
    m.io_write("io", 0xC8, 0x0C);
    m.io_write("io", 0xC1, 0x06);
    m.run_for(40 * MS);
    assert_eq!(pixel(&m, 0, 20), 0xFFFFFF, "foreground (colour 15)");
    // attribute 92h: background 1 (C0h bit 1 = 0), font half 2
    assert_eq!(pixel(&m, 16, 20), 0xFFAF00, "background of cell 1 (colour 1)");
    // colour register 40h (index 15) to 0: white becomes black
    m.io_write("io", 0x40, 0x0F);
    m.run_for(40 * MS);
    assert_eq!(pixel(&m, 0, 20), 0x000000);
    // 320x204 bitmap, 16 colours: pixel 0 of line 0 in colour 5
    m.io_write("io", 0xC8, 0x00);
    m.io_write("io", 0xCE, 0);
    m.io_write("io", 0x60, 0x00);
    wr(&mut m, 0x0000, 0x0F); // palette entry 15 (set to 0 above) -> black
    wr(&mut m, 0x0002, 0x01); // entry 1 of set 0 = colour 4
    m.io_write("io", 0xC1, 0x08); // bitmap, 320 dots, 204 lines
    m.run_for(40 * MS);
    assert_eq!(pixel(&m, 4, 18), 0xAF00FF, "pixel 2: colour 4");
    // the mkII modes when C8h bit 0 is set (doubled to 640 wide)
    m.io_write("io", 0xC8, 0x0D);
    m.run_for(40 * MS);
    assert_eq!(m.screen(0).unwrap().width, 640);
}

#[test]
fn sr_interrupt_mask_vectors_and_vrtc() {
    let mut m = machine();
    // SR mode at reset: every source masked, so the timer does not interrupt
    m.run_for(20 * MS);
    assert_eq!(m.signal_value("int"), Some(0));
    // unmask the timer (FAh bit 2) and give it its own vector (FBh bit 2, BAh)
    m.io_write("io", 0xFA, !0x04);
    m.io_write("io", 0xFB, 0x04);
    m.io_write("io", 0xBA, 0x44);
    m.run_for(5 * MS);
    assert_eq!(m.signal_value("int"), Some(1));
    let id = m.device_id("sub").unwrap();
    let ack = |m: &mut Machine| {
        let devs = &m.devs[..];
        let mut ctx = emu_core::Ctx::new(&mut m.w, devs);
        ctx.int_ack(Some(id))
    };
    assert_eq!(ack(&mut m), 0x44);
    // VRTC (FAh bit 4): vector 22h unless FBh bit 4
    m.io_write("io", 0xFA, !0x10);
    m.run_for(20 * MS);
    let mut seen = false;
    for _ in 0..400 {
        m.run_for(50 * US);
        if m.signal_value("int") == Some(1) {
            seen = true;
            break;
        }
    }
    assert!(seen, "no VRTC interrupt");
    assert_eq!(ack(&mut m), 0x22);
}

fn line(m: &mut Machine, bit: u8, on: bool) {
    m.io_write("io", 0xD3, (bit << 1) | on as u8);
}

#[test]
fn pc6031sr_set_mode_and_get_memory() {
    let mut m = machine();
    let d2 = |m: &mut Machine| m.io_read("io", 0xD2).unwrap();
    // attention, then command 17h (set mode, 1DD) is acknowledged
    line(&mut m, 7, true);
    m.io_write("io", 0xD1, 0x17);
    assert_eq!(d2(&mut m) & 0x04, 0x04, "DAC after the command");
    line(&mut m, 4, true);
    line(&mut m, 4, false);
    m.io_write("io", 0xD1, 0x01);
    assert_eq!(d2(&mut m) & 0x04, 0x04, "DAC after the parameter");
    // fast send without data: nothing valid until RFD
    line(&mut m, 7, false);
    line(&mut m, 7, true);
    m.io_write("io", 0xD1, 0x12);
    assert_eq!(m.io_read("io", 0xD0), Some(0xFF));
}

fn ack(m: &mut Machine) -> u8 {
    let id = m.device_id("sub").unwrap();
    let devs = &m.devs[..];
    let mut ctx = emu_core::Ctx::new(&mut m.w, devs);
    ctx.int_ack(Some(id))
}

#[test]
fn sr_sub_cpu_date_and_tv_reservation() {
    let mut m = machine();
    m.io_write("io", 0xFA, !0x01); // unmask the sub CPU
    // 32h: interrupt 1Ah, then month / weekday, day, hour, minute, second in BCD
    m.io_write("io", 0x90, 0x32);
    m.run_for(MS);
    assert_eq!(m.signal_value("int"), Some(1));
    assert_eq!(ack(&mut m), 0x1A);
    let d: Vec<u8> = (0..5).map(|_| m.io_read("io", 0x90).unwrap()).collect();
    assert!((1..=12).contains(&(d[0] >> 4)) && d[0] & 15 < 7, "month / weekday {:02X}", d[0]);
    let bcd = |v: u8| (v >> 4) * 10 + (v & 15);
    assert!(d[1..].iter().all(|v| v & 15 < 10), "BCD {:02X?}", d);
    assert!((1..=31).contains(&bcd(d[1])) && bcd(d[2]) < 24 && bcd(d[3]) < 60 && bcd(d[4]) < 60, "{:02X?}", d);
    // 31h before anything is stored: A6h, then the end mark
    m.io_write("io", 0x90, 0x31);
    m.run_for(MS);
    assert_eq!(ack(&mut m), 0x18);
    assert_eq!([m.io_read("io", 0x90), m.io_read("io", 0x90)], [Some(0xA6), Some(0xFF)]);
    // 30h stores the bytes up to FFh; 31h gives them back
    for v in [0x30, 0x12, 0x34, 0x56, 0xFF] {
        m.io_write("io", 0x90, v);
    }
    m.run_for(MS);
    assert_eq!(m.signal_value("int"), Some(0), "the stored bytes are not commands");
    m.io_write("io", 0x90, 0x31);
    m.run_for(MS);
    assert_eq!(ack(&mut m), 0x18);
    let back: Vec<u8> = (0..4).map(|_| m.io_read("io", 0x90).unwrap()).collect();
    assert_eq!(back, [0x12, 0x34, 0x56, 0xFF]);
}

const DISK: &str = r#"
[machine]
name = "6601sr disk test"

[[iospace]]
name = "io"
mask = 0xFF

[[device]]
name = "disk"
type = "p66_disk"
drives = 2
dd = 1
io = { space = "io", base = 0xDC, reg = 8, count = 2 }
"#;

/// A D88 image with one 256-byte sector (C = `c`, R = 1) at each given track entry.
fn d88_at(media: u8, entries: &[(usize, u8)]) -> Vec<u8> {
    let mut d = vec![0u8; 0x2B0];
    d[0x1B] = media;
    for &(e, c) in entries {
        let off = d.len() as u32;
        d[0x20 + e * 4..0x24 + e * 4].copy_from_slice(&off.to_le_bytes());
        let mut h = [0u8; 16];
        h[0] = c;
        h[2] = 1;
        h[3] = 1;
        h[4] = 1;
        h[0x0F] = 0x01;
        d.extend_from_slice(&h);
        d.extend(vec![0xE5; 256]);
    }
    let size = d.len() as u32;
    d[0x1C..0x20].copy_from_slice(&size.to_le_bytes());
    d
}

fn fdc(m: &mut Machine, bytes: &[u8]) -> Vec<u8> {
    for &b in bytes {
        m.io_write("io", 0xDD, b);
    }
    m.run_for(MS);
    let mut res = vec![];
    while m.io_read("io", 0xDC).unwrap() & 0xD0 == 0xD0 {
        res.push(m.io_read("io", 0xDD).unwrap());
    }
    res
}

/// SEEK drive 0 to `cyl`, then READ ID: the C found there, if any.
fn id_at(m: &mut Machine, cyl: u8) -> Option<u8> {
    fdc(m, &[0x0F, 0x00, cyl]);
    m.run_for(20 * MS);
    fdc(m, &[0x08]);
    let r = fdc(m, &[0x4A, 0x00]);
    (r.first().copied().unwrap_or(0xFF) & 0xC0 == 0).then(|| r[3])
}

#[test]
fn pc6601sr_drive_is_80_tracks_and_double_steps_1d_disks() {
    let mut fs = MemFs::default();
    fs.files.insert("t.toml".into(), DISK.as_bytes().to_vec());
    let mut m = emu_core::build("t.toml", &fs, &emu_modules::registry()).expect("builds");
    m.reset();
    // a 1DD disk: cylinder n is track entry 2n, up to cylinder 79
    m.insert_media("fdd0", d88_at(0x10, &[(2, 1), (158, 79)]), "dd.d88").unwrap();
    assert_eq!(id_at(&mut m, 1), Some(1));
    assert_eq!(id_at(&mut m, 79), Some(79));
    // a 1D disk (track t at entry 2t): found at cylinder 2t
    m.insert_media("fdd0", d88_at(0x00, &[(0, 0), (2, 1)]), "1d.d88").unwrap();
    // (a drive stands empty for a moment while its disk is changed)
    m.run_for(250 * MS);
    assert_eq!(id_at(&mut m, 1), None, "odd cylinder: between 1D tracks");
    assert_eq!(id_at(&mut m, 2), Some(1));
    // the blank disk is 1DD, formatted to cylinder 79
    m.media_command("fdd0", emu_core::MediaCmd::NewBlank).unwrap();
    m.run_for(250 * MS);
    assert_eq!(id_at(&mut m, 79), Some(79));
}

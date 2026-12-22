//! X1turbo / turbo Z parts on their own (no ROMs needed): the Z80 DMA, the Z80 SIO,
//! the EMM, the bank memory (0B00h, glue in the definition) and the screen's turbo
//! and Z registers.

use emu_modules::emu_core::{self, Machine, MemFs, MS, US};

const DEF: &str = r#"
[machine]
name = "x1turbo parts"

[clock.cpu]
hz = 4000000

[[region]]
name = "ram"
size = 0x100000      # 16 banks of 64KB; bank 0 is the main RAM

[[region]]
name = "font"
size = 0x800
fill = 0xFF

[[region]]
name = "kanji"
size = 0x4AC00
file = "FNT1616.X1"

[[space]]
name = "main"

[[iospace]]
name = "io"
mask = 0xFFFF

[[latch]]
name = "bank"          # 0B00h: bit 4 = 0 puts bank (bits 3-0) at 0000h-FFFFh
reset = 0x10

[[latch]]
name = "go"            # the DMA's RDY line in the tests

[[latch]]
name = "pc"

[[io]]
space = "io"
port = 0x0B00
write = "bank"
value = "data & 0x3F"

[[io]]
space = "io"
port = 0x0B00
read = "bank"

[[io]]
space = "io"
port = 0x0F00
write = "go"

[[map]]
space = "main"
range = [0x0000, 0xFFFF]
rw = "ram"

[[map]]
space = "main"
range = [0x0000, 0xFFFF]
rw = "ram"
offset = "(bank & 15) * 0x10000"
when = "!bank[4]"

[[device]]
name = "dma"
type = "z80dma"
clock = "cpu"
space = "main"
iospace = "io"
io = { space = "io", base = 0x1F80, count = 1 }
inputs = { rdy = "go" }
outputs = { int = "dma_int" }

# a second DMA on the floppy controller's DRQ (inverted), as on the X1turbo
[[device]]
name = "fdma"
type = "z80dma"
clock = "cpu"
space = "main"
iospace = "io"
io = { space = "io", base = 0x1F81, count = 1 }
inputs = { rdy = "!fdc_drq" }

[[latch]]
name = "fdc_ctl"

[[io]]
space = "io"
port = 0x0FFC
write = "fdc_ctl"

[[device]]
name = "fdc"
type = "mb8877"
drives = 1
slot_prefix = "fdd"
io = { space = "io", base = 0x0FF8, count = 4 }
inputs = { drive = "fdc_ctl[1:0]", side = "fdc_ctl[4]", motor = "fdc_ctl[7]" }
outputs = { drq = "fdc_drq" }

[[latch]]
name = "kbmode"

[[io]]
space = "io"
port = 0x0F01
write = "kbmode"

[[device]]
name = "sub"
type = "x1_sub"
turbo = true
io = { space = "io", base = 0x1900, count = 0x100, step = 0x100 }
inputs = { mode_b = "kbmode" }
outputs = { int = "sub_int", obf = "sub_obf", ibf = "sub_ibf" }

[[io]]
space = "io"
port = 0x1A01
read = "(sub_obf << 5) | (sub_ibf << 6)"

[[device]]
name = "sio"
type = "z80sio"
io = [{ space = "io", base = 0x1F90, reg = 0, count = 1 },   # channel A data
      { space = "io", base = 0x1F91, reg = 2, count = 1 },   # channel B data
      { space = "io", base = 0x1F92, reg = 1, count = 1 },   # channel A control
      { space = "io", base = 0x1F93, reg = 3, count = 1 }]   # channel B control
outputs = { int = "sio_int" }

[[device]]
name = "emm"
type = "x1_emm"
size = 0x50000
io = { space = "io", base = 0x0D00, count = 4 }

[[device]]
name = "video"
type = "x1_video"
z = true
font = "font"
kanji = "kanji"
io = [{ space = "io", base = 0x1000, reg = 0x1000, count = 0x900 }, { space = "io", base = 0x1FB0, reg = 0x1FB0, count = 0x40 }, { space = "io", base = 0x2000, reg = 0x2000, count = 0xE000 }]
inputs = { pc = "pc" }
outputs = { vdisp = "vdisp", vsync = "vsync", dam = "dam" }

[[device]]
name = "screen"
type = "screen"
width = 640
height = 400
inputs = { vsync = "vsync" }
layers = [{ device = "video" }]
"#;

/// 亜 (JIS 3021h): kanji ROM address 4010h, so kanji VRAM code 401h. In FNT1616.X1
/// (shift-JIS 889Fh) its rows are at 71E0h: row 0 = FFh (left), 0Fh (right).
const KANJI_OFF: usize = 0x71E0;

fn machine() -> Machine {
    let mut fs = MemFs::default();
    fs.files.insert("t.toml".into(), DEF.as_bytes().to_vec());
    let mut kanji = vec![0u8; 0x4AC00];
    for row in 0..16 {
        kanji[KANJI_OFF + row * 2] = 0xFF;
        kanji[KANJI_OFF + row * 2 + 1] = 0x0F;
    }
    fs.files.insert("FNT1616.X1".into(), kanji);
    let mut m = emu_core::build("t.toml", &fs, &emu_modules::registry()).expect("builds");
    m.reset();
    m
}

fn dma(m: &mut Machine, bytes: &[u8]) {
    for &b in bytes {
        m.io_write("io", 0x1F80, b);
    }
}

#[test]
fn dma_copies_memory_to_memory() {
    let mut m = machine();
    for i in 0..16 {
        m.mem_write("main", 0x1000 + i, 0x40 + i as u8).unwrap();
    }
    dma(
        &mut m,
        &[
            0xC3, // reset
            0x7D, 0x00, 0x10, 0x0F, 0x00, // WR0: A->B transfer, A = 1000h, length 0Fh (16 bytes)
            0x14, // WR1: A memory, increment
            0x10, // WR2: B memory, increment
            0xAD, 0x00, 0x20, // WR4: continuous, B = 2000h
            0x82, // WR5: RDY active low (the line is low: ready)
            0xCF, // load
            0x87, // enable
        ],
    );
    for i in 0..16 {
        assert_eq!(m.mem_read("main", 0x2000 + i).unwrap(), 0x40 + i as u8, "byte {}", i);
    }
    assert_eq!(m.mem_read("main", 0x2010).unwrap(), 0);
    // the read sequence: status (end of block: bit 5 = 0, a byte moved: bit 0), counter, A, B.
    // A block is the block length plus one byte, and the byte counter it leaves behind is
    // the block length itself: 0Fh here, one less than the sixteen bytes moved. LSX-Dodgers
    // reads it to work out where the next sector goes, so one too many shifts its buffer.
    dma(&mut m, &[0xBB, 0x7F, 0xA7]);
    let rr: Vec<u8> = (0..7).map(|_| m.io_read("io", 0x1F80).unwrap()).collect();
    assert_eq!(rr[0] & 0x21, 0x01);
    assert_eq!(&rr[1..], &[0x0F, 0x00, 0x10, 0x10, 0x10, 0x20]);
}

#[test]
fn dma_waits_for_ready_and_writes_a_fixed_port() {
    let mut m = machine();
    for i in 0..4 {
        m.mem_write("main", 0x3000 + i, 0xA0 + i as u8).unwrap();
    }
    // the EMM's address 0, then the DMA feeds its data port (fixed, I/O)
    for p in 0x0D00..0x0D03 {
        m.io_write("io", p, 0).unwrap();
    }
    dma(
        &mut m,
        &[
            0xC3, 0x7D, 0x00, 0x30, 0x03, 0x00, // A = 3000h, 4 bytes
            0x14, // A memory, increment
            0x28, // B I/O, fixed
            0x8D, 0x03, 0x0D, // WR4: byte mode, B = 0D03h
            0x8A, // WR5: RDY active high
            0xCF, 0x87,
        ],
    );
    // not ready: nothing moves
    m.run_for(MS);
    assert_eq!(m.devs[m.device_id("dma").unwrap() as usize].borrow().query("count"), Some(0));
    m.io_write("io", 0x0F00, 1).unwrap();
    m.run_for(MS);
    for p in 0x0D00..0x0D03 {
        m.io_write("io", p, 0).unwrap();
    }
    let got: Vec<u8> = (0..5).map(|_| m.io_read("io", 0x0D03).unwrap()).collect();
    assert_eq!(got, vec![0xA0, 0xA1, 0xA2, 0xA3, 0x00]);
}

#[test]
fn dma_search_stops_on_a_match_and_interrupts_at_the_end() {
    let mut m = machine();
    for (i, v) in [1u8, 2, 3, 0x55, 5].iter().enumerate() {
        m.mem_write("main", 0x4000 + i as u32, *v).unwrap();
    }
    // search for 55h from 4000h, stop on match
    dma(&mut m, &[0xC3, 0x7E, 0x00, 0x40, 0x07, 0x00, 0x14, 0x10, 0x81 | 0x20, 0x82, 0x94 | 0x08, 0x00, 0x55, 0xCF, 0x87]);
    assert_eq!(m.devs[m.device_id("dma").unwrap() as usize].borrow().query("a"), Some(0x4004));
    dma(&mut m, &[0xBF]);
    assert_eq!(m.io_read("io", 0x1F80).unwrap() & 0x10, 0, "match found");
    // a transfer that interrupts at the end of the block, status affects vector
    dma(
        &mut m,
        &[
            0xC3, 0x7D, 0x00, 0x40, 0x01, 0x00, 0x14, 0x10, //
            0xBD, 0x00, 0x50, 0x32, 0x40, // WR4: continuous, B = 5000h, int ctrl 32h (end of block, status affects vector), vector 40h
            0x82, 0xAB, 0xCF, 0x87,
        ],
    );
    assert_eq!(m.signal_value("dma_int"), Some(1));
    let id = m.device_id("dma").unwrap();
    let v = {
        let devs = &m.devs[..];
        let mut ctx = emu_core::Ctx::new(&mut m.w, devs);
        ctx.int_ack(Some(id))
    };
    assert_eq!(v, 0x44, "end of block: vector bits 2-1 = 10");
    assert_eq!(m.signal_value("dma_int"), Some(0));
}

#[test]
fn sio_registers_and_vector() {
    let mut m = machine();
    let ctl = |m: &mut Machine, port: u32, bytes: &[u8]| {
        for &b in bytes {
            m.io_write("io", port, b).unwrap();
        }
    };
    // channel B: vector 20h, status affects vector; channel A: transmit interrupts
    ctl(&mut m, 0x1F93, &[0x18, 0x02, 0x20, 0x01, 0x04]);
    ctl(&mut m, 0x1F92, &[0x18, 0x01, 0x02, 0x05, 0x6A]);
    // RR0 of A: transmit buffer empty, DCD and CTS (the inputs default to asserted)
    assert_eq!(m.io_read("io", 0x1F92).unwrap(), 0x2C);
    // RR2 of B: nothing pending -> 011
    ctl(&mut m, 0x1F93, &[0x02]);
    assert_eq!(m.io_read("io", 0x1F93).unwrap(), 0x26);
    assert_eq!(m.signal_value("sio_int"), Some(0));
    m.io_write("io", 0x1F90, 0x41).unwrap();
    assert_eq!(m.signal_value("sio_int"), Some(1));
    let id = m.device_id("sio").unwrap();
    let v = {
        let devs = &m.devs[..];
        let mut ctx = emu_core::Ctx::new(&mut m.w, devs);
        ctx.int_ack(Some(id))
    };
    assert_eq!(v, 0x28, "A transmit buffer empty: 100");
    assert_eq!(m.signal_value("sio_int"), Some(0));
    // RR1: all sent
    ctl(&mut m, 0x1F92, &[0x01]);
    assert_eq!(m.io_read("io", 0x1F92).unwrap() & 1, 1);
}

#[test]
fn emm_and_bank_memory() {
    let mut m = machine();
    // EMM: 3 bytes at 12345h, read back
    let at = |m: &mut Machine, a: u32| {
        for (i, p) in (0x0D00..0x0D03).enumerate() {
            m.io_write("io", p, (a >> (i * 8)) as u8).unwrap();
        }
    };
    at(&mut m, 0x12345);
    for v in [7u8, 8, 9] {
        m.io_write("io", 0x0D03, v).unwrap();
    }
    at(&mut m, 0x12346);
    assert_eq!(m.io_read("io", 0x0D03).unwrap(), 8);
    assert_eq!(m.io_read("io", 0x0D03).unwrap(), 9);
    assert_eq!(m.io_read("io", 0x0D00).unwrap(), 0xFF);
    // bank memory: bank 3 at 0000h-FFFFh, then the main RAM again
    m.mem_write("main", 0x8000, 0x11).unwrap();
    m.io_write("io", 0x0B00, 0x03).unwrap();
    assert_eq!(m.io_read("io", 0x0B00).unwrap(), 0x03);
    assert_eq!(m.mem_read("main", 0x8000).unwrap(), 0x00);
    m.mem_write("main", 0x8000, 0x33).unwrap();
    m.io_write("io", 0x0B00, 0x13).unwrap();
    assert_eq!(m.mem_read("main", 0x8000).unwrap(), 0x11);
    m.io_write("io", 0x0B00, 0x03).unwrap();
    assert_eq!(m.mem_read("main", 0x8000).unwrap(), 0x33);
}

/// Colour of a 640x400 screen pixel (RGB).
fn pixel(m: &Machine, x: usize, y: usize) -> u32 {
    let f = m.screen(0).unwrap();
    f.pixels[y * f.width as usize + x] & 0xFFFFFF
}

fn clear_text(m: &mut Machine) {
    for a in 0..0x800 {
        m.io_write("io", 0x3000 + a, 0x00).unwrap();
        m.io_write("io", 0x2000 + a, 0x07).unwrap();
        m.io_write("io", 0x3800 + a, 0x00).unwrap();
    }
}

#[test]
fn turbo_kanji_vram_draws_kanji() {
    let mut m = machine();
    // the CG font is all FFh: clear the text to code 0 in colour 0
    clear_text(&mut m);
    for a in 0..0x800 {
        m.io_write("io", 0x2000 + a, 0x00).unwrap();
    }
    // cell 0: left half of code 401h, cell 1: its right half, white
    m.io_write("io", 0x3000, 0x01).unwrap();
    m.io_write("io", 0x3001, 0x01).unwrap();
    m.io_write("io", 0x3800, 0x84).unwrap();
    m.io_write("io", 0x3801, 0xC4).unwrap();
    m.io_write("io", 0x2000, 0x07).unwrap();
    m.io_write("io", 0x2001, 0x07).unwrap();
    m.run_for(40 * MS);
    // 80 columns, 8 rasters: rows 0-7 of the glyph, each line twice
    assert_eq!(pixel(&m, 0, 0), 0xFFFFFF);
    assert_eq!(pixel(&m, 7, 1), 0xFFFFFF);
    assert_eq!(pixel(&m, 8, 0), 0x000000);
    assert_eq!(pixel(&m, 12, 0), 0xFFFFFF);
    // KSEN mode (1FD0h bit 7), 10 rasters a row: the underline (bit 5) on raster 9 in
    // graphic colour 1 (blue with the default palette)
    m.io_write("io", 0x1800, 9).unwrap();
    m.io_write("io", 0x1801, 9).unwrap();
    m.io_write("io", 0x1FD0, 0x80).unwrap();
    m.io_write("io", 0x3801, 0xE4).unwrap();
    m.run_for(40 * MS);
    assert_eq!(pixel(&m, 8, 18), 0x0000FF);
    assert_eq!(pixel(&m, 0, 18), 0x000000);
}

#[test]
fn turbo_400_lines_take_odd_rasters_from_page_1() {
    let mut m = machine();
    clear_text(&mut m);
    for a in 0..0x800 {
        m.io_write("io", 0x2000 + a, 0x00).unwrap();
    }
    // 16 rasters a row: a frame of 32 x 16 + 6 rasters is high resolution; CPU on page 1
    m.io_write("io", 0x1800, 9).unwrap();
    m.io_write("io", 0x1801, 15).unwrap();
    m.io_write("io", 0x1FD0, 0x10).unwrap();
    m.io_write("io", 0x4000, 0xFF).unwrap(); // page 1, blue, band 0, cell 0
    m.io_write("io", 0x1FD0, 0x00).unwrap();
    m.io_write("io", 0x8000, 0xFF).unwrap(); // page 0, red, band 0, cell 0
    assert_eq!(m.io_read("io", 0x4000).unwrap(), 0x00);
    m.run_for(40 * MS);
    // raster 0: page 0 (red), raster 1: page 1 (blue), raster 2: page 0, band 1 (black)
    assert_eq!(pixel(&m, 0, 0), 0xFF0000);
    assert_eq!(pixel(&m, 0, 1), 0x0000FF);
    assert_eq!(pixel(&m, 0, 2), 0x000000);
    // 1FD0h bit 1: no interleave, page 0 on every raster
    m.io_write("io", 0x1FD0, 0x02).unwrap();
    m.run_for(40 * MS);
    assert_eq!(pixel(&m, 0, 1), 0xFF0000);
}

#[test]
fn turbo_high_speed_pcg_and_16_line_pcg() {
    let mut m = machine();
    clear_text(&mut m);
    for a in 0..0x800 {
        m.io_write("io", 0x2000 + a, 0x00).unwrap();
    }
    // the high-speed mode reaches the character at 7FFh (PCG attribute), line = port bits 3-1
    m.io_write("io", 0x27FF, 0x20).unwrap();
    m.io_write("io", 0x37FF, 0x41).unwrap();
    m.io_write("io", 0x1FD0, 0x20).unwrap();
    m.io_write("io", 0x1502, 0xAA).unwrap(); // blue, line 1
    m.io_write("io", 0x1602, 0x55).unwrap(); // red, line 1
    assert_eq!(m.io_read("io", 0x1502).unwrap(), 0xAA);
    m.io_write("io", 0x1FD0, 0x00).unwrap();
    // cell 0 shows PCG 41h: its line 1
    m.io_write("io", 0x3000, 0x41).unwrap();
    m.io_write("io", 0x2000, 0x27).unwrap();
    m.run_for(40 * MS);
    assert_eq!(pixel(&m, 0, 2), 0x0000FF);
    assert_eq!(pixel(&m, 1, 2), 0xFF0000);
    // in the 外字 mode the address's bit 3 picks the half and bits 2-0 the line,
    // so the sixteen ports of a glyph land on its sixteen lines in order
    m.io_write("io", 0x3FFF, 0x10).unwrap();
    m.io_write("io", 0x1FD0, 0x24).unwrap();
    for line in 0..16u32 {
        m.io_write("io", 0x1500 + line, 1 << (line % 8)).unwrap();
    }
    for line in 0..16u32 {
        assert_eq!(m.io_read("io", 0x1500 + line).unwrap(), 1 << (line % 8), "外字 line {}", line);
    }
}

/// A 外字 glyph is two PCG characters stacked: the even code is its top eight
/// lines and the odd code the bottom eight. Writing the two halves as plain PCG
/// characters and then showing them as one glyph is what tells that apart from
/// the two codes alternating by raster.
#[test]
fn turbo_16_line_pcg_stacks_two_characters() {
    let mut m = machine();
    clear_text(&mut m);
    for a in 0..0x800 {
        m.io_write("io", 0x2000 + a, 0x00).unwrap();
    }
    m.io_write("io", 0x27FF, 0x20).unwrap();
    // 12-row mode (16 rasters a row), high speed: PCG character mode writes the
    // eight lines of 40h, then of 41h
    for (code, bits) in [(0x40u8, 0xF0u8), (0x41, 0x0F)] {
        m.io_write("io", 0x37FF, code).unwrap();
        m.io_write("io", 0x3FFF, 0x00).unwrap();
        m.io_write("io", 0x1FD0, 0x24).unwrap();
        for line in 0..8u32 {
            m.io_write("io", 0x1500 + line * 2, bits).unwrap();
        }
    }
    m.io_write("io", 0x1FD0, 0x04).unwrap();
    m.io_write("io", 0x3000, 0x40).unwrap();
    m.io_write("io", 0x2000, 0x27).unwrap();
    m.io_write("io", 0x3800, 0x10).unwrap();
    m.io_write("io", 0x1800, 9).unwrap();
    m.io_write("io", 0x1801, 15).unwrap();
    m.run_for(40 * MS);
    // rasters 0-7 are 40h (the left half lit), 8-15 are 41h (the right half)
    for raster in 0..8 {
        assert_eq!(pixel(&m, 0, raster), 0x0000FF, "raster {} left", raster);
        assert_eq!(pixel(&m, 7, raster), 0x000000, "raster {} right", raster);
    }
    for raster in 8..16 {
        assert_eq!(pixel(&m, 0, raster), 0x000000, "raster {} left", raster);
        assert_eq!(pixel(&m, 7, raster), 0x0000FF, "raster {} right", raster);
    }
}

/// How far the raster address is shifted follows the mode: a row of 16 rasters
/// shows each line of an 8-line PCG character twice, and one of 32 rasters four
/// times.
#[test]
fn turbo_pcg_characters_stretch_with_the_row_height() {
    // (1FD0h, rasters a row, output lines a glyph line, vertical total, lines an
    // output raster takes: a frame over 400 rasters is drawn one raster a line)
    for (scrn, rasters, each, vtotal, step) in [(0x00u8, 8u32, 1u32, 31u8, 2u32), (0x04, 16, 2, 12, 2), (0x05, 32, 4, 12, 1)] {
        let mut m = machine();
        clear_text(&mut m);
        for a in 0..0x800 {
            m.io_write("io", 0x2000 + a, 0x00).unwrap();
        }
        m.io_write("io", 0x27FF, 0x20).unwrap();
        m.io_write("io", 0x37FF, 0x40).unwrap();
        m.io_write("io", 0x3FFF, 0x00).unwrap();
        m.io_write("io", 0x1FD0, scrn | 0x20).unwrap();
        // line 0 lit, the rest blank
        m.io_write("io", 0x1500, 0xFF).unwrap();
        m.io_write("io", 0x1FD0, scrn).unwrap();
        m.io_write("io", 0x3000, 0x40).unwrap();
        m.io_write("io", 0x2000, 0x27).unwrap();
        for (reg, v) in [(4u8, vtotal), (6, 12), (9, (rasters - 1) as u8)] {
            m.io_write("io", 0x1800, reg).unwrap();
            m.io_write("io", 0x1801, v).unwrap();
        }
        m.run_for(40 * MS);
        for raster in 0..rasters.min(8) {
            let want = if raster < each { 0x0000FF } else { 0x000000 };
            assert_eq!(pixel(&m, 0, (raster * step) as usize), want, "scrn {:02X} raster {}", scrn, raster);
        }
    }
}

#[test]
fn z_palettes_and_black_clip() {
    let mut m = machine();
    clear_text(&mut m);
    for a in 0..0x800 {
        m.io_write("io", 0x2000 + a, 0x00).unwrap();
    }
    // graphic colour 1 (blue) at the top left; text colour 7 (all set: font FFh) in cell 1
    m.io_write("io", 0x4000, 0x80).unwrap();
    m.io_write("io", 0x2001, 0x07).unwrap();
    // the analog palette: table entry 00Fh (blue only) = blue level 5
    m.io_write("io", 0x1FB0, 0x90).unwrap();
    m.io_write("io", 0x1FC5, 0x80).unwrap();
    m.io_write("io", 0x1000, 0xF5).unwrap();
    // text colour 7 = red (--GGRRBB)
    m.io_write("io", 0x1FBF, 0x0C).unwrap();
    m.run_for(40 * MS);
    assert_eq!(pixel(&m, 0, 0), 0x000055);
    assert_eq!(pixel(&m, 8, 0), 0xFF0000);
    // black clip of text colour 7
    m.io_write("io", 0x1FE0, 0x0F).unwrap();
    assert_eq!(m.io_read("io", 0x1FE0).unwrap(), 0x0F);
    m.run_for(40 * MS);
    assert_eq!(pixel(&m, 8, 0), 0x000000);
}

#[test]
fn dma_reads_a_floppy_sector_on_drq() {
    let mut m = machine();
    // a raw 2D image (40 x 2 x 16 x 256): track 0, side 0, sector 1 holds 0..255
    let mut img = vec![0xE5u8; 327_680];
    for i in 0..256 {
        img[i] = i as u8;
    }
    m.insert_media("fdd0", img, "t.2d").unwrap();
    m.io_write("io", 0x0FFC, 0x80).unwrap(); // drive 0, motor on
    m.run_for(10 * MS);
    // the DMA: B (the FDC's data port, fixed) -> A (memory at 9000h), 256 bytes, byte
    // mode, RDY active low
    for b in [0xC3u8, 0x79, 0x00, 0x90, 0xFF, 0x00, 0x14, 0x28, 0x8D, 0xFB, 0x0F, 0x82, 0xCF, 0x87] {
        m.io_write("io", 0x1F81, b).unwrap();
    }
    m.io_write("io", 0x0FFA, 1).unwrap(); // sector 1
    m.io_write("io", 0x0FF8, 0x80).unwrap(); // read sector
    m.run_for(100 * MS);
    let got: Vec<u8> = (0..256).map(|i| m.mem_read("main", 0x9000 + i).unwrap()).collect();
    assert_eq!(got, (0..=255u8).collect::<Vec<_>>());
    // the command ended without lost data
    assert_eq!(m.io_read("io", 0x0FF8).unwrap() & 0x05, 0x00);
}

/// A program that forced the DMA ready for one transfer (a memory copy, say) and
/// then sets it up for the floppy without a reset: LOAD ends the force ready, so
/// the DMA waits for each byte. (Y's II reads its game disk this way; a DMA that
/// stayed forced ran through the block at once and took 85 of 1024 bytes.)
#[test]
fn dma_load_ends_a_force_ready() {
    let mut m = machine();
    let mut img = vec![0xE5u8; 327_680];
    for i in 0..256 {
        img[i] = i as u8;
    }
    m.insert_media("fdd0", img, "t.2d").unwrap();
    m.io_write("io", 0x0FFC, 0x80).unwrap(); // drive 0, motor on
    m.run_for(10 * MS);
    m.io_write("io", 0x1F81, 0xB3).unwrap(); // force ready, left over
    // as dma_reads_a_floppy_sector_on_drq, but no reset first
    for b in [0x79u8, 0x00, 0x90, 0xFF, 0x00, 0x14, 0x28, 0x8D, 0xFB, 0x0F, 0x82, 0xCF, 0x87] {
        m.io_write("io", 0x1F81, b).unwrap();
    }
    m.run_for(MS);
    assert_eq!(m.devs[m.device_id("dma").unwrap() as usize].borrow().query("count"), Some(0), "the DMA waits for RDY");
    m.io_write("io", 0x0FFA, 1).unwrap(); // sector 1
    m.io_write("io", 0x0FF8, 0x80).unwrap(); // read sector
    m.run_for(100 * MS);
    let got: Vec<u8> = (0..256).map(|i| m.mem_read("main", 0x9000 + i).unwrap()).collect();
    assert_eq!(got, (0..=255u8).collect::<Vec<_>>());
    assert_eq!(m.io_read("io", 0x0FF8).unwrap() & 0x05, 0x00, "no lost data");
}

/// A command (and its parameters) to the sub CPU, then `n` bytes back.
fn sub(m: &mut Machine, bytes: &[u8], n: usize) -> Vec<u8> {
    for &b in bytes {
        while m.io_read("io", 0x1A01).unwrap() & 0x40 != 0 {
            m.run_for(10 * US);
        }
        m.io_write("io", 0x1900, b);
        m.run_for(100 * US);
    }
    let mut out = vec![];
    for _ in 0..n {
        let mut t = 0;
        while m.io_read("io", 0x1A01).unwrap() & 0x20 != 0 && t < 100 {
            m.run_for(10 * US);
            t += 1;
        }
        out.push(m.io_read("io", 0x1900).unwrap());
    }
    out
}

fn key(m: &mut Machine, name: &str, down: bool) {
    m.key_event(emu_core::key_code(name).unwrap(), down);
    m.run_for(MS);
}

#[test]
fn turbo_keyboard_modes() {
    let mut m = machine();
    // game keys (E3h) only in the B mode
    key(&mut m, "Space", true);
    assert_eq!(sub(&mut m, &[0xE3], 3), vec![0, 0, 0]);
    m.io_write("io", 0x0F01, 1).unwrap();
    assert_eq!(sub(&mut m, &[0xE3], 3)[2] & 0x02, 0x02);
    key(&mut m, "Space", false);
    // the ten-key "/" is a game key; the main keyboard's 1 is not
    key(&mut m, "NumpadDivide", true);
    assert_eq!(sub(&mut m, &[0xE3], 3)[2] & 0x40, 0x40);
    key(&mut m, "NumpadDivide", false);
    key(&mut m, "Digit1", true);
    assert_eq!(sub(&mut m, &[0xE3], 3)[2] & 0x40, 0x00);
    key(&mut m, "Digit1", false);
    // kana: 1 is ヌ in the A mode (JIS layout), ア in the B mode (50-on layout)
    key(&mut m, "KanaMode", true);
    key(&mut m, "KanaMode", false);
    m.io_write("io", 0x0F01, 0).unwrap();
    key(&mut m, "Digit1", true);
    assert_eq!(sub(&mut m, &[0xE6], 2)[1], 0xC7);
    key(&mut m, "Digit1", false);
    m.io_write("io", 0x0F01, 1).unwrap();
    key(&mut m, "Digit1", true);
    assert_eq!(sub(&mut m, &[0xE6], 2)[1], 0xB1);
    key(&mut m, "Digit1", false);
    key(&mut m, "KanaMode", true);
    key(&mut m, "KanaMode", false);
    // PageUp = ROLL UP, 変換 = XFER
    key(&mut m, "PageUp", true);
    assert_eq!(sub(&mut m, &[0xE6], 2)[1], 0xEC);
    key(&mut m, "PageUp", false);
    key(&mut m, "Convert", true);
    assert_eq!(sub(&mut m, &[0xE6], 2)[1], 0xE8);
    key(&mut m, "Convert", false);
    // the keys with two legends: DEL / INS, HOME / CLR (with SHIFT)
    for (name, code, shifted) in [("PageDown", 0xEB, 0xEB), ("Help", 0xE2, 0xE2), ("PrintScreen", 0xE1, 0xE1), ("Delete", 0x08, 0x12), ("Home", 0x0B, 0x0C)] {
        for (shift, want) in [(false, code), (true, shifted)] {
            key(&mut m, "ShiftLeft", shift);
            key(&mut m, name, true);
            assert_eq!(sub(&mut m, &[0xE6], 2)[1], want, "{} {}", name, shift);
            key(&mut m, name, false);
        }
        key(&mut m, "ShiftLeft", false);
    }
    // CAPS and カナ lock, and their lamps tell
    for (name, lamp) in [("CapsLock", 1), ("KanaMode", 2)] {
        for lit in [lamp, 0] {
            key(&mut m, name, true);
            key(&mut m, name, false);
            assert_eq!(m.keyboard_lamps(), lit, "{}", name);
        }
    }
}

// ---------------------------------------------------------------- the FDC's copy protection cases

/// A D88 with only track 0, side 0: each sector as (R, N, D88 status, data).
fn d88_track0(sectors: &[(u8, u8, u8, Vec<u8>)]) -> Vec<u8> {
    let mut tr = vec![];
    for (r, n, status, data) in sectors {
        let mut h = [0u8; 16];
        h[2] = *r;
        h[3] = *n;
        h[4..6].copy_from_slice(&(sectors.len() as u16).to_le_bytes());
        h[8] = *status;
        h[0x0E..0x10].copy_from_slice(&(data.len() as u16).to_le_bytes());
        tr.extend_from_slice(&h);
        tr.extend_from_slice(data);
    }
    let mut out = vec![0u8; 0x2B0];
    out[0x20..0x24].copy_from_slice(&0x2B0u32.to_le_bytes());
    out.extend_from_slice(&tr);
    let size = out.len() as u32;
    out[0x1C..0x20].copy_from_slice(&size.to_le_bytes());
    out
}

/// A machine with `img` in drive 0, its motor turning.
fn fdc_with(img: Vec<u8>) -> Machine {
    let mut m = machine();
    m.insert_media("fdd0", img, "t.d88").unwrap();
    m.io_write("io", 0x0FFC, 0x80).unwrap(); // drive 0, motor on
    m.run_for(10 * MS);
    m
}

/// Run a command, the CPU taking (or giving) at most `take` bytes as a polling
/// loop would, then waiting for BUSY to drop, for at most `limit`. Returns the
/// bytes read, and the status once BUSY dropped (None: it never did).
fn fdc_command(m: &mut Machine, cmd: u8, take: usize, limit: emu_core::Time) -> (Vec<u8>, Option<u8>) {
    m.io_write("io", 0x0FFA, 1).unwrap(); // sector 1
    m.io_write("io", 0x0FF8, cmd).unwrap();
    let mut got = vec![];
    let mut waited = 0;
    loop {
        m.run_for(8 * US);
        waited += 8 * US;
        let st = m.io_read("io", 0x0FF8).unwrap();
        if st & 0x01 == 0 {
            return (got, Some(st));
        }
        if waited > limit {
            return (got, None);
        }
        if st & 0x02 != 0 && got.len() < take {
            if cmd & 0x20 != 0 {
                m.io_write("io", 0x0FFB, 0xAA).unwrap();
                got.push(0xAA);
            } else {
                got.push(m.io_read("io", 0x0FFB).unwrap());
            }
        }
    }
}

/// A program that reads part of a sector and then waits for the command to end:
/// the MB8877 goes on through the sector, the bytes nobody takes are lost, and
/// BUSY drops at the end of it (with LOST DATA).
#[test]
fn a_sector_read_only_in_part_still_ends() {
    let mut m = fdc_with(d88_track0(&[(1, 1, 0, (0..=255u8).collect())]));
    let (got, st) = fdc_command(&mut m, 0x80, 16, 100 * MS);
    assert_eq!(got, (0..16u8).collect::<Vec<_>>());
    let st = st.expect("BUSY never dropped");
    assert_eq!(st & 0x04, 0x04, "LOST DATA");
    // read in full, it ends clean
    let (got, st) = fdc_command(&mut m, 0x80, 1000, 100 * MS);
    assert_eq!(got.len(), 256);
    assert_eq!(st.expect("BUSY never dropped") & 0x1C, 0);
}

/// The MB8877 takes the sector length from the low two bits of the ID's N: a
/// sector whose ID says N = 6 is read as 512 bytes, and what follows them on the
/// disk is not their CRC (a copy protection: Falcom's among others).
#[test]
fn a_sector_length_beyond_1024_is_taken_from_the_low_two_bits() {
    let data: Vec<u8> = (0..8192).map(|i| (i * 7) as u8).collect();
    let mut m = fdc_with(d88_track0(&[(1, 6, 0, data.clone())]));
    let (got, st) = fdc_command(&mut m, 0x80, 100_000, 400 * MS);
    let st = st.expect("BUSY never dropped");
    assert_eq!(got, data[..512].to_vec(), "512 bytes: N = 6 & 3 = 2");
    assert_eq!(st & 0x0C, 0x08, "a CRC error and no lost data");
    // a sector stored shorter than its N says: the bytes after it on the disk
    let mut m = fdc_with(d88_track0(&[(1, 2, 0, vec![0x5A; 256])]));
    let (got, st) = fdc_command(&mut m, 0x80, 100_000, 400 * MS);
    assert_eq!(got.len(), 512);
    assert_eq!(&got[..256], &[0x5A; 256][..]);
    assert_eq!(st.expect("BUSY never dropped") & 0x08, 0x08);
}

/// A write the CPU never feeds gives up (LOST DATA) without touching the
/// sector; one fed in part writes zeros for the rest. Either way it ends.
#[test]
fn a_sector_write_nobody_feeds_still_ends() {
    let mut m = fdc_with(d88_track0(&[(1, 1, 0, vec![0x11; 256])]));
    let (_, st) = fdc_command(&mut m, 0xA0, 0, 100 * MS);
    assert_eq!(st.expect("BUSY never dropped") & 0x04, 0x04, "LOST DATA");
    let (got, _) = fdc_command(&mut m, 0x80, 1000, 100 * MS);
    assert_eq!(got, vec![0x11; 256], "a write that never started leaves the sector alone");
    // ten bytes, then nothing: the rest are zeros
    let (_, st) = fdc_command(&mut m, 0xA0, 10, 100 * MS);
    assert_eq!(st.expect("BUSY never dropped") & 0x04, 0x04);
    let (got, st) = fdc_command(&mut m, 0x80, 1000, 100 * MS);
    let mut want = vec![0xAA; 10];
    want.resize(256, 0);
    assert_eq!((got, st.map(|s| s & 0x1C)), (want, Some(0)));
}

/// Sectors the D88 records as unreadable (its status byte: the PC-98 BIOS's
/// result codes) read the way the chip would meet them: a copy protection asks
/// for one and expects it to fail.
#[test]
fn sectors_the_image_marks_unreadable_fail_as_on_the_disk() {
    let lim = 2 * emu_core::SEC; // Record Not Found takes five turns of the disk
    // no data mark: the ID is there, the data is not
    let mut m = fdc_with(d88_track0(&[(1, 1, 0xF0, vec![0x11; 256])]));
    let (got, st) = fdc_command(&mut m, 0x80, 1000, lim);
    assert_eq!((got.len(), st.map(|s| s & 0x18)), (0, Some(0x10)), "no data mark: Record Not Found");
    // the ID's CRC is bad: never matched, so not found, with the CRC error seen
    let mut m = fdc_with(d88_track0(&[(1, 1, 0xA0, vec![0x22; 256])]));
    let (got, st) = fdc_command(&mut m, 0x80, 1000, lim);
    assert_eq!((got.len(), st.map(|s| s & 0x18)), (0, Some(0x18)), "bad ID CRC: Record Not Found and CRC error");
    // no address mark at all: the sector is not there for the chip
    let mut m = fdc_with(d88_track0(&[(1, 1, 0xE0, vec![0x33; 256])]));
    let (got, st) = fdc_command(&mut m, 0x80, 1000, lim);
    assert_eq!((got.len(), st.map(|s| s & 0x18)), (0, Some(0x10)), "no address mark: Record Not Found");
    // a data CRC error still reads, and says so at the end
    let mut m = fdc_with(d88_track0(&[(1, 1, 0xB0, vec![0x44; 256])]));
    let (got, st) = fdc_command(&mut m, 0x80, 1000, lim);
    assert_eq!((got, st.map(|s| s & 0x18)), (vec![0x44; 256], Some(0x08)));
    // two sectors with the same ID: the readable one is the one read
    let mut m = fdc_with(d88_track0(&[(1, 1, 0xA0, vec![0x55; 256]), (1, 1, 0, vec![0x66; 256])]));
    let (got, st) = fdc_command(&mut m, 0x80, 1000, lim);
    assert_eq!((got, st.map(|s| s & 0x18)), (vec![0x66; 256], Some(0)));
    // a write lays down its own data mark, so a sector without one takes it
    let mut m = fdc_with(d88_track0(&[(1, 1, 0xF0, vec![0x11; 256])]));
    let (_, st) = fdc_command(&mut m, 0xA0, 256, lim);
    assert_eq!(st.map(|s| s & 0x1C), Some(0));
    let (got, st) = fdc_command(&mut m, 0x80, 1000, lim);
    assert_eq!((got, st.map(|s| s & 0x18)), (vec![0xAA; 256], Some(0)));
}

/// Read Address passes over a sector without an address mark, and reports the
/// CRC error of an ID whose CRC is bad.
#[test]
fn read_address_meets_the_ids_that_are_there() {
    let lim = 2 * emu_core::SEC;
    let mut m = fdc_with(d88_track0(&[(7, 1, 0xE0, vec![0; 256]), (9, 1, 0, vec![0; 256])]));
    for _ in 0..3 {
        let (id, st) = fdc_command(&mut m, 0xC0, 6, lim);
        assert_eq!((id[2], st.map(|s| s & 0x18)), (9, Some(0)), "only sector 9 has an ID");
    }
    let mut m = fdc_with(d88_track0(&[(5, 1, 0xA0, vec![0; 256])]));
    let (id, st) = fdc_command(&mut m, 0xC0, 6, lim);
    assert_eq!((id[2], st.map(|s| s & 0x18)), (5, Some(0x08)), "the ID is read, with its CRC error");
}

/// Two sectors with the same ID (a copy protection): which one a read finds
/// depends on where the disk has turned to, as on the drive, so reading the
/// sector again and again meets both.
#[test]
fn sectors_with_the_same_id_are_met_as_the_disk_turns() {
    let lim = 2 * emu_core::SEC;
    let mut m = fdc_with(d88_track0(&[(1, 1, 0, vec![0x11; 256]), (2, 1, 0, vec![0x22; 256]), (1, 1, 0, vec![0x33; 256])]));
    let mut seen = std::collections::BTreeSet::new();
    for i in 0..40 {
        let (got, st) = fdc_command(&mut m, 0x80, 1000, lim);
        assert_eq!(st.map(|s| s & 0x1C), Some(0));
        seen.insert(got[0]);
        m.run_for((7 + i % 5) * MS);
    }
    assert_eq!(seen.into_iter().collect::<Vec<_>>(), vec![0x11, 0x33]);
}

//! PC-8001mkIISR parts through machines/pc8001mk2sr.toml, with stand-in ROMs (no
//! real ROM needed: each one is `DI; HALT` and a fill byte, so the CPU stops at once
//! and the tests drive the ports themselves). Checks the SR additions against what
//! CSCP's ePC-8001mkIISR does: ROM banking (33h bit 7, 71h), the boot mode read back
//! at 30h / 31h, GVRAM plane select (5Ch-5Fh), the ALU (34h, 35h, 33h bit 6), the
//! palette (54h-5Bh), the colour and attribute graphics modes, PR1 / PR2 priority,
//! the OPN interrupt mask (33h bit 1) and the hiragana switch (33h bit 4).

use emu_modules::emu_core::{self, Machine, MemFs, MS};
use std::path::{Path, PathBuf};

const DIR: &str = "../ROM/PC-8001mk2SR";

fn rom(size: usize, fill: u8) -> Vec<u8> {
    let mut v = vec![fill; size];
    v[0] = 0xF3; // DI
    v[1] = 0x76; // HALT
    v
}

fn add_dir(fs: &mut MemFs, dir: &Path, prefix: &str) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if e.path().is_dir() {
            add_dir(fs, &e.path(), &format!("{}{}/", prefix, name));
        } else if name.ends_with(".toml") {
            fs.files.insert(format!("{}{}", prefix, name), std::fs::read(e.path()).unwrap());
        }
    }
}

/// The machine in BASIC mode `mode` (2 = N80SR / V2, 1 = N80 / V1, 0 = N).
fn machine(mode: u32) -> Machine {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut fs = MemFs::default();
    add_dir(&mut fs, &root.join("machines"), "");
    let mut put = |f: &str, d: Vec<u8>| {
        fs.files.insert(format!("{}/{}", DIR, f), d);
    };
    put("N80_2.ROM", rom(0x8000, 0x11));
    let mut sr = rom(0xA000, 0x22);
    sr[0x8000..].fill(0x33); // the 4th bank
    put("N80_3.ROM", sr);
    let mut cg = vec![0x44u8; 0x1000];
    cg[0x800..].fill(0x55); // the hiragana half
    put("80SRCG.ROM", cg);
    put("disk.rom", rom(0x2000, 0xFF));
    let mut m = emu_core::build("pc8001mk2sr.toml", &fs, &emu_modules::registry()).expect("machine builds");
    m.set_switch("basic_mode", mode).unwrap();
    m.reset();
    m
}

fn out(m: &mut Machine, port: u32, v: u8) {
    m.io_write("main_io", port, v).unwrap();
}

fn inp(m: &mut Machine, port: u32) -> u8 {
    m.io_read("main_io", port).unwrap()
}

fn gvram(m: &mut Machine) -> &mut [u8] {
    let r = m.w.mem.find("gvram").unwrap();
    m.w.mem.region_mut(r)
}

/// A frame drawn after the ports were set.
fn frame(m: &mut Machine) -> Vec<u32> {
    m.run_for(40 * MS);
    m.screen(0).unwrap().pixels.iter().map(|p| p & 0xFF_FFFF).collect()
}

fn px(f: &[u32], x: usize, y: usize) -> u32 {
    f[y * 640 + x]
}

const BLACK: u32 = 0x000000;
const BLUE: u32 = 0x0000FF;
const RED: u32 = 0xFF0000;
const GREEN: u32 = 0x00FF00;
const CYAN: u32 = 0x00FFFF;
const YELLOW: u32 = 0xFFFF00;
const WHITE: u32 = 0xFFFFFF;

#[test]
fn v2_boots_in_the_sr_rom_and_banks_its_4th_part_with_port_71h() {
    let mut m = machine(2);
    assert_eq!(inp(&mut m, 0x33), 0x80, "33h starts with N80SR set in V2 mode");
    assert_eq!(m.peek("main", 0x0002), Some(0x22), "SR ROM at 0000h");
    assert_eq!(m.peek("main", 0x6000), Some(0x22));
    out(&mut m, 0x71, 0xFE);
    assert_eq!(m.peek("main", 0x6000), Some(0x33), "71h bit 0 = 0: the 4th bank at 6000h");
    assert_eq!(m.peek("main", 0x5FFF), Some(0x22));
    out(&mut m, 0x71, 0xFF);
    // N80SR off: the N80 ROM (31h bit 0 = 1 at reset: N80 part at 6000h)
    out(&mut m, 0x33, 0x00);
    assert_eq!(inp(&mut m, 0x33), 0x00);
    assert_eq!(m.peek("main", 0x0002), Some(0x11));
    assert_eq!(m.peek("main", 0x6000), Some(0x11));
    // the boot mode read back: 30h bit 0 = 0 only in N, bit 1 = 0 only in V2; 31h bit 7 = 0 in V2
    assert_eq!(inp(&mut m, 0x30) & 3, 1);
    assert_eq!(inp(&mut m, 0x31) & 0x80, 0);
    // ports that read back
    assert_eq!(inp(&mut m, 0x32), 0x98);
    assert_eq!(inp(&mut m, 0x71), 0xFF);
    out(&mut m, 0x70, 0x5A);
    assert_eq!(inp(&mut m, 0x70), 0x5A);
}

#[test]
fn v1_and_n_boot_in_the_n80_rom() {
    let mut m = machine(1);
    assert_eq!(inp(&mut m, 0x33), 0x00);
    assert_eq!(m.peek("main", 0x0002), Some(0x11));
    assert_eq!(inp(&mut m, 0x30) & 3, 3);
    assert_eq!(inp(&mut m, 0x31) & 0x80, 0x80);
    // V1 software may still switch the SR ROM in
    out(&mut m, 0x33, 0x80);
    assert_eq!(m.peek("main", 0x0002), Some(0x22));
    let mut m = machine(0);
    assert_eq!(inp(&mut m, 0x30) & 3, 2);
}

#[test]
fn gvram_planes_are_selected_by_ports_5ch_to_5fh() {
    let mut m = machine(2);
    assert_eq!(inp(&mut m, 0x5C), 0xF8, "main RAM after reset");
    m.mem_write("main", 0x8000, 0x99).unwrap();
    assert_eq!(gvram(&mut m)[0], 0, "main RAM, not GVRAM");
    for (port, plane) in [(0x5C, 0usize), (0x5D, 1), (0x5E, 2)] {
        out(&mut m, port, 0);
        assert_eq!(inp(&mut m, 0x5C), 0xF8 | (1 << plane));
        m.mem_write("main", 0x8123, 0x10 + plane as u8).unwrap();
        assert_eq!(m.mem_read("main", 0x8123), Some(0x10 + plane as u8));
    }
    let gv = gvram(&mut m);
    assert_eq!([gv[0x0123], gv[0x4123], gv[0x8123]], [0x10, 0x11, 0x12]);
    out(&mut m, 0x5F, 0);
    assert_eq!(m.mem_read("main", 0x8000), Some(0x99), "5Fh: main RAM again");
    // full decoding: 5Dh-5Fh read nothing
    assert_eq!(inp(&mut m, 0x5D), 0xFF);
}

#[test]
fn the_alu_draws_into_all_planes_at_8000h() {
    let mut m = machine(2);
    out(&mut m, 0x5C, 0); // a plane selected, but GVAM takes over
    out(&mut m, 0x33, 0x80 | 0x40); // GVAM
    out(&mut m, 0x35, 0x80); // GAM, GDM 0 (ALU writes)
    out(&mut m, 0x34, 0x05); // B: set, R: reset, G: set
    gvram(&mut m)[0x4010] = 0xFF;
    m.mem_write("main", 0x8010, 0x0F).unwrap();
    let gv = gvram(&mut m);
    assert_eq!([gv[0x0010], gv[0x4010], gv[0x8010]], [0x0F, 0xF0, 0x0F]);
    // read: compare with the colour in 35h bits 0-2 (B and G set, R clear here)
    out(&mut m, 0x35, 0x85);
    assert_eq!(m.mem_read("main", 0x8010), Some(0x0F));
    // GAM off: main RAM at 8000h
    out(&mut m, 0x35, 0x00);
    m.mem_write("main", 0x8010, 0x77).unwrap();
    assert_eq!(gvram(&mut m)[0x0010], 0x0F);
    assert_eq!(m.peek("main", 0x8010), Some(0x77));
}

#[test]
fn v2_640x200_colour_uses_the_palette() {
    let mut m = machine(2);
    {
        let gv = gvram(&mut m);
        gv[0x0000] = 0x80; // dot 0: B
        gv[0x4000] = 0x40; // dot 1: R
        gv[0x8000] = 0x20 | 0x80; // dot 2: G, dot 0: B+G
    }
    out(&mut m, 0x31, 0x18); // graphics on, colour, 640 dots
    let f = frame(&mut m);
    assert_eq!([px(&f, 0, 0), px(&f, 1, 0), px(&f, 2, 0), px(&f, 3, 0)], [CYAN, RED, GREEN, BLACK]);
    // palette: colour 2 (R) shows yellow, colour 0 blue (the backdrop)
    out(&mut m, 0x56, 6);
    out(&mut m, 0x54, 1);
    let f = frame(&mut m);
    assert_eq!([px(&f, 1, 0), px(&f, 3, 0), px(&f, 639, 399)], [YELLOW, BLUE, BLUE]);
    // 53h bit 1 hides it, and then colour 0 is black
    out(&mut m, 0x53, 0x02);
    let f = frame(&mut m);
    assert_eq!([px(&f, 0, 0), px(&f, 3, 0)], [BLACK, BLACK]);
}

#[test]
fn v2_320x200_colour_shows_page_0_over_page_1_unless_pr1() {
    let mut m = machine(2);
    {
        let gv = gvram(&mut m);
        gv[0x0000] = 0x80; // page 0, dot 0: B
        gv[0x6000] = 0xC0; // page 1, dots 0-1: R
        gv[0x0001] = 0x80; // page 0 at byte 1 (dot 8)
        gv[40] = 0x80; // page 0, line 1
    }
    out(&mut m, 0x31, 0x1C); // graphics on, colour, 320 dots
    let f = frame(&mut m);
    assert_eq!([px(&f, 0, 0), px(&f, 1, 0), px(&f, 2, 0), px(&f, 4, 0)], [BLUE, BLUE, RED, BLACK]);
    assert_eq!(px(&f, 16, 0), BLUE, "40 bytes a line: byte 1 is dots 8-15");
    assert_eq!(px(&f, 0, 2), BLUE, "line 1");
    out(&mut m, 0x33, 0x80 | 0x04); // PR1: page 1 in front
    let f = frame(&mut m);
    assert_eq!([px(&f, 0, 0), px(&f, 2, 0)], [RED, RED]);
    out(&mut m, 0x33, 0x80);
    out(&mut m, 0x53, 0x02); // hide page 0
    let f = frame(&mut m);
    assert_eq!([px(&f, 0, 0), px(&f, 16, 0)], [RED, BLACK]);
}

#[test]
fn v2_attribute_graphics_without_text_are_white_and_320_dots_are_doubled() {
    let mut m = machine(2);
    out(&mut m, 0x31, 0x08 | 0x40); // graphics on, attribute mode, 640 dots, background R
    gvram(&mut m)[0x8000] = 0x80; // G plane, dot 0
    let f = frame(&mut m);
    // the CRTC shows no text here, so the dots are white on the background colour
    assert_eq!([px(&f, 0, 0), px(&f, 1, 0)], [WHITE, RED]);
    out(&mut m, 0x31, 0x08 | 0x04 | 0x40); // 320 dots: six planes, 40 bytes a line
    gvram(&mut m)[0xA000] = 0x40; // page 1 G plane, dot 1
    let f = frame(&mut m);
    assert_eq!([px(&f, 0, 0), px(&f, 1, 0), px(&f, 2, 0), px(&f, 3, 0), px(&f, 4, 0)], [WHITE, WHITE, WHITE, WHITE, RED]);
    out(&mut m, 0x53, 0x40); // hide G5 (page 1 G)
    let f = frame(&mut m);
    assert_eq!([px(&f, 1, 0), px(&f, 2, 0)], [WHITE, RED]);
}

#[test]
fn v1_modes_or_the_three_planes() {
    let mut m = machine(1);
    // 640x200 B&W (31h bit 2): dots in the colour of bits 7-5 (G = bit 7)
    {
        let gv = gvram(&mut m);
        gv[0x0000] = 0x80;
        gv[0x8000] = 0x40;
    }
    out(&mut m, 0x31, 0x01 | 0x08 | 0x04 | 0x80);
    let f = frame(&mut m);
    assert_eq!([px(&f, 0, 0), px(&f, 1, 0), px(&f, 2, 0)], [GREEN, GREEN, BLACK]);
    out(&mut m, 0x53, 0x08); // hide G2 (the G plane)
    let f = frame(&mut m);
    assert_eq!([px(&f, 0, 0), px(&f, 1, 0)], [GREEN, BLACK]);
    out(&mut m, 0x53, 0x00);
    // 320x200 4 colours (31h bit 4): 2 bits a dot, the planes OR'ed
    {
        let gv = gvram(&mut m);
        gv[0x0000] = 0x40; // dot 0 = 1
        gv[0x8000] = 0x80 | 0x02; // dot 0 |= 2, dot 3 = 2
    }
    out(&mut m, 0x31, 0x01 | 0x08 | 0x10 | 0x20); // chosen colour B for value 3
    let f = frame(&mut m);
    // set 0: value 1 red, 2 green, 3 the chosen colour; 0 black
    assert_eq!([px(&f, 0, 0), px(&f, 2, 0), px(&f, 6, 0)], [BLUE, BLACK, GREEN]);
}

/// A text screen at C000h (80x25, the CRTC's reset parameters: 20 attribute pairs a
/// row, colour attributes), every character code 0 (the stand-in font: dots 1 and 5
/// of each line) in colour `color`, shown through DMA channel 2.
fn show_text(m: &mut Machine, color: u8) {
    for row in 0..25u32 {
        let base = 0xC000 + row * 120;
        for i in 0..80 {
            m.mem_write("main", base + i, 0).unwrap();
        }
        for k in 0..20 {
            m.mem_write("main", base + 80 + k * 2, 0).unwrap();
            m.mem_write("main", base + 81 + k * 2, (color << 5) | 0x08).unwrap();
        }
    }
    out(m, 0x64, 0x00);
    out(m, 0x64, 0xC0);
    out(m, 0x68, 0x04);
    out(m, 0x51, 0x20); // start display
}

#[test]
fn attribute_graphics_take_the_cell_colour_from_the_sr_palette_and_pr2_puts_them_on_top() {
    let mut m = machine(2);
    show_text(&mut m, 4); // green characters
    out(&mut m, 0x58, 1); // palette 4: blue
    out(&mut m, 0x30, 0x01); // 80 columns
    out(&mut m, 0x31, 0x08); // graphics on, attribute mode, 640 dots
    gvram(&mut m)[0x0000] = 0xFF; // dots 0-7 of line 0
    let f = frame(&mut m);
    // the characters (text palette, fixed) over the dots (graphics palette, colour 4)
    assert_eq!([px(&f, 0, 0), px(&f, 1, 0), px(&f, 2, 0), px(&f, 9, 0), px(&f, 8, 0)], [BLUE, GREEN, BLUE, GREEN, BLACK]);
    out(&mut m, 0x33, 0x88); // PR2
    let f = frame(&mut m);
    assert_eq!([px(&f, 1, 0), px(&f, 9, 0)], [BLUE, GREEN]);
}

#[test]
fn v1_attribute_graphics_keep_the_fixed_colours() {
    let mut m = machine(1);
    show_text(&mut m, 4);
    out(&mut m, 0x58, 1); // no effect in V1 mode
    out(&mut m, 0x30, 0x01);
    out(&mut m, 0x31, 0x01 | 0x08 | 0x40); // attribute mode, background R
    gvram(&mut m)[0x4000] = 0x80; // the R plane counts too
    let f = frame(&mut m);
    assert_eq!([px(&f, 0, 0), px(&f, 1, 0), px(&f, 2, 0)], [GREEN, GREEN, RED]);
}

#[test]
fn pr2_puts_colour_graphics_over_the_text() {
    let mut m = machine(2);
    show_text(&mut m, 7); // white characters
    out(&mut m, 0x30, 0x01);
    out(&mut m, 0x31, 0x18); // 640x200 colour
    gvram(&mut m)[0x0000] = 0x40; // B dot under the character's dot 1
    let f = frame(&mut m);
    assert_eq!([px(&f, 1, 0), px(&f, 5, 0)], [WHITE, WHITE]);
    out(&mut m, 0x33, 0x88);
    let f = frame(&mut m);
    assert_eq!([px(&f, 1, 0), px(&f, 5, 0)], [BLUE, WHITE], "graphics over text, text where they are 0");
}

#[test]
fn port_33h_bit_1_masks_the_opn_interrupt() {
    let mut m = machine(2);
    let mask = |m: &Machine| m.signal_value("int_mask").unwrap() & 0x10;
    assert_eq!(mask(&m), 0x10);
    out(&mut m, 0x33, 0x82);
    assert_eq!(mask(&m), 0);
    // the OPN answers at 44h/45h (status), and 46h is nothing
    let _ = inp(&mut m, 0x44);
    assert_eq!(inp(&mut m, 0x46), 0xFF);
}

#[test]
fn port_33h_bit_4_shows_hiragana() {
    let mut m = machine(2);
    assert_eq!(m.peek("cgfont", 0x500), Some(0x44));
    out(&mut m, 0x33, 0x90);
    assert_eq!(m.peek("cgfont", 0x500), Some(0x55));
    assert_eq!(m.peek("cgfont", 0x6FF), Some(0x55));
    assert_eq!(m.peek("cgfont", 0x700), Some(0x44));
    assert_eq!(m.peek("cgrom", 0x500), Some(0x55), "what a PCG copies from");
}

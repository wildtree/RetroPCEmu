//! The TMS9918A / V9938 / V9958 parts on their own, driven through their ports
//! (no ROMs needed).

use emu_modules::emu_core::{self, Machine, MemFs, MS};

fn vdp(ty: &str) -> Machine {
    let def = format!(
        r#"
[machine]
name = "vdp test"

[clock.vdp]
hz = 21477270

[[iospace]]
name = "io"

[[device]]
name = "vdp"
type = "{}"
clock = "vdp"
io = {{ space = "io", base = 0x98 }}
outputs = {{ int = "int", vsync = "vsync" }}
"#,
        ty
    );
    let mut fs = MemFs::default();
    fs.files.insert("vdp.toml".into(), def.into_bytes());
    let mut m = emu_core::build("vdp.toml", &fs, &emu_modules::registry()).expect("builds");
    m.reset();
    m
}

fn query(m: &Machine, key: &str) -> i64 {
    let id = m.device_id("vdp").unwrap();
    m.devs[id as usize].borrow().query(key).unwrap()
}

fn reg(m: &mut Machine, r: u8, v: u8) {
    m.io_write("io", 0x99, v);
    m.io_write("io", 0x99, 0x80 | r);
}

fn vram_write(m: &mut Machine, addr: u32, data: &[u8]) {
    m.io_write("io", 0x99, addr as u8);
    m.io_write("io", 0x99, 0x40 | ((addr >> 8) & 0x3F) as u8);
    for &d in data {
        m.io_write("io", 0x98, d);
    }
}

/// Layer pixel of the dot (x, y) of a 256-wide picture with `top` border lines.
fn dot(m: &Machine, x: usize, y: usize, top: usize) -> i64 {
    query(m, &format!("pixel:{},{}", 16 + x * 2, top + y))
}

#[test]
fn tms9918a_graphic1_and_vblank_interrupt() {
    let mut m = vdp("tms9918a");
    // GRAPHIC 1: names at 1800h, patterns at 0000h, colours at 2000h
    reg(&mut m, 0, 0x00);
    reg(&mut m, 1, 0x60); // display on, interrupts on
    reg(&mut m, 2, 0x06);
    reg(&mut m, 3, 0x80);
    reg(&mut m, 4, 0x00);
    reg(&mut m, 7, 0x04);
    vram_write(&mut m, 0x0008, &[0xF0, 0, 0, 0, 0, 0, 0, 0]); // character 1: left half of line 0
    vram_write(&mut m, 0x2000, &[0x6F]); // characters 0-7: dark red on white
    vram_write(&mut m, 0x1800, &[1]);
    m.run_for(40 * MS);
    assert_eq!(dot(&m, 0, 0, 24), 0xD4524D, "foreground");
    assert_eq!(dot(&m, 5, 0, 24), 0xFFFFFF, "background");
    assert_eq!(m.signal_value("int"), Some(1), "vertical blanking interrupt");
    // reading the status clears it; only S0 exists (bit 7 = frame)
    let s = m.io_read("io", 0x99).unwrap();
    assert_eq!(s & 0x80, 0x80);
    assert_eq!(m.signal_value("int"), Some(0));
    // 16KB: addresses wrap
    vram_write(&mut m, 0x3FFF, &[0x12, 0x34]);
    assert_eq!(query(&m, "vram:0"), 0x34);
}

#[test]
fn v9938_palette_and_status_id() {
    let mut m = vdp("v9938");
    reg(&mut m, 15, 1);
    assert_eq!(m.io_read("io", 0x99).unwrap() & 0x3E, 0x00, "V9938 ID");
    let mut m = vdp("v9958");
    reg(&mut m, 15, 1);
    assert_eq!(m.io_read("io", 0x99).unwrap() & 0x3E, 0x04, "V9958 ID");
    // GRAPHIC 4 (SCREEN 5), palette 1 = pure green, dot (0,0) = colour 1
    reg(&mut m, 0, 0x06);
    reg(&mut m, 1, 0x40);
    reg(&mut m, 2, 0x1F);
    reg(&mut m, 8, 0x08);
    reg(&mut m, 16, 1);
    m.io_write("io", 0x9A, 0x00);
    m.io_write("io", 0x9A, 0x07);
    vram_write(&mut m, 0, &[0x10]);
    m.run_for(40 * MS);
    assert_eq!(dot(&m, 0, 0, 24), 0x00FF00);
}

#[test]
fn v9958_yjk_and_horizontal_scroll() {
    let mut m = vdp("v9958");
    // GRAPHIC 7 with YJK (SCREEN 12): Y = 31, J = K = 0 is white
    reg(&mut m, 0, 0x0E);
    reg(&mut m, 1, 0x40);
    reg(&mut m, 2, 0x1F);
    reg(&mut m, 8, 0x08);
    reg(&mut m, 25, 0x08);
    vram_write(&mut m, 0, &[0xF8, 0xF8, 0xF8, 0xF8]);
    m.run_for(40 * MS);
    assert_eq!(dot(&m, 0, 0, 24), 0xFFFFFF);
    assert_eq!(dot(&m, 4, 0, 24), 0x000000);
    // scroll 4 dots to the left: dot 0 shows what was at 4
    reg(&mut m, 26, 1);
    reg(&mut m, 27, 4);
    m.run_for(40 * MS);
    assert_eq!(dot(&m, 0, 0, 24), 0x000000);
    assert_eq!(dot(&m, 252, 0, 24), 0xFFFFFF, "wraps around");
}

#[test]
fn v9938_line_interrupt() {
    let mut m = vdp("v9938");
    reg(&mut m, 0, 0x10); // IE1
    reg(&mut m, 1, 0x40);
    reg(&mut m, 19, 100);
    m.run_for(40 * MS);
    assert_eq!(m.signal_value("int"), Some(1));
    reg(&mut m, 15, 1);
    assert_eq!(m.io_read("io", 0x99).unwrap() & 1, 1, "FH");
    assert_eq!(m.signal_value("int"), Some(0), "reading S1 clears it");
}

#[test]
fn v9938_commands_fill_and_copy() {
    let mut m = vdp("v9938");
    reg(&mut m, 0, 0x06); // SCREEN 5
    reg(&mut m, 1, 0x40);
    // HMMV (10,20) 8x4 with 77h
    for (r, v) in [(36u8, 10u8), (37, 0), (38, 20), (39, 0), (40, 8), (41, 0), (42, 4), (43, 0), (44, 0x77), (45, 0), (46, 0xC0)] {
        reg(&mut m, r, v);
    }
    assert_eq!(query(&m, &format!("vram:{:X}", 20 * 128 + 5)), 0x77);
    assert_eq!(query(&m, &format!("vram:{:X}", 23 * 128 + 8)), 0x77);
    assert_eq!(query(&m, &format!("vram:{:X}", 24 * 128 + 5)), 0x00);
    // LMMM with XOR from (10,20) to (100,50)
    for (r, v) in [(32u8, 10u8), (33, 0), (34, 20), (35, 0), (36, 100), (37, 0), (38, 50), (39, 0), (40, 2), (41, 0), (42, 1), (43, 0), (45, 0), (46, 0x93)] {
        reg(&mut m, r, v);
    }
    assert_eq!(query(&m, &format!("vram:{:X}", 50 * 128 + 50)), 0x77);
    // POINT reads it back through S7
    for (r, v) in [(32u8, 101u8), (33, 0), (34, 50), (35, 0), (46, 0x40)] {
        reg(&mut m, r, v);
    }
    reg(&mut m, 15, 7);
    assert_eq!(m.io_read("io", 0x99).unwrap(), 7);
}

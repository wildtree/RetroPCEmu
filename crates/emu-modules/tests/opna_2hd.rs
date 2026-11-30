//! The YM2608 (OPNA) part and the 2HD drive mode of the uPD765, on their own (no
//! ROMs needed).

use emu_modules::emu_core::{self, Machine, MediaCmd, MemFs, MS};

fn build(def: &str, extra: &[(&str, Vec<u8>)]) -> Machine {
    let mut fs = MemFs::default();
    fs.files.insert("t.toml".into(), def.as_bytes().to_vec());
    for (n, d) in extra {
        fs.files.insert(n.to_string(), d.clone());
    }
    let mut m = emu_core::build("t.toml", &fs, &emu_modules::registry()).expect("builds");
    m.set_audio_rate(48000.0);
    m.reset();
    m
}

const OPNA: &str = r#"
[machine]
name = "opna test"

[clock.opna]
hz = 7987200

[[iospace]]
name = "io"

[[region]]
name = "adpcm"
size = 0x40000

[[region]]
name = "rhythm"
size = 0x2000
file = "rhythm.rom"
optional = true
fill = 0xFF

[[latch]]
name = "fitted"
reset = 1

[[io]]
space = "io"
port = 0x10
latch = "fitted"

[[device]]
name = "opna"
type = "ym2608"
clock = "opna"
ram = "adpcm"
rhythm = "rhythm"
io = { space = "io", base = 0x44 }
inputs = { connected = "fitted" }
outputs = { irq = "irq" }
"#;

fn opna(rhythm: Option<Vec<u8>>) -> Machine {
    match rhythm {
        Some(r) => build(OPNA, &[("rhythm.rom", r)]),
        None => build(OPNA, &[]),
    }
}

fn w0(m: &mut Machine, r: u8, v: u8) {
    m.io_write("io", 0x44, r);
    m.io_write("io", 0x45, v);
}

fn w1(m: &mut Machine, r: u8, v: u8) {
    m.io_write("io", 0x46, r);
    m.io_write("io", 0x47, v);
}

/// Peak of the left and right channels while running `t`.
fn peaks(m: &mut Machine, t: u64) -> (f32, f32) {
    let _ = m.take_audio();
    let (mut l, mut r) = (0f32, 0f32);
    for _ in 0..t / (10 * MS) {
        m.run_for(10 * MS);
        for s in m.take_audio().chunks(2) {
            l = l.max(s[0].abs());
            r = r.max(s[1].abs());
        }
    }
    (l, r)
}

/// A plain sine on channel 4 (bank 1, channel 0): algorithm 7, only S4 audible.
fn tone_on_channel_4(m: &mut Machine) {
    w1(m, 0xB0, 0x07);
    for (i, r) in [0x30u8, 0x34, 0x38, 0x3C].iter().enumerate() {
        w1(m, *r, 0x01);
        w1(m, r + 0x10, if i == 3 { 0x00 } else { 0x7F });
        w1(m, r + 0x20, 0x1F);
        w1(m, r + 0x50, 0x0F);
    }
    w1(m, 0xA4, 0x22);
    w1(m, 0xA0, 0x6A);
    w0(m, 0x28, 0xF4);
}

#[test]
fn opna_id_and_board_switch() {
    let mut m = opna(None);
    m.io_write("io", 0x44, 0xFF);
    assert_eq!(m.io_read("io", 0x45), Some(0x01), "YM2608 ID");
    m.io_write("io", 0x10, 0);
    assert_eq!(m.io_read("io", 0x45), Some(0xFF), "no board: nothing answers");
}

#[test]
fn opna_channels_4_to_6_need_six_channel_mode_and_pan() {
    let mut m = opna(None);
    tone_on_channel_4(&mut m);
    let (l, r) = peaks(&mut m, 100 * MS);
    assert!(l < 0.01 && r < 0.01, "OPN compatible mode: channel 4 silent ({}, {})", l, r);
    w0(&mut m, 0x29, 0x80);
    let (l, r) = peaks(&mut m, 100 * MS);
    assert!(l > 0.05 && r > 0.05, "6-channel mode ({}, {})", l, r);
    w1(&mut m, 0xB4, 0x80); // left only
    let (l, r) = peaks(&mut m, 100 * MS);
    assert!(l > 0.05 && r < 0.01, "pan left ({}, {})", l, r);
}

#[test]
fn opna_adpcm_memory_and_playback() {
    let mut m = opna(None);
    // write 64 bytes (x8 RAM: addresses in 32-byte units) from 0
    w1(&mut m, 0x00, 0x01);
    w1(&mut m, 0x01, 0xC2);
    w1(&mut m, 0x02, 0);
    w1(&mut m, 0x03, 0);
    w1(&mut m, 0x04, 1);
    w1(&mut m, 0x05, 0);
    w1(&mut m, 0x00, 0x60);
    for i in 0..64u8 {
        w1(&mut m, 0x08, if i < 32 { 0x77 } else { i });
    }
    let st = m.io_read("io", 0x46).unwrap();
    assert_eq!(st & 0x0C, 0x0C, "BRDY and EOS after the last byte ({:02X})", st);
    assert_eq!(m.signal_value("irq"), Some(1));
    w1(&mut m, 0x10, 0x80);
    assert_eq!(m.signal_value("irq"), Some(0), "flags cleared");
    // read back: two dummy reads first
    w1(&mut m, 0x00, 0x20);
    m.io_write("io", 0x46, 0x08);
    m.io_read("io", 0x47);
    m.io_read("io", 0x47);
    let back: Vec<u8> = (0..64).map(|_| m.io_read("io", 0x47).unwrap()).collect();
    assert_eq!(&back[..32], &[0x77; 32][..]);
    assert_eq!(back[40], 40);
    // play it at about 16kHz
    w1(&mut m, 0x10, 0x80);
    w1(&mut m, 0x09, 0x00);
    w1(&mut m, 0x0A, 0x4A);
    w1(&mut m, 0x0B, 0xFF);
    w1(&mut m, 0x00, 0xA0);
    assert_eq!(m.io_read("io", 0x46).unwrap() & 0x20, 0x20, "PCMBSY");
    let (l, r) = peaks(&mut m, 20 * MS);
    assert!(l > 0.05 && r > 0.05, "ADPCM silent ({}, {})", l, r);
    // 128 nibbles at 16kHz: done in 8ms
    let st = m.io_read("io", 0x46).unwrap();
    assert_eq!(st & 0x24, 0x04, "EOS, not busy ({:02X})", st);
}

#[test]
fn opna_rhythm_from_the_rom() {
    let m = opna(None);
    let id = m.device_id("opna").unwrap();
    assert_eq!(m.devs[id as usize].borrow().query("drums"), Some(0), "no ROM, no drums");
    // a stand-in ROM: every drum a loud ADPCM-A burst
    let rom: Vec<u8> = (0..0x2000).map(|i| if i % 4 < 2 { 0x77 } else { 0xFF }).collect();
    let mut m = opna(Some(rom));
    let id = m.device_id("opna").unwrap();
    assert_eq!(m.devs[id as usize].borrow().query("drums"), Some(6));
    w0(&mut m, 0x11, 0x3F);
    w0(&mut m, 0x18, 0xDF); // bass drum: both sides, full level
    w0(&mut m, 0x10, 0x01);
    let (l, r) = peaks(&mut m, 20 * MS);
    assert!(l > 0.02 && r > 0.02, "bass drum silent ({}, {})", l, r);
}

#[test]
fn opna_timer_interrupt_like_the_opn() {
    let mut m = opna(None);
    w0(&mut m, 0x26, 0xF0);
    w0(&mut m, 0x27, 0x2A); // timer B on, flag on, reset flag
    m.run_for(10 * MS);
    assert_eq!(m.io_read("io", 0x44).unwrap() & 2, 2);
    assert_eq!(m.signal_value("irq"), Some(1));
}

// ---------------------------------------------------------------- 2HD

const FDC: &str = r#"
[machine]
name = "fdc test"

[[iospace]]
name = "io"

[[latch]]
name = "mode"

[[io]]
space = "io"
port = 0x10
latch = "mode"

[[device]]
name = "fdc"
type = "upd765"
drives = 2
io = { space = "io", base = 0 }
inputs = { hd_mode = "mode" }
"#;

/// One-track D88 (cylinder 0, head 0, one 256-byte sector) of the given media type.
fn d88(media: u8) -> Vec<u8> {
    let mut d = vec![0u8; 0x2B0];
    d[0x1B] = media;
    let off = d.len() as u32;
    d[0x20..0x24].copy_from_slice(&off.to_le_bytes());
    let mut h = [0u8; 16];
    h[2] = 1; // R
    h[3] = 1; // N
    h[4] = 1; // sectors in the track
    h[0x0E] = 0x00;
    h[0x0F] = 0x01; // 256 bytes
    d.extend_from_slice(&h);
    d.extend(vec![0xE5; 256]);
    let size = d.len() as u32;
    d[0x1C..0x20].copy_from_slice(&size.to_le_bytes());
    d
}

fn command(m: &mut Machine, bytes: &[u8]) -> Vec<u8> {
    for &b in bytes {
        m.io_write("io", 1, b);
    }
    let mut res = vec![];
    while m.io_read("io", 0).unwrap() & 0xD0 == 0xD0 {
        res.push(m.io_read("io", 1).unwrap());
    }
    res
}

#[test]
fn upd765_reads_2hd_disks_only_in_2hd_mode() {
    let mut m = build(FDC, &[]);
    m.insert_media("fdd0", d88(0x20), "hd.d88").unwrap();
    m.insert_media("fdd1", d88(0x00), "2d.d88").unwrap();
    // READ ID (MFM) on drive 0, then drive 1
    let st0 = |r: &[u8]| r.first().copied().unwrap_or(0xFF) & 0xC0;
    assert_eq!(st0(&command(&mut m, &[0x4A, 0x00])), 0x40, "2HD disk in a 2D drive");
    assert_eq!(st0(&command(&mut m, &[0x4A, 0x01])), 0x00, "2D disk in a 2D drive");
    m.io_write("io", 0x10, 0x01); // drive 0 to 2HD
    assert_eq!(st0(&command(&mut m, &[0x4A, 0x00])), 0x00, "2HD disk in a 2HD drive");
    m.io_write("io", 0x10, 0x03);
    assert_eq!(st0(&command(&mut m, &[0x4A, 0x01])), 0x40, "2D disk in a 2HD drive");
}

#[test]
fn upd765_formats_2hd_in_2hd_mode() {
    let mut m = build(FDC, &[]);
    m.media_command("fdd0", MediaCmd::NewBlank).unwrap();
    m.io_write("io", 0x10, 0x01);
    // FORMAT TRACK (MFM): N=1, 2 sectors, gap, fill E5h
    for b in [0x4D, 0x00, 0x01, 0x02, 0x54, 0xE5] {
        m.io_write("io", 1, b);
    }
    for id in [[0u8, 0, 1, 1], [0, 0, 2, 1]] {
        for b in id {
            m.io_write("io", 1, b);
        }
    }
    while m.io_read("io", 0).unwrap() & 0xD0 == 0xD0 {
        m.io_read("io", 1);
    }
    let img = m.save_media("fdd0").unwrap();
    assert_eq!(img[0x1B], 0x20, "the image is now 2HD");
}

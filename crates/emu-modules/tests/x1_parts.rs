//! Sharp X1 parts on their own (no ROMs needed): the sub CPU (keys, clock, cassette),
//! the YM2151, the Z80 CTC and the daisy chain.

use emu_modules::emu_core::{self, Machine, MediaCmd, MemFs, MS, US};

const DEF: &str = r#"
[machine]
name = "x1 parts"

[clock.fm]
hz = 4000000

[clock.ctc]
hz = 4000000

[[iospace]]
name = "io"
mask = 0xFFFF

[[latch]]
name = "pc"

[[io]]
space = "io"
port = 0x1A02
latch = "pc"

[[io]]
space = "io"
port = 0x1A01
read = "(sub_obf << 5) | (sub_ibf << 6) | (ear << 1) | brk"

[[device]]
name = "sub"
type = "x1_sub"
io = { space = "io", base = 0x1900, count = 0x100, step = 0x100 }
inputs = { cmt_out = "pc[0]" }
outputs = { int = "sub_int", obf = "sub_obf", ibf = "sub_ibf", brk = "brk", ear = "ear" }

[[device]]
name = "opm"
type = "ym2151"
clock = "fm"
io = { space = "io", base = 0x0700, count = 2 }
outputs = { irq = "opm_irq" }

[[device]]
name = "ctc"
type = "z80ctc"
clock = "ctc"
link = [[0, 3]]
io = { space = "io", base = 0x0704, count = 4 }
outputs = { int = "ctc_int" }

[[device]]
name = "daisy"
type = "z80_daisy"
devices = ["ctc", "sub"]
inputs = { int0 = "ctc_int", int1 = "sub_int" }
outputs = { int = "irq" }
"#;

fn machine() -> Machine {
    let mut fs = MemFs::default();
    fs.files.insert("t.toml".into(), DEF.as_bytes().to_vec());
    let mut m = emu_core::build("t.toml", &fs, &emu_modules::registry()).expect("builds");
    m.set_audio_rate(48000.0);
    m.reset();
    m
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

fn ack(m: &mut Machine) -> u8 {
    let id = m.device_id("daisy").unwrap();
    let devs = &m.devs[..];
    let mut ctx = emu_core::Ctx::new(&mut m.w, devs);
    ctx.int_ack(Some(id))
}

#[test]
fn sub_cpu_keys_and_clock() {
    let mut m = machine();
    let t = sub(&mut m, &[0xEF], 3);
    assert!(t[0] <= 0x23 && t[1] <= 0x59 && t[2] <= 0x59, "time {:02X?}", t);
    // set the time, read it back
    sub(&mut m, &[0xEE, 0x12, 0x34, 0x56], 0);
    let t = sub(&mut m, &[0xEF], 3);
    assert_eq!(&t[..2], &[0x12, 0x34]);
    // key data, polled (no vector): flags with KIN low, then the code
    let a = emu_core::key_code("KeyA").unwrap();
    m.key_event(a, true);
    m.run_for(MS);
    let k = sub(&mut m, &[0xE6], 2);
    assert_eq!((k[0] & 0x40, k[1]), (0, b'a'), "key data {:02X?}", k);
    m.key_event(a, false);
    // with SHIFT: upper case, SHIFT flag low
    let sh = emu_core::key_code("ShiftLeft").unwrap();
    m.key_event(sh, true);
    m.key_event(a, true);
    m.run_for(MS);
    let k = sub(&mut m, &[0xE6], 2);
    assert_eq!((k[0] & 0x42, k[1]), (0, b'A'), "shifted {:02X?}", k);
    m.key_event(a, false);
    m.key_event(sh, false);
    // GRAPH: a code of its own for each key, another on the ten-key pad; SHIFT changes
    // nothing, and a key without one sends nothing
    let key = |m: &mut Machine, names: &[&str]| {
        for n in names {
            m.key_event(emu_core::key_code(n).unwrap(), true);
        }
        m.run_for(MS);
        let k = sub(m, &[0xE6], 2);
        for n in names.iter().rev() {
            m.key_event(emu_core::key_code(n).unwrap(), false);
        }
        m.run_for(MS);
        k[1]
    };
    assert_eq!(key(&mut m, &["AltLeft", "KeyE"]), 0xE2);
    assert_eq!(key(&mut m, &["AltLeft", "ShiftLeft", "KeyE"]), 0xE2);
    assert_eq!(key(&mut m, &["AltLeft", "Digit7"]), 0xF7);
    assert_eq!(key(&mut m, &["AltLeft", "Numpad7"]), 0x9A);
    assert_eq!(key(&mut m, &["Numpad7"]), b'7');
    // a reset by the user lets SHIFT go
    m.key_event(sh, true);
    m.reset_keys(&[]);
    assert_eq!(key(&mut m, &["KeyA"]), b'a');
    // game keys: SPACE is port 2 bit 1
    let sp = emu_core::key_code("Space").unwrap();
    m.key_event(sp, true);
    assert_eq!(sub(&mut m, &[0xE3], 3)[2] & 0x02, 0x02);
    m.key_event(sp, false);
    // with a vector: a key raises the interrupt, the acknowledge gives the vector,
    // then the port gives the key data
    sub(&mut m, &[0xE4, 0x40], 0);
    m.run_for(MS);
    let d = emu_core::key_code("Digit1").unwrap();
    m.key_event(d, true);
    m.run_for(MS);
    assert_eq!(m.signal_value("irq"), Some(1));
    assert_eq!(ack(&mut m), 0x40);
    let k = sub(&mut m, &[], 2);
    assert_eq!(k[1], b'1', "{:02X?}", k);
}

#[test]
fn sub_cpu_cassette_records_and_plays() {
    let mut m = machine();
    // no tape: PLAY leaves the deck ejected
    sub(&mut m, &[0xE9, 0x02], 0);
    assert_eq!(sub(&mut m, &[0xEA], 1)[0], 0x00);
    m.media_command("tape", MediaCmd::NewBlank).unwrap();
    sub(&mut m, &[0xE9, 0x0A], 0);
    assert_eq!(sub(&mut m, &[0xEA], 1)[0], 0x0A, "deck recording");
    for i in 0..40 {
        m.io_write("io", 0x1A02, (i & 1) as u8);
        m.run_for(MS);
    }
    sub(&mut m, &[0xE9, 0x01], 0);
    let img = m.save_media("tape").unwrap();
    assert_eq!(&img[..4], &48000u32.to_le_bytes());
    assert!(img.len() > 4 + 40 * 48 / 8 - 20, "recorded {} bytes", img.len());
    m.media_command("tape", MediaCmd::Rewind).unwrap();
    sub(&mut m, &[0xE9, 0x02], 0);
    let mut edges = 0;
    let mut last = 0;
    for _ in 0..400 {
        m.run_for(100 * US);
        let b = m.io_read("io", 0x1A01).unwrap() & 2;
        if b != last {
            edges += 1;
            last = b;
        }
    }
    assert!(edges >= 30, "played back {} edges", edges);
    // the image loads back as an X1 tape
    let mut m2 = machine();
    m2.insert_media("tape", img, "t.tap").unwrap();
}

#[test]
fn ym2151_plays_a440() {
    let mut m = machine();
    let w = |m: &mut Machine, r: u8, v: u8| {
        m.io_write("io", 0x0700, r);
        m.io_write("io", 0x0701, v);
    };
    // channel 0, algorithm 7 (all carriers), only C2 audible: a sine
    w(&mut m, 0x20, 0xC7);
    for (slot, tl) in [(0u8, 0x7F), (8, 0x7F), (16, 0x7F), (24, 0x00)] {
        w(&mut m, 0x40 + slot, 0x01);
        w(&mut m, 0x60 + slot, tl);
        w(&mut m, 0x80 + slot, 0x1F);
        w(&mut m, 0xE0 + slot, 0x0F);
    }
    w(&mut m, 0x28, 0x4A); // octave 4, A
    w(&mut m, 0x08, 0x78);
    let id = m.device_id("opm").unwrap();
    // A4 at 3.58MHz is 440Hz: at 4MHz the same KC sounds 440 * 4 / 3.579545
    let inc = m.devs[id as usize].borrow().query("inc:0:3").unwrap() as f64;
    let hz = inc * 62500.0 / (1u32 << 20) as f64;
    assert!((hz / (440.0 * 4_000_000.0 / 3_579_545.0) - 1.0).abs() < 0.01, "{} Hz", hz);
    let _ = m.take_audio();
    m.run_for(50 * MS);
    let a = m.take_audio();
    let peak = a.iter().fold(0f32, |p, v| p.max(v.abs()));
    assert!(peak > 0.05, "silent ({})", peak);
    // timer A flag
    w(&mut m, 0x10, 0xFF);
    w(&mut m, 0x11, 0x03);
    w(&mut m, 0x14, 0x05);
    m.run_for(MS);
    assert_eq!(m.io_read("io", 0x0701).unwrap() & 1, 1);
    assert_eq!(m.signal_value("opm_irq"), Some(1));
}

#[test]
fn ym2151_is_busy_after_a_data_write() {
    let mut m = machine();
    assert_eq!(m.io_read("io", 0x0701).unwrap() & 0x80, 0);
    // an address write does not make it busy
    m.io_write("io", 0x0700, 0x20);
    assert_eq!(m.io_read("io", 0x0701).unwrap() & 0x80, 0);
    // a data write: busy for 64 clocks of 4MHz (16us), on both status ports
    m.io_write("io", 0x0701, 0xC7);
    assert_eq!(m.io_read("io", 0x0701).unwrap() & 0x80, 0x80);
    assert_eq!(m.io_read("io", 0x0700).unwrap() & 0x80, 0x80);
    m.run_for(15 * US);
    assert_eq!(m.io_read("io", 0x0701).unwrap() & 0x80, 0x80);
    m.run_for(2 * US);
    assert_eq!(m.io_read("io", 0x0701).unwrap() & 0x80, 0);
}

#[test]
fn ctc_timer_interrupts_through_the_daisy_chain() {
    let mut m = machine();
    m.io_write("io", 0x0704, 0x10); // vector 10h
    // channel 1: interrupt, timer, /16, time constant 250 -> 1ms
    m.io_write("io", 0x0705, 0x85);
    m.io_write("io", 0x0705, 250);
    m.run_for(500 * US);
    assert_eq!(m.signal_value("irq"), Some(0));
    m.run_for(600 * US);
    assert_eq!(m.signal_value("irq"), Some(1));
    assert_eq!(ack(&mut m), 0x12, "channel 1's vector");
    assert_eq!(m.signal_value("irq"), Some(0));
    // channel 3 counts channel 0's zero counts
    m.io_write("io", 0x0704, 0x07); // timer, /16, TC follows
    m.io_write("io", 0x0704, 10);
    m.io_write("io", 0x0707, 0xC5); // counter, interrupt
    m.io_write("io", 0x0707, 3);
    m.run_for(100 * US);
    assert!(m.io_read("io", 0x0707).unwrap() < 3);
}

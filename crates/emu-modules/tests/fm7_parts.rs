//! FM-7 parts through machines/fm7.toml, with stand-in ROMs (no real ROM needed).
//! The main CPU's boot ROM is `BRA *` with interrupts masked, so the tests drive the
//! ports themselves; the sub CPU counts at C000h in a loop, which shows whether HALT
//! stops it. Checks against XM7 / MAME: the memory map and ROM switches, the shared
//! RAM and the main / sub handshake (FD05h, D40Ah, ATTENTION, CANCEL), the keyboard
//! and timer interrupts, the VRAM offset, multipage and palette, the PSG behind
//! FD0Dh / FD0Eh, the FM sound card (FD15h-FD17h), the Z80 card (FD05h bit 0), the FDC
//! glue, the kanji ROM, BEEP and the .t77 cassette.

use emu_modules::emu_core::{self, key_code, Machine, MediaCmd, MemFs, MS};
use std::path::{Path, PathBuf};

const DIR: &str = "../ROM/FM7";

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

/// A boot ROM: `BRA *` at FE00h, `fill` elsewhere, the reset vector FE00h.
fn boot(fill: u8) -> Vec<u8> {
    let mut v = vec![fill; 0x200];
    v[0] = 0x20;
    v[1] = 0xFE;
    v[0x1FE] = 0xFE;
    v[0x1FF] = 0x00;
    v
}

fn machine() -> Machine {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut fs = MemFs::default();
    add_dir(&mut fs, &root.join("machines"), "");
    let mut put = |f: &str, d: Vec<u8>| {
        fs.files.insert(format!("{}/{}", DIR, f), d);
    };
    put("boot_bas.rom", boot(0x11));
    put("boot_dos.rom", boot(0x22));
    put("fbasic30.rom", vec![0x33; 0x7C00]);
    // sub: D800h INC $C000 / BRA D800h; D810h RTI for every interrupt
    let mut sub = vec![0xFF; 0x2800];
    sub[..5].copy_from_slice(&[0x7C, 0xC0, 0x00, 0x20, 0xFB]);
    sub[0x10] = 0x3B;
    for v in (0x27F2..0x27FE).step_by(2) {
        sub[v..v + 2].copy_from_slice(&[0xD8, 0x10]);
    }
    sub[0x27FE..].copy_from_slice(&[0xD8, 0x00]);
    put("subsys_c.rom", sub);
    // kanji: byte n = n / 2 low byte ^ (n & 1 ? 0xFF : 0)
    put("KANJI.ROM", (0..0x20000u32).map(|n| ((n >> 1) as u8) ^ if n & 1 != 0 { 0xFF } else { 0 }).collect());
    let mut m = emu_core::build("fm7.toml", &fs, &emu_modules::registry()).expect("machine builds");
    m.reset();
    m.run_for(MS);
    m
}

fn out(m: &mut Machine, port: u32, v: u8) {
    m.io_write("main_io", port, v).unwrap();
}

fn inp(m: &mut Machine, port: u32) -> u8 {
    m.io_read("main_io", port).unwrap()
}

fn sub_out(m: &mut Machine, port: u32, v: u8) {
    m.io_write("sub_io", port, v).unwrap();
}

fn sub_in(m: &mut Machine, port: u32) -> u8 {
    m.io_read("sub_io", port).unwrap()
}

fn sig(m: &Machine, name: &str) -> u32 {
    m.signal_value(name).unwrap()
}

#[test]
fn rom_switches_and_the_boot_area() {
    let mut m = machine();
    // BASIC mode: the F-BASIC ROM is on; writes under it reach the RAM
    assert_eq!(sig(&m, "basic_rom"), 1);
    assert_eq!(m.mem_read("main", 0x8000), Some(0x33));
    m.mem_write("main", 0x8000, 0x5A);
    assert_eq!(m.mem_read("main", 0x8000), Some(0x33));
    out(&mut m, 0xFD0F, 0); // off
    assert_eq!(m.mem_read("main", 0x8000), Some(0x5A));
    assert_eq!(m.mem_read("main", 0xFC00), Some(0x00)); // RAM above it either way
    inp(&mut m, 0xFD0F); // on again
    assert_eq!(m.mem_read("main", 0x8000), Some(0x33));
    // FE00h-FFDFh boot ROM, FFE0h-FFFDh RAM (the vectors), FFFEh-FFFFh boot ROM
    assert_eq!(m.mem_read("main", 0xFE02), Some(0x11));
    m.mem_write("main", 0xFE02, 0x00);
    assert_eq!(m.mem_read("main", 0xFE02), Some(0x11));
    m.mem_write("main", 0xFFF8, 0x12);
    assert_eq!(m.mem_read("main", 0xFFF8), Some(0x12));
    m.mem_write("main", 0xFFFE, 0x00);
    assert_eq!(m.mem_read("main", 0xFFFE), Some(0xFE));
    assert_eq!(m.cpu_view(0).unwrap().pc, 0xFE00);
    // DOS mode: the other boot ROM, and the F-BASIC ROM off after reset
    m.set_switch("dos", 1).unwrap();
    m.reset(); // as the frontend does for a `reset = true` switch
    m.run_for(MS);
    assert_eq!(m.mem_read("main", 0xFE02), Some(0x22));
    assert_eq!(sig(&m, "basic_rom"), 0);
    assert_eq!(m.mem_read("main", 0x8000), Some(0x5A)); // the RAM, kept over the reset
}

#[test]
fn shared_ram_and_sub_halt() {
    let mut m = machine();
    let count = |m: &Machine| m.peek("sub", 0xC000).unwrap();
    // the sub CPU runs; the main CPU cannot see the shared RAM
    let c0 = count(&m);
    m.run_for(MS);
    assert_ne!(count(&m), c0, "sub CPU not running");
    m.mem_write("sub", 0xD380, 0x77);
    assert_eq!(m.mem_read("main", 0xFC80), Some(0xFF));
    m.mem_write("main", 0xFC81, 0x99);
    assert_eq!(m.mem_read("sub", 0xD381), Some(0x00));
    // busy until the sub system says it is ready (D40Ah read)
    assert_eq!(inp(&mut m, 0xFD05), 0xFE);
    sub_in(&mut m, 0x0A);
    assert_eq!(inp(&mut m, 0xFD05), 0x7E);
    assert_eq!(inp(&mut m, 0xFD04) & 0x80, 0x00);
    sub_out(&mut m, 0x0A, 0); // busy again
    assert_eq!(inp(&mut m, 0xFD05), 0xFE);
    sub_in(&mut m, 0x0A);
    // HALT: the sub CPU stops, the main CPU owns the shared RAM, FD05h shows busy
    out(&mut m, 0xFD05, 0x80);
    m.run_for(MS);
    assert_eq!(sig(&m, "sub_halt"), 1);
    let c1 = count(&m);
    m.run_for(5 * MS);
    assert_eq!(count(&m), c1, "sub CPU still running while halted");
    assert_eq!(inp(&mut m, 0xFD05), 0xFE);
    assert_eq!(m.mem_read("main", 0xFC80), Some(0x77));
    m.mem_write("main", 0xFC81, 0x99);
    assert_eq!(m.mem_read("sub", 0xD381), Some(0x99));
    // released, it carries on
    out(&mut m, 0xFD05, 0x00);
    m.run_for(MS);
    assert_ne!(count(&m), c1);
    assert_eq!(m.mem_read("main", 0xFC80), Some(0xFF));
}

#[test]
fn attention_and_cancel() {
    let mut m = machine();
    // ATTENTION: the sub CPU reads D404h, the main CPU gets FIRQ until it reads FD04h
    assert_eq!(sig(&m, "main_firq"), 0);
    sub_in(&mut m, 0x04);
    assert_eq!(sig(&m, "main_firq"), 1);
    assert_eq!(inp(&mut m, 0xFD04) & 0x01, 0x00);
    assert_eq!(sig(&m, "main_firq"), 0);
    assert_eq!(inp(&mut m, 0xFD04) & 0x01, 0x01);
    // CANCEL: FD05h bit 6 is the sub CPU's IRQ until it reads D402h
    out(&mut m, 0xFD05, 0x40);
    assert_eq!(sig(&m, "sub_irq"), 1);
    assert_eq!(sig(&m, "sub_halt"), 0);
    sub_in(&mut m, 0x02);
    assert_eq!(sig(&m, "sub_irq"), 0);
    // the INS LED: on by reading D40Dh, off by writing it, off at reset
    assert_eq!(sig(&m, "ins_led"), 0);
    sub_in(&mut m, 0x0D);
    assert_eq!(sig(&m, "ins_led"), 1);
    sub_out(&mut m, 0x0D, 0);
    assert_eq!(sig(&m, "ins_led"), 0);
    sub_in(&mut m, 0x0D);
    m.reset();
    assert_eq!(sig(&m, "ins_led"), 0);
}

fn tap(m: &mut Machine, key: &str) {
    let k = key_code(key).unwrap();
    m.key_event(k, true);
    m.run_for(MS);
    m.key_event(k, false);
    m.run_for(MS);
}

#[test]
fn keyboard_interrupts_go_to_the_sub_or_the_main_cpu() {
    let mut m = machine();
    // with FD02h bit 0 clear, a key is the sub CPU's FIRQ, read at D400h / D401h
    tap(&mut m, "KeyA");
    assert_eq!(sig(&m, "sub_firq"), 1);
    assert_eq!(sig(&m, "main_irq"), 0);
    assert_eq!(sub_in(&mut m, 0x00) & 0x80, 0x00);
    assert_eq!(sub_in(&mut m, 0x01), b'a');
    assert_eq!(sig(&m, "sub_firq"), 0);
    // with it set, the main CPU's IRQ (FD03h bit 0), read at FD00h / FD01h
    out(&mut m, 0xFD02, 0x01);
    m.key_event(key_code("ShiftLeft").unwrap(), true);
    tap(&mut m, "KeyA");
    m.key_event(key_code("ShiftLeft").unwrap(), false);
    assert_eq!(sig(&m, "main_irq"), 1);
    assert_eq!(sig(&m, "sub_firq"), 0);
    assert_eq!(inp(&mut m, 0xFD03) & 0x01, 0x00);
    assert_eq!(inp(&mut m, 0xFD01), b'A');
    assert_eq!(sig(&m, "main_irq"), 0);
    // PF1 is a 9-bit code (101h)
    tap(&mut m, "F1");
    assert_eq!(inp(&mut m, 0xFD00) & 0x80, 0x80);
    assert_eq!(inp(&mut m, 0xFD01), 0x01);
    // BREAK: FIRQ and FD04h bit 1 while held
    m.key_event(key_code("Pause").unwrap(), true);
    m.run_for(MS);
    assert_eq!(sig(&m, "main_firq"), 1);
    assert_eq!(inp(&mut m, 0xFD04) & 0x02, 0x00);
    m.key_event(key_code("Pause").unwrap(), false);
    m.run_for(MS);
    assert_eq!(sig(&m, "main_firq"), 0);
}

#[test]
fn key_repeat_sends_the_code_again() {
    let mut m = machine();
    let k = key_code("KeyQ").unwrap();
    m.key_event(k, true);
    m.run_for(MS);
    assert_eq!(sub_in(&mut m, 0x01), b'q');
    m.run_for(600 * MS);
    assert_eq!(sig(&m, "sub_firq"), 0, "repeated too early");
    m.run_for(150 * MS);
    assert_eq!(sig(&m, "sub_firq"), 1, "no repeat");
    m.key_event(k, false);
}

#[test]
fn timer_interrupt_every_2ms() {
    let mut m = machine();
    m.run_for(5 * MS);
    assert_eq!(sig(&m, "main_irq"), 0, "masked");
    out(&mut m, 0xFD02, 0x04);
    let mut n = 0;
    for _ in 0..100 {
        m.run_for(MS / 4);
        if sig(&m, "main_irq") != 0 {
            assert_eq!(inp(&mut m, 0xFD03) & 0x04, 0x00);
            assert_eq!(sig(&m, "main_irq"), 0, "reading FD03h clears it");
            n += 1;
        }
    }
    // 25ms / 2.0345ms
    assert!((11..=13).contains(&n), "{} timer interrupts", n);
}

#[test]
fn beep_lasts_205ms() {
    let mut m = machine();
    out(&mut m, 0xFD03, 0x41);
    assert_eq!(sig(&m, "beep_on"), 1);
    m.run_for(200 * MS);
    assert_eq!(sig(&m, "beep_on"), 1);
    m.run_for(10 * MS);
    assert_eq!(sig(&m, "beep_on"), 0);
    // continuous until cleared; the sub CPU's D403h also beeps once
    out(&mut m, 0xFD03, 0x81);
    m.run_for(300 * MS);
    assert_eq!(sig(&m, "beep_on"), 1);
    out(&mut m, 0xFD03, 0x01);
    assert_eq!(sig(&m, "beep_on"), 0);
    sub_in(&mut m, 0x03);
    assert_eq!(sig(&m, "beep_on"), 1);
}

#[test]
fn vram_offset_multipage_and_palette() {
    let mut m = machine();
    // the offset moves both the CPU's view and the picture
    m.mem_write("sub", 0x0000, 0x80); // blue plane, dot (0, 0)
    sub_out(&mut m, 0x0E, 0x00);
    sub_out(&mut m, 0x0F, 0x5F); // bits 7-5 only: 40h
    assert_eq!(m.mem_read("sub", 0x0000), Some(0x00));
    assert_eq!(m.mem_read("sub", 0x4000 - 0x40), Some(0x80), "plane wraps at 16KB");
    sub_out(&mut m, 0x0F, 0x00);
    assert_eq!(m.mem_read("sub", 0x0000), Some(0x80));
    // multipage: FD37h bit 0 hides the blue plane from the sub CPU
    out(&mut m, 0xFD37, 0x01);
    assert_eq!(m.mem_read("sub", 0x0000), Some(0xFF));
    m.mem_write("sub", 0x0000, 0x00);
    out(&mut m, 0xFD37, 0x00);
    assert_eq!(m.mem_read("sub", 0x0000), Some(0x80));
    // the picture: display on (D408h), dot (0, 0) in colour 1 (blue), palette 1 -> 6
    sub_in(&mut m, 0x08);
    m.run_for(40 * MS);
    let px = |m: &Machine, x: usize| m.screen(0).unwrap().pixels[x] & 0xFFFFFF;
    assert_eq!(px(&m, 0), 0x0000FF);
    assert_eq!(px(&m, 1), 0x000000);
    out(&mut m, 0xFD39, 6);
    m.run_for(40 * MS);
    assert_eq!(px(&m, 0), 0xFFFF00);
    // the palette reads back its 4 bits under F0h; at reset entry n holds n | 8
    assert_eq!(inp(&mut m, 0xFD39), 0xF6);
    out(&mut m, 0xFD3A, 0xFF);
    assert_eq!(inp(&mut m, 0xFD3A), 0xFF);
    assert_eq!(inp(&mut m, 0xFD3F), 0xFF);
    assert_eq!(inp(&mut m, 0xFD38), 0xF8);
    // FD37h bit 4: the blue plane not shown
    out(&mut m, 0xFD37, 0x10);
    m.run_for(40 * MS);
    assert_eq!(px(&m, 0), 0x000000);
    // display off (D408h write): blank
    out(&mut m, 0xFD37, 0x00);
    sub_out(&mut m, 0x08, 0);
    assert_eq!(sig(&m, "crt_on"), 0);
}

#[test]
fn psg_through_the_bus_control_port() {
    let mut m = machine();
    let reg = |m: &mut Machine, r: u8, v: u8| {
        out(m, 0xFD0E, r);
        out(m, 0xFD0D, 3); // latch the address
        out(m, 0xFD0D, 0);
        out(m, 0xFD0E, v);
        out(m, 0xFD0D, 2); // write
        out(m, 0xFD0D, 0);
    };
    reg(&mut m, 0, 0xA5);
    reg(&mut m, 1, 0xFF); // 4 bits kept
    out(&mut m, 0xFD0E, 1);
    out(&mut m, 0xFD0D, 3);
    out(&mut m, 0xFD0D, 1); // read into the latch
    assert_eq!(inp(&mut m, 0xFD0E), 0x0F);
    out(&mut m, 0xFD0E, 0);
    out(&mut m, 0xFD0D, 3);
    out(&mut m, 0xFD0D, 1);
    assert_eq!(inp(&mut m, 0xFD0E), 0xA5);
}

/// After a reset the envelope is at its end, silent (shape 0 falls to 0 and stays):
/// a channel on the envelope is heard only when a program writes the shape (UOOTOY
/// gives C the noise and the envelope at its start: it hissed at full volume)
#[test]
fn psg_envelope_is_silent_until_its_shape_is_written() {
    let mut m = machine();
    m.set_audio_rate(48000.0);
    let reg = |m: &mut Machine, r: u8, v: u8| {
        for (port, v) in [(0xFD0E, r), (0xFD0D, 3), (0xFD0D, 0), (0xFD0E, v), (0xFD0D, 2), (0xFD0D, 0)] {
            out(m, port, v);
        }
    };
    let swing = |m: &mut Machine| {
        m.run_for(50 * MS); // let the output settle
        let _ = m.take_audio();
        m.run_for(100 * MS);
        let a = m.take_audio();
        assert!(!a.is_empty());
        a.iter().cloned().fold(f32::MIN, f32::max) - a.iter().cloned().fold(f32::MAX, f32::min)
    };
    reg(&mut m, 7, 0xDC); // tones A and B, noise C
    reg(&mut m, 9, 0x10);
    reg(&mut m, 10, 0x10);
    let quiet = swing(&mut m);
    assert!(quiet < 0.001, "noise after the reset: {}", quiet);
    reg(&mut m, 11, 0xFF);
    reg(&mut m, 12, 0xFF); // a slow fall
    reg(&mut m, 13, 0);
    let loud = swing(&mut m);
    assert!(loud > 0.1, "no noise with the envelope started: {}", loud);
}

#[test]
fn fdc_glue_and_kanji_rom() {
    let mut m = machine();
    out(&mut m, 0xFD1C, 0x01);
    assert_eq!(inp(&mut m, 0xFD1C), 0xFF);
    out(&mut m, 0xFD1C, 0x00);
    assert_eq!(inp(&mut m, 0xFD1C), 0xFE);
    // FD1Dh reads the motor (bit 7) and drive (bits 1-0) back, bits 5-2 high
    out(&mut m, 0xFD1D, 0x81);
    assert_eq!(inp(&mut m, 0xFD1D), 0xBD);
    out(&mut m, 0xFD1D, 0x42);
    assert_eq!(inp(&mut m, 0xFD1D), 0x3E);
    assert_eq!(inp(&mut m, 0xFD1E), 0xFF);
    // without the RS-232C card there is nothing at FD06h
    m.set_switch("rs232c_rate", 0).unwrap();
    for port in [0xFD06, 0xFD07, 0xFD10, 0xFD24, 0xFD37, 0xFD40] {
        assert_eq!(inp(&mut m, port), 0xFF, "{:04X}", port);
    }
    // no disk: a restore ends at once with INTRQ (FD1Fh bit 6)
    out(&mut m, 0xFD1D, 0x80);
    out(&mut m, 0xFD18, 0x00);
    m.run_for(50 * MS);
    assert_eq!(inp(&mut m, 0xFD1F) & 0xC0, 0x40);
    // kanji: address 1234h (FD20h high, FD21h low) -> bytes 2468h / 2469h
    out(&mut m, 0xFD20, 0x12);
    out(&mut m, 0xFD21, 0x34);
    assert_eq!(inp(&mut m, 0xFD22), 0x34);
    assert_eq!(inp(&mut m, 0xFD23), 0x34 ^ 0xFF);
}

/// A .t77 image of `words`.
fn t77(words: &[u16]) -> Vec<u8> {
    let mut v = b"XM7 TAPE IMAGE 0".to_vec();
    for w in words {
        v.extend_from_slice(&w.to_be_bytes());
    }
    v
}

#[test]
fn cassette_plays_and_records_t77() {
    let mut m = machine();
    // 1000 units (about 8.9ms) high, then 2000 low, then 1000 high
    m.insert_media("tape", t77(&[0x8000 | 1000, 2000, 0x8000 | 1000]), "t.t77").unwrap();
    let level = |m: &mut Machine| inp(m, 0xFD02) >> 7;
    assert_eq!(level(&mut m), 0, "motor off");
    out(&mut m, 0xFD00, 0x02); // motor on
    m.run_for(4 * MS);
    assert_eq!(level(&mut m), 1);
    m.run_for(10 * MS);
    assert_eq!(level(&mut m), 0);
    m.run_for(18 * MS);
    assert_eq!(level(&mut m), 1);
    out(&mut m, 0xFD00, 0x00);
    // record: FD00h bit 0 is the level written
    m.media_command("tape", MediaCmd::NewBlank).unwrap();
    m.media_command("tape", MediaCmd::Record).unwrap();
    out(&mut m, 0xFD00, 0x03);
    m.run_for(9 * MS);
    out(&mut m, 0xFD00, 0x02);
    m.run_for(18 * MS);
    out(&mut m, 0xFD00, 0x00); // motor off ends the last stretch
    let img = m.eject_media("tape").expect("recorded tape");
    assert_eq!(&img[..16], b"XM7 TAPE IMAGE 0");
    let words: Vec<u16> = img[16..].chunks(2).map(|w| u16::from_be_bytes([w[0], w[1]])).collect();
    assert_eq!(words.len(), 2, "{:04X?}", words);
    assert_eq!(words[0] & 0x8000, 0x8000);
    assert_eq!(words[1] & 0x8000, 0);
    let near = |w: u16, n: i32| ((w & 0x7FFF) as i32 - n).abs() < 10;
    assert!(near(words[0], 1009) && near(words[1], 2018), "{:04X?}", words);
}

#[test]
fn character_input_types_the_hosts_characters() {
    let mut m = machine();
    // US layout: Shift+2 is '@', which the FM-7 has unshifted on another key
    let k2 = key_code("Digit2").unwrap();
    m.char_event(k2, Some('@'), true);
    m.run_for(MS);
    assert_eq!(sub_in(&mut m, 0x01), b'@');
    m.char_event(k2, None, false);
    m.run_for(800 * MS);
    assert_eq!(sig(&m, "sub_firq"), 0, "repeats after release");
    // a character not printable goes to the key map as usual
    let ent = key_code("Enter").unwrap();
    m.char_event(ent, None, true);
    m.key_event(ent, true);
    m.run_for(MS);
    assert_eq!(sub_in(&mut m, 0x01), 0x0D);
    m.key_event(ent, false);
}

/// Writes OPN register `r` through the FM card's command port, as the BIOS does.
fn opn_reg(m: &mut Machine, r: u8, v: u8) {
    out(m, 0xFD16, r);
    out(m, 0xFD15, 3); // latch the address
    out(m, 0xFD15, 0);
    out(m, 0xFD16, v);
    out(m, 0xFD15, 2); // write
    out(m, 0xFD15, 0);
}

/// Runs command `f` on OPN register `r` and reads FD16h.
fn opn_cmd(m: &mut Machine, r: u8, f: u8) -> u8 {
    out(m, 0xFD16, r);
    out(m, 0xFD15, 3);
    out(m, 0xFD15, f);
    let v = inp(m, 0xFD16);
    out(m, 0xFD15, 0);
    v
}

#[test]
fn fm_card_registers_status_and_interrupt() {
    let mut m = machine();
    assert_eq!(inp(&mut m, 0xFD15), 0xFF, "the command port is write-only");
    assert_eq!(inp(&mut m, 0xFD17), 0xFF);
    opn_reg(&mut m, 0x00, 0x5A);
    assert_eq!(opn_cmd(&mut m, 0x00, 1), 0x5A);
    opn_reg(&mut m, 0x28, 0xF0);
    assert_eq!(opn_cmd(&mut m, 0x28, 1), 0xFF, "FM registers read FFh");
    // the latch reads back while the command is 0
    out(&mut m, 0xFD16, 0x3C);
    assert_eq!(inp(&mut m, 0xFD16), 0x3C);

    // timer A at its shortest period (72 OPN clocks)
    assert_eq!(opn_cmd(&mut m, 0, 4) & 3, 0);
    opn_reg(&mut m, 0x24, 0xFF);
    opn_reg(&mut m, 0x25, 0x03);
    opn_reg(&mut m, 0x27, 0x05); // load and enable timer A
    m.run_for(MS / 2);
    assert_eq!(opn_cmd(&mut m, 0, 4) & 3, 1, "timer A flag in the status");
    assert_eq!(inp(&mut m, 0xFD17), 0xF7);
    assert_eq!(sig(&m, "main_irq"), 1, "the OPN interrupt is not masked by FD02h");
    assert_eq!(inp(&mut m, 0xFD03) & 0x08, 0x00, "FD03h bit 3: extended interrupt");
    opn_reg(&mut m, 0x27, 0x10); // stop and reset timer A
    assert_eq!(inp(&mut m, 0xFD17), 0xFF);
    assert_eq!(sig(&m, "main_irq"), 0);
    assert_eq!(inp(&mut m, 0xFD03) & 0x08, 0x08);
}

#[test]
fn fm_card_joystick_ports() {
    let mut m = machine();
    assert!(m.pad(0, 0x11)); // up, trigger A
    assert!(m.pad(1, 0x02)); // down
    opn_reg(&mut m, 0x07, 0x80); // port A in, port B out
    opn_reg(&mut m, 0x0F, 0x2F);
    assert_eq!(opn_cmd(&mut m, 0x0E, 9), 0xEE, "port 1: low active, bits 7-6 high");
    assert_eq!(opn_cmd(&mut m, 0x0E, 1), 0xEE, "a data read of port A sees it too");
    assert_eq!(opn_cmd(&mut m, 0x0F, 9), 0x00, "command 9 on another register");
    opn_reg(&mut m, 0x0F, 0x5F);
    assert_eq!(opn_cmd(&mut m, 0x0E, 9), 0xFD, "port 2");
    opn_reg(&mut m, 0x0F, 0x00);
    assert_eq!(opn_cmd(&mut m, 0x0E, 9), 0xFF, "no port selected");
}

#[test]
fn fm_card_switched_off() {
    let mut m = machine();
    m.set_switch("fmcard", 0).unwrap();
    m.reset();
    m.run_for(MS);
    opn_reg(&mut m, 0x00, 0x5A);
    assert_eq!(opn_cmd(&mut m, 0x00, 1), 0xFF);
    opn_reg(&mut m, 0x24, 0xFF);
    opn_reg(&mut m, 0x25, 0x03);
    opn_reg(&mut m, 0x27, 0x05);
    m.run_for(MS / 2);
    for port in [0xFD15, 0xFD16, 0xFD17] {
        assert_eq!(inp(&mut m, port), 0xFF, "{:04X}h", port);
    }
    assert_eq!(sig(&m, "main_irq"), 0);
}

fn z80_pc(m: &Machine) -> i64 {
    let id = m.device_id("z80cpu").unwrap();
    m.devs[id as usize].borrow().query("pc").unwrap()
}

/// The Z80 counts 2000h up to 10h, reads an I/O port and the F-BASIC ROM, then gives
/// the bus back through FD05h.
const Z80_PROG: &[u8] = &[
    0x21, 0x00, 0x20, // 0000: LD HL,2000h
    0x34, //             0003: INC (HL)
    0x7E, //             0004: LD A,(HL)
    0xFE, 0x10, //       0005: CP 10h
    0x20, 0xFA, //       0007: JR NZ,0003h
    0xDB, 0x00, //       0009: IN A,(00h)
    0x32, 0x01, 0x20, // 000B: LD (2001h),A
    0x3A, 0x00, 0x80, // 000E: LD A,(8000h)
    0x32, 0x02, 0x20, // 0011: LD (2002h),A
    0xAF, //             0014: XOR A
    0x32, 0x05, 0xFD, // 0015: LD (FD05h),A
    0x18, 0xFE, //       0018: JR $
];

fn z80_machine(card: u32) -> Machine {
    let mut m = machine();
    m.set_switch("z80card", card).unwrap();
    m.reset();
    m.run_for(MS);
    for (i, &b) in Z80_PROG.iter().enumerate() {
        m.mem_write("main", i as u32, b).unwrap();
    }
    m
}

#[test]
fn z80_card_takes_over_and_gives_back_the_bus() {
    let mut m = z80_machine(1);
    assert_eq!(sig(&m, "z80_run"), 0, "the 6809 runs after reset");
    m.run_for(MS);
    assert_eq!(m.peek("main", 0x2000), Some(0x00), "the Z80 waits for FD05h");
    assert_eq!(z80_pc(&m), 0);

    out(&mut m, 0xFD05, 0x01);
    assert_eq!(sig(&m, "z80_run"), 1);
    m.run_for(MS);
    assert_eq!(m.peek("main", 0x2000), Some(0x10));
    assert_eq!(m.peek("main", 0x2001), Some(0xFF), "no I/O ports on the card");
    assert_eq!(m.peek("main", 0x2002), Some(0x33), "the same memory map as the 6809");
    assert_eq!(sig(&m, "z80_run"), 0, "the Z80 wrote 0 to FD05h");
    assert_eq!(z80_pc(&m), 0x18, "it stops after that instruction");

    // selected again, it goes on from where it stopped (no reset)
    out(&mut m, 0xFD05, 0x01);
    m.run_for(MS);
    assert_eq!(m.peek("main", 0x2000), Some(0x10));
    assert_eq!(z80_pc(&m), 0x18);
    assert_eq!(sig(&m, "z80_run"), 1);
    m.reset();
    assert_eq!(sig(&m, "z80_run"), 0, "reset gives the bus to the 6809");
}

#[test]
fn z80_card_absent() {
    let mut m = z80_machine(0);
    out(&mut m, 0xFD05, 0x01);
    assert_eq!(sig(&m, "z80_run"), 0);
    m.run_for(MS);
    assert_eq!(m.peek("main", 0x2000), Some(0x00));
    assert_eq!(z80_pc(&m), 0);
}

//! PC-9801BA and PC-9821Ap2 through their machines/*.toml, with stand-in ROMs: the start-up ROM (ITF)
//! is a small program of the test's own, the BIOS a pattern. Checks what this machine
//! has over the PC-9801VM2: the memory above 1MB and its window, the ROM and RAM banks,
//! A20, the resets of the CPU alone, the EGC seen from the CPU, the DMA past 64KB, the
//! 1.44MB mode of the drives, the software DIP switches, the time stamp, what the
//! battery keeps, what a port tells of the cache, the IDE disk and its BIOS, an FPU error's interrupt, a saved
//! state. Of the Ap2: the 256 colours as the CPU, the ports and the screen have them, the
//! ROM at the end of the 4GB, the sound of the PC-9801-86.

use emu_modules::emu_core::{self, Machine, MediaCmd, MemFs, MS};
use std::path::{Path, PathBuf};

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

/// The machine with `prog` at F800:0000 of the ITF (run from reset). The ITF is filled
/// with 1Fh, the BIOS with B1h.
fn machine(prog: &[u8], sw: &[(&str, u32)]) -> Machine {
    model("pc9801ba.toml", "../ROM/PC-9801BA", prog, sw)
}

fn ap2(prog: &[u8]) -> Machine {
    model("pc9821ap2.toml", "../ROM/PC-9821Ap2", prog, &[])
}

fn model(toml: &str, dir: &str, prog: &[u8], sw: &[(&str, u32)]) -> Machine {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut fs = MemFs::default();
    add_dir(&mut fs, &root.join("machines"), "");
    let mut itf = vec![0x1Fu8; 0x8000];
    itf[..prog.len()].copy_from_slice(prog);
    itf[0x7FF0..0x7FF5].copy_from_slice(&[0xEA, 0x00, 0x00, 0x00, 0xF8]); // JMP F800:0000
    fs.files.insert(format!("{}/ITF.ROM", dir), itf);
    fs.files.insert(format!("{}/BIOS.ROM", dir), vec![0xB1; 0x18000]);
    fs.files.insert(format!("{}/FONT.ROM", dir), vec![0; 0x46800]);
    fs.files.insert(format!("{}/SETUP.ROM", dir), vec![0x5E; 0x6000]);
    fs.files.insert(format!("{}/BASIC_CRT_KB.ROM", dir), vec![0xBC; 0x8000]);
    let mut ide = vec![0x1D; 0x2000];
    ide[9..11].copy_from_slice(&[0x55, 0xAA]);
    fs.files.insert(format!("{}/IDE.ROM", dir), ide);
    let mut m = emu_core::build(toml, &fs, &emu_modules::registry()).expect("machine builds");
    for &(n, v) in sw {
        m.set_switch(n, v).unwrap();
    }
    m.reset();
    m
}

/// A machine whose CPU stops at once (CLI; HLT): the test drives the ports.
fn idle(sw: &[(&str, u32)]) -> Machine {
    machine(&[0xFA, 0xF4], sw)
}

fn out(m: &mut Machine, port: u32, v: u8) {
    m.io_write("io", port, v).unwrap();
}

fn inp(m: &mut Machine, port: u32) -> u8 {
    m.io_read("io", port).unwrap()
}

fn wr(m: &mut Machine, a: u32, v: u8) {
    m.mem_write("main", a, v).unwrap();
}

fn rd(m: &Machine, a: u32) -> u8 {
    m.peek("main", a).unwrap()
}

#[test]
fn memory_above_1mb_is_a_switch() {
    for (mb, end) in [(1, 0x20_0000), (3, 0x40_0000), (7, 0x80_0000), (14, 0xF0_0000)] {
        let mut m = idle(&[("ext_mb", mb)]);
        for a in [0x10_0000, end - 1, end] {
            wr(&mut m, a, 0x5A);
        }
        assert_eq!([rd(&m, 0x10_0000), rd(&m, end - 1), rd(&m, end)], [0x5A, 0x5A, 0xFF], "{} MB", mb);
        // the window at 80000h (its bit 16 is the CPU's)
        out(&mut m, 0x461, ((end >> 16) - 2) as u8 | 1);
        assert_eq!(rd(&m, 0x9FFFF), 0x5A);
        out(&mut m, 0x461, (end >> 16) as u8);
        assert_eq!(rd(&m, 0x80000), 0xFF, "past the memory");
        out(&mut m, 0x461, 0x08);
        assert_eq!(rd(&m, 0x9FFFF), 0x00);
    }
}

#[test]
fn rom_banks_and_the_ram_under_them() {
    let mut m = idle(&[]);
    assert_eq!([rd(&m, 0xE8000), rd(&m, 0xF7FFF), rd(&m, 0xF8100)], [0xB1, 0xB1, 0x1F], "the ITF after a reset");
    out(&mut m, 0x43D, 0x12);
    assert_eq!(rd(&m, 0xF8100), 0xB1, "the BIOS");
    // the ROM's other parts in the ITF's place
    for (v, want) in [(0xE6, 0x5E), (0xE0, 0xBC), (0x22, 0xBC), (0xE8, 0x1F)] {
        out(&mut m, 0x43D, 0x10);
        out(&mut m, 0x43F, v);
        assert_eq!(rd(&m, 0xFA100), want, "43Fh = {:02X}h", v);
        out(&mut m, 0x43D, 0x12);
        assert_eq!(rd(&m, 0xFA100), 0xB1);
    }
    out(&mut m, 0x43F, 0x20);
    // its RAM is written through the window, and shown by 53Dh
    out(&mut m, 0x461, 0x0E);
    wr(&mut m, 0x98100, 0x77);
    assert_eq!(rd(&m, 0xF8100), 0xB1);
    out(&mut m, 0x53D, 0x02);
    assert_eq!(rd(&m, 0xF8100), 0x77);
    wr(&mut m, 0xF8100, 0x00);
    assert_eq!(rd(&m, 0xF8100), 0x77, "written only through the window");
    out(&mut m, 0x43D, 0x10);
    assert_eq!(rd(&m, 0xF8100), 0x1F, "the ITF is over it");
    out(&mut m, 0x53D, 0x06);
    assert_eq!(rd(&m, 0x98100), 0xFF, "the window closed for the ROMs' RAM");
    out(&mut m, 0x461, 0x08);
    // the EMS page frame in place of the VRAM's plane R
    wr(&mut m, 0xB0000, 0x11);
    out(&mut m, 0x43F, 0x22);
    wr(&mut m, 0xB0000, 0x22);
    out(&mut m, 0x43F, 0x20);
    assert_eq!(rd(&m, 0xB0000), 0x11);
    out(&mut m, 0x43F, 0x22);
    assert_eq!(rd(&m, 0xB0000), 0x22);
    // DA000h
    out(&mut m, 0x1E8E, 0x81);
    wr(&mut m, 0xDA000, 0x33);
    assert_eq!(rd(&m, 0xDA000), 0x33);
    out(&mut m, 0x1E8E, 0x80);
    assert_ne!(rd(&m, 0xDA000), 0x33);
}

#[test]
fn a20_ports() {
    let mut m = idle(&[]);
    let a20 = |m: &Machine| m.signal_value("a20").unwrap();
    assert_eq!(a20(&m), 0);
    out(&mut m, 0xF2, 0x00);
    assert_eq!((a20(&m), inp(&mut m, 0xF2) & 1), (1, 0));
    out(&mut m, 0xF6, 0x03);
    assert_eq!((a20(&m), inp(&mut m, 0xF6) & 1), (0, 1));
    out(&mut m, 0xF6, 0x02);
    assert_eq!(a20(&m), 1);
    out(&mut m, 0xF0, 0x00);
    assert_eq!(a20(&m), 0, "a reset of the CPU masks it");
}

/// Counts its starts at 500h; the first two write `port`, and stop.
fn restarts(port: u16) -> Vec<u8> {
    let [l, h] = port.to_le_bytes();
    vec![
        0xFA, 0x31, 0xC0, 0x8E, 0xD8, // CLI; XOR AX,AX; MOV DS,AX
        0xFE, 0x06, 0x00, 0x05, // INC BYTE [500h]
        0xA0, 0x00, 0x05, 0x3C, 0x03, 0x73, 0x04, // MOV AL,[500h]; CMP AL,3; JAE end
        0xBA, l, h, 0xEE, // MOV DX,port; OUT DX,AL
        0xF4, 0xEB, 0xFD, // end: HLT; JMP end
    ]
}

/// F0h resets the CPU at once; 534h does when its bit 0 changes (the clock changes with
/// the CPU stopped: NEC's BIOS restarts the machine through it).
#[test]
fn the_cpu_alone_is_reset_by_two_ports() {
    for port in [0xF0, 0x534] {
        let mut m = machine(&restarts(port), &[]);
        out(&mut m, 0x43D, 0x10);
        m.run_for(20 * MS);
        assert_eq!(rd(&m, 0x500), 3, "port {:X}h", port);
    }
    let mut m = machine(&restarts(0x534), &[]);
    m.run_for(20 * MS);
    let v = inp(&mut m, 0x534);
    out(&mut m, 0x534, v);
    m.run_for(20 * MS);
    assert_eq!(rd(&m, 0x500), 3, "the same speed again: no reset");
}

/// 32 dots of all the planes moved by 3 dots, a word at a time.
#[test]
fn the_egc_moves_dots_for_the_cpu() {
    let mut p = vec![0xFA, 0x31, 0xC0, 0x8E, 0xD8, 0x80, 0x3E, 0x00, 0x05, 0x00, 0x74, 0xF9]; // wait for [500h]
    for (port, v) in [(0x6A, 0x07), (0x6A, 0x05), (0x7C, 0x80)] {
        p.extend([0xB0, v, 0xE6, port]);
    }
    for (port, v) in [(0x4A0u16, 0xFFF0u16), (0x4A2, 0x00FF), (0x4A4, 0x28F0), (0x4A8, 0xFFFF), (0x4AC, 0x0030), (0x4AE, 31)] {
        let ([pl, ph], [vl, vh]) = (port.to_le_bytes(), v.to_le_bytes());
        p.extend([0xBA, pl, ph, 0xB8, vl, vh, 0xEF]); // MOV DX,port; MOV AX,v; OUT DX,AX
    }
    p.extend([0xB8, 0x00, 0xA8, 0x8E, 0xD8]); // DS = A800h
    for a in [0u8, 2, 4] {
        p.extend([0xA1, a, 0x00, 0xA3, a, 0x01]); // MOV AX,[a]; MOV [100h+a],AX
    }
    p.extend([0xB0, 0x00, 0xE6, 0x7C, 0xF4]);
    let mut m = machine(&p, &[]);
    let planes = [0xA8000u32, 0xB0000, 0xB8000, 0xE0000];
    let src = [0x1234_5678u32, 0xDEAD_BEEF, 0x8000_0001, 0x0F0F_3C3C];
    // the display's 16-colour mode shows the fourth plane
    out(&mut m, 0x6A, 0x01);
    for (base, v) in planes.into_iter().zip(src) {
        for (i, b) in v.to_be_bytes().into_iter().enumerate() {
            wr(&mut m, base + i as u32, b);
        }
        for i in 0..6 {
            wr(&mut m, base + 0x100 + i, 0xA5);
        }
    }
    wr(&mut m, 0x500, 1);
    m.run_for(20 * MS);
    for (base, v) in planes.into_iter().zip(src) {
        let got = (0..6).fold(0u64, |a, i| a << 8 | rd(&m, base + 0x100 + i) as u64);
        let mask = 0xFFFF_FFFFu64 << 13;
        assert_eq!(got, 0xA5A5_A5A5_A5A5 & !mask | (v as u64) << 13, "plane {:05X}h", base);
    }
}

/// A software request on channel 1 (no device there: FFh) over the end of 64KB.
fn dma_4_bytes(m: &mut Machine, page: u8) {
    out(m, 0x19, 0);
    out(m, 0x17, 0x45);
    out(m, 0x05, 0xFE);
    out(m, 0x05, 0xFF);
    out(m, 0x21, page);
    out(m, 0x07, 3);
    out(m, 0x07, 0);
    out(m, 0x15, 0x01);
    out(m, 0x13, 0x05);
    m.run_for(MS);
}

#[test]
fn dma_goes_on_past_64kb_when_told_and_above_1mb() {
    let mut m = idle(&[]);
    dma_4_bytes(&mut m, 0x01);
    assert_eq!([rd(&m, 0x1FFFF), rd(&m, 0x10000), rd(&m, 0x20000)], [0xFF, 0xFF, 0x00], "round in the 64KB");
    let mut m = idle(&[]);
    out(&mut m, 0x29, 0x05);
    dma_4_bytes(&mut m, 0x01);
    assert_eq!([rd(&m, 0x1FFFF), rd(&m, 0x10000), rd(&m, 0x20001), rd(&m, 0x20002)], [0xFF, 0x00, 0xFF, 0x00], "on into the next");
    let mut m = idle(&[]);
    dma_4_bytes(&mut m, 0x12);
    assert_eq!([rd(&m, 0x2FFFF), rd(&m, 0x12FFFF)], [0xFF, 0x00], "439h keeps it below 1MB");
    out(&mut m, 0x439, 0x00);
    dma_4_bytes(&mut m, 0x13);
    assert_eq!([rd(&m, 0x3FFFF), rd(&m, 0x13FFFF)], [0x00, 0xFF]);
}

/// READ ID finds the sectors of a 1.44MB disk only in that mode of the drive, and those
/// of a 1.2MB disk only out of it.
#[test]
fn drives_have_a_1_44mb_mode() {
    let read_id = |m: &mut Machine| {
        for b in [0x4A, 0x00] {
            out(m, 0x92, b);
        }
        m.run_for(250 * MS);
        let mut r = vec![];
        while inp(m, 0x90) & 0xD0 == 0xD0 {
            r.push(inp(m, 0x92));
        }
        assert_eq!(r.len(), 7);
        r[0] & 0xC0 == 0
    };
    for (name, size, is_144) in [("a.img", 80 * 2 * 18 * 512, true), ("a.xdf", 77 * 2 * 8 * 1024, false)] {
        let mut m = idle(&[]);
        out(&mut m, 0xBE, 0x03);
        m.insert_media("fdd0", vec![0xE5; size], name).unwrap();
        assert_eq!(inp(&mut m, 0x4BE) & 0x11, 0x10, "the drive has the mode, and is not in it");
        assert_eq!(read_id(&mut m), !is_144, "{}", name);
        out(&mut m, 0x4BE, 0x11);
        assert_eq!(inp(&mut m, 0x4BE) & 0x11, 0x11);
        assert_eq!(read_id(&mut m), is_144, "{}", name);
        // the other drive's mode is its own
        out(&mut m, 0x4BE, 0x20);
        assert_eq!(inp(&mut m, 0x4BE) & 0x01, 0x00);
        out(&mut m, 0x4BE, 0x00);
        assert_eq!(inp(&mut m, 0x4BE) & 0x01, 0x01);
    }
}

#[test]
fn software_dip_switches_and_time_stamp() {
    let mut m = idle(&[]);
    out(&mut m, 0x851E, 0xE3);
    out(&mut m, 0x871E, 0x20);
    assert_eq!(m.signal_value("dipsw2"), Some(0xF3), "DIP switch 2, with 2-5 from the fourth byte");
    out(&mut m, 0x8F1F, 0xC0);
    out(&mut m, 0x851E, 0x55);
    assert_eq!((inp(&mut m, 0x851E), m.signal_value("dipsw2")), (0x55, Some(0xF3)), "the second bank is memory");
    out(&mut m, 0x8F1F, 0x80);
    assert_eq!(inp(&mut m, 0x851E), 0xE3);
    // 307.2kHz: 3072 in 10ms, 30720 in 100ms
    let stamp = |m: &mut Machine| inp(m, 0x5C) as u32 | (inp(m, 0x5D) as u32) << 8 | (inp(m, 0x5F) as u32) << 16;
    let t = stamp(&mut m);
    m.run_for(100 * MS);
    let d = stamp(&mut m) - t;
    assert!((30719..=30722).contains(&d), "{}", d);
}

/// The switches are registers with a battery: the start-up test looks at them, and not at
/// a copy, to see whether the machine was ever set up.
#[test]
fn software_dip_switches_are_kept_by_the_battery() {
    let mut m = idle(&[]);
    out(&mut m, 0x851E, 0xE3);
    out(&mut m, 0x871E, 0x20);
    out(&mut m, 0x8F1F, 0xC0);
    out(&mut m, 0x851E, 0x55);
    let check = |m: &mut Machine, what: &str| {
        assert_eq!((inp(m, 0x851E), inp(m, 0x871E), m.signal_value("dipsw2")), (0xE3, 0x20, Some(0xF3)), "{}", what);
        out(m, 0x8F1F, 0xC0);
        assert_eq!(inp(m, 0x851E), 0x55, "{}: the second bank", what);
    };
    m.reset();
    check(&mut m, "after a reset");
    let kept = m.save_battery();
    let mut m = idle(&[]);
    assert_eq!(inp(&mut m, 0x851E), 0, "a new machine");
    m.load_battery(&kept).unwrap();
    m.reset();
    check(&mut m, "from the battery");
    m.clear_battery();
    out(&mut m, 0x8F1F, 0x80);
    assert_eq!(inp(&mut m, 0x851E), 0, "the battery taken out");
}

/// Bit 2 of port 43Dh tells of a line filled in the CPU's cache, as the start-up test
/// wants it: with the first 32 bits of each 16 bytes only.
#[test]
fn a_port_tells_of_cache_lines_filled() {
    let prog = |cr0: u8| {
        let mut p = vec![0xFA, 0x0F, 0x20, 0xC0, 0x66, 0x25, 0xFF, 0xFF, 0xFF, cr0, 0x0F, 0x22, 0xC0, 0xFC]; // CR0 AND ..FFFFFFh
        p.extend([0xBA, 0x3D, 0x04, 0xBE, 0x00, 0x10, 0xBF, 0x00, 0x05, 0xB9, 0x08, 0x00, 0xEC]); // from 1000h to 0500h, 8 times
        p.extend([0x66, 0xAD, 0xEC, 0xAA, 0xE2, 0xFA, 0xF4]); // LODSD; IN AL,DX; STOSB; LOOP; HLT
        p
    };
    let bits = |cr0: u8| {
        let mut m = machine(&prog(cr0), &[]);
        m.run_for(MS);
        (0..8).map(|i| rd(&m, 0x500 + i) >> 2 & 1).collect::<Vec<_>>()
    };
    assert_eq!(bits(0x1F), [1, 0, 0, 0, 1, 0, 0, 0]);
    assert_eq!(bits(0xFF), [0; 8], "the cache off");
}

/// The 8251's keyboard reset: the keys held are told of again (HELP held at a reset
/// opens the settings menu), and those that came before are not.
#[test]
fn a_keyboard_reset_tells_of_the_keys_held() {
    let key = |n: &str| emu_core::key_code(n).unwrap();
    let mut m = idle(&[]);
    m.key_event(key("KeyA"), true);
    m.key_event(key("KeyA"), false);
    m.key_event(key("End"), true);
    m.run_for(20 * MS);
    for v in [0x00, 0x00, 0x00, 0x40, 0x5E, 0x3A, 0x32, 0x16] {
        out(&mut m, 0x43, v);
    }
    let mut got = vec![];
    for _ in 0..5 {
        m.run_for(5 * MS);
        if inp(&mut m, 0x43) & 2 != 0 {
            got.push(inp(&mut m, 0x41));
        }
    }
    assert_eq!(got, [0x3F]);
}

/// The ITF's settings: behind the character generator, kept by the battery.
#[test]
fn settings_are_kept_by_the_battery() {
    let at = |m: &mut Machine| {
        for (p, v) in [(0xA1, 0x21), (0xA3, 0x56), (0xA5, 0x04)] {
            out(m, p, v);
        }
    };
    let mut m = idle(&[]);
    assert!(m.battery_items().iter().any(|i| i.label == "System settings"));
    out(&mut m, 0x8E1E, 0x04);
    at(&mut m);
    out(&mut m, 0xA9, 0x5A);
    assert_eq!(inp(&mut m, 0xA9), 0x5A);
    // the CG window reaches them too (odd bytes, two for a line), in any mode
    out(&mut m, 0x68, 0x0A);
    assert_eq!(m.mem_read("main", 0xA4009).unwrap(), 0x5A);
    wr(&mut m, 0xA400B, 0x66);
    out(&mut m, 0xA5, 0x05);
    assert_eq!(inp(&mut m, 0xA9), 0x66);
    out(&mut m, 0xA5, 0x04);
    out(&mut m, 0x8E1E, 0x00);
    assert_ne!(inp(&mut m, 0xA9), 0x5A, "the character generator again");
    let kept = m.save_battery();
    let mut m = idle(&[]);
    m.load_battery(&kept).unwrap();
    out(&mut m, 0x8E1E, 0x04);
    at(&mut m);
    assert_eq!(inp(&mut m, 0xA9), 0x5A);
}

#[test]
fn a_saved_state_goes_on_in_a_new_machine() {
    let mut m = machine(&restarts(0x534), &[]);
    out(&mut m, 0x461, 0x14);
    wr(&mut m, 0x80000, 0x44);
    out(&mut m, 0x4BE, 0x11);
    out(&mut m, 0x8D1E, 0x12);
    // in the middle of the first restart
    m.run_for(50 * emu_core::US);
    assert_eq!(rd(&m, 0x500), 1);
    let s = m.save_state();
    let mut n = machine(&restarts(0x534), &[]);
    assert!(n.load_state(&s).unwrap().is_empty());
    assert_eq!([rd(&n, 0x140000), rd(&n, 0x80000)], [0x44, 0x44]);
    assert_eq!([inp(&mut n, 0x4BE) & 1, inp(&mut n, 0x8D1E)], [1, 0x12]);
    n.run_for(20 * MS);
    assert_eq!(rd(&n, 0x500), 3);
}

/// The IDE BIOS shows only with a disk; the start-up test copies it into the RAM below.
#[test]
fn the_ide_bios_comes_with_a_disk() {
    let mut m = idle(&[]);
    assert_eq!(inp(&mut m, 0xF0) & 0x60, 0x60, "no disk inside");
    out(&mut m, 0x53D, 0x10);
    assert_eq!(rd(&m, 0xD8000), 0xFF);
    assert_eq!(inp(&mut m, 0x64E), 0xFF);
    m.media_command("ide0", MediaCmd::NewHardDisk(40)).unwrap();
    assert!(m.media_command("ide1", MediaCmd::NewHardDisk(40)).is_err(), "one drive");
    m.reset();
    assert_eq!(inp(&mut m, 0xF0) & 0x60, 0x40);
    assert_eq!(rd(&m, 0xD8000), 0xFF);
    out(&mut m, 0x53D, 0x10);
    assert_eq!([rd(&m, 0xD8000), rd(&m, 0xD8009), rd(&m, 0xD9FFF)], [0x1D, 0x55, 0x1D]);
    out(&mut m, 0x461, 0x0C);
    wr(&mut m, 0x98000, 0x42);
    assert_eq!(rd(&m, 0xD8000), 0x1D);
    out(&mut m, 0x53D, 0x02);
    assert_eq!(rd(&m, 0xD8000), 0x42);
    wr(&mut m, 0xD8000, 0x00);
    assert_eq!(rd(&m, 0xD8000), 0x42);
}

/// One sector written and read back with words by the CPU, its interrupt on IR9.
#[test]
fn an_ide_sector_goes_there_and_back() {
    #[rustfmt::skip]
    let prog = [
        0xFA, 0xFC, 0xB8, 0, 0, 0x8E, 0xD8, 0x8E, 0xC0, // CLI; CLD; DS = ES = 0
        0xBA, 0x44, 0x06, 0xB0, 1, 0xEE,   // one sector:
        0xBA, 0x46, 0x06, 0xB0, 5, 0xEE,   // sector 5
        0xBA, 0x48, 0x06, 0xB0, 0, 0xEE, 0xBA, 0x4A, 0x06, 0xEE, // of cylinder 0
        0xBA, 0x4C, 0x06, 0xB0, 0xA2, 0xEE, // head 2
        0xBA, 0x4E, 0x06, 0xB0, 0x30, 0xEE, // written
        0xBE, 0x00, 0x10, 0xB9, 0x00, 0x01, 0xBA, 0x40, 0x06, 0xF3, 0x6F, // REP OUTSW from 1000h
        0xBA, 0x4E, 0x06, 0xEC, 0xA8, 0x80, 0x75, 0xFB, // until it is not busy
        0xBA, 0x4C, 0x07, 0xB0, 0, 0xEE,
        0xBA, 0x46, 0x06, 0xB0, 5, 0xEE,
        0xBA, 0x44, 0x06, 0xB0, 1, 0xEE,
        0xBA, 0x4E, 0x06, 0xB0, 0x20, 0xEE, // read
        0xEC, 0xA8, 0x08, 0x74, 0xFB,       // until it has data
        0xBF, 0x00, 0x20, 0xB9, 0x00, 0x01, 0xBA, 0x40, 0x06, 0xF3, 0x6D, // REP INSW to 2000h
        0xBA, 0x4E, 0x06, 0xEC, 0xA2, 0x00, 0x05, 0xF4, // its status to 500h
    ];
    let mut m = machine(&prog, &[]);
    m.media_command("ide0", MediaCmd::NewHardDisk(80)).unwrap();
    for i in 0..512 {
        wr(&mut m, 0x1000 + i, (i * 7 >> 3) as u8);
    }
    m.reset();
    m.run_for(50 * MS);
    assert_eq!(rd(&m, 0x500), 0x50);
    let v: Vec<u8> = (0..512).map(|i| rd(&m, 0x2000 + i)).collect();
    assert!(v.iter().enumerate().all(|(i, &b)| b == (i * 7 >> 3) as u8));
    // head 2, sector 5 of a disk with 17 sectors a track, behind the file's header
    let d = m.save_media("ide0").unwrap();
    assert_eq!(d.len(), 4096 + 1222 * 8 * 17 * 512);
    assert_eq!(d[4096 + (2 * 17 + 4) * 512..][..512], v[..]);
    // IDENTIFY asks for the interrupt, reading the status takes it back
    out(&mut m, 0x64E, 0xEC);
    m.run_for(MS);
    assert_eq!(m.signal_value("int3"), Some(1));
    assert_eq!(inp(&mut m, 0x64E), 0x58);
    assert_eq!(m.signal_value("int3"), Some(0));
}

/// 1 / 0 with the error not masked and CR0.NE = 0: the interrupt request to IR8, taken
/// back by port F8h.
#[test]
fn an_fpu_error_is_an_interrupt() {
    #[rustfmt::skip]
    let prog = [
        0xFA, 0xB8, 0, 0, 0x8E, 0xD8,      // CLI; DS = 0
        0xC7, 0x06, 0x00, 0x05, 0x7B, 0x03, // FLDCW 037Bh
        0xDB, 0xE3, 0xD9, 0x2E, 0x00, 0x05,
        0xD9, 0xE8, 0xD9, 0xEE, 0xDE, 0xF9, // FLD1, FLDZ, FDIVP
        0xDD, 0x3E, 0x02, 0x05,            // FNSTSW [502h]
        0xE6, 0xF8, 0x9B,                  // OUT F8h; FWAIT
        0xC6, 0x06, 0x04, 0x05, 0x99, 0xF4, // [504h] = 99h
    ];
    let mut m = machine(&prog, &[]);
    let mut seen = false;
    for _ in 0..2000 {
        m.run_for(emu_core::US);
        seen |= m.signal_value("fpu_error") == Some(1);
    }
    assert!(seen);
    assert_eq!([rd(&m, 0x502), rd(&m, 0x504)], [0x84, 0x99]);
    assert_eq!(m.signal_value("fpu_error"), Some(0));
}

/// Assembled from: DX kept at 500h; ES made flat through protected mode; A20 (F2h);
/// 6Ah 07h, 21h; the
/// linear window (E0102h) written at F00004h and FFF7FFFCh, a word of it read at F7FFFEh to
/// 502h; the byte at FFFE8000h to 504h; planes with a mask of 32 dots, colours 47h and 21h,
/// a 32 bit write of 810000F0h to A8100h and its read to 508h; 510h = 1; HLT.
#[rustfmt::skip]
const PEGC_PROG: &[u8] = &[
    0xFA, 0x31, 0xC0, 0x8E, 0xD8, 0x89, 0x16, 0x00, 0x05, 0x2E, 0x0F, 0x01, 0x16, 0xE0, 0x00, 0x0F,
    0x20, 0xC0, 0x0C, 0x01, 0x0F, 0x22, 0xC0, 0xEB, 0x00, 0xBB, 0x08, 0x00, 0x8E, 0xC3, 0x24, 0xFE,
    0x0F, 0x22, 0xC0, 0xEB, 0x00, 0xE6, 0xF2, 0xB0, 0x07, 0xE6, 0x6A, 0xB0, 0x21, 0xE6, 0x6A, 0xB8,
    0x00, 0xE0, 0x8E, 0xD8, 0xC6, 0x06, 0x02, 0x01, 0x01, 0x66, 0xBF, 0x04, 0x00, 0xF0, 0x00, 0x26,
    0x67, 0x66, 0xC7, 0x07, 0x11, 0x22, 0x33, 0x44, 0x66, 0xBF, 0xFC, 0xFF, 0xF7, 0xFF, 0x26, 0x67,
    0x66, 0xC7, 0x07, 0x55, 0x66, 0x77, 0x88, 0x66, 0xBF, 0xFE, 0xFF, 0xF7, 0x00, 0x26, 0x67, 0x8B,
    0x07, 0x31, 0xDB, 0x8E, 0xD3, 0x36, 0xA3, 0x02, 0x05, 0x66, 0xBF, 0x00, 0x80, 0xFE, 0xFF, 0x26,
    0x67, 0x8A, 0x07, 0x36, 0xA2, 0x04, 0x05, 0xC6, 0x06, 0x00, 0x01, 0x01, 0xC7, 0x06, 0x04, 0x01,
    0x00, 0x00, 0xC7, 0x06, 0x08, 0x01, 0xAA, 0x1D, 0x66, 0xC7, 0x06, 0x0C, 0x01, 0xFF, 0xFF, 0xFF,
    0xFF, 0xC7, 0x06, 0x10, 0x01, 0x1F, 0x00, 0xC7, 0x06, 0x12, 0x01, 0x00, 0x00, 0xC7, 0x06, 0x14,
    0x01, 0x47, 0x00, 0xC7, 0x06, 0x18, 0x01, 0x21, 0x00, 0xB8, 0x00, 0xA8, 0x8E, 0xE0, 0x64, 0x66,
    0xC7, 0x06, 0x00, 0x01, 0xF0, 0x00, 0x00, 0x81, 0x64, 0x66, 0xA1, 0x00, 0x01, 0x36, 0x66, 0xA3,
    0x08, 0x05, 0x36, 0xC6, 0x06, 0x10, 0x05, 0x01, 0xF4, 0x8D, 0xB4, 0x00, 0x00, 0x8D, 0x74, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x92, 0xCF, 0x00,
    0x0F, 0x00, 0xD0, 0x80, 0x0F, 0x00,
];

#[test]
fn the_256_colours_for_the_cpu() {
    let mut m = ap2(PEGC_PROG);
    m.run_for(20 * MS);
    assert_eq!(rd(&m, 0x510), 1, "{:?}", m.debug_state("cpu"));
    let word = |m: &Machine, a| u16::from_le_bytes([rd(m, a), rd(m, a + 1)]);
    assert_eq!((word(&m, 0x500), word(&m, 0x502)), (0x0435, 0x8877));
    assert_eq!(rd(&m, 0x504), 0xB1, "the BIOS at the end of the 4GB");
    assert_eq!((word(&m, 0x508), word(&m, 0x50A)), (0x00F0, 0x8100));
    let vram = |a: u32| rd(&m, 0xF0_0000 + a);
    assert_eq!([vram(4), vram(7), vram(0x7FFFC)], [0x11, 0x44, 0x55]);
    // F0h 00h 00h 81h: the first dot is bit 7 of the first byte
    let dots: Vec<u8> = (0..34).map(|i| vram(0x800 + i)).collect();
    let mut want = vec![0x21; 32];
    for i in [0, 1, 2, 3, 24, 31] {
        want[i] = 0x47;
    }
    want.extend([0, 0]);
    assert_eq!(dots, want);
}

#[test]
fn the_256_colours_are_switched_and_banked() {
    let mut m = ap2(&[0xFA, 0xF4]);
    m.run_for(MS);
    let index = |m: &mut Machine, n: u8| {
        out(m, 0x9A0, n);
        inp(m, 0x9A0) & 1
    };
    // not before 07h
    out(&mut m, 0x6A, 0x21);
    assert_eq!((m.signal_value("pegc"), index(&mut m, 0x0A)), (Some(0), 0));
    wr(&mut m, 0xE0004, 0x5A); // the fourth plane, or nothing: no register
    out(&mut m, 0x6A, 0x07);
    out(&mut m, 0x6A, 0x21);
    out(&mut m, 0x6A, 0x69);
    out(&mut m, 0x6A, 0x06);
    assert_eq!((m.signal_value("pegc"), index(&mut m, 0x0A), index(&mut m, 0x0D)), (Some(1), 1, 1));
    out(&mut m, 0x6A, 0x20);
    assert_eq!(m.signal_value("pegc"), Some(1), "locked by 06h");
    assert_eq!(rd(&m, 0xF0_0000), 0xFF, "no linear window yet");
    // the same 32KB through both windows, and its place in the whole
    wr(&mut m, 0xE0004, 0xF9);
    wr(&mut m, 0xE0006, 0x09);
    wr(&mut m, 0xA8123, 0x77);
    assert_eq!([rd(&m, 0xB0123), rd(&m, 0xB8123)], [0x77, 0xFF]);
    assert_eq!(m.mem_read("main", 0xE0004), Some(9));
    wr(&mut m, 0xE0102, 1);
    assert_eq!([rd(&m, 0xF4_8123), rd(&m, 0x1F4_8123)], [0x77, 0x77]);
    // the 16th megabyte given to the RAM: only the one at the end of the 4GB is left
    let v = inp(&mut m, 0x43B);
    out(&mut m, 0x43B, v | 4);
    assert_ne!(rd(&m, 0xF4_8123), 0x77);
    assert_eq!(rd(&m, 0x1F4_8123), 0x77);
    out(&mut m, 0x43B, v);
    // back to 16 colours: the other VRAM is there
    out(&mut m, 0x6A, 0x07);
    out(&mut m, 0x6A, 0x20);
    assert_eq!(m.signal_value("pegc_linear"), Some(0));
    assert_eq!(rd(&m, 0xA8123), 0);
}

#[test]
fn the_256_colours_on_the_screen() {
    let mut m = ap2(&[0xFA, 0xF4]);
    m.run_for(MS);
    let gdc = |m: &mut Machine, cmd: u8, p: &[u8]| {
        out(m, 0xA2, cmd);
        for &v in p {
            out(m, 0xA0, v);
        }
    };
    // 640x480, 31.5kHz, as the BIOS of the Ap2 sets it
    let sync = [0x4Eu8, 0x4B, 0x0C, 0x03, 0x06, 0xE0, 0x95];
    out(&mut m, 0x62, 0x0E);
    for v in [0x10].into_iter().chain(sync) {
        out(&mut m, 0x60, v);
    }
    gdc(&mut m, 0x0E, &[0x02, sync[0], sync[1], sync[2], 0x83, sync[4], sync[5], sync[6]]);
    gdc(&mut m, 0x4B, &[0x00]);
    gdc(&mut m, 0x47, &[80]);
    gdc(&mut m, 0x70, &[0, 0, 0xF0, 0x3F, 0, 0, 0, 0]);
    out(&mut m, 0x9A8, 1);
    assert_eq!(inp(&mut m, 0x9A8) & 3, 1);
    for v in [0x07, 0x01, 0x83, 0x85, 0x21, 0x69, 0x06] {
        out(&mut m, 0x6A, v);
    }
    out(&mut m, 0x68, 0x08);
    out(&mut m, 0x68, 0x0F);
    out(&mut m, 0x62, 0x0D);
    gdc(&mut m, 0x0D, &[]);
    out(&mut m, 0xA8, 0xC4);
    for (port, v) in [(0xAA, 0x12), (0xAC, 0x9A), (0xAE, 0xFE)] {
        out(&mut m, port, v);
        assert_eq!(inp(&mut m, port), v);
    }
    wr(&mut m, 0xE0102, 1);
    wr(&mut m, 0xF0_0000 + 640 * 479 + 639, 0xC4);
    wr(&mut m, 0xF0_0000 + 640 * 10 + 5, 0x42);
    m.run_for(60 * MS);
    let f = m.screen(0).unwrap();
    assert_eq!((f.width, f.height), (640, 480));
    let at = |x: usize, y: usize| f.pixels[y * 640 + x] & 0xFF_FFFF;
    assert_eq!([at(639, 479), at(5, 10), at(6, 10)], [0x9A12FE, 0x470000, 0], "{:?}", m.debug_state("video"));
    // 05h stops the display, as the BIOS wants it
    gdc(&mut m, 0x05, &[]);
    m.run_for(60 * MS);
    assert_eq!(m.screen(0).unwrap().pixels[479 * 640 + 639] & 0xFF_FFFF, 0);
}

#[test]
fn the_sound_of_the_86() {
    let mut m = ap2(&[0xFA, 0xF4]);
    m.run_for(MS);
    assert_eq!(inp(&mut m, 0xA460), 0x40);
    assert_eq!(inp(&mut m, 0x188) & 0x7F, 0);
    out(&mut m, 0xA460, 2);
    assert_eq!((inp(&mut m, 0xA460), inp(&mut m, 0x188)), (0x42, 0xFF), "the OPNA is masked");
    out(&mut m, 0xA460, 1);
    // 16 bits, left alone, 11.025kHz; an interrupt with 256 bytes left
    for (port, v) in [(0xA466, 0xA0), (0xA468, 0x08), (0xA468, 0x04), (0xA46A, 0x22)] {
        out(&mut m, port, v);
    }
    assert_eq!(inp(&mut m, 0xA466) & 0xC0, 0x40);
    for _ in 0..512 {
        out(&mut m, 0xA46C, 0x40);
        out(&mut m, 0xA46C, 0x00);
    }
    out(&mut m, 0xA468, 0x24);
    out(&mut m, 0xA46A, 2);
    let _ = m.take_audio();
    out(&mut m, 0xA468, 0xA4);
    // 384 samples: 34.8ms
    m.run_for(34 * MS);
    assert_eq!((m.signal_value("snd_irq"), inp(&mut m, 0xA468)), (Some(0), 0xA4));
    m.run_for(2 * MS);
    assert_eq!((m.signal_value("snd_irq"), inp(&mut m, 0xA468)), (Some(1), 0xB4));
    out(&mut m, 0xA468, 0xA4);
    assert_eq!(m.signal_value("snd_irq"), Some(0));
    let a = m.take_audio();
    let peak = |c: usize| a.iter().skip(c).step_by(2).fold(0.0f32, |p, v| p.max(v.abs()));
    assert!(peak(0) > 0.1 && peak(1) < 0.01, "{} {}", peak(0), peak(1));
    // empty: no second one, and full: no more goes in
    m.run_for(20 * MS);
    assert_eq!((inp(&mut m, 0xA466) & 0xC0, m.signal_value("snd_irq")), (0x40, Some(0)));
    out(&mut m, 0xA468, 0x04);
    for _ in 0..0x8001 {
        out(&mut m, 0xA46C, 0);
    }
    assert_eq!(inp(&mut m, 0xA466) & 0xC0, 0x80);
}

#[test]
fn a_saved_state_keeps_the_256_colours() {
    let mut m = ap2(PEGC_PROG);
    out(&mut m, 0xA8, 3);
    m.run_for(20 * MS);
    out(&mut m, 0xA8, 0x99);
    out(&mut m, 0xAA, 0x55);
    let s = m.save_state();
    let mut n = ap2(&[0xFA, 0xF4]);
    n.load_state(&s).unwrap();
    assert_eq!((n.signal_value("pegc"), inp(&mut n, 0xA8), inp(&mut n, 0xAA)), (Some(2), 0x99, 0x55));
    assert_eq!([rd(&n, 0xF0_0800), n.mem_read("main", 0xE0114).unwrap()], [0x47, 0x47]);
}

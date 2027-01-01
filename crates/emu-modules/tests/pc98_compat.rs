//! The PC-9801VM2-COMPAT machine: the emulator's own BIOS (machines/roms/pc98/bios.asm)
//! and font, built in, so these always run. The boot tests with MS-DOS disks (DOS5-1.fdi,
//! DOS33-1.fdi, DOS5WORK.fdi) run when they are in the folder $PC98_DISKS names; they
//! are skipped otherwise.

use emu_modules::emu_core::{self, key_code, serial::SerialIn, FileSystem, Machine, StdFs, MS, SEC};
use std::path::PathBuf;

/// The stock files from the source tree, the ROMs from the built-in set only.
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
    let mut m = emu_core::build("pc9801vm2_compat.toml", &fs, &emu_modules::registry()).expect("machine builds");
    m.reset();
    m
}

fn rd(m: &Machine, a: u32) -> u8 {
    m.peek("main", a).unwrap()
}

fn word(m: &Machine, a: u32) -> u16 {
    rd(m, a) as u16 | (rd(m, a + 1) as u16) << 8
}

/// The text screen as lines of ASCII (kanji and the rest as '?').
fn screen(m: &Machine) -> Vec<String> {
    (0..25)
        .map(|y| {
            (0..80)
                .map(|x| {
                    let c = word(m, 0xA0000 + (y * 80 + x) * 2);
                    match c {
                        0x20..=0x7E => c as u8 as char,
                        0 => ' ',
                        _ => '?',
                    }
                })
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect()
}

fn screen_has(m: &Machine, s: &str) -> bool {
    screen(m).iter().any(|l| l.contains(s))
}

/// A 2HD (1.23MB) FDI image: 77 cylinders, 2 heads, 8 sectors of 1024 bytes, with
/// `boot` in cylinder 0 head 0 sector 1.
fn fdi_2hd(boot: &[u8]) -> Vec<u8> {
    let len = 77 * 2 * 8 * 1024;
    let mut d = vec![0u8; 0x1000 + len];
    for (o, v) in [(4, 0x90u32), (8, 0x1000), (0x0C, len as u32), (0x10, 1024), (0x14, 8), (0x18, 2), (0x1C, 77)] {
        d[o..o + 4].copy_from_slice(&v.to_le_bytes());
    }
    d[0x1000..0x1000 + boot.len()].copy_from_slice(boot);
    d
}

/// A raw 1.44MB image with `boot` in sector 1.
fn img_144(boot: &[u8]) -> Vec<u8> {
    let mut d = vec![0u8; 1_474_560];
    d[..boot.len()].copy_from_slice(boot);
    d
}

/// The boot sector of the tests: writes "OK" to the top-left of the screen, then stops.
fn boot_sector() -> Vec<u8> {
    let src = "
        cpu 8086
        org 0
        mov ax, 0A000h
        mov es, ax
        mov word [es:0], 'O'
        mov word [es:2], 'K'
    stop: hlt
        jmp stop
    ";
    emu_asm::assemble(src).unwrap().bytes
}

#[test]
fn the_bios_and_font_are_built_in() {
    let bios = emu_modules::builtin_file("roms/pc98/bios.rom").expect("bios.rom built in");
    assert_eq!(bios.len(), 0x8000);
    assert_eq!((bios[0x7FF0], &bios[0x7FF3..0x7FF5]), (0xEA, &[0x00, 0xF8][..]), "JMP F800:start at FFFF0h");
    let font = emu_modules::builtin_file("roms/pc98/FONT.ROM").expect("FONT.ROM built in");
    assert_eq!(font.len(), 0x46800);
}

#[test]
fn without_a_disk_it_asks_for_one() {
    let mut m = machine();
    m.run_for(1500 * MS);
    let s = screen(&m);
    assert_eq!(s[0].trim_end(), "MEMORY 640KB OK", "{:#?}", s);
    assert!(s[2].contains("PC-9801 compatible BIOS"), "{:#?}", s);
    assert!(screen_has(&m, "Insert a system disk."), "{:#?}", s);
    // the work area
    assert_eq!(word(&m, 0x0522), 0x0E00, "KB_SHIFT_TBL");
    assert_eq!(word(&m, 0x0524), 0x0502, "KB_BUF_HEAD");
    assert_eq!(rd(&m, 0x053B), 0x0F, "CRT_RASTER");
    assert_eq!(word(&m, 0x18 * 4 + 2), 0xF800, "INT 18h");
}

/// The memory test after the beep, as in NEC's start-up code: 128KB at a time, written
/// and read back twice (FFFFh, 0000h), and the sum with "OK". The memory ends as 0.
#[test]
fn the_memory_is_counted_up_to_640kb() {
    let mut m = machine();
    for a in [0x20000, 0x5A5A5, 0x9FFFF] {
        m.mem_write("main", a, 0xFF).unwrap();
    }
    let mut seen: Vec<(String, u32)> = vec![];
    for _ in 0..1800 {
        m.run_for(MS);
        let l = screen(&m)[0].trim_end().to_string();
        match seen.last_mut() {
            Some(s) if s.0 == l => s.1 += 1,
            // the line half written: not one of them
            Some(s) if s.1 == 1 && l.starts_with(&s.0) => s.0 = l,
            _ => seen.push((l, 1)),
        }
    }
    let i = seen.iter().position(|s| s.0.starts_with("MEMORY")).expect("the display");
    let got: Vec<&str> = seen[i..].iter().map(|s| &s.0[..]).collect();
    let want: Vec<String> = (1..=5).map(|n| format!("MEMORY {:03}KB OK", n * 128)).collect();
    assert_eq!(got, want);
    assert!(seen[i..i + 4].iter().all(|s| (200..=400).contains(&s.1)), "{:?}", seen);
    assert_eq!([0x20000, 0x5A5A5, 0x9FFFF].map(|a| rd(&m, a)), [0; 3], "cleared");
}

/// The start-up beep: the buzzer on for about 140ms after reset, at 2kHz (beep
/// counter 1229 at 2.4576MHz), then 1kHz (2458), then off with 2kHz set again.
#[test]
fn the_start_up_beep_goes_pi_po() {
    let mut m = machine();
    let id = m.device_id("timer").unwrap();
    let mut on_ms = 0;
    let mut counts = vec![];
    for _ in 0..100 {
        m.run_for(5 * MS);
        if m.signal_value("sys_pc").unwrap() & 8 == 0 {
            on_ms += 5;
            counts.push(m.devs[id as usize].borrow().query("reload1").unwrap());
        }
    }
    assert_eq!(m.devs[id as usize].borrow().query("reload1"), Some(1229), "2kHz again");
    assert!((100..=200).contains(&on_ms), "the buzzer sounded {}ms", on_ms);
    assert_eq!(counts.first(), Some(&1229), "2kHz first: {:?}", counts);
    assert_eq!(counts.last(), Some(&2458), "then 1kHz: {:?}", counts);
    assert_eq!(m.signal_value("sys_pc").unwrap() & 8, 8, "off at the end");
}

/// The buzzer goes on and off when the BIOS says so, however long the machine runs at a
/// time: the sound since the last look at the timer is not what comes after the change.
#[test]
fn the_start_up_beep_is_on_time_in_a_long_run() {
    let sounding = |step: u64| -> (f64, f64) {
        let mut m = machine();
        m.set_audio_rate(48000.0);
        m.take_audio();
        let mut left: Vec<f32> = vec![];
        for _ in 0..800 / step {
            m.run_for(step * MS);
            left.extend(m.take_audio().chunks(2).map(|f| f[0]));
        }
        let on = |v: &f32| v.abs() > 0.05;
        let first = left.iter().position(on).expect("no beep");
        let last = left.iter().rposition(on).unwrap();
        (first as f64 / 48.0, last as f64 / 48.0)
    };
    let (from, to) = sounding(1);
    assert!((130.0..150.0).contains(&(to - from)), "from {} to {} ms", from, to);
    for step in [10, 200, 800] {
        let (f, t) = sounding(step);
        assert!((f - from).abs() < 0.5 && (t - to).abs() < 0.5, "{} ms at a time: from {} to {} ms, not {} to {}", step, f, t, from, to);
    }
}

/// The compatible machine with a boot sector that makes the INT 19h calls the test asks
/// for: registers at 2F002h (AX, BX, CX, DX), the receive buffer at 30000h.
fn rs_machine(sw: &[(&str, u32)]) -> Machine {
    let src = "
        cpu 8086
        org 0
        cli
        mov ax, 2F00h
        mov ds, ax
        mov ss, ax
        mov sp, 0F00h
        sti
        mov byte [0], 0
    l:  cmp byte [0], 1
        jne l
        mov ax, [2]
        mov bx, [4]
        mov cx, [6]
        mov dx, [8]
        mov si, 3000h
        mov es, si
        xor di, di
        int 19h
        mov [2], ax
        mov [4], bx
        mov [6], cx
        mov [8], dx
        mov byte [0], 2
        jmp l
    ";
    let mut m = machine();
    for &(n, v) in sw {
        m.set_switch(n, v).unwrap();
    }
    m.reset();
    m.insert_media("fdd0", fdi_2hd(&emu_asm::assemble(src).unwrap().bytes), "t.fdi").unwrap();
    m.serial_connect(0, true, SerialIn::READY);
    m.run_for(2 * SEC);
    m
}

/// One INT 19h call: (AX, CX) after it and how many ms it took.
fn rs_call(m: &mut Machine, ax: u16, bx: u16, cx: u16, dx: u16) -> (u16, u16, u64) {
    for (i, v) in [ax, bx, cx, dx].into_iter().enumerate() {
        m.mem_write("main", 0x2F002 + i as u32 * 2, v as u8);
        m.mem_write("main", 0x2F003 + i as u32 * 2, (v >> 8) as u8);
    }
    let t = m.now();
    m.mem_write("main", 0x2F000, 1);
    while rd(m, 0x2F000) == 1 {
        m.run_for(MS / 4);
        assert!(m.now() - t < 30 * SEC, "INT 19h AX={:04X} does not return", ax);
    }
    assert_eq!((word(m, 0x2F004), word(m, 0x2F008)), (bx, dx), "BX and DX are kept");
    (word(m, 0x2F002), word(m, 0x2F006), (m.now() - t) / MS)
}

/// INT 19h: send, receive, the status and the buffer's control block, as in chapter
/// 11 of NEC's BIOS data book.
#[test]
fn int19_sends_and_receives() {
    let mut m = rs_machine(&[]);
    for ah in 2..=6 {
        assert_eq!(rs_call(&mut m, ah << 8, 0, 0, 0).0, 0x0100, "AH={:02X}: not initialized", ah);
    }
    assert_eq!(rs_call(&mut m, 0x0900, 0, 0x1234, 0), (0, 0x1234, 0), "no such command");
    assert_eq!(rs_call(&mut m, 0x0007, 0, 0x4E37, 0x40).0, 0x0007);
    let block = |m: &Machine| (0..0x14).map(|i| rd(m, 0x30000 + i)).collect::<Vec<u8>>();
    assert_eq!(block(&m), [0, 0, 0x80, 0x37, 2, 0x1E, 8, 0, 0x18, 0, 0x14, 0, 0x54, 0, 0, 0, 0x14, 0, 0x14, 0]);
    assert_eq!((word(&m, 0x556), word(&m, 0x558)), (0, 0x3000));
    assert_eq!(m.serial_ports()[0].format.to_string(), "9600 8N1");

    for c in b"Hello" {
        assert_eq!(rs_call(&mut m, 0x0300 | *c as u16, 0, 0, 0).0, *c as u16);
    }
    m.run_for(5 * MS);
    assert_eq!(m.serial_take(0), b"Hello");

    m.serial_receive(0, b"xyz");
    m.run_for(10 * MS);
    assert_eq!(rs_call(&mut m, 0x0200, 0, 0, 0).1, 3);
    assert_eq!((rd(&m, 0x30000), rd(&m, 0x30014), rd(&m, 0x30015)), (0x80, b'x', 0x84), "a character, then its status");
    for c in b"xyz" {
        assert_eq!(rs_call(&mut m, 0x0400, 0, 0, 0).1, (*c as u16) << 8 | 0x84);
    }
    // the 8251 (DSR, TxEMPTY, TxRDY) and port 33h (CI off, CS and CD on)
    let (ax, cx, _) = rs_call(&mut m, 0x0600, 0, 0, 0);
    assert_eq!((ax >> 8, cx), (0, 0x8588));

    // the receiver off, then the line closed
    rs_call(&mut m, 0x0500, 0, 0x0033, 0);
    assert_eq!(m.signal_value("sys_pc").unwrap() & 1, 0);
    rs_call(&mut m, 0x0500, 0, 0x0040, 0);
    assert_eq!(rs_call(&mut m, 0x0200, 0, 0, 0).0, 0x0100);
}

#[test]
fn int19_overflow_and_timeouts() {
    let mut m = rs_machine(&[]);
    rs_call(&mut m, 0x0007, 0x0102, 0x4E37, 0x20);
    let (ax, _, ms) = rs_call(&mut m, 0x0400, 0, 0, 0);
    assert_eq!(ax, 0x0300);
    assert!((950..=1050).contains(&ms), "2 * 500ms: {}", ms);
    m.serial_receive(0, b"0123456789ABCDEFGH"); // 16 fit
    m.run_for(30 * MS);
    assert_eq!(rs_call(&mut m, 0x0200, 0, 0, 0), (0x0200, 16, 0));
    assert_eq!(rs_call(&mut m, 0x0400, 0, 0, 0).0, 0x0200, "the first one read says so and ends it");
    for c in b"123456789ABCDEF" {
        let (ax, cx, _) = rs_call(&mut m, 0x0400, 0, 0, 0);
        assert_eq!((ax, cx >> 8), (0, *c as u16));
    }
    m.serial_receive(0, b"I");
    let (ax, cx, _) = rs_call(&mut m, 0x0400, 0, 0, 0);
    assert_eq!((ax, cx >> 8), (0, b'I' as u16), "it goes on");
}

/// AH = 01h: XOFF at 3/4 of the buffer, XON at 1/4; so a sender that heeds them loses
/// nothing however slowly the program reads.
#[test]
fn int19_x_flow_control() {
    let mut m = rs_machine(&[]);
    rs_call(&mut m, 0x0107, 0, 0x4E37, 0x40);
    m.serial_xon_xoff(0, true);
    let text: Vec<u8> = (0..200u8).map(|i| 0x20 + i % 90).collect();
    let mut sent = 0;
    let mut got = vec![];
    while got.len() < text.len() {
        let n = m.serial_room(0).min(text.len() - sent);
        m.serial_receive(0, &text[sent..sent + n]);
        sent += n;
        m.run_for(3 * MS);
        let (ax, cx, _) = rs_call(&mut m, 0x0400, 0, 0, 0);
        assert_eq!(ax, 0);
        got.push((cx >> 8) as u8);
    }
    assert_eq!(got, text);
}

#[test]
fn int19_speeds_on_both_clocks() {
    for clock10 in [0, 1] {
        let mut m = rs_machine(&[("clock10", clock10)]);
        for (al, baud) in [(0, 75), (1, 150), (2, 300), (3, 600), (4, 1200), (5, 2400), (6, 4800), (7, 9600), (8, 1200)] {
            rs_call(&mut m, al, 0, 0x4E37, 0x40);
            assert_eq!(m.serial_ports()[0].format.to_string(), format!("{} 8N1", baud), "AL={}, clock10={}", al, clock10);
        }
        rs_call(&mut m, 5, 0, 0xFB37, 0x40);
        assert_eq!(m.serial_ports()[0].format.to_string(), "2400 7E2", "x64");
    }
}

/// SI / SO on receipt (055Bh bit 7) and DEL as NUL (05C1h bit 0, memory switch 3).
#[test]
fn int19_shifts_and_del() {
    let mut m = rs_machine(&[]);
    rs_call(&mut m, 0x0007, 0, 0x4A37, 0x40); // 7 bits
    m.mem_write("main", 0x55B, 0x80);
    m.serial_receive(0, b"A\x0E1\x0D\x0F1");
    m.run_for(10 * MS);
    let got: Vec<u8> = (0..rs_call(&mut m, 0x0200, 0, 0, 0).1).map(|_| (rs_call(&mut m, 0x0400, 0, 0, 0).1 >> 8) as u8).collect();
    assert_eq!(got, [b'A', 0xB1, 0x0D, b'1']);
    assert_eq!(rd(&m, 0x55B), 0x80);
    m.mem_write("main", 0x5C1, 0x01);
    m.serial_receive(0, b"\x7F");
    assert_eq!(rs_call(&mut m, 0x0400, 0, 0, 0).1 >> 8, 0x7F, "memory switch 3 bit 7 = 0");
    m.io_write("io", 0x68, 0x0D).unwrap(); // the memory switches may be written
    m.mem_write("main", 0xA3FEA, 0x80);
    m.serial_receive(0, b"\x7F");
    assert_eq!(rs_call(&mut m, 0x0400, 0, 0, 0).1 >> 8, 0x00, "memory switch 3 bit 7 = 1");
}

/// Software that finds no LIO driver copies INT A0h-AFh from the table at
/// F990:0006h (4 bytes an entry); each must lead to code that returns.
#[test]
fn the_lio_table_leads_to_calls_that_return() {
    let mut m = machine();
    m.run_for(100 * MS);
    assert_eq!(rd(&m, 0xF9900), 0x10);
    for i in 0..16 {
        let e = 0xF9904 + i * 4;
        assert_eq!(rd(&m, e), 0xA0 + i as u8);
        let off = word(&m, e + 2) as u32;
        assert_eq!((0..3).map(|k| rd(&m, 0xF9900 + off + k)).collect::<Vec<_>>(), [0xB4, 0x00, 0xCF], "INT {:X}h", 0xA0 + i);
    }
}

/// A disk in the N88-BASIC(86) format boots through its IPL, which loads the disk
/// BASIC and then jumps into ROM BASIC at E800:0002h. There is no ROM BASIC here:
/// that entry (and E800:0000h) says so instead of running into empty ROM.
#[test]
fn the_rom_basic_entry_says_there_is_no_basic() {
    let rom = emu_modules::builtin_file("roms/pc98/basic.rom").expect("basic.rom built in");
    assert_eq!(&rom[..4], &[0xEB, 0x02, 0xEB, 0x00], "JMP SHORT at E800:0000h and 0002h");
    for entry in [0u16, 2] {
        let src = format!(
            "
            cpu 8086
            org 0
            mov ah, 0Dh             ; the text screen off, as the IPL may leave it
            int 18h
            jmp far 0E800h:{}
            ",
            entry
        );
        let boot = emu_asm::assemble(&src).unwrap().bytes;
        let mut m = machine();
        m.insert_media("fdd0", fdi_2hd(&boot), "boot.fdi").unwrap();
        m.run_for(1500 * MS);
        assert!(screen_has(&m, "ROM BASIC is not available."), "E800:{:04X}h: {:#?}", entry, screen(&m));
        let pc = m.cpu_view(0).unwrap().pc;
        assert!((0xF8000..0x100000).contains(&pc), "E800:{:04X}h: stopped in the BIOS, not at {:05X}h", entry, pc);
    }
}

#[test]
fn boots_a_2hd_disk_into_1fc0() {
    let mut m = machine();
    m.insert_media("fdd0", fdi_2hd(&boot_sector()), "boot.fdi").unwrap();
    m.run_for(1500 * MS);
    let s = screen(&m);
    assert_eq!(&s[0][..2], "OK", "{:#?}", s);
    assert_eq!(rd(&m, 0x0584), 0x90, "DISK_BOOT");
    assert_eq!(rd(&m, 0x1FC00), 0xB8, "the boot sector at 1FC0:0000");
}

#[test]
fn boots_a_144mb_disk_into_1fe0() {
    let mut m = machine();
    m.insert_media("fdd1", img_144(&boot_sector()), "boot.img").unwrap();
    m.run_for(2 * SEC);
    let s = screen(&m);
    assert_eq!(&s[0][..2], "OK", "{:#?}", s);
    assert_eq!(rd(&m, 0x0584), 0x31, "DISK_BOOT: 1.44MB, drive 1");
    assert_eq!(rd(&m, 0x1FE00), 0xB8, "the boot sector at 1FE0:0000");
}

/// A 1.2MB disk (15 sectors of 512 bytes) with `boot` in track 0.
fn d88_12(boot: &[u8]) -> emu_chips::d88::Disk {
    let mut data = boot.to_vec();
    data.resize(15 * 512, 0);
    let mut d = emu_chips::d88::Disk::blank(0x20);
    for t in 0..160usize {
        let sec = |r: u8| emu_chips::d88::Sector {
            c: (t / 2) as u8,
            h: (t % 2) as u8,
            r,
            n: 2,
            density: 0,
            deleted: false,
            status: 0,
            rate: 0,
            data: if t == 0 { data[(r as usize - 1) * 512..][..512].to_vec() } else { vec![t as u8; 512] },
        };
        d.tracks[t].sectors = (1..=15).map(sec).collect();
    }
    d
}

/// 512-byte sectors are 1.44MB only where there are more than 15: a 1.2MB disk boots
/// from 90h, as with NEC's BIOS (Gambler Jiko Chuushinha 2 takes 30h for 9 sectors).
#[test]
fn boots_a_12mb_disk_into_1fc0_from_90h() {
    let mut boot = boot_sector();
    boot.resize(512, 0);
    boot.push(0x5A);
    let mut m = machine();
    m.insert_media("fdd0", d88_12(&boot).to_d88(), "boot.d88").unwrap();
    m.run_for(2 * SEC);
    let s = screen(&m);
    assert_eq!(&s[0][..2], "OK", "{:#?}", s);
    assert_eq!(rd(&m, 0x0584), 0x90, "DISK_BOOT");
    assert_eq!((rd(&m, 0x1FC00), rd(&m, 0x1FE00)), (0xB8, 0x5A), "1024 bytes at 1FC0:0000");
}

/// INT 1Bh AH = 72h, READ DIAGNOSTIC with N = 7: one command for all the bytes, from
/// the first sector of the track on, whatever R says. A copy protection reads so.
#[test]
fn int1b_read_diagnostic_reads_the_track() {
    let src = "
        cpu 8086
        org 0
        mov ax, 3000h
        mov es, ax
        xor bp, bp
        mov ax, 7290h
        mov bx, 4000h
        mov cx, 0705h
        mov dx, 0001h
        int 1Bh
        xor bx, bx
        mov ds, bx
        mov [0600h], ah
        mov byte [0601h], 1
    stop: hlt
        jmp stop
    ";
    let mut d = d88_12(&emu_asm::assemble(src).unwrap().bytes);
    d.tracks[10].sectors.rotate_left(1); // R = 2 comes first after the index hole
    d.tracks[10].sectors[0].data[0] = 0xA5;
    let mut m = machine();
    m.insert_media("fdd0", d.to_d88(), "boot.d88").unwrap();
    m.run_for(3 * SEC);
    assert_eq!(rd(&m, 0x601), 1, "INT 1Bh came back");
    assert_eq!(rd(&m, 0x600), 0, "TC ends it well: no data CRC is looked at");
    assert_eq!((rd(&m, 0x30000), rd(&m, 0x30001)), (0xA5, 10), "the first sector");
    assert_ne!(rd(&m, 0x33000), 0, "and the track after it");
}

/// INT 1Bh reads where the head is unless AH bit 4 asks for the seek, whatever CL says;
/// DA/UA bit 2 turns the side over, and DH is the H of the IDs in full. Ys has cylinder
/// 0's IDs also on track 1, with H = 1 on side 0, and Xevious looks for H = 52h.
#[test]
fn int1b_seeks_and_turns_the_side_only_when_told() {
    let src = "
        cpu 8086
        org 0
        mov ax, 3000h
        mov es, ax
        xor di, di
        mov ds, di
        mov si, 0600h
        mov ax, 1090h           ; seek to cylinder 5
        mov cl, 5
        int 1Bh
        mov ax, 4690h           ; C = 9: no seek
        mov cx, 0209h
        mov dx, 0001h
        call rd
        mov ax, 4694h           ; H = 1 on side 0
        mov cx, 0209h
        mov dx, 0102h
        call rd
        mov ax, 4690h           ; H = 52h
        mov cx, 0209h
        mov dx, 5203h
        call rd
        mov ax, 5690h           ; with the seek
        mov cx, 0209h
        mov dx, 0001h
        call rd
        mov byte [0610h], 1
    stop: hlt
        jmp stop
    rd: mov bx, 512
        mov bp, di
        push di
        push si
        int 1Bh
        pop si
        pop di
        mov [si], ah
        inc si
        add di, 512
        ret
    ";
    let mut d = d88_12(&emu_asm::assemble(src).unwrap().bytes);
    for (i, h) in [(0, 0), (1, 1), (2, 0x52)] {
        let s = &mut d.tracks[10].sectors[i];
        (s.c, s.h) = (9, h);
        s.data[0] = 0xA0 + i as u8;
    }
    let mut m = machine();
    m.insert_media("fdd0", d.to_d88(), "boot.d88").unwrap();
    m.run_for(3 * SEC);
    assert_eq!(rd(&m, 0x610), 1, "all four came back");
    assert_eq!([0, 1, 2, 3].map(|i| rd(&m, 0x600 + i)), [0; 4], "no error");
    assert_eq!([0, 1, 2, 3].map(|i| rd(&m, 0x30000 + i * 512)), [0xA0, 0xA1, 0xA2, 18]);
}

/// The track ends at its last sector number, not at any number above it: sectors 14h and
/// 15h are read one after the other on the same track, and 0Fh is followed by the other
/// side's 1. Dragon Slayer: The Legend of Heroes keeps its program in sectors 10h-27h.
#[test]
fn int1b_reads_on_past_the_usual_sector_numbers() {
    let src = "
        cpu 8086
        org 0
        mov ax, 3000h
        mov es, ax
        mov ax, 0D690h
        mov bx, 1024
        mov cx, 0205h
        mov dx, 0014h
        xor bp, bp
        int 1Bh
        xor di, di
        mov ds, di
        mov [0600h], ah
        mov ax, 0D690h
        mov dx, 000Fh
        mov bp, 1024
        int 1Bh
        mov [0601h], ah
        mov byte [0602h], 1
    stop: hlt
        jmp stop
    ";
    let mut d = d88_12(&emu_asm::assemble(src).unwrap().bytes);
    for (i, r) in [(3, 0x14), (4, 0x15), (14, 0x0F)] {
        let s = &mut d.tracks[10].sectors[i];
        s.r = r;
        s.data[0] = r;
    }
    let mut m = machine();
    m.insert_media("fdd0", d.to_d88(), "boot.d88").unwrap();
    m.run_for(3 * SEC);
    assert_eq!(rd(&m, 0x602), 1, "both came back");
    assert_eq!((rd(&m, 0x600), rd(&m, 0x601)), (0, 0), "no error");
    assert_eq!([0, 1, 2, 3].map(|i| rd(&m, 0x30000 + i * 512)), [0x14, 0x15, 0x0F, 11]);
}

/// INT 1Bh AH = 0Eh / 8Eh: a drive's sides and its 40 or 80 cylinders. With 40 (2D) the
/// head goes two steps a cylinder. The FDC's result bytes stay at 05D0h.
#[test]
fn int1b_mode_makes_the_640kb_drive_step_twice() {
    let src = "
        cpu 8086
        org 0
        xor ax, ax
        mov ds, ax
        mov ax, 0470h           ; as the machine starts: 80 cylinders
        int 1Bh
        mov [0600h], ah
        mov ax, 8E70h           ; 40 cylinders (all units)
        int 1Bh
        mov ax, 0470h
        int 1Bh
        mov [0601h], ah
        mov ax, 3000h
        mov es, ax
        xor bp, bp
        mov ax, 5670h
        mov bx, 256
        mov cx, 0103h           ; cylinder 3
        mov dx, 0002h
        int 1Bh
        mov [0602h], ah
        mov byte [0610h], 1
    stop: hlt
        jmp stop
    ";
    let mut d = emu_chips::d88::Disk::parse_d88(&d88_2dd(&emu_asm::assemble(src).unwrap().bytes)).unwrap().remove(0);
    for s in &mut d.tracks[12].sectors {
        s.c = 3; // the 2D disk's cylinder 3 is where a 2DD drive has its 6
        s.data[0] = 0x33;
    }
    let mut m = machine();
    m.insert_media("fdd0", d.to_d88(), "boot.d88").unwrap();
    m.run_for(3 * SEC);
    assert_eq!(rd(&m, 0x610), 1);
    assert_eq!((rd(&m, 0x600) & 5, rd(&m, 0x601) & 5), (5, 1), "SENSE: two sides, 80 then 40 cylinders");
    assert_eq!(rd(&m, 0x5CA), 0x0F, "F2DD_MODE");
    assert_eq!((rd(&m, 0x602), rd(&m, 0x30000)), (0, 0x33), "read at two steps a cylinder");
    assert_eq!([0, 1, 6].map(|i| rd(&m, 0x5D0 + i)), [0, 0, 1], "ST0, ST1 and N");
}

/// An N88-BASIC(86) disk: track 0 is single density, 26 sectors of 128 bytes.
#[test]
fn boots_a_2hd_disk_with_an_fm_track_0_into_1fe0() {
    let mut data = boot_sector();
    data.resize(26 * 128, 0);
    let mut d = emu_chips::d88::Disk::blank(0x20);
    let sec = |r: u8| emu_chips::d88::Sector { c: 0, h: 0, r, n: 0, density: 0x40, deleted: false, status: 0, rate: 0, data: data[(r as usize - 1) * 128..][..128].to_vec() };
    d.tracks[0].sectors = (1..=26).map(sec).collect();
    let mut m = machine();
    m.insert_media("fdd0", d.to_d88(), "boot.d88").unwrap();
    m.run_for(1500 * MS);
    let s = screen(&m);
    assert_eq!(&s[0][..2], "OK", "{:#?}", s);
    assert_eq!(rd(&m, 0x0584), 0x90, "DISK_BOOT");
    assert_eq!(rd(&m, 0x1FE00), 0xB8, "the boot sector at 1FE0:0000");
}

/// A 2DD D88 image (640KB: 80 cylinders, 2 heads, 16 sectors of 256 bytes, as the
/// 2DD games are) with `boot` from cylinder 0 head 0 sector 1 on.
fn d88_2dd(boot: &[u8]) -> Vec<u8> {
    let mut d = vec![0u8; 0x2B0];
    d[0x1B] = 0x10; // 2DD
    let mut data = boot.to_vec();
    data.resize(16 * 256, 0);
    for t in 0..160usize {
        let off = d.len() as u32;
        d[0x20 + t * 4..0x24 + t * 4].copy_from_slice(&off.to_le_bytes());
        for r in 0..16usize {
            let mut h = [0u8; 16];
            h[..4].copy_from_slice(&[(t / 2) as u8, (t % 2) as u8, r as u8 + 1, 1]);
            h[4] = 16;
            h[0x0E] = 0;
            h[0x0F] = 1; // 256 bytes
            d.extend_from_slice(&h);
            if t == 0 {
                d.extend_from_slice(&data[r * 256..(r + 1) * 256]);
            } else {
                d.extend_from_slice(&[0xE5; 256]);
            }
        }
    }
    let len = d.len() as u32;
    d[0x1C..0x20].copy_from_slice(&len.to_le_bytes());
    d
}

#[test]
fn boots_a_2dd_disk_through_the_640kb_interface() {
    // the 640KB interface's DMA is channel 3: the boot sector arrives there too
    let mut m = machine();
    m.insert_media("fdd0", d88_2dd(&boot_sector()), "boot.d88").unwrap();
    m.run_for(2 * SEC);
    let s = screen(&m);
    assert_eq!(&s[0][..2], "OK", "{:#?}", s);
    assert_eq!(rd(&m, 0x0584), 0x70, "DISK_BOOT: 640KB interface, drive 0");
    // the BIOS's title is gone: the screen is blank for what boots
    assert!(!screen_has(&m, "compatible BIOS"), "{:#?}", s);
}

/// A disk put in or taken out leaves ST0 in the drive's result bytes, without an INT
/// 1Bh: Alice Soft's DOS waits there for the disk it asked for (it has put FFh there).
/// INT 1Bh finds the new disk after it.
#[test]
fn a_disk_change_is_filed_in_the_work_area() {
    let src = "
        cpu 8086
        org 0
        xor ax, ax
        mov ds, ax
        mov byte [056Ch], 0FFh      ; drive 1's ST0
        mov byte [0600h], 1
        sti
    wait: cmp byte [0601h], 0
        je wait
        mov ax, 1000h
        mov es, ax
        xor bp, bp
        mov ax, 0D691h              ; read: DA 90h, drive 1
        mov bx, 1024
        mov cx, 0300h
        mov dx, 0001h
        int 1Bh
        mov [0602h], ah
        mov byte [0600h], 2
    stop: jmp stop
    ";
    let mut m = machine();
    m.insert_media("fdd0", fdi_2hd(&emu_asm::assemble(src).unwrap().bytes), "a.fdi").unwrap();
    m.run_for(3 * SEC);
    assert_eq!((rd(&m, 0x600), rd(&m, 0x56C)), (1, 0xFF), "started, no change yet");
    m.insert_media("fdd1", fdi_2hd(&[0x11; 16]), "b.fdi").unwrap();
    m.run_for(50 * MS);
    assert_eq!((rd(&m, 0x56C), rd(&m, 0x55E) & 0x82), (0xC1, 0x02), "drive 1 went ready");
    m.eject_media("fdd1");
    m.run_for(50 * MS);
    assert_eq!(rd(&m, 0x56C), 0xC9, "not ready");
    m.run_for(300 * MS);
    m.insert_media("fdd1", fdi_2hd(&[0x22; 16]), "c.fdi").unwrap();
    m.run_for(50 * MS);
    assert_eq!(rd(&m, 0x56C), 0xC1);
    let main = m.space_id("main").unwrap();
    assert!(m.poke_at(main, 0x601, 1));
    m.run_for(2 * SEC);
    assert_eq!((rd(&m, 0x600), rd(&m, 0x602) & 0xF0, rd(&m, 0x10000)), (2, 0, 0x22), "INT 1Bh reads the new disk");
    assert_eq!(rd(&m, 0x55E) & 0x80, 0, "INT 1Bh is over");
}

/// A reset keeps the graphics VRAM, the start-up code clears it, as NEC's does: both
/// pages, all four planes. (MS-DOS shows the graphics before it clears them, and a
/// picture from before the reset was there.)
#[test]
fn the_graphics_vram_is_cleared_at_reset() {
    let mut m = machine();
    let gvram = m.w.mem.find("gvram").unwrap();
    m.run_for(SEC);
    m.w.mem.region_mut(gvram).fill(0xA5);
    m.reset();
    assert!(m.w.mem.region(gvram).iter().all(|&b| b == 0xA5), "the reset itself leaves it");
    m.run_for(SEC);
    assert_eq!(m.w.mem.region(gvram).len(), 0x40000);
    assert_eq!(m.w.mem.region(gvram).iter().filter(|&&b| b != 0).count(), 0);
}

/// The CRT mode (INT 18h 0Bh) has bit 6 clear, also with the cursor shown: 30BIOS
/// takes a 1 there for itself, already resident, and then leaves MS-DOS at 25 rows.
#[test]
fn int18_0b_keeps_bit_6_clear() {
    let src = "
        cpu 8086
        org 0
        xor ax, ax
        mov ds, ax
        mov ah, 11h
        int 18h
        mov ah, 0Bh
        int 18h
        mov [0600h], al
        mov byte [0601h], 1
    stop: hlt
        jmp stop
    ";
    let mut m = machine();
    m.insert_media("fdd0", fdi_2hd(&emu_asm::assemble(src).unwrap().bytes), "boot.fdi").unwrap();
    m.run_for(2 * SEC);
    assert_eq!((rd(&m, 0x600), rd(&m, 0x601)), (0x80, 1));
}

/// The graphic screen in 200-line mode (INT 18h 42h): `ch` 80h the upper half of
/// the VRAM, 40h the lower; each line shown on the even raster, the odd one blank.
#[test]
fn int18_42_shows_the_upper_or_lower_200_lines() {
    for (ch, from) in [(0x80u8, 0u32), (0x40, 16000)] {
        let src = format!(
            "
            cpu 8086
            org 0
            mov ah, 40h
            int 18h
            mov ah, 42h
            mov ch, {ch}
            int 18h
            mov ax, 0B800h          ; G plane: line 0 of the half
            mov es, ax
            mov byte [es:{l0}], 0FFh
            mov ax, 0A800h          ; B plane: line 1
            mov es, ax
            mov byte [es:{l1}], 0FFh
        stop: hlt
            jmp stop
            ",
            ch = ch,
            l0 = from,
            l1 = from + 80
        );
        let boot = emu_asm::assemble(&src).unwrap().bytes;
        let mut m = machine();
        m.insert_media("fdd0", fdi_2hd(&boot), "boot.fdi").unwrap();
        m.run_for(2 * SEC);
        let f = m.screen(0).unwrap();
        let px = |x: usize, y: usize| f.pixels[y * f.width as usize + x] & 0xFFFFFF;
        assert_eq!(px(0, 0) & 0x00FF00, 0x00FF00, "{:02X}: VRAM line 0 on raster 0", ch);
        assert_eq!(px(0, 1), 0, "{:02X}: raster 1 blank", ch);
        assert_eq!(px(0, 2) & 0x0000FF, 0x0000FF, "{:02X}: VRAM line 1 on raster 2", ch);
        assert_eq!(px(0, 4), 0, "{:02X}: raster 4 (line 2) empty", ch);
    }
}

/// Without any mode set, the graphics have 200 lines, each on an even raster with a
/// blank one after it, as NEC's start-up code leaves them: Ys only starts the GDC.
#[test]
fn the_graphics_start_with_200_lines() {
    let src = "
        cpu 8086
        org 0
        mov al, 0Dh
        out 0A2h, al
        mov ax, 0B800h          ; G plane: lines 0, 1 and 199
        mov es, ax
        mov byte [es:0], 0FFh
        mov byte [es:80], 0FFh
        mov byte [es:199 * 80], 0FFh
    stop: hlt
        jmp stop
    ";
    let mut m = machine();
    m.insert_media("fdd0", fdi_2hd(&emu_asm::assemble(src).unwrap().bytes), "boot.fdi").unwrap();
    m.run_for(2 * SEC);
    let f = m.screen(0).unwrap();
    let lit: Vec<usize> = (0..400).filter(|y| f.pixels[y * f.width as usize] & 0xFFFFFF != 0).collect();
    assert_eq!(lit, [0, 2, 398]);
}

/// Keys with GRPH, CTRL and SHIFT through INT 18h 00h, then the 20-line mode
/// (INT 18h 0Ah) and an unknown disk command (INT 1Bh).
#[test]
fn int18_keys_line_counter_and_an_unknown_disk_command() {
    let src = "
        cpu 8086
        org 0
        xor ax, ax
        mov es, ax
        mov di, 0600h
        mov cx, 6
    next:
        mov ah, 0
        int 18h
        stosw
        loop next
        mov ax, 0A01h           ; 20 lines a screen
        int 18h
        mov ax, 0B90h           ; command 0Bh: none
        int 1Bh
        pushf
        mov [es:0610h], ah
        pop ax
        mov [es:0612h], ax
    stop: hlt
        jmp stop
    ";
    let boot = emu_asm::assemble(src).unwrap().bytes;
    let mut m = machine();
    m.insert_media("fdd0", fdi_2hd(&boot), "boot.fdi").unwrap();
    m.run_for(1500 * MS);
    let id = m.device_id("video").unwrap();
    let lc = |m: &Machine| m.devs[id as usize].borrow().query("line_counter").unwrap();
    assert_eq!(lc(&m), 0x10_0F_00, "25 rows: PL 00h, BL 0Fh, CL 10h");
    let chord = |m: &mut Machine, held: Option<&str>, key: &str| {
        let h = held.map(|n| key_code(n).unwrap());
        if let Some(h) = h {
            m.key_event(h, true);
            m.run_for(60 * MS);
        }
        keys(m, &[key]);
        if let Some(h) = h {
            m.key_event(h, false);
            m.run_for(60 * MS);
        }
    };
    chord(&mut m, Some("AltLeft"), "KeyQ");
    chord(&mut m, Some("ControlLeft"), "Escape");
    chord(&mut m, Some("ShiftLeft"), "F1");
    chord(&mut m, Some("ControlLeft"), "F1");
    chord(&mut m, Some("AltLeft"), "F1"); // GRPH + f.1: no key data
    chord(&mut m, None, "F11");
    chord(&mut m, Some("ShiftLeft"), "F11");
    m.run_for(200 * MS);
    let got: Vec<u16> = (0..6).map(|i| word(&m, 0x600 + i * 2)).collect();
    assert_eq!(got, [0x109C, 0x001B, 0x8200, 0x9200, 0x5200, 0xC200], "{:04X?}", got);
    assert_eq!(lc(&m), 0x10_11_1E, "20 rows: PL 1Eh, BL 11h, CL 10h");
    assert_eq!(rd(&m, 0x610), 0x00, "an unknown disk command ends normally");
    assert_eq!(word(&m, 0x612) & 1, 0, "CF clear");
}

/// Folder of the MS-DOS images: $PC98_DISKS.
fn disks() -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os("PC98_DISKS")?);
    p.is_dir().then_some(p)
}

fn boot_dos(file: &str, secs: u64) -> Option<Machine> {
    let path = disks()?.join(file);
    let data = std::fs::read(&path).ok()?;
    let mut m = machine();
    if std::env::var_os("PC98_PROBE").is_some() {
        // the instruction history, and a stop at INT 1Eh (no ROM BASIC: something went wrong)
        m.set_debug_active(true);
        m.debug_mut().keep_history = true;
        m.debug_mut().add_bp(emu_core::Bp::exec(0xF8000 + bios_sym("int1e") as u32));
    }
    if let Some(bp) = std::env::var("PC98_BP").ok().and_then(|s| u32::from_str_radix(&s, 16).ok()) {
        m.set_debug_active(true);
        m.debug_mut().keep_history = true;
        let kind = if std::env::var_os("PC98_BPW").is_some() { emu_core::BpKind::Write } else { emu_core::BpKind::Exec };
        let mut b = emu_core::Bp::new(kind, 0, bp);
        b.pass = std::env::var("PC98_BPPASS").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
        b.len = std::env::var("PC98_BPLEN").ok().and_then(|s| u32::from_str_radix(&s, 16).ok()).unwrap_or(1);
        m.debug_mut().add_bp(b);
    }
    m.insert_media("fdd0", data, file).unwrap();
    for _ in 0..secs * 10 {
        m.run_for(100 * MS);
        if m.debug_stopped() {
            break;
        }
    }
    Some(m)
}

#[test]
fn ms_dos_5_and_3_3_start_their_install_commands() {
    for file in ["DOS5-1.fdi", "DOS33-1.fdi"] {
        let Some(m) = boot_dos(file, 20) else {
            eprintln!("skipped: {} not found", file);
            continue;
        };
        let s = screen(&m);
        assert!(s.iter().any(|l| l.contains("Copyright (C) NEC Corporation 1990")), "{}: {:#?}", file, s);
    }
}

/// Presses and releases host keys (W3C names) one after another.
fn keys(m: &mut Machine, names: &[&str]) {
    for n in names {
        let k = key_code(n).unwrap_or_else(|| panic!("{}", n));
        m.key_event(k, true);
        m.run_for(60 * MS);
        m.key_event(k, false);
        m.run_for(60 * MS);
    }
}

#[test]
fn ms_dos_5_takes_commands() {
    let Some(mut m) = boot_dos("DOS5WORK.fdi", 15) else {
        eprintln!("skipped: DOS5WORK.fdi not found");
        return;
    };
    keys(&mut m, &["Enter"]);
    m.run_for(2 * SEC);
    keys(&mut m, &["Enter"]);
    m.run_for(2 * SEC);
    keys(&mut m, &["KeyV", "KeyE", "KeyR", "Enter"]);
    m.run_for(2 * SEC);
    keys(&mut m, &["KeyD", "KeyI", "KeyR", "Enter"]);
    m.run_for(4 * SEC);
    let s = screen(&m);
    eprintln!("{}", s.join("
"));
    if let Some(p) = std::env::var_os("PC98_SHOT") {
        save_bmp(&m, &p.to_string_lossy());
    }
    // DIR's listing (the screen has scrolled past VER) and the prompt again
    assert!(s.iter().any(|l| l.starts_with("COMMAND  COM") || l.starts_with("SYS      EXE")), "{:#?}", s);
    assert!(s.iter().any(|l| l == "A>"), "{:#?}", s);
}

/// Writes the screen to a BMP file (for looking at a test by eye).
#[allow(dead_code)]
fn save_bmp(m: &Machine, path: &str) {
    let f = m.screen(0).unwrap();
    let (w, h) = (f.width as usize, f.height as usize);
    let mut d = vec![];
    let size = 54 + w * h * 4;
    d.extend_from_slice(b"BM");
    d.extend_from_slice(&(size as u32).to_le_bytes());
    d.extend_from_slice(&[0; 4]);
    d.extend_from_slice(&54u32.to_le_bytes());
    d.extend_from_slice(&40u32.to_le_bytes());
    d.extend_from_slice(&(w as i32).to_le_bytes());
    d.extend_from_slice(&(-(h as i32)).to_le_bytes());
    d.extend_from_slice(&1u16.to_le_bytes());
    d.extend_from_slice(&32u16.to_le_bytes());
    d.extend_from_slice(&[0; 24]);
    for p in &f.pixels {
        d.extend_from_slice(&p.to_le_bytes());
    }
    std::fs::write(path, d).unwrap();
}

fn bios_sym(name: &str) -> i64 {
    let src = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../machines/roms/pc98/bios.asm")).unwrap();
    emu_asm::assemble(&src).unwrap().symbols[name]
}

fn probe(m: &Machine) {
    let src = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../machines/roms/pc98/bios.asm")).unwrap();
    let a = emu_asm::assemble(&src).unwrap();
    let mut syms: Vec<_> = a.symbols.iter().filter(|(k, _)| !k.contains('.') ).map(|(k, v)| (*v, k.clone())).collect();
    syms.sort();
    let near = |ip: i64| syms.iter().rev().find(|(v, _)| *v <= ip).map(|(v, k)| format!("{}+{:X}", k, ip - v)).unwrap_or_default();
    let v = m.cpu_view(0).unwrap();
    eprintln!("pc {:X} {}", v.pc, near((v.pc & 0x7FFF) as i64));
    eprintln!("   bytes {}", (0..16).map(|i| format!("{:02X}", rd(m, v.pc + i))).collect::<Vec<_>>().join(" "));
    for i in m.disasm(0, v.pc.saturating_sub(0x18), 14) {
        eprintln!("  {:X} {} {}", i.addr, i.text, near((i.addr & 0x7FFF) as i64));
    }
    let st = m.debug_state("cpu").unwrap();
    let reg = |n: &str| u32::from_str_radix(st.split(&format!("{}=", n)).nth(1).unwrap().split(' ').next().unwrap(), 16).unwrap();
    let ss = reg("SS");
    let sp = reg("SP");
    for i in 0..16 {
        let a = ss * 16 + sp + i * 2;
        let w = word(m, a);
        eprint!("{:04X}{} ", w, if (0x0..0x8000).contains(&w) { format!("({})", near(w as i64)) } else { String::new() });
    }
    eprintln!();
    let hist = m.cpu_history(0);
    let keep = std::env::var("PC98_HIST").ok().and_then(|s| s.parse().ok()).unwrap_or(120);
    for h in hist.iter().skip(hist.len().saturating_sub(keep)) {
        let t = m.disasm(0, *h, 1).pop().map(|i| i.text).unwrap_or_default();
        eprintln!("{:X} {:24} {}", h, t, if *h >= 0xF8000 { near((*h & 0x7FFF) as i64) } else { String::new() });
    }
    eprintln!();
}

/// PC98_BOOT=<image> [PC98_SECS=n] [PC98_SHOT=x.bmp] [PC98_PROBE=1]: boot an image
/// and show the screen (for trying disks by hand). Also: PC98_BP=<hex address> stop
/// there (PC98_BPW=1 on a write instead, PC98_BPLEN=<hex> a range, PC98_BPPASS=n
/// after n hits), PC98_HIST=n instructions of history, PC98_DIS=<hex>,n a
/// disassembly, PC98_DEVS=a,b devices' states, PC98_GV=1 the graphic planes' use,
/// each page's colours and the analogue palette.
#[test]
fn boot_probe() {
    let Some(file) = std::env::var_os("PC98_BOOT") else { return };
    let secs = std::env::var("PC98_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(20);
    let Some(mut m) = boot_dos(&file.to_string_lossy(), secs) else {
        eprintln!("not found");
        return;
    };
    eprintln!("{}", screen(&m).join("\n"));
    eprintln!("{}", m.debug_state("cpu").unwrap_or_default());
    for d in std::env::var("PC98_DEVS").unwrap_or_default().split(',').filter(|d| !d.is_empty()) {
        eprintln!("{}: {}", d, m.debug_state(d).unwrap_or_default());
    }
    if std::env::var_os("PC98_GV").is_some() {
        for (n, base) in [("B", 0xA8000u32), ("R", 0xB0000), ("G", 0xB8000), ("I", 0xE0000)] {
            let nz = (0..0x8000).filter(|i| rd(&m, base + i) != 0).count();
            eprintln!("plane {} nonzero {}", n, nz);
        }
        // colour index histogram of each page, and the analogue palette
        let acc = m.io_read("io", 0xA6).unwrap_or(0);
        for page in 0..2u8 {
            m.io_write("io", 0xA6, page).unwrap();
            let mut h = [0usize; 16];
            for o in 0..0x8000u32 {
                let p = [rd(&m, 0xA8000 + o), rd(&m, 0xB0000 + o), rd(&m, 0xB8000 + o), rd(&m, 0xE0000 + o)];
                for b in 0..8 {
                    h[(0..4).fold(0, |c, k| c | (((p[k] >> b) & 1) as usize) << k)] += 1;
                }
            }
            eprintln!("page {} colours {:?}", page, h);
        }
        m.io_write("io", 0xA6, acc).unwrap();
        let pal: Vec<String> = (0..16u8)
            .map(|i| {
                m.io_write("io", 0xA8, i).unwrap();
                format!("{:X}{:X}{:X}", m.io_read("io", 0xAC).unwrap() & 15, m.io_read("io", 0xAA).unwrap() & 15, m.io_read("io", 0xAE).unwrap() & 15)
            })
            .collect();
        eprintln!("palette (RGB) {}", pal.join(" "));
    }
    if std::env::var_os("PC98_DUMP").is_some() {
        for y in 0..3 {
            let l: Vec<String> = (0..40).map(|x| format!("{:04X}", word(&m, 0xA0000 + (y * 80 + x) * 2))).collect();
            eprintln!("{}", l.join(" "));
        }
    }
    if let Some(p) = std::env::var_os("PC98_SHOT") {
        save_bmp(&m, &p.to_string_lossy());
    }
    if std::env::var_os("PC98_PROBE").is_some() {
        probe(&m);
    }
    if let Some((a, n)) = std::env::var("PC98_DIS").ok().and_then(|s| s.split_once(',').map(|(a, n)| (u32::from_str_radix(a, 16).unwrap(), n.parse().unwrap()))) {
        for i in m.disasm(0, a, n) {
            eprintln!("  {:X} {}", i.addr, i.text);
        }
    }
}

#[test]
fn the_rom_dump_disk_saves_the_roms_as_files() {
    let img = emu_modules::pc98_romdump_disk();
    assert_eq!(img.len(), 1_474_560);
    let before = emu_modules::pc98_romdump_files(&img);
    let names: Vec<&str> = before.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        ["README.TXT", "RESULT.TXT", "WORKAREA.BIN", "MEMSW.BIN", "BIOS.ROM", "SOUND.ROM", "FONT.ROM", "EXTROM.BIN", "BANK0.BIN", "BANK1.BIN", "BANK2.BIN",
         "BANK3.BIN", "BANK4.BIN", "BANK5.BIN", "BANK6.BIN", "BANK7.BIN"]
    );
    let mut m = machine();
    m.insert_media("fdd0", img, "romdump.img").unwrap();
    for _ in 0..60 {
        m.run_for(SEC);
        if screen_has(&m, "done.") {
            break;
        }
    }
    let s = screen(&m);
    eprintln!("{}", s.join("\n"));
    assert!(screen_has(&m, "done."), "{:#?}", s);
    let files = emu_modules::pc98_romdump_files(&m.save_media("fdd0").unwrap());
    let file = |n: &str| files.iter().find(|(f, _)| f == n).map(|(_, d)| d.clone()).unwrap();
    let bios = emu_modules::builtin_file("roms/pc98/bios.rom").unwrap();
    let b = file("BIOS.ROM");
    assert_eq!(b.len(), 0x18000);
    let basic = emu_modules::builtin_file("roms/pc98/basic.rom").unwrap();
    assert_eq!(&b[..basic.len()], basic, "ROM BASIC's entries (basic.asm)");
    assert!(b[basic.len()..0x10000].iter().all(|&x| x == 0xFF), "no N88-BASIC in the compat machine");
    assert_eq!(&b[0x10000..], bios);
    let font = file("FONT.ROM");
    let real = emu_modules::builtin_file("roms/pc98/FONT.ROM").unwrap();
    assert_eq!(&font[0x800..0x1800], &real[0x800..0x1800], "ANK 8x16");
    assert_eq!(&font[0x1800..], &real[0x1800..], "the 16x16 characters");
    let work = file("WORKAREA.BIN");
    assert_eq!(&work[0x18 * 4 + 2..0x18 * 4 + 4], &[0x00, 0xF8], "INT 18h in the vectors");
    assert_eq!(work[0x584], 0x30, "booted from a 1.44MB disk in drive 0");
    let result = String::from_utf8_lossy(&file("RESULT.TXT")).to_string();
    eprintln!("{}", result.trim_end());
    assert!(result.contains("BIOS.ROM     E8000 OK"), "{}", result);
    assert!(result.contains("skipped: no 386"), "{}", result);
    assert!(!result.contains("ERROR"), "{}", result);
}

/// PC98_SURVEY=1 [PC98_SURVEY_ONLY=substring] [PC98_SECS=n] [PC98_SHOTS=dir]
/// [PC98_VERBOSE=1: each INT 1Bh call and INT 18h 40h-4Ah] [PC98_IOW=<hex port>:
/// writes to it and the 7 after]: boot
/// every FDI / D88 in $PC98_DISKS and list the BIOS calls each makes (INT 18h /
/// 1Bh / 1Ch by AH) and where it ends up (for finding what the BIOS lacks).
#[test]
fn survey() {
    if std::env::var_os("PC98_SURVEY").is_none() {
        return;
    }
    let Some(dir) = disks() else { return };
    let only = std::env::var("PC98_SURVEY_ONLY").ok();
    let secs: u64 = std::env::var("PC98_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(30);
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("fdi") || e.eq_ignore_ascii_case("d88")))
        .collect();
    files.sort();
    let entries: Vec<(&str, i64)> = ["int18", "int1b", "int1c", "int1e", "int19", "int1a"].iter().map(|n| (*n, bios_sym(n))).collect();
    for f in files {
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        if only.as_ref().is_some_and(|o| !name.contains(o.as_str())) {
            continue;
        }
        let mut m = machine();
        m.set_debug_active(true);
        for (_, a) in &entries {
            m.debug_mut().add_bp(emu_core::Bp::exec(0xF8000 + *a as u32));
        }
        let verbose = std::env::var_os("PC98_VERBOSE").is_some();
        let ret1b = 0xF8000 + bios_sym("int1b.pop") as u32;
        let entry1b = 0xF8000 + bios_sym("int1b") as u32;
        if verbose {
            m.debug_mut().add_bp(emu_core::Bp::exec(ret1b));
        }
        let iow = std::env::var("PC98_IOW").ok().and_then(|s| u32::from_str_radix(&s, 16).ok());
        if let Some(p) = iow {
            let mut b = emu_core::Bp::new(emu_core::BpKind::IoWrite, 0, p);
            b.len = 8;
            m.debug_mut().add_bp(b);
        }
        let mut empty = emu_core::Bp::exec(0xE8000);
        empty.len = 0x10000;
        m.debug_mut().add_bp(empty);
        if let Err(e) = m.insert_media("fdd0", std::fs::read(&f).unwrap(), &name) {
            eprintln!("== {}: {}", name, e);
            continue;
        }
        let end = m.now() + secs * SEC;
        let mut calls: std::collections::BTreeMap<String, u32> = Default::default();
        let mut note = String::new();
        let mut hits = 0u32;
        while m.now() < end {
            m.run_for(end - m.now());
            if !m.debug_stopped() {
                break;
            }
            let v = m.cpu_view(0).unwrap();
            let st = m.debug_state("cpu").unwrap();
            let reg = |n: &str| u32::from_str_radix(st.split(&format!("{}=", n)).nth(1).unwrap().split(' ').next().unwrap(), 16).unwrap();
            let ax = reg("AX");
            let pc = v.pc;
            if verbose && (pc == ret1b || pc == entry1b) {
                eprintln!("   {} {}", if pc == ret1b { "  ->" } else { "1Bh" }, st.split(" SP=").next().unwrap_or(""));
                if pc == ret1b {
                    hits += 1;
                    m.debug_resume();
                    continue;
                }
                let ss = reg("SS");
                let sp = reg("SP");
                eprintln!("       from {:04X}:{:04X} ES={:04X} BP={:04X}", word(&m, ss * 16 + sp + 2), word(&m, ss * 16 + sp), reg("ES"), reg("BP"));
            }
            if let Some(p) = iow {
                if !entries.iter().any(|(_, a)| 0xF8000 + *a as u32 == pc) && !(0xE8000..0xF8000).contains(&pc) {
                    eprintln!("   io {:X} AL={:02X} DX={:04X} at {:X}", p, ax & 0xFF, reg("DX"), pc);
                    hits += 1;
                    m.debug_resume();
                    continue;
                }
            }
            match entries.iter().find(|(_, a)| 0xF8000 + *a as u32 == pc) {
                Some((n, _)) => {
                    if verbose && *n == "int18" && ax >> 8 >= 0x40 {
                        eprintln!("   int18 {:02X} CX={:04X} BX={:04X} DX={:04X} t={}ms", ax >> 8, reg("CX"), reg("BX"), reg("DX"), m.now() / MS);
                    }
                    let k = if *n == "int1b" { format!("{} {:02X} AL={:02X}", n, ax >> 8, ax & 0xF0) } else { format!("{} {:02X}", n, ax >> 8) };
                    *calls.entry(k).or_default() += 1;
                    if *n == "int1e" {
                        note = "ROM BASIC (INT 1Eh)".into();
                        break;
                    }
                }
                None => {
                    // the caller: the stack's top
                    let ss = reg("SS");
                    let sp = reg("SP");
                    note = format!("ran into the empty ROM at {:X} (stack {:04X} {:04X} {:04X})", pc, word(&m, ss * 16 + sp), word(&m, ss * 16 + sp + 2), word(&m, ss * 16 + sp + 4));
                    break;
                }
            }
            hits += 1;
            if hits > 300_000 {
                note = "too many calls".into();
                break;
            }
            m.debug_resume();
        }
        let v = m.cpu_view(0).unwrap();
        eprintln!("== {} pc={:X} {}", name, v.pc, note);
        let mut line = String::new();
        for (k, n) in &calls {
            line += &format!("[{} x{}] ", k, n);
        }
        eprintln!("   {}", line);
        for l in screen(&m).iter().filter(|l| !l.trim().is_empty()).take(6) {
            eprintln!("   | {}", l);
        }
        if let Some(d) = std::env::var_os("PC98_SHOTS") {
            let stem: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
            save_bmp(&m, &PathBuf::from(d).join(format!("{}.bmp", stem)).to_string_lossy());
        }
    }
}

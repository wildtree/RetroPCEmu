//! PC-9801VM2-COMPAT's hard disks: the PC-9801-27 SASI interface (crates/emu-pc98
//! sasi.rs) and the compatible BIOS's INT 1Bh for DA 80h / 00h (bios.asm).
//!
//! The INT 1Bh and boot tests make their own disks and always run. The MS-DOS tests
//! use 40MB SASI images (Anex86 HDI: DOS5.hdi, DOS33.hdi) and install disks from the
//! folder $PC98_DISKS names; they are skipped when it is not set or a file is not
//! there. The images are read into memory: the files are never written.

use emu_modules::emu_core::{self, key_code, FileSystem, Machine, MediaCmd, StdFs, MS, SEC};
use std::path::PathBuf;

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

fn screen(m: &Machine) -> Vec<String> {
    (0..25)
        .map(|y| {
            (0..80)
                .map(|x| match word(m, 0xA0000 + (y * 80 + x) * 2) {
                    c @ 0x20..=0x7E => c as u8 as char,
                    0 => ' ',
                    _ => '?',
                })
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect()
}

/// A 2HD FDI image with `boot` in cylinder 0 head 0 sector 1.
fn fdi_2hd(boot: &[u8]) -> Vec<u8> {
    let len = 77 * 2 * 8 * 1024;
    let mut d = vec![0u8; 0x1000 + len];
    for (o, v) in [(4, 0x90u32), (8, 0x1000), (0x0C, len as u32), (0x10, 1024), (0x14, 8), (0x18, 2), (0x1C, 77)] {
        d[o..o + 4].copy_from_slice(&v.to_le_bytes());
    }
    d[0x1000..0x1000 + boot.len()].copy_from_slice(boot);
    d
}

fn asm(src: &str) -> Vec<u8> {
    emu_asm::assemble(src).unwrap().bytes
}

/// Boots a floppy whose program calls INT 1Bh and leaves its results at 0000:0600h
/// (AX and FLAGS after each call), then sets 0000:05FEh to 1.
fn run_program(m: &mut Machine, body: &str) {
    let src = format!(
        "
        cpu 8086
        org 0
        jmp start
    save:                       ; AX and the flags to 0000:[05FCh], 4 bytes on
        push    ds
        push    bx
        push    ax
        pushf
        xor     bx, bx
        mov     ds, bx
        mov     bx, [05FCh]
        mov     [bx], ax
        pop     ax
        mov     [bx+2], ax
        add     word [05FCh], 4
        pop     ax
        pop     bx
        pop     ds
        ret
    start:
        xor     ax, ax
        mov     ds, ax
        mov     word [05FCh], 0600h
        {}
        xor     ax, ax
        mov     ds, ax
        mov     byte [05FEh], 1
    stop: hlt
        jmp stop
    ",
        body
    );
    m.insert_media("fdd0", fdi_2hd(&asm(&src)), "prog.fdi").unwrap();
    for _ in 0..40 {
        m.run_for(100 * MS);
        if rd(m, 0x5FE) == 1 {
            return;
        }
    }
    panic!("the program did not finish: {:#?}", screen(m));
}

/// (AX, CF) of call n.
fn result(m: &Machine, n: u32) -> (u16, bool) {
    (word(m, 0x600 + n * 4), word(m, 0x602 + n * 4) & 1 != 0)
}

#[test]
fn a_new_disk_is_seen_by_the_bios() {
    let mut m = machine();
    assert_eq!(m.media_blank_sizes("hdd0"), vec![5, 10, 20, 40]);
    m.media_command("hdd0", MediaCmd::NewHardDisk(20)).unwrap();
    m.reset();
    m.run_for(1000 * MS);
    assert_eq!(word(&m, 0x55C) & 0x0300, 0x0100, "DISK_EQUIP: drive #1 only");
}

#[test]
fn int1b_reads_writes_and_senses_a_hard_disk() {
    let mut m = machine();
    m.media_command("hdd0", MediaCmd::NewHardDisk(20)).unwrap();
    m.reset();
    // 2000h: 512 bytes of a pattern; written to cylinder 1 head 2 sector 3 and the
    // next, read back to 3000h by the relative address (1 * 8 + 2) * 33 + 3 = 333,
    // and verified
    run_program(
        &mut m,
        "
        mov     ax, 8480h           ; new sense, drive #1: BX CX DX to 0700h
        int     1Bh
        call    save
        mov     [0700h], bx
        mov     [0702h], cx
        mov     [0704h], dx
        mov     ax, 0481h           ; drive #2: none
        int     1Bh
        call    save
        mov     ax, 0
        mov     es, ax
        mov     di, 2000h
        mov     cx, 512
    fill:
        mov     ax, cx
        stosb
        loop    fill
        mov     ax, 0580h           ; write 512 bytes at C1 H2 S3
        mov     bx, 512
        mov     cx, 1
        mov     dx, 0203h
        mov     bp, 2000h
        int     1Bh
        call    save
        mov     ax, 0600h           ; read them by DA 00h: sector 333
        mov     bx, 512
        mov     cx, 333
        mov     dx, 0
        mov     bp, 3000h
        int     1Bh
        call    save
        mov     ax, 0180h           ; verify
        mov     bx, 512
        mov     cx, 1
        mov     dx, 0203h
        int     1Bh
        call    save
        mov     ax, 0680h           ; read past the end: cylinder 310
        mov     bx, 256
        mov     cx, 310
        mov     dx, 0
        mov     bp, 3000h
        int     1Bh
        call    save
        mov     ax, 0680h           ; 100 bytes: the rest of the sector is dropped
        mov     bx, 100
        mov     cx, 1
        mov     dx, 0203h
        mov     bp, 4000h
        int     1Bh
        call    save
        mov     ax, 0380h           ; initialize
        int     1Bh
        call    save
        mov     ax, 0D80h           ; format the track C1 H3: sector 366 E5h
        mov     bx, 0
        mov     cx, 1
        mov     dx, 0300h
        int     1Bh
        call    save
        mov     ax, 0180h           ; verify the last sector, and past it
        mov     bx, 256
        mov     cx, 309
        mov     dx, 0720h
        int     1Bh
        call    save
        mov     ax, 0180h
        mov     bx, 512
        mov     cx, 309
        mov     dx, 0720h
        int     1Bh
        call    save
        ",
    );
    assert_eq!(result(&m, 0), (0x0380, false), "sense: 20MB (AL kept)");
    assert_eq!((word(&m, 0x700), word(&m, 0x702), word(&m, 0x704)), (256, 310, 0x0821), "84h: 256 bytes, 310 cylinders, 8 heads, 33 sectors");
    assert_eq!(result(&m, 1), (0x6081, true), "drive #2 is not ready");
    assert_eq!(result(&m, 2).1, false, "write: {:04X?}", result(&m, 2));
    assert_eq!(result(&m, 3).1, false, "read: {:04X?}", result(&m, 3));
    let a: Vec<u8> = (0..512).map(|i| rd(&m, 0x2000 + i)).collect();
    let b: Vec<u8> = (0..512).map(|i| rd(&m, 0x3000 + i)).collect();
    assert_eq!(a, b, "read back");
    assert_eq!(a[0], 0x00, "the pattern (512 & FFh)");
    assert_eq!(result(&m, 4), (0x0080, false), "verify");
    assert_eq!(result(&m, 5).1, true, "past the end: {:04X?}", result(&m, 5));
    assert_eq!(result(&m, 6).1, false, "100 bytes: {:04X?}", result(&m, 6));
    assert_eq!(rd(&m, 0x4000 + 99), a[99], "{:02X?}", (92..104).map(|i| rd(&m, 0x4000 + i)).collect::<Vec<_>>());
    assert_eq!(rd(&m, 0x4000 + 100), 0, "nothing past 100 bytes");
    assert_eq!(result(&m, 7), (0x0080, false), "initialize");
    assert_eq!(result(&m, 8), (0x0080, false), "format a track");
    assert_eq!(result(&m, 9), (0x0080, false), "verify the last sector");
    assert_eq!(result(&m, 10).1, true, "verify past the end: {:04X?}", result(&m, 10));
    // the disk itself: sector 333
    let img = m.save_media("hdd0").unwrap();
    let hdr = 4096;
    assert_eq!(&img[hdr + 333 * 256..hdr + 335 * 256], &a[..], "the image holds the sectors");
    assert!(img[hdr + 330 * 256..hdr + 333 * 256].iter().all(|&v| v == 0), "the track before: not formatted");
    assert!(img[hdr + 363 * 256..hdr + 396 * 256].iter().all(|&v| v == 0xE5), "C1 H3: formatted");
    assert_eq!(img[hdr + 396 * 256], 0, "the next track: not formatted");
    assert!(m.media_status("hdd0").unwrap().modified);
}

/// Boot code for the hard disk: "HD" at the screen's top-left.
fn hd_boot() -> Vec<u8> {
    asm("
        cpu 8086
        org 0
        jmp short go
        nop
    go: mov ax, 0A000h
        mov es, ax
        mov word [es:0], 'H'
        mov word [es:2], 'D'
    stop: hlt
        jmp stop
    ")
}

#[test]
fn boots_from_the_hard_disk_when_no_floppy_boots() {
    let mut m = machine();
    m.media_command("hdd0", MediaCmd::NewHardDisk(10)).unwrap();
    // an unformatted disk does not boot
    m.reset();
    m.run_for(1500 * MS);
    assert!(screen(&m).iter().any(|l| l.contains("Insert a system disk")), "{:#?}", screen(&m));
    // with boot code in sector 0 it does
    let mut img = m.save_media("hdd0").unwrap();
    let code = hd_boot();
    img[4096..4096 + code.len()].copy_from_slice(&code);
    m.insert_media("hdd0", img, "boot.hdi").unwrap();
    m.reset();
    m.run_for(1500 * MS);
    let s = screen(&m);
    assert_eq!(&s[0][..2], "HD", "{:#?}", s);
    assert_eq!(rd(&m, 0x584), 0x80, "DISK_BOOT");
}

#[test]
fn the_board_can_be_taken_out() {
    let mut m = machine();
    m.media_command("hdd0", MediaCmd::NewHardDisk(10)).unwrap();
    m.set_switch("hdd_board", 0).unwrap();
    m.reset();
    m.run_for(1000 * MS);
    assert_eq!(word(&m, 0x55C) & 0x0300, 0, "DISK_EQUIP: no hard disks");
}

// ------------------------------------------------------------------ MS-DOS

fn disks() -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os("PC98_DISKS")?);
    p.is_dir().then_some(p)
}

fn file(name: &str) -> Option<Vec<u8>> {
    std::fs::read(disks()?.join(name)).ok()
}

fn keys(m: &mut Machine, names: &[&str]) {
    for n in names {
        let k = key_code(n).unwrap_or_else(|| panic!("{}", n));
        m.key_event(k, true);
        m.run_for(60 * MS);
        m.key_event(k, false);
        m.run_for(60 * MS);
    }
}

/// Types letters, digits, spaces, '.', ':', '\', '>' (the PC-98 layout) and Enter.
fn type_line(m: &mut Machine, s: &str) {
    for c in s.chars() {
        let (k, shift) = match c {
            'A'..='Z' => (format!("Key{}", c), false),
            'a'..='z' => (format!("Key{}", c.to_ascii_uppercase()), false),
            '0'..='9' => (format!("Digit{}", c), false),
            ' ' => ("Space".to_string(), false),
            '.' => ("Period".to_string(), false),
            ':' => ("Quote".to_string(), false),
            '\\' => ("IntlYen".to_string(), false),
            '>' => ("Period".to_string(), true),
            _ => panic!("{:?}", c),
        };
        let sh = key_code("ShiftLeft").unwrap();
        if shift {
            m.key_event(sh, true);
        }
        keys(m, &[&k]);
        if shift {
            m.key_event(sh, false);
        }
    }
    keys(m, &["Enter"]);
}

fn wait_for(m: &mut Machine, secs: u64, what: impl Fn(&[String]) -> bool) -> bool {
    for _ in 0..secs * 10 {
        m.run_for(100 * MS);
        if what(&screen(m)) {
            return true;
        }
    }
    false
}

#[test]
fn ms_dos_boots_from_a_hard_disk_and_writes_to_it() {
    for name in ["DOS5.hdi", "DOS33.hdi"] {
        let Some(img) = file(name) else {
            eprintln!("skipped: {} not found ($PC98_DISKS)", name);
            continue;
        };
        let mut m = machine();
        m.insert_media("hdd0", img, name).unwrap();
        m.reset();
        let ok = wait_for(&mut m, 30, |s| s.iter().any(|l| l.ends_with('>')));
        let s = screen(&m);
        eprintln!("{}:\n{}", name, s.join("\n"));
        assert!(ok, "{}: no prompt: {:#?}", name, s);
        assert_eq!(rd(&m, 0x584), 0x80, "{}: DISK_BOOT", name);
        // a file written to the hard disk and found again
        type_line(&mut m, "VER > HDTEST.TXT");
        m.run_for(2 * SEC);
        type_line(&mut m, "DIR HDTEST.TXT");
        let found = wait_for(&mut m, 10, |s| s.iter().any(|l| l.starts_with("HDTEST   TXT")));
        assert!(found, "{}: {:#?}", name, screen(&m));
        assert!(m.media_status("hdd0").unwrap().modified, "{}: the image changed", name);
    }
}

/// Runs `steps`: "#Key,Key" presses keys, "@n" waits n seconds, anything else is
/// typed (with Enter); 3 seconds after each.
fn script(m: &mut Machine, steps: &[&str]) {
    for s in steps {
        if let Some(w) = s.strip_prefix('@') {
            m.run_for(w.parse::<u64>().unwrap() * SEC);
        } else if let Some(k) = s.strip_prefix('#') {
            keys(m, &k.split(',').collect::<Vec<_>>());
        } else {
            type_line(m, s);
        }
        m.run_for(3 * SEC);
    }
}

#[test]
fn ms_dos_5_formats_a_new_hard_disk_that_then_boots() {
    let Some(img) = file("DOS5.hdi") else {
        eprintln!("skipped: DOS5.hdi not found ($PC98_DISKS)");
        return;
    };
    let mut m = machine();
    m.insert_media("hdd0", img, "DOS5.hdi").unwrap();
    m.media_command("hdd1", MediaCmd::NewHardDisk(20)).unwrap();
    m.reset();
    m.run_for(3 * SEC);
    // with two drives the IPL shows its menu: Enter boots the first partition. Then
    // FORMAT: fixed disk, unit 2, initialize (extended format, yes), allocate 20MB
    // from cylinder 1 with the system, no label, run, yes; a key, ESC (FORMAT ends).
    script(
        &mut m,
        &["#Enter", "@15", "FORMAT", "#ArrowDown", "#Enter", "#ArrowUp,ArrowUp,Enter", "#ArrowRight,Enter", "#Enter", "#Enter", "#Enter", "@20", "#Space", "#ArrowDown,Enter", "20", "#Enter", "#Enter", "#Enter", "#Enter", "@30", "#Space", "#Escape"],
    );
    let new = m.save_media("hdd1").unwrap();
    // the new disk alone boots MS-DOS (which asks for the date: no AUTOEXEC.BAT)
    let mut m = machine();
    m.insert_media("hdd0", new, "new.hdi").unwrap();
    m.reset();
    let ok = wait_for(&mut m, 30, |s| s.iter().any(|l| l.contains("Copyright (C) 1981,1992 Microsoft Corp.")));
    m.run_for(2 * SEC);
    assert!(ok, "{:#?}", screen(&m));
    assert_eq!(rd(&m, 0x584), 0x80, "DISK_BOOT");
}

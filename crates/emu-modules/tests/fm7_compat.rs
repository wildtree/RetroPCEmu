//! The FM-7-COMPAT machine and its built-in replacement ROMs (machines/roms/fm7):
//! they need no ROM files, so these always run.

use emu_modules::emu_core::{self, key_code, FileSystem, Machine, MediaCmd, StdFs, MS, SEC};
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
    let mut m = emu_core::build("fm7_compat.toml", &fs, &emu_modules::registry()).expect("machine builds");
    m.reset();
    m
}

/// A D88 image of a 2D disk with only track 0 side 0: 16 sectors of 256 bytes,
/// sector 1 holding `boot`.
fn boot_disk(boot: &[u8]) -> Vec<u8> {
    disk(&[(1, boot)])
}

/// A D88 image of a 2D disk with only track 0 side 0: 16 sectors of 256 bytes,
/// with the data given for some of them.
fn disk(sectors: &[(u8, &[u8])]) -> Vec<u8> {
    let mut tr = vec![];
    for r in 1..=16u8 {
        let mut h = [0u8; 16];
        h[2] = r;
        h[3] = 1;
        h[4..6].copy_from_slice(&16u16.to_le_bytes());
        h[0x0E..0x10].copy_from_slice(&256u16.to_le_bytes());
        tr.extend_from_slice(&h);
        let mut data = vec![0u8; 256];
        if let Some((_, d)) = sectors.iter().find(|(n, _)| *n == r) {
            data[..d.len()].copy_from_slice(d);
        }
        tr.extend_from_slice(&data);
    }
    let mut out = vec![0u8; 0x2B0];
    out[0x20..0x24].copy_from_slice(&0x2B0u32.to_le_bytes());
    out.extend_from_slice(&tr);
    let size = out.len() as u32;
    out[0x1C..0x20].copy_from_slice(&size.to_le_bytes());
    out
}

/// The boot sector: LDA #$5A / STA $2000 / BRA *
const BOOT: &[u8] = &[0x86, 0x5A, 0xB7, 0x20, 0x00, 0x20, 0xFE];

fn pc(m: &Machine) -> u32 {
    m.cpu_view(0).unwrap().pc
}

#[test]
fn the_roms_are_built_in() {
    for f in ["boot_bas.rom", "boot_dos.rom"] {
        let d = emu_modules::builtin_file(&format!("roms/fm7/{}", f)).unwrap();
        assert_eq!(d.len(), 512, "{}", f);
        // the reset vector points into the ROM
        assert_eq!(&d[0x1FE..], &[0xFE, 0x00], "{}", f);
    }
    // the ROM files fm7_roms writes: the sizes fm7.toml expects
    let sizes: Vec<_> = emu_modules::fm7_compat_roms().iter().map(|(f, d)| (*f, d.len())).collect();
    assert_eq!(
        sizes,
        [("boot_bas.rom", 512), ("boot_dos.rom", 512), ("fbasic30.rom", 31744), ("subsys_c.rom", 10240), ("KANJI.ROM", 131072)]
    );
}

/// The kanji ROM card through FD20h-FD23h: the 12-bit character number of the
/// system specification's code table, then the 4-bit row.
#[test]
fn the_kanji_rom_is_in_the_documented_layout() {
    let mut m = machine();
    m.run_for(10 * MS);
    let mut glyph = |n: u16| -> Vec<u16> {
        (0..16)
            .map(|r| {
                let a = n << 4 | r;
                m.mem_write("main", 0xFD20, (a >> 8) as u8).unwrap();
                m.mem_write("main", 0xFD21, a as u8).unwrap();
                u16::from_be_bytes([m.mem_read("main", 0xFD22).unwrap(), m.mem_read("main", 0xFD23).unwrap()])
            })
            .collect()
    };
    let dots = |g: &[u16]| g.iter().map(|r| r.count_ones()).sum::<u32>();
    // number 0 is the space; row 0 holds nothing else. JIS 2122h (an ideographic
    // comma: a few dots) is row 1, column 2
    assert!((0..32).all(|n| dots(&glyph(n)) == 0));
    assert!((1..20).contains(&dots(&glyph(32 + 2))));
    // 2330h "0" .. 2339h "9" at row 3, columns 16-25; 2341h "A" at 200h + row 3, column 1;
    // 2361h "a" at 100h + row 3, column 1
    let one = glyph(3 * 32 + 17);
    assert!(one.iter().all(|r| r.count_ones() <= 4) && dots(&one) >= 8, "1: {:04X?}", one);
    let (a_up, a_low) = (glyph(0x200 + 3 * 32 + 1), glyph(0x100 + 3 * 32 + 1));
    assert!(dots(&a_up) > 8 && dots(&a_low) > 8 && a_up != a_low, "A and a");
    // kanji: 3021h (the first) at 400h + 1, 4F53h (the last of level 1) at 0C00h + 15 * 32 + 19
    assert!(dots(&glyph(0x401)) > 30);
    assert!(dots(&glyph(0xC00 + 15 * 32 + 19)) > 30);
    assert_eq!(dots(&glyph(0xC00 + 15 * 32 + 20)), 0, "after the last kanji");
    // the second half of block 1 is not used
    assert!((0x300..0x400).all(|n| dots(&glyph(n)) == 0));
}

#[test]
fn without_a_disk_basic_mode_cold_starts_the_rom_basic() {
    let mut m = machine();
    m.run_for(2 * SEC);
    let t = text(&m);
    assert!(t.contains("Fake-BASIC") && t.contains("Bytes Free") && t.contains("Ready"), "{}", t);
    // interrupts nobody uses land on an RTI
    let v = u16::from_be_bytes([m.peek("main", 0xFFFA).unwrap(), m.peek("main", 0xFFFB).unwrap()]);
    assert_eq!(m.peek("main", v as u32), Some(0x3B));
}

#[test]
fn break_held_at_reset_is_a_hot_start() {
    let mut m = basic();
    m.key_event(key_code("Pause").unwrap(), true);
    m.reset();
    m.run_for(50 * MS);
    m.key_event(key_code("Pause").unwrap(), false);
    m.run_for(SEC);
    // "Ready" on a cleared screen, without the banner
    let t = text(&m);
    assert!(!t.contains("Bytes Free") && t.contains("Ready"), "{}", t);
}

/// The same with the user's reset: BREAK really held still counts, one that was only
/// left down does not.
#[test]
fn a_reset_forgets_a_break_that_is_not_held() {
    let brk = key_code("Pause").unwrap();
    for held in [vec![brk], vec![]] {
        let mut m = basic();
        m.key_event(brk, true);
        m.reset_keys(&held);
        m.run_for(50 * MS);
        m.key_event(brk, false);
        m.run_for(SEC);
        assert_eq!(text(&m).contains("Bytes Free"), held.is_empty(), "{}", text(&m));
    }
}

#[test]
fn boots_sector_1_into_0100h_in_basic_mode() {
    let mut m = machine();
    m.insert_media("fdd0", boot_disk(BOOT), "boot.d77").unwrap();
    m.reset();
    m.run_for(2 * SEC);
    assert_eq!(m.peek("main", 0x2000), Some(0x5A), "boot sector did not run");
    assert_eq!(pc(&m), 0x0105);
    assert_eq!(m.signal_value("basic_rom"), Some(1));
}

#[test]
fn dos_mode_boots_into_0300h_with_the_rom_off_and_waits_for_a_disk() {
    let mut m = machine();
    m.set_switch("dos", 1).unwrap();
    m.reset();
    m.run_for(SEC);
    // no disk: still trying, in the boot ROM
    assert!((0xFE00..0xFFE0).contains(&pc(&m)), "main CPU at {:04X}", pc(&m));
    m.insert_media("fdd0", boot_disk(BOOT), "boot.d77").unwrap();
    m.run_for(2 * SEC);
    assert_eq!(m.peek("main", 0x2000), Some(0x5A), "boot sector did not run");
    assert_eq!(pc(&m), 0x0305);
    assert_eq!(m.signal_value("basic_rom"), Some(0));
}

/// The disk routines boot programs call in the boot ROM (FE02h restore, FE05h /
/// FE08h write or read a sector), with X pointing at an RCB, whatever DP is.
#[test]
fn boot_programs_can_read_and_write_sectors_through_the_boot_rom() {
    let prog = emu_asm::assemble(
        "        cpu 6809
        org 0100h
        lda #12h                ; the routines must not depend on DP
        tfr a,dp
        ldx #rd2
        jsr 0FE08h              ; sector 2 -> 3000h
        sta 2001h
        ldx #wr3
        jsr 0FE05h              ; this program -> sector 3
        sta 2002h
        ldx #rst
        jsr 0FE02h
        sta 2003h
        ldx #rd3
        jsr 0FE08h              ; sector 3 -> 3100h
        sta 2004h
        ldx #rdt1
        jsr 0FE08h              ; track 1 is not on the disk
        sta 2005h
        tfr cc,b
        stb 2006h
        ldx #rdd1
        jsr 0FE08h              ; drive 1 has no disk
        sta 2007h
        lda rdd1+1
        sta 2008h
        lda #5Ah
        sta 2000h
done:   bra done
rd2:    fcb 10, 0
        fdb 3000h
        fcb 0, 2, 0, 0
wr3:    fcb 9, 0
        fdb 0100h
        fcb 0, 3, 0, 0
rst:    fcb 8, 0, 0, 0, 0, 0, 0, 0
rd3:    fcb 10, 0
        fdb 3100h
        fcb 0, 3, 0, 0
rdt1:   fcb 10, 0
        fdb 3200h
        fcb 1, 1, 0, 0
rdd1:   fcb 10, 0
        fdb 3200h
        fcb 0, 1, 0, 1
",
    )
    .expect("boot program assembles");
    let pattern: Vec<u8> = (0..=255u8).collect();
    let mut m = machine();
    m.insert_media("fdd0", disk(&[(1, &prog.bytes), (2, &pattern)]), "rw.d77").unwrap();
    m.reset();
    m.run_for(3 * SEC);
    assert_eq!(m.peek("main", 0x2000), Some(0x5A), "the program did not finish: main CPU at {:04X}", pc(&m));
    let read = |m: &Machine, a: u32, n: u32| (a..a + n).map(|a| m.peek("main", a).unwrap()).collect::<Vec<u8>>();
    assert_eq!(read(&m, 0x2001, 4), [0, 0, 0, 0], "read, write, restore, read back");
    assert_eq!(read(&m, 0x3000, 256), pattern);
    // written before the later requests put their status in the program's RCBs
    let mut sector3 = prog.bytes.clone();
    sector3.resize(256, 0);
    assert_eq!(read(&m, 0x3100, 256), sector3, "the written sector reads back");
    assert_eq!(m.peek("main", 0x2005), Some(0x0C), "record not found on track 1");
    assert_eq!(m.peek("main", 0x2006).unwrap() & 1, 1, "carry set on an error");
    assert_eq!(read(&m, 0x2007, 2), [0x0A, 0x0A], "drive 1 not ready, also in the RCB");
}

/// A seek across the disk at the boot ROM's slowest steps takes over a second: the
/// read waits for it (and gets that cylinder's sector, not the one under the head)
#[test]
fn the_boot_rom_waits_for_a_long_seek() {
    let prog = emu_asm::assemble(
        "        cpu 6809
        org 0100h
        ldx #far
        jsr 0FE08h
        sta 2001h
        ldx #near
        jsr 0FE08h
        sta 2002h
        lda #5Ah
        sta 2000h
done:   bra done
far:    fcb 10, 0
        fdb 3000h
        fcb 39, 9, 1, 0
near:   fcb 10, 0
        fdb 3100h
        fcb 1, 2, 0, 0
",
    )
    .expect("boot program assembles");
    // 40 cylinders, 2 sides: each sector starts with its C, H, R
    let mut out = vec![0u8; 0x2B0];
    for t in 0..80u8 {
        let at = out.len() as u32;
        out[0x20 + 4 * t as usize..0x24 + 4 * t as usize].copy_from_slice(&at.to_le_bytes());
        for r in 1..=16u8 {
            let mut h = [0u8; 16];
            h[..4].copy_from_slice(&[t / 2, t & 1, r, 1]);
            h[4..6].copy_from_slice(&16u16.to_le_bytes());
            h[0x0E..0x10].copy_from_slice(&256u16.to_le_bytes());
            out.extend_from_slice(&h);
            let mut data = vec![0u8; 256];
            if t == 0 && r == 1 {
                data[..prog.bytes.len()].copy_from_slice(&prog.bytes);
            } else {
                data[..3].copy_from_slice(&[t / 2, t & 1, r]);
            }
            out.extend_from_slice(&data);
        }
    }
    let size = out.len() as u32;
    out[0x1C..0x20].copy_from_slice(&size.to_le_bytes());
    let mut m = machine();
    m.insert_media("fdd0", out, "seek.d77").unwrap();
    m.reset();
    m.run_for(6 * SEC);
    assert_eq!(m.peek("main", 0x2000), Some(0x5A), "the program did not finish: main CPU at {:04X}", pc(&m));
    let read = |m: &Machine, a: u32, n: u32| (a..a + n).map(|a| m.peek("main", a).unwrap()).collect::<Vec<u8>>();
    assert_eq!(read(&m, 0x2001, 2), [0, 0]);
    assert_eq!(read(&m, 0x3000, 3), [39, 1, 9]);
    assert_eq!(read(&m, 0x3100, 3), [1, 0, 2]);
}

// ---------------------------------------------------------------- the sub system

/// The machine with the sub system started (it clears the screen first).
/// A program started from a disk's boot sector sets only the address of the timer
/// hook (05E0h) and lets the timer interrupt in: the IRQ goes through the boot ROM's
/// vectors and F-BASIC's jumps (01DDh, carried by the sector as on F-BASIC disks)
/// to the hook, which ends with RTS or with JMP ED72h.
#[test]
fn a_boot_program_gets_the_timer_through_the_hook_address() {
    for end in ["rts", "jmp 0ED72h"] {
        let src = format!(
            "        cpu 6809
        org 0100h
        orcc #50h
        ldx #0
        stx 2000h
        ldd #hook
        std 05E0h
        lda #04h            ; the timer only
        sta 0FD02h
        andcc #0AFh
loop:   bra loop
hook:   ldx 2000h
        leax 1,x
        stx 2000h
        {}
        org 01D1h           ; F-BASIC's jumps: RTI x 4, IRQ, FIRQ
        fcb 3Bh, 0, 0, 3Bh, 0, 0, 3Bh, 0, 0, 3Bh, 0, 0
        fcb 7Eh, 0D2h, 0FCh, 7Eh, 0C9h, 52h
",
            end
        );
        let prog = emu_asm::assemble(&src).expect("boot program assembles");
        let mut m = machine();
        m.insert_media("fdd0", boot_disk(&prog.bytes), "boot.d77").unwrap();
        m.reset();
        m.run_for(2 * SEC);
        let n = u16::from_be_bytes([m.peek("main", 0x2000).unwrap(), m.peek("main", 0x2001).unwrap()]);
        assert!(n > 100, "{}: {} timer interrupts", end, n);
        let loop_at = prog.symbols["loop"] as u32;
        assert_eq!(pc(&m), loop_at, "{}: the program goes on", end);
    }
}

fn ready() -> Machine {
    let mut m = machine();
    // the main CPU kept in a loop of its own (BASIC would use the sub system)
    m.run_for(MS);
    m.mem_write("main", 0x5FFE, 0x20).unwrap();
    m.mem_write("main", 0x5FFF, 0xFE).unwrap();
    assert!(m.set_cpu_reg(0, "PC", 0x5FFE));
    m.run_for(500 * MS);
    m
}

const SEND: &str = "
        cpu 6809
        org 6000h
        orcc #50h
w1:     lda 0FD05h          ; not busy
        bmi w1
        lda #80h            ; halt
        sta 0FD05h
w2:     lda 0FD05h
        bpl w2
        ldx #6800h          ; the command block from +0
        ldu #0FC80h
        ldb #128
c1:     lda ,x+
        sta ,u+
        decb
        bne c1
        clr 0FD05h          ; go
w3:     lda 0FD05h          ; done
        bmi w3
        lda #80h
        sta 0FD05h
w4:     lda 0FD05h
        bpl w4
        ldx #0FC80h         ; the shared RAM back to 7000h
        ldu #7000h
        ldb #128
c2:     lda ,x+
        sta ,u+
        decb
        bne c2
        lda #80h            ; READY request
        sta 0FC80h
        clr 0FD05h
done:   bra done
";

/// Send a command the documented way (the main CPU halts the sub CPU, writes the
/// shared RAM from +0, lets it go, waits for it, reads the shared RAM back) and
/// return the shared RAM as it was after the command. `block` starts at +1 (S').
fn send(m: &mut Machine, block: &[u8]) -> Vec<u8> {
    send_keys(m, block, &[])
}

/// As `send`, with host keys typed while the command runs.
fn send_keys(m: &mut Machine, block: &[u8], keys: &[&str]) -> Vec<u8> {
    let prog = emu_asm::assemble(SEND).expect("main program assembles");
    let done = prog.symbols["done"] as u32;
    for (i, b) in prog.bytes.iter().enumerate() {
        m.mem_write("main", 0x6000 + i as u32, *b).unwrap();
    }
    let mut full = [0u8; 128];
    full[1..1 + block.len()].copy_from_slice(block);
    for (i, b) in full.iter().enumerate() {
        m.mem_write("main", 0x6800 + i as u32, *b).unwrap();
    }
    m.mem_write("main", 0x7000, 0xEE).unwrap();
    assert!(m.set_cpu_reg(0, "PC", 0x6000));
    m.run_for(20 * MS);
    for k in keys {
        let k = key_code(k).unwrap();
        m.key_event(k, true);
        m.run_for(40 * MS);
        m.key_event(k, false);
        m.run_for(40 * MS);
    }
    for _ in 0..1000 {
        if pc(m) == done {
            break;
        }
        m.run_for(10 * MS);
    }
    assert_eq!(pc(m), done, "the command did not finish");
    (0..128).map(|i| m.peek("main", 0x7000 + i).unwrap()).collect()
}

fn vram(m: &mut Machine, a: u32) -> u8 {
    m.mem_read("sub", a).unwrap()
}

fn glyph(c: u8) -> Vec<u8> {
    let rom = emu_modules::builtin_file("roms/fm7/subsys_c.rom").unwrap();
    rom[c as usize * 8..c as usize * 8 + 8].to_vec()
}

/// The dots of text cell (x, y) in 80 x 25: blue, red, green
fn cell(m: &mut Machine, x: u32, y: u32) -> [Vec<u8>; 3] {
    let at = |m: &mut Machine, p: u32| (0..8).map(|r| vram(m, p * 0x4000 + (y * 8 + r) * 80 + x)).collect::<Vec<_>>();
    [at(m, 0), at(m, 1), at(m, 2)]
}

fn put(m: &mut Machine, text: &[u8]) -> Vec<u8> {
    let mut b = vec![0, 0x03, text.len() as u8];
    b.extend_from_slice(text);
    send(m, &b)
}

#[test]
fn the_sub_system_starts_ready_with_a_clear_screen() {
    let mut m = ready();
    assert_eq!(m.io_read("main_io", 0xFD05).unwrap() & 0x80, 0, "BUSY");
    assert_eq!(m.signal_value("crt_on"), Some(1));
    assert!((0..16000).step_by(97).all(|a| vram(&mut m, a) == 0));
    // the font is at D800h
    assert_eq!(&emu_modules::builtin_file("roms/fm7/subsys_c.rom").unwrap()[0x41 * 8..0x41 * 8 + 2], &[0x10, 0x28]);
}

#[test]
fn put_writes_characters_and_gbadr_reads_the_cursor() {
    let mut m = ready();
    let r = put(&mut m, b"AB");
    assert_eq!(r[0], 0, "error");
    assert_eq!(cell(&mut m, 0, 0), [glyph(b'A'), glyph(b'A'), glyph(b'A')]);
    assert_eq!(cell(&mut m, 1, 0)[0], glyph(b'B'));
    assert_eq!(m.peek("sub", 0xC000), Some(b'A'));
    let r = send(&mut m, &[0, 0x0A]);
    assert_eq!(&r[3..5], &[2, 0]);
}

#[test]
fn orders_move_the_cursor_and_colour_the_text() {
    let mut m = ready();
    // SBA 5 10, SF red, "R", CR (auto LF)
    let r = put(&mut m, &[0x12, 5, 10, 0x11, 0x02, b'R', 0x0D, b'x']);
    assert_eq!(r[0], 0);
    let c = cell(&mut m, 5, 10);
    assert_eq!(c[0], vec![0; 8], "blue");
    assert_eq!(c[1], glyph(b'R'), "red");
    assert_eq!(c[2], vec![0; 8], "green");
    assert_eq!(cell(&mut m, 0, 11)[1], glyph(b'x'));
    let r = send(&mut m, &[0, 0x0A]);
    assert_eq!(&r[3..5], &[1, 11]);
    // RC: 3 x '*'; reverse
    put(&mut m, &[0x12, 0, 0, 0x11, 0x0F, 0x13, 3, b'*']);
    let inv: Vec<u8> = glyph(b'*').iter().map(|b| !b).collect();
    assert_eq!(cell(&mut m, 2, 0)[2], inv);
    assert_eq!(m.peek("sub", 0xC003), Some(0));
    // a bad SBA is error 3Dh
    assert_eq!(put(&mut m, &[0x12, 80, 0])[0], 0x3D);
}

#[test]
fn the_last_line_scrolls_the_picture() {
    let mut m = ready();
    let mut text = vec![];
    for i in 0..26u8 {
        text.extend_from_slice(&[b'a' + i, 0x0D]);
    }
    let r = put(&mut m, &text[..text.len() - 1]);
    assert_eq!(r[0], 0);
    // 'a' scrolled out: the top line is 'b', the last 'z'
    assert_eq!(m.peek("sub", 0xC000), Some(b'b'));
    assert_eq!(m.peek("sub", 0xC000 + 24 * 80), Some(b'z'));
    assert_eq!(cell(&mut m, 0, 0)[0], glyph(b'b'));
    assert_eq!(cell(&mut m, 0, 24)[0], glyph(b'z'));
    assert_eq!(cell(&mut m, 0, 23)[0], glyph(b'y'));
}

#[test]
fn init_sets_40_columns_and_reports_bad_parameters() {
    let mut m = ready();
    // BC 1 (blue), 40 x 25, scroll 0-25, no PF keys, clear
    let r = send(&mut m, &[0, 0x01, 1, 40, 25, 0, 25, 0, 1, 0]);
    assert_eq!(r[0], 0);
    put(&mut m, b"A");
    let g = glyph(b'A');
    let dbl = |b: u8| (0..8).fold(0u16, |a, i| if b & (0x80 >> i) != 0 { a | (0xC000 >> (i * 2)) } else { a });
    for (r, &b) in g.iter().enumerate() {
        let w = dbl(b);
        // white on blue: blue all set, red and green the glyph
        assert_eq!(vram(&mut m, 0x4000 + r as u32 * 80), (w >> 8) as u8);
        assert_eq!(vram(&mut m, 0x4000 + r as u32 * 80 + 1), w as u8);
        assert_eq!(vram(&mut m, r as u32 * 80), 0xFF);
    }
    assert_eq!(vram(&mut m, 79), 0xFF, "the background is blue");
    let r = send(&mut m, &[0, 0x01, 0, 50, 25, 0, 25, 0, 1, 0]);
    assert_eq!(r[0], 0x3C);
}

/// In 40 columns the console keeps 40 bytes a line (C000h-C3E7h, attributes from
/// C7D0h), and C400h-C7CFh is free: programs put code there with TEST, then
/// erase and scroll the screen. A width change that keeps the screen keeps the text.
#[test]
fn forty_columns_leave_c400h_alone() {
    let mut m = ready();
    assert_eq!(send(&mut m, &[0, 0x01, 0, 40, 25, 0, 25, 0, 1, 0])[0], 0);
    for i in 0..100 {
        m.mem_write("sub", 0xC400 + i, i as u8 ^ 0x5A).unwrap();
    }
    assert_eq!(send(&mut m, &[0, 0x02, 0, 0])[0], 0, "ERASE");
    let mut text = vec![];
    for i in 0..27u8 {
        text.extend_from_slice(&[b'a' + i % 26, 0x0D]);
    }
    assert_eq!(put(&mut m, &text[..text.len() - 1])[0], 0);
    assert_eq!(send(&mut m, &[0, 0x02, 0, 0])[0], 0, "ERASE");
    put(&mut m, b"ab\x0Dcd");
    assert!((0..100).all(|i| m.peek("sub", 0xC400 + i) == Some(i as u8 ^ 0x5A)), "C400h was overwritten");
    assert_eq!(m.peek("sub", 0xC000 + 40), Some(b'c'), "the second line at C028h");
    // back to 80 columns, the screen kept: the second line at C050h
    assert_eq!(send(&mut m, &[0, 0x01, 0, 80, 25, 0, 25, 0, 0, 0])[0], 0);
    assert_eq!(m.peek("sub", 0xC000 + 1), Some(b'b'));
    assert_eq!(m.peek("sub", 0xC000 + 80), Some(b'c'));
    assert_eq!(m.peek("sub", 0xC000 + 81), Some(b'd'));
    assert_eq!(m.peek("sub", 0xC000 + 40), Some(0), "the new columns are blank");
    assert_eq!(cell(&mut m, 1, 1)[0], glyph(b'd'));
}

#[test]
fn the_pf_keys_can_be_shown_on_the_last_line() {
    let mut m = ready();
    let r = send(&mut m, &[0, 0x2A, 1, 4, b'L', b'I', b'S', b'T']);
    assert_eq!(r[0], 0);
    let r = send(&mut m, &[0, 0x01, 0, 80, 25, 0, 23, 1, 1, 0]);
    assert_eq!(r[0], 0);
    assert_eq!(m.peek("sub", 0xC000 + 24 * 80), Some(b'L'));
    let inv: Vec<u8> = glyph(b'L').iter().map(|b| !b).collect();
    assert_eq!(cell(&mut m, 0, 24)[0], inv);
    let r = send(&mut m, &[0, 0x2B, 1]);
    assert_eq!(&r[3..9], &[1, 4, b'L', b'I', b'S', b'T']);
}

/// a dot's colour
fn dot(m: &mut Machine, x: u32, y: u32) -> u8 {
    let a = y * 80 + x / 8;
    let bit = 0x80 >> (x % 8);
    (0..3).fold(0, |c, p| if vram(m, p * 0x4000 + a) & bit != 0 { c | 1 << p } else { c })
}

fn w(v: i16) -> [u8; 2] {
    v.to_be_bytes()
}

/// LINE from (x1, y1) to (x2, y2): `xy` = [x1, y1, x2, y2]
fn line(m: &mut Machine, col: u8, f: u8, xy: [i16; 4], b: u8) -> u8 {
    let mut c = vec![0, 0x15, col, f];
    for v in xy {
        c.extend_from_slice(&w(v));
    }
    c.push(b);
    send(m, &c)[0]
}

#[test]
fn line_draws_lines_and_boxes() {
    let mut m = ready();
    assert_eq!(line(&mut m, 2, 0, [0, 0, 15, 0], 0), 0);
    assert_eq!(vram(&mut m, 0x4000), 0xFF);
    assert_eq!(vram(&mut m, 0x4001), 0xFF);
    assert_eq!(vram(&mut m, 0), 0);
    // diagonal
    assert_eq!(line(&mut m, 7, 0, [100, 50, 110, 60], 0), 0);
    for i in 0..=10 {
        assert_eq!(dot(&mut m, 100 + i, 50 + i), 7);
    }
    assert_eq!(dot(&mut m, 101, 50), 0);
    // filled box, then XOR a box over it
    assert_eq!(line(&mut m, 4, 0, [203, 20, 230, 30], 2), 0);
    assert_eq!(dot(&mut m, 203, 20), 4);
    assert_eq!(dot(&mut m, 230, 30), 4);
    assert_eq!(dot(&mut m, 202, 25), 0);
    assert_eq!(dot(&mut m, 231, 25), 0);
    assert_eq!(line(&mut m, 4, 4, [203, 20, 230, 30], 1), 0);
    assert_eq!(dot(&mut m, 203, 20), 0);
    assert_eq!(dot(&mut m, 210, 25), 4);
    assert_eq!(dot(&mut m, 230, 25), 0);
    // clipped, and a bad function
    assert_eq!(line(&mut m, 1, 0, [-100, 199, 1000, 199], 0), 0);
    assert_eq!(dot(&mut m, 639, 199), 1);
    assert_eq!(line(&mut m, 1, 9, [0, 0, 1, 1], 0), 0x40);
}

/// PGBLK1 (1Ch) and PGBLK2 (1Eh) on a box whose edges are not on byte
/// boundaries and on one whose lines are whole bytes (the data byte is a VRAM
/// byte), over a picture, checked dot by dot against what the commands say
#[test]
fn pgblk1_and_pgblk2_put_dots_in_the_box() {
    let mut m = ready();
    let mut seed = 12345u32;
    let mut rnd = move || {
        seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
        (seed >> 16) as u8
    };
    for (x1, y1, x2, y2) in [(13u32, 5u32, 37u32, 9u32), (16, 2, 39, 9)] {
        let n = ((x2 - x1 + 1) * (y2 - y1 + 1)) as usize;
        let nb = n.div_ceil(8);
        let picture = |m: &mut Machine, rnd: &mut dyn FnMut() -> u8| {
            for p in 0..3 {
                for y in 0..12 {
                    for x in 0..6 {
                        m.mem_write("sub", p * 0x4000 + y * 80 + x, rnd()).unwrap();
                    }
                }
            }
        };
        let snap = |m: &mut Machine| (0..40u32).flat_map(|x| (0..12u32).map(move |y| (x, y))).map(|(x, y)| dot(m, x, y)).collect::<Vec<_>>();
        let bit = |d: &[u8], i: usize| d[i / 8] & (0x80 >> (i % 8)) != 0;
        let head = |cmd: u8| {
            let mut c = vec![0, cmd];
            for v in [x1, y1, x2, y2] {
                c.extend_from_slice(&w(v as i16));
            }
            c
        };
        // PGBLK1: CL, F; the dots set get the colour by the function
        let optab: [[u8; 2]; 6] = [[0, 1], [0, 1], [3, 1], [0, 3], [3, 2], [2, 2]];
        for (cl, f) in [(5u8, 0u8), (3, 4), (6, 2), (1, 3)] {
            picture(&mut m, &mut rnd);
            let data: Vec<u8> = (0..nb).map(|_| rnd()).collect();
            let before = snap(&mut m);
            let mut c = head(0x1C);
            c.extend_from_slice(&[cl, f, nb as u8]);
            c.extend_from_slice(&data);
            assert_eq!(send(&mut m, &c)[0], 0);
            let after = snap(&mut m);
            for (k, (&b, &a)) in before.iter().zip(&after).enumerate() {
                let (x, y) = (k as u32 / 12, k as u32 % 12);
                let inside = (x1..=x2).contains(&x) && (y1..=y2).contains(&y);
                let i = if inside { ((y - y1) * (x2 - x1 + 1) + x - x1) as usize } else { 0 };
                let mut want = b;
                if inside && bit(&data, i) {
                    for p in 0..3 {
                        match optab[f as usize][(cl >> p & 1) as usize] {
                            0 => want &= !(1 << p),
                            1 => want |= 1 << p,
                            2 => want ^= 1 << p,
                            _ => {}
                        }
                    }
                }
                assert_eq!(a, want, "PGBLK1 CL {} F {}: dot {}, {}", cl, f, x, y);
            }
        }
        // PGBLK2: F; each plane's dots from a byte of its own
        for f in [0u8, 2, 3, 4, 5] {
            picture(&mut m, &mut rnd);
            let data: Vec<u8> = (0..nb * 3).map(|_| rnd()).collect();
            let before = snap(&mut m);
            let mut c = head(0x1E);
            c.extend_from_slice(&[0, f, (nb * 3) as u8]);
            c.extend_from_slice(&data);
            assert_eq!(send(&mut m, &c)[0], 0);
            let after = snap(&mut m);
            for (k, (&b, &a)) in before.iter().zip(&after).enumerate() {
                let (x, y) = (k as u32 / 12, k as u32 % 12);
                let inside = (x1..=x2).contains(&x) && (y1..=y2).contains(&y);
                let i = if inside { ((y - y1) * (x2 - x1 + 1) + x - x1) as usize } else { 0 };
                let mut want = b;
                if inside {
                    for p in 0..3 {
                        let one = bit(&data[p * nb..], i);
                        let m = 1u8 << p;
                        want = match (f, one) {
                            (0, true) | (2, true) | (5, false) => want | m,
                            (0, false) | (3, false) | (5, true) => want & !m,
                            (4, true) => want ^ m,
                            _ => want,
                        };
                    }
                }
                assert_eq!(a, want, "PGBLK2 F {}: dot {}, {}", f, x, y);
            }
        }
    }
}

#[test]
fn paint_fills_up_to_the_boundary() {
    let mut m = ready();
    line(&mut m, 2, 0, [10, 10, 60, 40], 1);
    let mut c = vec![0, 0x18];
    c.extend_from_slice(&w(30));
    c.extend_from_slice(&w(20));
    c.extend_from_slice(&[4, 1, 2]);
    assert_eq!(send(&mut m, &c)[0], 0);
    assert_eq!(dot(&mut m, 11, 11), 4);
    assert_eq!(dot(&mut m, 59, 39), 4);
    assert_eq!(dot(&mut m, 10, 10), 2);
    assert_eq!(dot(&mut m, 9, 20), 0);
    assert_eq!(dot(&mut m, 61, 20), 0);
}

/// PAINT tests 8 dots at a time: the whole screen around a box takes seconds,
/// not the 2 minutes it took a dot at a time (`send` waits 10 s)
#[test]
fn paint_fills_the_whole_screen_within_seconds() {
    let mut m = ready();
    line(&mut m, 2, 0, [100, 50, 200, 150], 1);
    let mut c = vec![0, 0x18];
    c.extend_from_slice(&w(5));
    c.extend_from_slice(&w(5));
    c.extend_from_slice(&[7, 1, 2]);
    assert_eq!(send(&mut m, &c)[0], 0);
    for (x, y) in [(0, 0), (639, 0), (0, 199), (639, 199), (99, 100), (201, 100), (150, 49), (150, 151)] {
        assert_eq!(dot(&mut m, x, y), 7, "({}, {}) painted", x, y);
    }
    assert_eq!(dot(&mut m, 100, 100), 2);
    assert_eq!(dot(&mut m, 150, 100), 0, "inside the box left alone");
}

#[test]
fn symbol_and_point_and_ccolor() {
    let mut m = ready();
    // "A" twice as wide, at 100, 100
    let mut c = vec![0, 0x19, 6, 0, 0, 2, 1];
    c.extend_from_slice(&w(100));
    c.extend_from_slice(&w(100));
    c.extend_from_slice(&[1, b'A']);
    assert_eq!(send(&mut m, &c)[0], 0);
    let g = glyph(b'A');
    for (r, &b) in g.iter().enumerate() {
        for i in 0..8 {
            let on = b & (0x80 >> i) != 0;
            assert_eq!(dot(&mut m, 100 + i * 2, 100 + r as u32) == 6, on);
            assert_eq!(dot(&mut m, 101 + i * 2, 100 + r as u32) == 6, on);
        }
    }
    // POINT: two dots
    let mut c = vec![0, 0x17, 2];
    for (x, y, col) in [(5i16, 5i16, 3u8), (6, 5, 5)] {
        c.extend_from_slice(&w(x));
        c.extend_from_slice(&w(y));
        c.extend_from_slice(&[col, 0]);
    }
    assert_eq!(send(&mut m, &c)[0], 0);
    assert_eq!(dot(&mut m, 5, 5), 3);
    assert_eq!(dot(&mut m, 6, 5), 5);
    // CCOLOR: 3 -> 1 over the screen
    let mut c = vec![0, 0x1A];
    for v in [0i16, 0, 639, 199] {
        c.extend_from_slice(&w(v));
    }
    c.extend_from_slice(&[1, 3, 1]);
    assert_eq!(send(&mut m, &c)[0], 0);
    assert_eq!(dot(&mut m, 5, 5), 1);
    assert_eq!(dot(&mut m, 6, 5), 5);
}

#[test]
fn inkey_reads_the_key_buffer() {
    let mut m = ready();
    let r = send(&mut m, &[0, 0x29, 0]);
    assert_eq!(&r[3..5], &[0, 0], "no key");
    m.key_event(key_code("KeyA").unwrap(), true);
    m.run_for(30 * MS);
    m.key_event(key_code("KeyA").unwrap(), false);
    m.run_for(30 * MS);
    let r = send(&mut m, &[0, 0x29, 0]);
    assert_eq!(&r[3..5], &[b'a', 1]);
    // waiting
    let r = send_keys(&mut m, &[0, 0x29, 1], &["KeyB"]);
    assert_eq!(&r[3..5], &[b'b', 1]);
}

#[test]
fn get_returns_the_line_the_operator_typed() {
    let mut m = ready();
    put(&mut m, &[0x12, 0, 3]);
    let r = send_keys(&mut m, &[0, 0x04, 2, b'?', b' '], &["KeyA", "KeyB", "Enter"]);
    assert_eq!(r[0], 0);
    assert_eq!(r[3], 0, "RETURN");
    assert_eq!(&r[4..4 + 1 + r[4] as usize], &[7, 0x12, 0, 3, b'?', b' ', b'a', b'b']);
    // no more changed fields; the cursor is on the next line
    let r = send(&mut m, &[0, 0x05]);
    assert_eq!(r[4], 0);
    let r = send(&mut m, &[0, 0x0A]);
    assert_eq!(&r[3..5], &[0, 4]);
}

/// Programs draw with sub CPU code of their own, put in the character buffer, and
/// with Fujitsu's LINE and PAINT scratch as its variables (ZAMA ADVENTURE). PUT
/// then does not take a coordinate for ESC's pause, and the code left in the buffer
/// is not read as text: not by GET, nor by a block, nor when a DEL moves cells
#[test]
fn a_programs_own_drawing_code_leaves_the_console_working() {
    let mut m = ready();
    assert_eq!(send(&mut m, &[0, 0x01, 0, 40, 25, 19, 6, 0, 1, 0])[0], 0);
    let trash = |m: &mut Machine| {
        for a in (0xC000..0xC7D0).chain(0xD070..0xD0D9).chain(0xD1C0..0xD2BF) {
            m.mem_write("sub", a, 0x58).unwrap();
        }
    };
    // a PUT's spaces are text while they are there
    assert_eq!(put(&mut m, &[0x12, 0, 20, 0x13, 20, b' '])[0], 0);
    let r = send_keys(&mut m, &[0, 0x04, 3, 0x12, 0, 20], &["KeyA", "Enter"]);
    assert_eq!((r[4], &r[8..11]), (3 + 20, &b"a  "[..]));
    trash(&mut m);
    // (`send` fails if PUT waits for a key); SF starts a field on an erased cell
    assert_eq!(put(&mut m, &[0x12, 8, 22, 0x11, 7, b'I', b'?'])[0], 0);
    let r = send_keys(&mut m, &[0, 0x04, 3, 0x12, 8, 23], &["KeyA", "KeyB", "Enter"]);
    assert_eq!(&r[3..8], &[0, 3 + 8 + 2, 0x12, 0, 23], "only up to what was typed");
    assert_eq!(&r[8..18], b"        ab", "the line's cells before it are blank");
    // the same over spaces a PUT wrote
    assert_eq!(put(&mut m, &[0x12, 0, 23, 0x13, 39, b' '])[0], 0);
    for (i, b) in [0x20, 0x86, 0x20, 0x20, 0xBD].iter().cycle().take(40).enumerate() {
        m.mem_write("sub", 0xC000 + 23 * 40 + i as u32, *b).unwrap();
    }
    let r = send_keys(&mut m, &[0, 0x04, 3, 0x12, 0, 23], &["KeyA", "Enter"]);
    assert_eq!(&r[4..9], &[4, 0x12, 0, 23, b'a'], "a program's code over the spaces");
    let r = send(&mut m, &[0, 0x06, 7, 22, 11, 22]);
    assert_eq!(&r[3..9], &[5, 0, b'I', b'?', 0, 0]);
    let r = send(&mut m, &[0, 0x08, 10, 22, 10, 22]);
    assert_eq!(&r[3..6], &[2, 0x07, 0], "an erased cell's attribute, without the mark");
    // typed text deleted, then the buffer overwritten again
    let r = send_keys(&mut m, &[0, 0x04, 5, 0x12, 0, 20, 0x11, 7], &["KeyA", "KeyB", "Backspace", "Enter"]);
    assert_eq!(&r[4..9], &[4, 0x12, 0, 20, b'a']);
    trash(&mut m);
    let r = send(&mut m, &[0, 0x06, 1, 20, 3, 20]);
    assert_eq!(&r[3..7], &[3, 0, 0, 0]);
}

#[test]
fn gcblk1_and_pcblk1_move_character_boxes() {
    let mut m = ready();
    let r = send(&mut m, &[0, 0x07, 2, 1, 4, 2, 0x07, 6, b'a', b'b', b'c', b'd', b'e', b'f']);
    assert_eq!(r[0], 0);
    assert_eq!(m.peek("sub", 0xC000 + 80 + 2), Some(b'a'));
    assert_eq!(m.peek("sub", 0xC000 + 160 + 4), Some(b'f'));
    let r = send(&mut m, &[0, 0x06, 3, 1, 4, 2]);
    assert_eq!(&r[3..8], &[4, b'b', b'c', b'e', b'f']);
}

#[test]
fn the_timer_counts_and_test_copies_memory() {
    let mut m = ready();
    // T1 = 12:34:56.00
    let mut c = vec![0, 0x3D, 0x02, 0, 12, 34, 56, 0];
    c.resize(20, 0);
    assert_eq!(send(&mut m, &c)[0], 0);
    m.run_for(SEC);
    let r = send(&mut m, &[0, 0x3E]);
    assert_eq!(&r[5..7], &[12, 34]);
    assert!(r[7] == 57 || r[7] == 58, "seconds {}", r[7]);
    // TEST: copy the font of 'A' to D100h
    let mut c = vec![0, 0x3F, 0, 0, 0, 0, 0, 0, 0, 0, 0x91, 0xDA, 0x08, 0xD1, 0x00, 0x00, 0x08, 0x90];
    c.resize(20, 0);
    assert_eq!(send(&mut m, &c)[0], 0);
    assert_eq!((0..8).map(|i| m.peek("sub", 0xD100 + i).unwrap()).collect::<Vec<_>>(), glyph(b'A'));
}

/// The gamepad works as a joystick (the default) or as the ten-key's 2 4 6 8 and
/// the space bar, which reach the sub system as those keys
#[test]
fn the_gamepad_can_be_the_ten_key_2468_and_space() {
    let mut m = ready();
    assert!(m.joysticks() > 0);
    let g = m.gamepad_keys().iter().find(|g| g.up == "Numpad8").cloned().expect("a 2468 assignment");
    assert_eq!((g.down.as_str(), g.left.as_str(), g.right.as_str(), g.buttons[0].as_str()), ("Numpad2", "Numpad4", "Numpad6", "Space"));
    for (k, c) in [(&g.up, b'8'), (&g.down, b'2'), (&g.left, b'4'), (&g.right, b'6'), (&g.buttons[0], b' ')] {
        m.key_event(key_code(k).unwrap(), true);
        m.run_for(30 * MS);
        m.key_event(key_code(k).unwrap(), false);
        m.run_for(30 * MS);
        let r = send(&mut m, &[0, 0x29, 0]);
        assert_eq!(&r[3..5], &[c, 1], "{}", k);
    }
}

/// TEST (93h) calling an address of Fujitsu's ROM
fn call_rom(m: &mut Machine, a: u16) -> u8 {
    let mut c = vec![0, 0x3F, 0, 0, 0, 0, 0, 0, 0, 0, 0x93];
    c.extend_from_slice(&a.to_be_bytes());
    c.push(0x90);
    c.resize(20, 0);
    send(m, &c)[0]
}

/// Addresses of Fujitsu's ROM that software calls through TEST (93h): they come
/// back, and the sub system goes on. FD9Eh empties the key buffer; CUROFF
/// (EDE3h) turns the cursor off and keeps it off.
#[test]
fn test_can_call_the_known_rom_addresses() {
    let mut m = ready();
    assert_eq!(m.peek("sub", 0xD067).unwrap() & 1, 1, "the cursor is on");
    for a in [0xE3C3u16, 0xE3DC, 0xE787, 0xEA7F, 0xEDE3, 0xFD9E] {
        assert_eq!(call_rom(&mut m, a), 0, "{:04X}", a);
    }
    assert_eq!(m.peek("sub", 0xD067).unwrap() & 1, 0, "CUROFF");
    assert_eq!(m.peek("sub", 0xD06D), Some(0), "not drawn");
    assert_eq!(put(&mut m, b"Z")[0], 0);
    // keys typed ahead wait for INKEY 29h, until FD9Eh drops them
    for k in ["KeyA", "KeyB"] {
        m.key_event(key_code(k).unwrap(), true);
        m.run_for(30 * MS);
        m.key_event(key_code(k).unwrap(), false);
        m.run_for(30 * MS);
    }
    let r = send(&mut m, &[0, 0x29, 0]);
    assert_eq!(&r[3..5], &[b'a', 1]);
    assert_eq!(call_rom(&mut m, 0xFD9E), 0);
    let r = send(&mut m, &[0, 0x29, 0]);
    assert_eq!(&r[3..5], &[0, 0], "the B was dropped");
}

/// Routines at the addresses of Fujitsu's sub ROM's table, as a game uses them
/// from its own code in the sub system: BITEXT E50Bh, ERSVRM E302h (erases to the
/// background colour; Y is not its data), KEYIN FD74h, PFINT FE61h, and the
/// commands' addresses at E077h
#[test]
fn the_sub_rom_has_its_documented_entry_points() {
    let mut m = ready();
    let code = [
        0x86, 0xA5, // LDA #A5h
        0xBD, 0xE5, 0x0B, // JSR BITEXT: bits 3-0
        0xF7, 0xD1, 0x40, // STB D140h
        0xBD, 0xE5, 0x0B, // JSR BITEXT: bits 7-4
        0xF7, 0xD1, 0x41, // STB D141h
        0x8E, 0x00, 0x10, // LDX #0010h
        0xCE, 0x00, 0x14, // LDU #0014h
        0x10, 0x8E, 0x12, 0x34, // LDY #1234h
        0xBD, 0xE3, 0x02, // JSR ERSVRM
        0x4F, // CLRA: no wait
        0xBD, 0xFD, 0x74, // JSR KEYIN
        0xB7, 0xD1, 0x42, // STA D142h
        0xBD, 0xFE, 0x61, // JSR PFINT (D383h-D384h as INTCTL's)
        0x39, // RTS
    ];
    for p in [0u32, 0x4000, 0x8000] {
        for a in 0x0F..0x15 {
            m.mem_write("sub", p + a, 0x5A).unwrap();
        }
    }
    for k in ["KeyA"] {
        m.key_event(key_code(k).unwrap(), true);
        m.run_for(30 * MS);
        m.key_event(key_code(k).unwrap(), false);
        m.run_for(30 * MS);
    }
    // TEST: the code (from D396h) copied to D100h and called
    let mut c = vec![0, 0x3F, 0x02, 0x81, 0, 0, 0, 0, 0, 0];
    c.extend_from_slice(&[0x91, 0xD3, 0x96, 0xD1, 0x00, 0x00, code.len() as u8, 0x93, 0xD1, 0x00, 0x90]);
    c.extend_from_slice(&code);
    assert_eq!(send(&mut m, &c)[0], 0);
    let s = |m: &mut Machine, a: u32| m.peek("sub", a).unwrap();
    assert_eq!((s(&mut m, 0xD140), s(&mut m, 0xD141)), (0x33, 0xCC), "A5h's bits doubled");
    assert_eq!(s(&mut m, 0xD142), b'a', "the key");
    assert_eq!((s(&mut m, 0xD021), s(&mut m, 0xD022)), (0x02, 0x81), "PF10, PF8 and PF1 interrupt");
    for p in [0u32, 0x4000, 0x8000] {
        let v: Vec<u8> = (0x0F..0x15).map(|a| vram(&mut m, p + a)).collect();
        assert_eq!(v, [0x5A, 0, 0, 0, 0, 0x5A], "plane {:04X}", p);
    }
    // the commands by number: LINE 15h and PGBLK1 1Ch are there, 0Eh is not
    let e = |m: &mut Machine, c: u32| u16::from_be_bytes([s(m, 0xE077 + 2 * c), s(m, 0xE078 + 2 * c)]);
    let bad = e(&mut m, 0);
    assert_eq!(e(&mut m, 0x0E), bad);
    for c in [1, 0x15, 0x16, 0x18, 0x1C, 0x20] {
        assert_ne!(e(&mut m, c), bad, "{:02X}", c);
    }
    // and the sub system goes on
    assert_eq!(put(&mut m, b"Z")[0], 0);
}

/// GETENA (EA7Fh) puts the cursor on the cell of the attribute buffer address in Y;
/// CBADR (E3C3h) gives the cursor's character address in X and attribute address
/// in Y. PUT then writes there.
#[test]
fn getena_and_cbadr_move_the_cursor_by_its_buffer_address() {
    let mut m = ready();
    let code = [
        0x10, 0x8E, 0xC8, 0xC5, // LDY #C8C5h: line 3, column 5 of the attributes
        0xBD, 0xEA, 0x7F, // JSR GETENA
        0x10, 0x8E, 0xC0, 0x00, // LDY #C000h: not an attribute address
        0xBD, 0xEA, 0x7F, // JSR GETENA: the cursor stays
        0xBD, 0xE3, 0xC3, // JSR CBADR
        0xBF, 0xD1, 0x40, // STX D140h
        0x10, 0xBF, 0xD1, 0x42, // STY D142h
        0x39, // RTS
    ];
    let mut c = vec![0, 0x3F, 0, 0, 0, 0, 0, 0, 0, 0];
    c.extend_from_slice(&[0x91, 0xD3, 0x96, 0xD1, 0x00, 0x00, code.len() as u8, 0x93, 0xD1, 0x00, 0x90]);
    c.extend_from_slice(&code);
    assert_eq!(send(&mut m, &c)[0], 0);
    let s = |m: &mut Machine, a: u32| m.peek("sub", a).unwrap();
    assert_eq!((s(&mut m, 0xD058), s(&mut m, 0xD059)), (3, 5), ".CY, .CX");
    let w = |m: &mut Machine, a: u32| u16::from_be_bytes([s(m, a), s(m, a + 1)]);
    assert_eq!((w(&mut m, 0xD140), w(&mut m, 0xD142)), (0xC0F5, 0xC8C5), "X, Y");
    assert_eq!((w(&mut m, 0xD05A), w(&mut m, 0xD05C)), (0xC0F5, 0xC8C5), ".CBAD, .CAAD");
    assert_eq!(put(&mut m, b"Z")[0], 0);
    assert_eq!(s(&mut m, 0xC0F5), b'Z');
}

/// Sub system code (from D100h) run through TEST: copied there from the command
/// block and called.
fn run_sub(m: &mut Machine, src: &str) -> u8 {
    let code = emu_asm::assemble(&format!("        cpu 6809\n        org 0D100h\n{}", src)).expect("the code assembles").bytes;
    let mut c = vec![0, 0x3F, 0, 0, 0, 0, 0, 0, 0, 0];
    c.extend_from_slice(&[0x91, 0xD3, 0x96, 0xD1, 0x00, 0x00, code.len() as u8, 0x93, 0xD1, 0x00, 0x90]);
    c.extend_from_slice(&code);
    assert!(c.len() < 128, "{} bytes of code", code.len());
    send(m, &c)[0]
}

fn word(m: &mut Machine, a: u32) -> u16 {
    u16::from_be_bytes([m.peek("sub", a).unwrap(), m.peek("sub", a + 1).unwrap()])
}

/// The sub ROM's routines for addresses and checks, at Fujitsu's addresses: BADR
/// E20Ch, BVAD E225h, CFADR E3B7h, GADDR E3DCh, GXOFF E3F2h, LSRD3 E3FBh, FUNADR
/// FE3Dh, CAXCR E3D5h
#[test]
fn the_documented_address_routines_work() {
    let mut m = ready();
    let r = run_sub(
        &mut m,
        "
        lda #3
        ldb #5
        jsr 0E20Ch
        stx 0D170h
        sty 0D172h
        lda #3
        ldb #5
        jsr 0E225h
        std 0D174h
        lda #41h
        jsr 0E3B7h
        stx 0D176h
        ldx #100
        ldy #10
        jsr 0E3DCh
        stu 0D178h
        stb 0D17Ah
        ldd #0123h
        jsr 0E3F2h
        stx 0D17Bh
        stb 0D17Dh
        ldd #0100h
        jsr 0E3FBh
        std 0D17Eh
        ldb #1
        jsr 0FE3Dh
        stx 0D180h
        lda #80
        clrb
        jsr 0E3D5h
        tfr cc,a
        sta 0D182h
        clra
        clrb
        jsr 0E3D5h
        tfr cc,a
        sta 0D183h
        rts
",
    );
    assert_eq!(r, 0);
    assert_eq!((word(&mut m, 0xD170), word(&mut m, 0xD172)), (0xC0F5, 0xC8C5), "BADR: line 3, column 5");
    assert_eq!(word(&mut m, 0xD174), 3 * 640 + 5, "BVAD");
    assert_eq!(word(&mut m, 0xD176), 0xD800 + 0x41 * 8, "CFADR");
    assert_eq!((word(&mut m, 0xD178), m.peek("sub", 0xD17A).unwrap()), (10 * 80 + 12, 0x08), "GADDR: dot 100, 10");
    assert_eq!((word(&mut m, 0xD17B), m.peek("sub", 0xD17D).unwrap()), (0x24, 3), "GXOFF");
    assert_eq!(word(&mut m, 0xD17E), 0x20, "LSRD3");
    assert_eq!(word(&mut m, 0xD180), 0xD2C0, "FUNADR: PF1");
    assert_eq!(m.peek("sub", 0xD182).unwrap() & 1, 0, "CAXCR: column 80 is off the console");
    assert_eq!(m.peek("sub", 0xD183).unwrap() & 1, 1, "CAXCR: 0, 0 is on it");
    assert_eq!(put(&mut m, b"Z")[0], 0);
}

/// Erasing and VRAM bytes: ERSARA E348h, CLRARA FE34h, LNOR F094h, LNEOR F0A3h,
/// ERSV E368h (a plane each), ERSVRM E2D3h (the lines .CVTOP up to .CVTOP+1)
#[test]
fn the_documented_erasing_routines_work() {
    let mut m = ready();
    for a in 0xD160..0xD16A {
        m.mem_write("sub", a, 0x55).unwrap();
    }
    for p in [0u32, 0x4000, 0x8000] {
        for a in (0x10..0x26).chain(0x500..0x502).chain(0xA00..0xA02) {
            m.mem_write("sub", p + a, 0x5A).unwrap();
        }
    }
    let r = run_sub(
        &mut m,
        "
        ldx #0D160h
        ldu #0D165h
        lda #77h
        jsr 0E348h
        ldx #0D166h
        ldb #3
        jsr 0FE34h
        ldu #0010h
        ldb #2
        jsr 0F094h
        ldu #0012h
        clrb
        jsr 0F0A3h
        ldx #0020h
        ldu #0024h
        lda #5
        jsr 0E368h
        jsr 0E368h
        jsr 0E368h
        ldd #0204h
        std 0D07Dh
        jsr 0E2D3h
        rts
",
    );
    assert_eq!(r, 0);
    let s = |m: &mut Machine, a: u32| m.peek("sub", a).unwrap();
    let v: Vec<u8> = (0xD160..0xD16A).map(|a| s(&mut m, a)).collect();
    assert_eq!(v, [0x77, 0x77, 0x77, 0x77, 0x77, 0x55, 0, 0, 0, 0x55], "ERSARA, CLRARA");
    let v: Vec<u8> = (0x10..0x14).map(|a| vram(&mut m, a)).collect();
    assert_eq!(v, [0xFF, 0xFF, 0x00, 0x5A], "LNOR 3 bytes, LNEOR the last");
    assert_eq!(vram(&mut m, 0x4010), 0x5A, "one plane");
    for (p, b) in [(0u32, 0xFF), (0x4000, 0), (0x8000, 0xFF)] {
        let v: Vec<u8> = (0x20..0x26).map(|a| vram(&mut m, p + a)).collect();
        assert_eq!(v, [b, b, b, b, 0x5A, 0x5A], "ERSV plane {:04X}", p);
        assert_eq!(vram(&mut m, p + 0x500), 0, "ERSVRM: line 2, plane {:04X}", p);
        assert_eq!(vram(&mut m, p + 0xA00), 0x5A, "line 4 stays");
    }
    assert_eq!(put(&mut m, b"Z")[0], 0);
}

/// CSR EA44h / CSL EA60h move the cursor on and back in its area (.MDRG), carry set
/// when they wrap; CURSTP EE01h stops the blink (.CURSR bit 7), CURGO EE07h starts it.
#[test]
fn the_documented_cursor_routines_work() {
    let mut m = ready();
    let r = run_sub(
        &mut m,
        "
        lda 0D04Eh
        deca
        sta 0D058h
        lda #79
        sta 0D059h
        jsr 0EA44h
        tfr cc,a
        sta 0D170h
        ldd 0D058h
        std 0D171h
        jsr 0EA60h
        tfr cc,a
        sta 0D173h
        ldd 0D058h
        std 0D174h
        clr 0D059h
        jsr 0EA44h
        tfr cc,a
        sta 0D176h
        ldd 0D058h
        std 0D177h
        jsr 0EE01h
        lda 0D01Ch
        sta 0D179h
        jsr 0EE07h
        lda 0D01Ch
        sta 0D17Ah
        rts
",
    );
    assert_eq!(r, 0);
    let s = |m: &mut Machine, a: u32| m.peek("sub", a).unwrap();
    let (top, end) = (s(&mut m, 0xD04D), s(&mut m, 0xD04E));
    assert!(top < end, ".MDRG {} {}", top, end);
    assert_eq!((s(&mut m, 0xD170) & 1, s(&mut m, 0xD171), s(&mut m, 0xD172)), (1, top, 0), "CSR past the end: the top");
    assert_eq!((s(&mut m, 0xD173) & 1, s(&mut m, 0xD174), s(&mut m, 0xD175)), (1, end - 1, 79), "CSL before the start: the end");
    assert_eq!((s(&mut m, 0xD176) & 1, s(&mut m, 0xD177), s(&mut m, 0xD178)), (0, end - 1, 1), "CSR");
    assert_eq!((s(&mut m, 0xD179), s(&mut m, 0xD17A)), (0x80, 0), "CURSTP, CURGO");
    assert_eq!(put(&mut m, b"Z")[0], 0);
}

#[test]
fn an_unknown_command_is_error_46h() {
    let mut m = ready();
    assert_eq!(send(&mut m, &[0, 0x30])[0], 0x46);
    // and the sub system goes on
    assert_eq!(put(&mut m, b"Z")[0], 0);
}

/// The main CPU ROMs from ROM/FM7 (as in tests/fm7.rs: XM7's compatible set there)
/// with the replacement sub system ROM.
struct OtherMainRoms(StdFs, PathBuf);

impl FileSystem for OtherMainRoms {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        self.0.read(path)
    }
    fn read_rom(&self, _machine: &str, rom_dir: &str, file: &str) -> Result<Vec<u8>, String> {
        if file == "fbasic30.rom" || file == "boot_bas.rom" || file == "boot_dos.rom" {
            return std::fs::read(self.1.join(file)).map_err(|e| e.to_string());
        }
        emu_modules::builtin_file(&format!("{}/{}", rom_dir, file)).map(|d| d.to_vec()).ok_or_else(|| format!("{}: not built in", file))
    }
}

/// Another program's use of the sub system: the screen it prints through it.
#[test]
fn other_main_roms_print_through_the_replacement_sub_system() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = root.join("ROM/FM7");
    if !dir.join("fbasic30.rom").exists() {
        eprintln!("ROM/FM7 not found; skipping");
        return;
    }
    let fs = OtherMainRoms(StdFs::new(root.join("machines")), dir);
    let mut m = emu_core::build("fm7_compat.toml", &fs, &emu_modules::registry()).expect("machine builds");
    m.reset();
    m.run_for(3 * SEC);
    let text: String = (0..25 * 80).map(|a| m.peek("sub", 0xC000 + a).unwrap()).map(|c| if (0x20..0x7F).contains(&c) { c as char } else { ' ' }).collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(text.contains("PLEASE INSERT DISKETTE"), "{}", text);
}


// ---------------------------------------------------------------- F-BASIC

/// The machine at F-BASIC's "Ready" after a cold start.
fn basic() -> Machine {
    let mut m = machine();
    m.run_for(2 * SEC);
    assert!(text(&m).contains("Ready"), "no Ready: {}", text(&m));
    m
}

/// The text screen (80 x 25), a line each.
fn lines(m: &Machine) -> Vec<String> {
    (0..25)
        .map(|y| {
            let s: String = (0..80).map(|x| m.peek("sub", 0xC000 + y * 80 + x).unwrap()).map(|c| if (0x20..0x7F).contains(&c) { c as char } else { ' ' }).collect();
            s.trim_end().to_string()
        })
        .collect()
}

fn text(m: &Machine) -> String {
    lines(m).join("\n")
}

/// Type `s` (a newline is RETURN) and let it run.
fn typ(m: &mut Machine, s: &str) {
    let q = key_code("KeyQ").unwrap();
    let ent = key_code("Enter").unwrap();
    for c in s.chars() {
        if c == '\n' {
            m.key_event(ent, true);
            m.run_for(30 * MS);
            m.key_event(ent, false);
        } else {
            m.char_event(q, Some(c), true);
            m.run_for(30 * MS);
            m.char_event(q, None, false);
        }
        m.run_for(30 * MS);
    }
}

/// Type the lines and return the screen after them (waits up to `secs`).
fn run_basic(m: &mut Machine, s: &str, secs: u64) -> String {
    typ(m, s);
    m.run_for(secs * SEC);
    text(m)
}

#[test]
fn basic_starts_with_its_banner_and_prints() {
    let mut m = basic();
    let t = text(&m);
    assert!(t.contains("Fake-BASIC Version 3.0\nCopyright (c) 2026 WILDTREE/CLAUDE\n"), "{}", t);
    assert!(t.contains(" Bytes Free\n\nReady"), "{}", t);
    let t = run_basic(&mut m, "print 1+2*3\n", 1);
    assert!(t.contains(" 7"), "{}", t);
    // USR: a machine routine (RTS) given FAC1 back as it got it
    let t = run_basic(&mut m, "cls:poke 24576,57:def usr1=24576:print usr1(5)*2
", 1);
    assert!(t.contains(" 10"), "{}", t);
}

/// CONSOLE puts the cursor on the scroll area's first line, and a small area
/// scrolls on its own: the picture and the text outside it stay (INOUE's one-line
/// area under its map and status)
#[test]
fn console_moves_the_cursor_into_its_area_and_scrolls_only_that() {
    let mut m = basic();
    let t = run_basic(&mut m, "cls:line(0,8)-(639,15),pset,4,bf:console 20,5:for i=1 to 12:print i:next\n", 2);
    let l = lines(&m);
    assert!(l[..20].iter().all(|s| s.is_empty()), "{}", t);
    assert!(l[20] == " 10" && l[22] == " 12" && l[23] == "Ready", "{}", t);
    for x in [0, 320, 639] {
        assert_eq!(dot(&mut m, x, 8), 4, "the picture above the area kept at x {}", x);
        assert_eq!(dot(&mut m, x, 15), 4);
        assert_eq!(dot(&mut m, x, 16), 0);
    }
    // one line: what is above it stays, each line feed clears it
    let t = run_basic(&mut m, "console 24,1:print \"abc\"\n", 2);
    let l = lines(&m);
    assert!(l[22] == "Ready" && l[23].starts_with("console 24,1") && l[24].is_empty(), "{}", t);
    assert_eq!(dot(&mut m, 100, 10), 4);
    // a line typed in the one-line area is read before its line feed clears it
    run_basic(&mut m, "poke &h6000,7\n", 1);
    assert_eq!(m.peek("main", 0x6000).unwrap(), 7);
    let t = run_basic(&mut m, "console 0,25:cls:print 5*5\n", 1);
    assert!(t.contains(" 25\nReady"), "{}", t);
}

/// CLS clears the whole screen and puts the cursor at the top of the scroll area,
/// not of the screen (THE LOST WORLD's CONSOLE 18,7:CLS: its messages came out over
/// its pictures)
#[test]
fn cls_puts_the_cursor_at_the_scroll_areas_top() {
    for (console, first) in [("console 18,7", 18), ("console 20,3,1", 20), ("console 0,10", 0)] {
        let mut m = basic();
        run_basic(&mut m, &format!("locate 0,3:print \"gone\":{}:locate 5,{}:cls:print csrlin\n", console, first + 1), 1);
        let l = lines(&m);
        assert_eq!(l[first], format!(" {}", first), "{}: {:?}", console, l);
        assert_eq!(l[first + 1], "Ready", "{}: {:?}", console, l);
        assert!(l[..first].iter().all(|s| s.is_empty()), "{}: {:?}", console, l);
    }
    // in 40 columns too (the text is read two lines at a time)
    let mut m = basic();
    run_basic(&mut m, "width 40,25:console 18,7:cls:print csrlin\n", 1);
    let l = lines(&m);
    assert!(l[..9].iter().all(|s| s.is_empty()) && l[9].starts_with(" 18 ") && l[9].ends_with("Ready"), "{:?}", l);
}

/// The simple variables found are remembered by their names (VCACHE, two for
/// each place): names that share a place, the same name with two types, and
/// after CLEAR or a new line the variables made again in another order.
#[test]
fn variables_are_found_through_the_cache() {
    let mut m = basic();
    let t = run_basic(&mut m, "x=1:an=2:dm=3:y=4:z=5:jy=6:x%=7:for i=1 to 3:x=x+an+dm+y+z+jy+x%:next:print x;an;dm;y;z;jy;x%\n", 1);
    assert!(t.contains(" 82  2  3  4  5  6  7\n"), "{}", t);
    let t = run_basic(&mut m, "clear:jy=60:z=50:x%=70:y=40:dm=30:an=20:x=10:print x;an;dm;y;z;jy;x%;q\n", 1);
    assert!(t.contains(" 10  20  30  40  50  60  70  0\n"), "{}", t);
    run_basic(&mut m, "10 a=1:b=2:dm=a+b:print dm;an\nrun\n", 1);
    let t = run_basic(&mut m, "20 print \"x\";dm\nrun\n", 1);
    assert!(t.contains(" 3  0\nx 3\nReady"), "{}", t);
}

/// CLEAR [string space] [, top + 1]: without the string space it stays as it is.
#[test]
fn clear_may_leave_out_the_string_space() {
    let mut m = basic();
    let t = run_basic(&mut m, "clear 500,&h6000:print fre(\"\")\n", 1);
    assert!(t.contains(" 500\nReady"), "{}", t);
    let t = run_basic(&mut m, "cls:clear ,&h4fff:print fre(\"\")\n", 1);
    assert!(t.contains(" 500\nReady") && !t.contains("Error"), "{}", t);
    let top = (m.peek("main", 0x45).unwrap() as u32) << 8 | m.peek("main", 0x46).unwrap() as u32;
    assert_eq!(top, 0x4FFE);
}

/// SAVE / LOAD of a program in binary and in ascii, and a data file, on the tape
/// (the format: see fb_mach.inc).
#[test]
fn basic_saves_and_loads_on_the_tape() {
    let mut m = basic();
    m.media_command("tape", MediaCmd::NewBlank).unwrap();
    m.media_command("tape", MediaCmd::Record).unwrap();
    let t = run_basic(&mut m, "10 print 6*7
20 a$=\"tape\":print a$
save \"CAS0:PROG\"
save \"ASC\",a
", 10);
    assert_eq!(t.matches("Ready").count(), 3, "{}", t);
    let t = run_basic(&mut m, "open \"o\",#1,\"DAT\":print #1,12.5;\"x y\":print #1,\"z\":close
", 6);
    assert_eq!(t.matches("Ready").count(), 4, "{}", t);
    m.media_command("tape", MediaCmd::Rewind).unwrap();
    assert!(m.save_media("tape").expect("recording").len() > 1000);
    m.media_command("tape", MediaCmd::Play).unwrap();
    let t = run_basic(&mut m, "cls
new
load \"PROG\"
run
", 8);
    assert!(t.contains(" 42
tape"), "binary: {}", t);
    let t = run_basic(&mut m, "cls
new
load \"ASC\"
list
", 8);
    assert!(t.contains("10 PRINT 6*7
20 A$=\"tape\":PRINT A$"), "ascii: {}", t);
    let t = run_basic(&mut m, "cls
open \"i\",#1,\"DAT\":input #1,a,b$,c$:print a;b$;c$;eof(1):close
", 6);
    assert!(t.contains(" 12.5 x yz-1"), "data: {}", t);
    // the headers passed on the way, and the one found
    m.media_command("tape", MediaCmd::Rewind).unwrap();
    m.media_command("tape", MediaCmd::Play).unwrap();
    let t = run_basic(&mut m, "cls
load \"ASC\"
", 8);
    assert!(t.contains("load \"ASC\"\n\nSearching\nSkip :PROG\nFound:ASC\nReady"), "messages: {}", t);
    // from a program: nothing
    m.media_command("tape", MediaCmd::Rewind).unwrap();
    m.media_command("tape", MediaCmd::Play).unwrap();
    let t = run_basic(&mut m, "cls\nnew\n10 load \"ASC\"\nrun\n", 8);
    assert!(t.contains("run\nReady") && !t.contains("Searching") && !t.contains("Found"), "in a program: {}", t);
}

/// Machine code saved and loaded through the documented entries, as a game does:
/// CE1Bh with the addresses on the stack, CF77h with the LOADM flag (2F0h) clear;
/// the device at 2E6h, the name at 2DDh-2E5h
#[test]
fn machine_code_saves_and_loads_through_ce1b_and_cf77() {
    let mut m = basic();
    m.media_command("tape", MediaCmd::NewBlank).unwrap();
    m.media_command("tape", MediaCmd::Record).unwrap();
    let w = |m: &mut Machine, a: u32, b: &[u8]| {
        for (i, v) in b.iter().enumerate() {
            m.mem_write("main", a + i as u32, *v).unwrap();
        }
    };
    let data: Vec<u8> = (0..16u8).map(|i| i * 3 + 1).collect();
    w(&mut m, 0x7000, &data);
    // LDX #700Fh (the last byte), LDU #7000h (the first), LDD #7000h (the entry),
    // PSHS D,X,U, JMP CE1Bh: it returns to EXEC's caller
    w(&mut m, 0x6000, &[0x8E, 0x70, 0x0F, 0xCE, 0x70, 0x00, 0xCC, 0x70, 0x00, 0x34, 0x56, 0x7E, 0xCE, 0x1B]);
    // JSR CF77h, RTS
    w(&mut m, 0x6010, &[0xBD, 0xCF, 0x77, 0x39]);
    w(&mut m, 0x02DC, &[0, 4]);
    w(&mut m, 0x02DE, b"DATA    ");
    w(&mut m, 0x02E6, &[0x02]);
    let t = run_basic(&mut m, "exec &h6000\n", 6);
    assert!(t.trim_end().ends_with("exec &h6000\nReady"), "{}", t);
    m.media_command("tape", MediaCmd::Rewind).unwrap();
    m.media_command("tape", MediaCmd::Play).unwrap();
    w(&mut m, 0x7000, &[0; 16]);
    w(&mut m, 0x02DC, &[0, 4]);
    w(&mut m, 0x02DE, b"DATA    ");
    w(&mut m, 0x02E6, &[0x02]);
    w(&mut m, 0x02EE, &[0, 0, 0, 0, 0]);
    let t = run_basic(&mut m, "cls:exec &h6010\n", 6);
    assert!(t.trim_end().ends_with("Ready"), "{}", t);
    let back: Vec<u8> = (0..16u32).map(|i| m.mem_read("main", 0x7000 + i).unwrap()).collect();
    assert_eq!(back, data);
}

/// BASIC runs with the IRQ on, so machine code it starts that turns on the timer
/// (FD02h) gets it without an ANDCC of its own (PACMAN waits for its music so)
#[test]
fn machine_code_from_basic_gets_the_timer_irq() {
    let mut m = basic();
    let w = |m: &mut Machine, a: u32, b: &[u8]| {
        for (i, v) in b.iter().enumerate() {
            m.mem_write("main", a + i as u32, *v).unwrap();
        }
    };
    // LDA #4, STA FD02h, LDX #0, loop: LEAX 1,X, CMPX #4000h, BNE loop, CLR FD02h, RTS
    w(&mut m, 0x6000, &[0x86, 0x04, 0xB7, 0xFD, 0x02, 0x8E, 0x00, 0x00, 0x30, 0x01, 0x8C, 0x40, 0x00, 0x26, 0xF9, 0x7F, 0xFD, 0x02, 0x39]);
    // the timer hook: INC 6100h, RTS
    w(&mut m, 0x6020, &[0x7C, 0x61, 0x00, 0x39]);
    w(&mut m, 0x6100, &[0]);
    w(&mut m, 0x05E0, &[0x60, 0x20]);
    let t = run_basic(&mut m, "exec &h6000\n", 3);
    assert!(t.trim_end().ends_with("exec &h6000\nReady"), "{}", t);
    let n = m.mem_read("main", 0x6100).unwrap();
    assert!(n > 10, "the timer hook ran {} times", n);
}

/// The BIOS waits for the sub system with the interrupts as its caller had them: a
/// game's timer music plays on while the sub system draws (PACMAN's sounds).
#[test]
fn the_timer_irq_runs_while_the_bios_waits_for_the_sub_system() {
    let mut m = basic();
    let w = |m: &mut Machine, a: u32, b: &[u8]| {
        for (i, v) in b.iter().enumerate() {
            m.mem_write("main", a + i as u32, *v).unwrap();
        }
    };
    // LDA #4, STA FD02h, LDB #10, STB 6102h, loop: LDX #6200h, JSR [FBFAh] (SUBOUT),
    // DEC 6102h, BNE loop, CLR FD02h, INC 6103h, RTS
    w(&mut m, 0x6000, &[0x86, 0x04, 0xB7, 0xFD, 0x02, 0xC6, 0x0A, 0xF7, 0x61, 0x02, 0x8E, 0x62, 0x00, 0xAD, 0x9F, 0xFB, 0xFA, 0x7A, 0x61, 0x02, 0x26, 0xF4, 0x7F, 0xFD, 0x02, 0x7C, 0x61, 0x03, 0x39]);
    // the timer hook: LDX 6100h, LEAX 1,X, STX 6100h, RTS
    w(&mut m, 0x6020, &[0xBE, 0x61, 0x00, 0x30, 0x01, 0xBF, 0x61, 0x00, 0x39]);
    w(&mut m, 0x6100, &[0, 0, 0, 0]);
    // SUBOUT: LINE (0, 0)-(639, 199), 7, BF
    w(&mut m, 0x6200, &[0x10, 0, 0x62, 0x10, 0, 14]);
    w(&mut m, 0x6210, &[0, 0, 0x15, 7, 0, 0, 0, 0, 0, 0x02, 0x7F, 0, 0xC7, 2]);
    w(&mut m, 0x05E0, &[0x60, 0x20]);
    typ(&mut m, "exec &h6000
");
    let mut ms = 0;
    while m.peek("main", 0x6103).unwrap() == 0 && ms < 20000 {
        m.run_for(MS);
        ms += 1;
    }
    assert!(ms < 20000, "the program did not finish");
    let n = (m.peek("main", 0x6100).unwrap() as u32) << 8 | m.peek("main", 0x6101).unwrap() as u32;
    // a tick each 2.03 ms
    assert!(n as f64 * 2.0345 > ms as f64 * 0.8, "the timer hook ran {} times in {} ms", n, ms);
}

/// CE4Bh closes the file whose number is at BFh, and only that one; CE81h closes
/// them all
#[test]
fn ce4b_closes_one_file_and_ce81_all() {
    let mut m = basic();
    m.media_command("tape", MediaCmd::NewBlank).unwrap();
    m.media_command("tape", MediaCmd::Record).unwrap();
    // LDA #n, STA BFh, JSR CE4Bh, RTS (n = 2 at 6010h, 1 at 6020h); JSR CE81h, RTS
    for (a, n) in [(0x6010u32, 2u8), (0x6020, 1)] {
        for (i, v) in [0x86, n, 0xB7, 0x00, 0xBF, 0xBD, 0xCE, 0x4B, 0x39].iter().enumerate() {
            m.mem_write("main", a + i as u32, *v).unwrap();
        }
    }
    for (i, v) in [0xBD, 0xCE, 0x81, 0x39].iter().enumerate() {
        m.mem_write("main", 0x6030 + i as u32, *v).unwrap();
    }
    let t = run_basic(&mut m, "open \"o\",#1,\"DAT\":exec &h6010:print #1,\"a\"\n", 3);
    assert!(t.trim_end().ends_with("Ready") && !t.contains("Error"), "file 2 closed, 1 stays open: {}", t);
    let t = run_basic(&mut m, "cls:exec &h6020:print #1,\"a\"\n", 10);
    assert!(t.contains("File Not Open"), "{}", t);
    let t = run_basic(&mut m, "cls:open \"o\",#1,\"DAT2\":exec &h6030:print #1,\"a\"\n", 10);
    assert!(t.contains("File Not Open"), "{}", t);
}

/// The bytes as a .t77 image: each byte a start bit (0), the bits from bit 0 and two
/// stop bits (1); a bit is a cycle, high then low, of 51 (0) or 102 (1) units.
fn t77(bytes: &[u8]) -> Vec<u8> {
    let mut v = b"XM7 TAPE IMAGE 0".to_vec();
    let mut cycle = |one: bool| {
        let (h, l): (u16, u16) = if one { (51, 51) } else { (26, 25) };
        v.extend_from_slice(&(0x8000 | h).to_be_bytes());
        v.extend_from_slice(&l.to_be_bytes());
    };
    for &b in bytes {
        cycle(false);
        for i in 0..8 {
            cycle(b >> i & 1 != 0);
        }
        cycle(true);
        cycle(true);
    }
    v
}

/// The bytes on a .t77 image (the cycles longer than 76 units are 1s)
fn t77_bytes(d: &[u8]) -> Vec<u8> {
    let w: Vec<u16> = d[16..].chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
    let mut bits = vec![];
    let mut i = 0;
    while i + 1 < w.len() {
        if w[i] & 0x8000 != 0 && w[i + 1] & 0x8000 == 0 {
            bits.push((w[i] & 0x7FFF) + w[i + 1] > 76);
            i += 2;
        } else {
            i += 1;
        }
    }
    let mut out = vec![];
    let mut i = 0;
    while i + 9 <= bits.len() {
        if bits[i] {
            i += 1;
            continue;
        }
        out.push((0..8).fold(0u8, |a, k| a | (bits[i + 1 + k] as u8) << k));
        i += 9;
        while i < bits.len() && bits[i] {
            i += 1;
        }
    }
    out
}

/// A block of the tape: 01h 3Ch, the type, the length, the data, the checksum
fn tape_block(kind: u8, data: &[u8]) -> Vec<u8> {
    let mut v = vec![0xFF; 20];
    v.extend_from_slice(&[0x01, 0x3C, kind, data.len() as u8]);
    v.extend_from_slice(data);
    v.push(data.iter().fold(kind.wrapping_add(data.len() as u8), |a, &b| a.wrapping_add(b)));
    v.extend_from_slice(&[0xFF; 4]);
    v
}

/// Program text at 0790h from its lines (the line number and the tokens, without
/// the link and the 0): the links filled in, the end mark after them
fn program_text(lines: &[&[u8]]) -> Vec<u8> {
    let mut text = vec![];
    let mut at = 0x0790u16;
    for l in lines {
        at += l.len() as u16 + 3;
        text.extend_from_slice(&at.to_be_bytes());
        text.extend_from_slice(l);
        text.push(0);
    }
    text.extend_from_slice(&[0, 0]);
    text
}

/// The published tape format of a BASIC program in binary: the header block (the
/// name, type 0, binary), a data block of FFh (not protected), the UNLIST line
/// (FFFFh: none) and the text as it is in memory, the end block. SAVE writes it and
/// LOAD reads it. The program is one DumpListEditor wrote (its numbers FEh, the
/// type and the value).
#[test]
fn basic_programs_on_the_tape_are_in_the_published_format() {
    // 100 CLS / 110 FOR C=0 TO 7 / 120  LINE(80*C,0)-(80*C+79,199),C,BF / 130 NEXT
    let l110: &[u8] = b"\x00\x6E\x81 C\xE6\xFE\x01\x00 \xCD \xFE\x01\x07";
    let l120 = b"\xB6(\xFE\x01\x50\xDBC,\xFE\x01\x00)\xDA(\xFE\x01\x50\xDBC\xD9\xFE\x01\x4F,\xFE\x01\xC7),C,BF";
    let l120s = [b"\x00\x78  ".as_slice(), l120].concat();
    let l120t = [b"\x00\x78".as_slice(), l120].concat();
    let text = program_text(&[&[0x00, 0x64, 0xA4], l110, &l120s, &[0x00, 0x82, 0x82]]);
    let mut head = b"BASIC   ".to_vec();
    head.resize(20, 0);
    let mut data = vec![0xFF, 0xFF, 0xFF];
    data.extend_from_slice(&text);
    let mut tape = vec![0xFF; 100];
    tape.extend(tape_block(0, &head));
    tape.extend(tape_block(1, &data));
    tape.extend(tape_block(0xFF, &[]));
    let mut m = basic();
    m.insert_media("tape", t77(&tape), "prog.t77").unwrap();
    m.media_command("tape", MediaCmd::Play).unwrap();
    let t = run_basic(&mut m, "load\nlist\n", 6);
    assert!(t.contains("100 CLS\n110 FOR C=0 TO 7\n120   LINE(80*C,0)-(80*C+79,199),C,BF\n130 NEXT"), "{}", t);
    // it runs: eight bars 80 dots wide in colours 0-7 (blue, red, green planes)
    let t = run_basic(&mut m, "run\n", 3);
    assert!(t.trim_end().ends_with("Ready") && !t.contains("Error"), "{}", t);
    for c in 0..8u32 {
        let a = 100 * 80 + c * 10 + 5;
        let planes: Vec<u8> = (0..3).map(|p| m.mem_read("sub", p * 0x4000 + a).unwrap()).collect();
        let want: Vec<u8> = (0..3).map(|p| if c >> p & 1 != 0 { 0xFF } else { 0 }).collect();
        assert_eq!(planes, want, "colour {}", c);
    }
    // a protected program is not read
    let mut prot = data.clone();
    prot[0] = 0xFE;
    let mut tape2 = vec![0xFF; 100];
    tape2.extend(tape_block(0, &head));
    tape2.extend(tape_block(1, &prot));
    tape2.extend(tape_block(0xFF, &[]));
    m.insert_media("tape", t77(&tape2), "prot.t77").unwrap();
    m.media_command("tape", MediaCmd::Play).unwrap();
    let t = run_basic(&mut m, "cls\nload\n", 6);
    assert!(t.contains("Bad File Mode"), "{}", t);
    // SAVE writes the same blocks
    let mut m = basic();
    m.media_command("tape", MediaCmd::NewBlank).unwrap();
    m.media_command("tape", MediaCmd::Record).unwrap();
    let t = run_basic(&mut m, "100 cls\n110 for c=0 to 7\n120 line(80*c,0)-(80*c+79,199),c,bf\n130 next\nsave \"BASIC\"\n", 6);
    assert!(t.trim_end().ends_with("Ready"), "{}", t);
    m.media_command("tape", MediaCmd::Rewind).unwrap();
    let got = t77_bytes(&m.save_media("tape").expect("recording"));
    let mut blocks = vec![];
    let mut i = 0;
    while let Some(k) = got[i..].windows(2).position(|w| w == [0x01, 0x3C]) {
        let b = i + k + 2;
        let (kind, n) = (got[b], got[b + 1] as usize);
        blocks.push((kind, got[b + 2..b + 2 + n].to_vec(), got[b + 2 + n]));
        i = b + 3 + n;
    }
    let block = |kind: u8, d: &[u8]| (kind, d.to_vec(), d.iter().fold(kind.wrapping_add(d.len() as u8), |a, &b| a.wrapping_add(b)));
    let mut data = vec![0xFF, 0xFF, 0xFF];
    data.extend(program_text(&[&[0x00, 0x64, 0xA4], l110, &l120t, &[0x00, 0x82, 0x82]]));
    assert_eq!(blocks, [block(0, &head), block(1, &data), block(0xFF, &[])]);
}

/// The function of PSET, CONNECT and SYMBOL is a word (PSET, PRESET, OR, AND,
/// XOR, NOT), as in the manual
#[test]
fn graphics_functions_are_words() {
    let mut m = basic();
    let t = run_basic(
        &mut m,
        "cls
connect(10,10)-(20,10)-(20,20),7,pset
connect(10,10)-(15,10),7,xor
pset(30,30),4,pset:pset(30,30),4,xor:pset(31,30),2:circle(400,160),20,3,1
symbol(100,100),\"A\",1,1,6,0,pset
",
        3,
    );
    assert!(!t.contains("Error"), "{}", t);
    assert_eq!(dot(&mut m, 12, 10), 0, "XORed off");
    assert_eq!(dot(&mut m, 17, 10), 7);
    assert_eq!(dot(&mut m, 20, 15), 7);
    assert_eq!(dot(&mut m, 30, 30), 0);
    assert_eq!(dot(&mut m, 31, 30), 2);
    let a = (100..108).flat_map(|y| (100..108).map(move |x| (x, y))).filter(|&(x, y)| dot(&mut m, x, y) == 6).count();
    assert!(a > 10, "no A: {}", a);
    // SYMBOL: the colour, the angle, then the function (as the manual has them)
    let t = run_basic(&mut m, "symbol(200,100),\"A\",1,1,6,,xor:symbol(200,100),\"A\",1,1,6,,xor:symbol(300,100),\"A\",2,2,5,1,pset\n", 2);
    assert!(!t.contains("Error"), "{}", t);
    let n = |m: &mut Machine, x0: u32, y0: u32, c: u8| (y0 - 20..y0 + 20).flat_map(|y| (x0 - 20..x0 + 20).map(move |x| (x, y))).filter(|&(x, y)| dot(m, x, y) == c).count();
    assert_eq!(n(&mut m, 200, 100, 6), 0, "XORed twice");
    assert!(n(&mut m, 300, 100, 5) > 20, "turned A");
    let t = run_basic(&mut m, "symbol(300,100),\"A\",1,1,5,4\n", 2);
    assert!(t.contains("Illegal Function Call"), "{}", t);
    // CIRCLE: the function after the ratio, the start, the end and F / N
    let t = run_basic(&mut m, "circle(300,100),20,5,1,0,0,n,pset:circle(400,100),20,3,1,,,,xor\n", 2);
    assert!(!t.contains("Error"), "{}", t);
    assert_eq!(dot(&mut m, 320, 100), 5);
    // each dot once: XOR leaves no holes (none of the PSET one's dots at y 160 is
    // off), and twice clears
    let axes = |m: &mut Machine| [(420, 100), (380, 100), (400, 120), (400, 80)].map(|(x, y)| dot(m, x, y));
    let ring = |m: &mut Machine, y0: u32| (380..=420).flat_map(|x| (y0 - 20..=y0 + 20).map(move |y| (x, y))).filter(|&(x, y)| dot(m, x, y) == 3).count();
    assert_eq!(axes(&mut m), [3; 4]);
    let holes = (380..=420).flat_map(|x| (80..=120).map(move |y| (x, y))).filter(|&(x, y)| dot(&mut m, x, y + 60) == 3 && dot(&mut m, x, y) == 0).count();
    assert!(ring(&mut m, 160) > 100 && holes == 0, "XOR left {} holes", holes);
    run_basic(&mut m, "circle(400,100),20,3,1,,,,xor\n", 2);
    assert_eq!(ring(&mut m, 100), 0, "XORed twice");
    let t = run_basic(&mut m, "circle(500,100),20,3,,,,,pset\ncircle(500,100),20,3,1,0,0,x\n", 2);
    assert_eq!(dot(&mut m, 520, 100), 3);
    assert!(t.contains("Syntax Error"), "{}", t);
}

/// GET@ / PUT@: the screen's characters (with their attributes: @A), its dots
/// (G or a function) and its three planes (@A ... G) to arrays and back
#[test]
fn get_and_put_at_copy_the_screen() {
    let mut m = basic();
    // characters: a byte each, row by row
    let t = run_basic(
        &mut m,
        "cls:dim a%(4):locate 0,10:print \"HELLO\";:locate 0,11:print \"WORLD\";:get@(0,10)-(4,11),a%:put@(20,12)-(24,13),a%:locate 0,15:print a%(0);a%(4)
",
        3,
    );
    let l = lines(&m);
    assert_eq!(&l[12], "                    HELLO", "{}", t);
    assert_eq!(&l[13], "                    WORLD", "{}", t);
    assert!(l[15].starts_with(" 18501  19524"), "HE, LD: {}", t);
    // @A: the attribute before each, and PUT@A puts the colours back
    let t = run_basic(&mut m, "cls:dim b%(1):color 2:locate 3,3:print \"RG\";:color 7:get@a(3,3)-(4,3),b%:put@a(30,5)-(31,5),b%:locate 0,8:print b%(0)\n", 3);
    assert_eq!(&lines(&m)[5], "                              RG", "{}", t);
    assert!(lines(&m)[8].starts_with(&format!(" {}", 2 * 256 + 82)), "{}", t);
    assert!((0..8).any(|r| dot(&mut m, 30 * 8 + 2, 5 * 8 + r) == 2), "red R");
    // a colour for PUT@
    run_basic(&mut m, "put@(40,5)-(41,5),a%,6\n", 2);
    assert_eq!(&lines(&m)[5][40..42], "HE");
    assert!((0..8).any(|r| dot(&mut m, 40 * 8 + 2, 5 * 8 + r) == 6), "yellow H");
    // the whole screen: in blocks of 119 and more (CONT both ways)
    let t = run_basic(&mut m, "cls:dim z%(999):locate 70,20:print \"END\";:get@(0,0)-(79,24),z%:cls:put@(0,0)-(79,24),z%\n", 4);
    assert_eq!(&lines(&m)[20], &format!("{}END", " ".repeat(70)), "{}", t);

    // dots: a bit each, the colours asked for (none: all but the background)
    let t = run_basic(
        &mut m,
        "cls:dim c%(7),d%(7),e%(7):line(16,50)-(31,57),pset,2,bf:pset(16,50),4
get@(16,50)-(31,57),c%,g:get@(16,50)-(31,57),d%,g,4:get@(16,50)-(31,57),e%,g,1,4
put@(100,50)-(115,57),c%,pset,5:put@(200,50)-(215,57),d%,pset,3:locate 0,10:print c%(0);d%(0);e%(0);c%(7)
",
        4,
    );
    assert!(!t.contains("Error"), "{}", t);
    assert!(lines(&m)[10].starts_with("-1 -32768 -32768 -1"), "{}", t);
    assert_eq!(dot(&mut m, 100, 50), 5);
    assert_eq!(dot(&mut m, 115, 57), 5);
    assert_eq!(dot(&mut m, 200, 50), 3);
    assert_eq!(dot(&mut m, 201, 50), 0, "PSET puts the 0s too");
    // XOR twice clears; a long line goes in blocks (CONT)
    let t = run_basic(
        &mut m,
        "cls:dim g%(479):line(0,100)-(639,111),pset,7,b:get@(0,100)-(639,111),g%,g:cls:put@(0,100)-(639,111),g%,pset:put@(0,140)-(639,151),g%,xor,1:put@(0,140)-(639,151),g%,xor,1
",
        5,
    );
    assert!(!t.contains("Error"), "{}", t);
    assert_eq!([dot(&mut m, 0, 100), dot(&mut m, 639, 111), dot(&mut m, 320, 111), dot(&mut m, 320, 105)], [7, 7, 7, 0]);
    assert_eq!([dot(&mut m, 0, 140), dot(&mut m, 320, 151)], [0, 0], "XORed twice");

    // @A ... G: blue, red and green, each from a new byte; the colours come back
    let t = run_basic(
        &mut m,
        "cls:dim p%(14):line@(200,100)-(209,107),pset,6,bf:pset(200,100),1
get@a(200,100)-(209,107),p%,g:put@a(300,100)-(309,107),p%,pset:locate 0,20:print p%(0);p%(5);p%(10)
",
        4,
    );
    assert!(!t.contains("Error"), "{}", t);
    // 80 dots, 10 bytes a plane: blue only the first dot, red and green all but it
    assert!(lines(&m)[20].starts_with("-32768  32767  32767"), "{}", t);
    assert_eq!([dot(&mut m, 300, 100), dot(&mut m, 301, 100), dot(&mut m, 309, 107), dot(&mut m, 310, 107)], [1, 6, 6, 0]);
    run_basic(&mut m, "put@a(300,100)-(309,107),p%,xor\n", 2);
    assert_eq!([dot(&mut m, 300, 100), dot(&mut m, 305, 104)], [0, 0], "XORed with itself");

    // too small, not an array, a string array; a colour after PUT@A
    let t = run_basic(
        &mut m,
        "cls:dim s%(1),s$(9):get@(0,0)-(79,0),s%
get@(0,0)-(1,0),q%
get@(0,0)-(1,0),s$
put@a(0,0)-(1,0),s%,3
put@(0,0)-(639,0),s%,pset
",
        4,
    );
    assert_eq!(t.matches("Illegal Function Call").count(), 3, "{}", t);
    assert!(t.contains("Type Mismatch"), "{}", t);
    assert!(t.contains("Syntax Error"), "{}", t);
}

/// The program's text (0790h up to VARTAB)
fn text_bytes(m: &mut Machine) -> Vec<u8> {
    let end = u16::from_be_bytes([m.mem_read("main", 0x35).unwrap(), m.mem_read("main", 0x36).unwrap()]) as u32;
    (0x790..end).map(|a| m.mem_read("main", a).unwrap()).collect()
}

/// Numbers in the text are kept as F-BASIC keeps them (and as DumpListEditor
/// writes them): FEh, then 01h and a byte or 02h and a word for an integer, 04h and
/// a single, 08h and a double, as in memory; F2h and the number for a line number
/// after GOTO, GOSUB, THEN and ELSE; ELSE is ":" ELSE. Hex and octal, DATA, REM
/// and strings stay as typed. LIST shows them again, and they run.
#[test]
fn numbers_in_the_text_are_kept_in_binary() {
    let mut m = basic();
    let prog = "10 A=0:A=255:A=256:A=32767:A=-1
20 A=1.5:A=3.14159:A=1E10:A=1.23456789#:A=12345678
30 A=&H1F:A=&HFFFF:A=&O17:A=1%:A=1!
40 GOTO 10:GOSUB 20:IF A THEN 10 ELSE 20
50 DATA 1,2,3:PRINT \"12\":REM 123
";
    run_basic(&mut m, prog, 1);
    let l10 = b"\x00\x0AA\xE6\xFE\x01\x00:A\xE6\xFE\x01\xFF:A\xE6\xFE\x02\x01\x00:A\xE6\xFE\x02\x7F\xFF:A\xE6\xDA\xFE\x01\x01";
    // (3.14159 and 1.23456789 rounded to the nearest, as F-BASIC's own reading does)
    let l20 = b"\x00\x14A\xE6\xFE\x04\x81\x40\x00\x00:A\xE6\xFE\x04\x82\x49\x0F\xD0:A\xE6\xFE\x04\xA2\x15\x02\xF9:\
A\xE6\xFE\x08\x81\x1E\x06\x52\x14\x1E\xF0\xDC:A\xE6\xFE\x08\x98\x3C\x61\x4E\x00\x00\x00\x00";
    let l30 = b"\x00\x1EA\xE6&H1F:A\xE6&HFFFF:A\xE6&O17:A\xE6\xFE\x01\x01%:A\xE6\xFE\x04\x81\x00\x00\x00";
    let l40 = b"\x00\x28\x87\xCD \xFE\xF2\x00\x0A:\x87\xCE \xFE\xF2\x00\x14:\x89 A \xD6 \xFE\xF2\x00\x0A :\x8F \xFE\xF2\x00\x14";
    let l50 = b"\x00\x32\x83 1,2,3:\xB9 \"12\":\x8C 123";
    assert_eq!(text_bytes(&mut m), program_text(&[l10, l20, l30, l40, l50]));
    let t = run_basic(&mut m, "cls\nlist\n", 2);
    assert!(
        t.contains(
            "10 A=0:A=255:A=256:A=32767:A=-1
20 A=1.5:A=3.14159:A=1E+10:A=1.23456789:A=12345678
30 A=&H1F:A=&HFFFF:A=&O17:A=1%:A=1!
40 GOTO 10:GOSUB 20:IF A THEN 10 ELSE 20
50 DATA 1,2,3:PRINT \"12\":REM 123"
        ),
        "{}",
        t
    );
    // a double that looks like a short number, a single like an integer: "#" / "!"
    let t = run_basic(&mut m, "new\n10 a=2#:b=3!:c=40000:d=1.5#\ncls\nlist\n", 2);
    assert!(t.contains("10 A=2#:B=3!:C=40000:D=1.5#"), "{}", t);
    // they run: GOTO / GOSUB / IF ... ELSE / ON ... GOTO, FOR, WHILE, READ
    let t = run_basic(
        &mut m,
        "new
10 a=0:gosub 100:on a goto 20,30
20 print \"no\":end
30 if a=2 then 40 else 20
40 for i=1 to 3:s=s+i*1.5:next:print s;
50 while a<5:a=a+1:wend:print a;
60 read x,y$:print x;y$;&h10;
70 if a=0 then print \"no\" else print 1e3
80 end
90 data 7,ok
100 a=a+2:return
cls
run
",
        3,
    );
    assert!(t.contains(" 9  5  7 ok 16  1000\n"), "{}", t);
    // RENUM moves the line numbers in the text (they keep their size)
    let t = run_basic(&mut m, "renum 1000,10,5\ncls\nlist 1000-1020\n", 3);
    assert!(t.contains("1000 A=0:GOSUB 1045:ON A GOTO 1005,1010\n1005 PRINT \"no\":END\n1010 IF A=2 THEN 1015 ELSE 1005"), "{}", t);
    let t = run_basic(&mut m, "cls\nrun\n", 3);
    assert!(t.contains(" 9  5  7 ok 16  1000\n"), "{}", t);
}

/// USR gives the routine X = FAC1, an integer argument at 2,X (the demo tape's
/// music player takes the tune's number from there), and BREAK stops a program
/// that has turned FIRQ on for its own handler: C953h keeps it in BRKFLG
#[test]
fn usr_points_x_at_its_argument_and_break_passes_a_firq_handler() {
    let mut m = basic();
    // LDD 2,X : ADDD #1 : STD 2,X : RTS
    let t = run_basic(&mut m, "cls:new\n10 for i=0 to 7:read a:poke 24576+i,a:next:def usr1=24576:print usr1(5)\n20 data &hec,2,&hc3,0,1,&hed,2,&h39\nrun\n", 1);
    assert!(t.contains(" 6\n"), "{}", t);
    // ANDCC #BFh : RTS
    run_basic(&mut m, "cls:new\n10 poke 24576,&h1c:poke 24577,&hbf:poke 24578,&h39:exec 24576\n20 goto 20\nrun\n", 1);
    let k = key_code("Pause").unwrap();
    m.key_event(k, true);
    m.run_for(100 * MS);
    m.key_event(k, false);
    m.run_for(SEC);
    let t = text(&m);
    assert!(t.contains("Break in 20\nReady"), "{}", t);
}

/// USR with a string gives the routine X = its descriptor (length, address), and
/// what it does to the characters is seen (ZAMA ADVENTURE looks its words up so)
#[test]
fn usr_points_x_at_a_strings_descriptor() {
    let mut m = basic();
    // LDB ,X : LDY 1,X : LEAY B,Y : INC -1,Y : RTS (the last character + 1)
    let t = run_basic(
        &mut m,
        "cls:new\n10 for i=0 to 9:read a:poke 24576+i,a:next:def usr1=24576\n20 a$=\"ab\"+\"c\":b$=usr1(a$):print a$;b$;len(b$)\n30 data &he6,&h84,&h10,&hae,1,&h31,&ha5,&h6c,&h3f,&h39\nrun\n",
        1,
    );
    assert!(t.contains("abdabd 3\n"), "{}", t);
}

/// CHR$(28) and CHR$(29) move POS(0) with the cursor, round the line's ends too
/// (ZAMA ADVENTURE draws its instructions at POS(0) and steps with CHR$(28))
#[test]
fn pos_follows_the_cursor_codes() {
    let mut m = basic();
    let t = run_basic(
        &mut m,
        "cls:new\n10 width 40,25:locate 5,5:print chr$(28);:a=pos(0):print chr$(28);chr$(28);\"X\";:b=pos(0):print chr$(29);chr$(8);:c=pos(0)\n20 print chr$(31);chr$(30);:d=pos(0):locate 0,6:print chr$(29);:e=pos(0):print chr$(28);:f=pos(0):locate 9,6:print chr$(11);:g=pos(0)\n30 locate 0,10:print a;b;c;d;e;f;g\nrun\n",
        1,
    );
    assert!(t.contains(" 6  9  7  7  39  0  0"), "{}", t);
}

/// PRINT leaves the BIOS's jump at 00DEh alone: machine code run after it still gets
/// the BIOS there (OUTPUT, request 14h)
#[test]
fn the_bios_jump_in_page_0_stays_after_print() {
    let mut m = basic();
    let t = run_basic(
        &mut m,
        "cls:new\n10 clear 300,&h5fff:for i=0 to 20:read a$:poke &h6000+i,val(\"&h\"+a$):next\n20 data 8e,60,10,9d,de,39,0,0,0,0,0,0,0,0,0,0,14,0,60,18,0\n30 poke &h6015,2:poke &h6018,asc(\"H\"):poke &h6019,asc(\"I\")\n40 print 1;2,3:exec &h6000:print:print 4;:exec &h6000:print:print using \"##\";5:exec &h6000:print\nrun\n",
        2,
    );
    let hi = t.lines().filter(|l| l.trim_end().ends_with("HI")).count();
    assert_eq!(hi, 3, "{}", t);
    assert_eq!([0xDE, 0xDF, 0xE0].map(|a| m.peek("main", a).unwrap()), [0x7E, 0xF1, 0x7D]);
}

/// POS(0) and CSRLIN are where the cursor is, whatever was printed: new lines, the
/// moves up and down, line ends, the scroll area, BS where it stops, the orders
#[test]
fn pos_and_csrlin_are_the_cursors_place() {
    let mut m = basic();
    for (s, x, y) in [
        ("locate 5,5:print \"AB\";chr$(13);\"C\";chr$(10);\"D\";", 2, 7),
        ("locate 5,5:print", 0, 6),
        ("locate 5,24:print", 0, 24),
        ("locate 5,5:print chr$(31);chr$(31);chr$(30);", 5, 6),
        ("locate 5,0:print chr$(30);", 5, 24),
        ("locate 5,24:print chr$(31);", 5, 0),
        ("locate 38,5:print \"ABC\";", 1, 6),
        ("locate 5,5:print chr$(12);", 0, 0),
        ("console 3,10:locate 5,12:print chr$(31);", 5, 3),
        ("console 3,10:locate 5,12:print \"A\"", 0, 12),
        ("locate 0,5:print chr$(8);", 39, 4),
        ("locate 5,5:color 3:print chr$(8);", 5, 5),
        ("locate 5,5:print chr$(127);", 5, 5),
        ("locate 5,5:print chr$(18);chr$(9);chr$(7);\"A\";", 10, 7),
        ("locate 5,5:print chr$(19);chr$(33);\"A\";", 38, 5),
    ] {
        let t = run_basic(
            &mut m,
            &format!("new\nwidth 40,25:console 0,25:color 7:cls\n10 {}\n20 p=pos(0):l=csrlin:locate 0,8:print \"<\";p;l;\">\"\nrun\n", s),
            1,
        );
        assert!(t.contains(&format!("< {}  {} >", x, y)), "{}: {}", s, t);
    }
}

/// Line numbers go up to 65529. Typed after LIST, DELETE, EDIT, RENUM or AUTO one
/// above 32767 is a single in the text, and those take it as the line number
/// (DEMO1 on Fujitsu's demo tape has lines 51000-61070)
#[test]
fn range_statements_take_line_numbers_above_32767() {
    let mut m = basic();
    run_basic(&mut m, "100 PRINT 1\n40000 PRINT 2\n61000 PRINT 3\n", 1);
    let t = run_basic(&mut m, "cls\nlist 40000\n", 2);
    assert!(t.contains("list 40000\n40000 PRINT 2\nReady"), "{}", t);
    let t = run_basic(&mut m, "cls\nlist 61000-\n", 2);
    assert!(t.contains("list 61000-\n61000 PRINT 3\nReady"), "{}", t);
    let t = run_basic(&mut m, "cls\nlist 60000-61070\n", 2);
    assert!(t.contains("list 60000-61070\n61000 PRINT 3\nReady"), "{}", t);
    let t = run_basic(&mut m, "cls\nlist -40000\n", 2);
    assert!(t.contains("list -40000\n100 PRINT 1\n40000 PRINT 2\nReady"), "{}", t);
    let t = run_basic(&mut m, "cls\nlist 65529\n", 2);
    assert!(t.contains("list 65529\nReady"), "{}", t);
    for bad in ["list 65530", "list 70000", "list 40000.5-"] {
        let t = run_basic(&mut m, &format!("cls\n{}\n", bad), 2);
        assert!(t.contains("Syntax Error"), "{}: {}", bad, t);
    }
    let t = run_basic(&mut m, "cls\ndelete 40000\nlist\n", 2);
    assert!(t.contains("list\n100 PRINT 1\n61000 PRINT 3\nReady"), "{}", t);
    let t = run_basic(&mut m, "cls\nrenum 50000,61000,10\nlist\n", 2);
    assert!(t.contains("list\n100 PRINT 1\n50000 PRINT 3\nReady"), "{}", t);
    let t = run_basic(&mut m, "cls\nedit 50000\n", 2);
    assert!(t.contains("edit 50000\n50000 PRINT 3"), "{}", t);
}

/// The dots of F-BASIC's LINE, worked out from screens of the FM-7's own ROM: N dots
/// along and D lines (or columns), line j has every dot j*N/D to (j+1)*N/D touches
fn fm7_line((x1, y1): (i32, i32), (x2, y2): (i32, i32)) -> Vec<(i32, i32)> {
    let (dx, dy) = ((x2 - x1).abs(), (y2 - y1).abs());
    let (n, d) = (dx.max(dy) + 1, dx.min(dy) + 1);
    let (sx, sy) = ((x2 - x1).signum(), (y2 - y1).signum());
    let mut out = vec![];
    for j in 0..d {
        for i in j * n / d..=((j + 1) * n - 1) / d {
            let (a, b) = if dx >= dy { (i, j) } else { (j, i) };
            out.push((x1 + a * sx, y1 + b * sy));
        }
    }
    out
}

/// The screen's dots that are not as `want` (any colour)
fn unlike(m: &mut Machine, want: &std::collections::HashSet<(i32, i32)>) -> Vec<(i32, i32)> {
    let mut bad = vec![];
    for y in 0..184 {
        for x in 0..640 {
            if (dot(m, x as u32, y as u32) != 0) != want.contains(&(x, y)) {
                bad.push((x, y));
            }
        }
    }
    bad
}

/// LINE draws the dots of the FM-7's own F-BASIC from either end (THE LOST WORLD
/// paints its pictures by the areas they leave)
#[test]
fn line_draws_f_basics_dots() {
    assert_eq!(fm7_line((0, 12), (60, 13)).iter().filter(|p| p.0 == 30).count(), 2, "a step's dot is in both lines");
    let mut m = basic();
    let t = run_basic(
        &mut m,
        "new
10 cls:for s=0 to 7:read w,h:for d=0 to 3
20 x=s*80:y=d*46:u=x+w:v=y+h
30 if d and 1 then swap x,u
40 if d and 2 then swap y,v
50 line(x,y)-(u,v),pset,7:next d,s
60 goto 60
70 data 69,24,52,37,59,8,45,45,24,44,9,43,37,40,3,42
run
",
        6,
    );
    assert!(!t.contains("Error"), "{}", t);
    let mut want = std::collections::HashSet::new();
    for (s, (w, h)) in (0..).zip([(69, 24), (52, 37), (59, 8), (45, 45), (24, 44), (9, 43), (37, 40), (3, 42)]) {
        for d in 0..4 {
            let (x, y) = (s * 80, d * 46);
            let (a, b) = if d == 1 || d == 2 { ((x + w, y), (x, y + h)) } else { ((x, y), (x + w, y + h)) };
            want.extend(fm7_line(a, b));
        }
    }
    let bad = unlike(&mut m, &want);
    assert!(bad.is_empty(), "{} dots: {:?}", bad.len(), &bad[..bad.len().min(8)]);
}

/// CIRCLE draws the dots of the FM-7's own F-BASIC: lines between points 1/64 turn
/// apart, r cos and r sin cut to whole dots, the second then x the ratio (cut to
/// 1/256) and cut again; a point off the screen is at its edge; an arc's ends are
/// rounded to 1/64 turn (the tape's 7 closes on its lines)
#[test]
fn circle_draws_f_basics_dots() {
    let mut m = basic();
    let t = run_basic(
        &mut m,
        "new
10 cls:for i=1 to 12:read x,y,r,k:circle(x,y),r,7,k:next
20 circle(300,130),90,7,.5,0,.208
30 circle(300,130),70,7,.5,.5,0
40 circle(300,130),50,7,.5,.7,.3
50 goto 50
60 data 100,50,96,.4495,100,50,60,.4495,100,50,24,.4495,100,50,12,.4495
70 data 300,40,72,.4495,300,40,6,.4495,470,50,60,.28,470,50,36,.28
80 data 590,50,44,2,470,130.6,60,.7,470,130.6,24,1,100,130.4,18,.44
run
",
        8,
    );
    assert!(!t.contains("Error"), "{}", t);
    let mut want = std::collections::HashSet::new();
    let mut arc = |x: i32, y: i32, r: f64, k: i32, from: i32, to: i32| {
        let pt = |i: i32| {
            let (s, c) = (i as f64 * std::f64::consts::PI / 32.0).sin_cos();
            let cut = |v: f64| (v.abs() + 1e-6) as i32;
            let down = k * cut(r * s) / 256 * if s < 0.0 { -1 } else { 1 };
            ((x + cut(r * c) * if c < 0.0 { -1 } else { 1 }).clamp(0, 639), (y + down).clamp(0, 199))
        };
        for i in from..to {
            want.extend(fm7_line(pt(i), pt(i + 1)));
        }
    };
    for (x, y, r, k) in [
        (100, 50, 96., 115),
        (100, 50, 60., 115),
        (100, 50, 24., 115),
        (100, 50, 12., 115),
        (300, 40, 72., 115),
        (300, 40, 6., 115),
        (470, 50, 60., 71),
        (470, 50, 36., 71),
        (590, 50, 44., 512),
        (470, 131, 60., 179),
        (470, 131, 24., 256),
        (100, 130, 18., 112),
    ] {
        arc(x, y, r, k, 0, 64);
    }
    arc(300, 130, 90., 128, 0, 13);
    arc(300, 130, 70., 128, 32, 64);
    arc(300, 130, 50., 128, 45, 64 + 19);
    let bad = unlike(&mut m, &want);
    assert!(bad.is_empty(), "{} dots: {:?}", bad.len(), &bad[..bad.len().min(8)]);
}

/// PAINT goes up, down, left and right, not through a 45 degree line's corners
#[test]
fn paint_stops_at_a_slanted_line() {
    let mut m = basic();
    run_basic(&mut m, "cls:line(100,50)-(136,86),pset,7,b:line(100,50)-(136,86),pset,7:paint(130,56),2,7\n", 3);
    run_basic(&mut m, "line(200,50)-(236,86),pset,7,b:line(200,86)-(236,50),pset,7:paint(230,80),2,7\n", 3);
    for (x0, up) in [(100, false), (200, true)] {
        for y in 1..36i32 {
            for x in 1..36i32 {
                let side = if up { x + y - 36 } else { x - y };
                let want = [0, 7, 2][(side.signum() + 1) as usize];
                assert_eq!(dot(&mut m, x0 + x as u32, 50 + y as u32), want, "({}, {})", x, y);
            }
        }
    }
}

/// The demonstration tape's DEMO2: the O of its logo (XY 0.95) is painted from a
/// dot under its inner curve's top, and the car's wheel (centre y 137.2, height
/// 7.92) starts at y 130, so erasing to y 129 leaves its top line (else the PAINT
/// in the wheel floods the screen)
#[test]
fn demo2s_o_is_painted_and_its_wheel_keeps_its_top() {
    let mut m = basic();
    let t = run_basic(
        &mut m,
        "new
10 cls:xx=220:yy=20:a=.4495*.95
20 circle(xx+19,yy+9*.95),22,,a,3,.7:line(xx+13,yy+18*.95)-(xx+27,yy+18*.95),pset
30 circle(xx+21,yy+9*.95),22,,a,.8,.2:line(xx+27,yy)-(xx+13,yy),pset
40 circle(xx+20,yy+7*.95),10,,a,.5,0:line(xx+10,yy+7*.95)-(xx+10,yy+11*.95),pset
50 circle(xx+20,yy+11*.95),10,,a,0,.5:line(xx+30,yy+11*.95)-(xx+30,yy+7*.95),pset
60 paint(xx+18,yy+2*.95)
70 circle(503,137.2),18,7,1.1*.4
run
",
        8,
    );
    assert!(!t.contains("Error"), "{}", t);
    assert_eq!((dot(&mut m, 238, 22), dot(&mut m, 226, 28), dot(&mut m, 240, 28)), (7, 7, 0), "the O's ring painted, not its hole");
    assert_eq!((dot(&mut m, 503, 129), dot(&mut m, 503, 130)), (0, 7), "the wheel's top");
}

/// The demonstration tape's DEMO21: the pie charts' disc is rings of growing
/// ellipses, each painted from its right side, up the ring's side and over its top
#[test]
fn demo21s_rings_are_all_painted() {
    let mut m = basic();
    let t = run_basic(&mut m, "cls:for a=12 to 96 step 6:circle(320,110),a,7,.4495:paint(318+a,110),7:next\n", 12);
    assert!(!t.contains("Error"), "{}", t);
    let mut holes = vec![];
    for y in 72..149 {
        for x in 230..411 {
            let (u, v) = ((x as f64 - 320.0) / 93.0, (y as f64 - 110.0) / 40.0);
            if u * u + v * v < 1.0 && dot(&mut m, x, y) != 7 {
                holes.push((x, y));
            }
        }
    }
    assert!(holes.is_empty(), "{} dots left: {:?}", holes.len(), &holes[..holes.len().min(8)]);
}

/// The clock: FM-7-COMPAT's RP5C01 gives DATE$ and TIME$ at power on and keeps
/// what DATE$= and TIME$= set; TIME (seconds) and DATE (the day of the year)
#[test]
fn date_and_time_come_from_the_clock() {
    let mut m = basic();
    let t = run_basic(&mut m, "print date$;\"/\";time$\n", 1);
    assert!(!t.contains("00/00/00/"), "{}", t);
    let t = run_basic(&mut m, "cls\ntime$=\"10:20:30\":date$=\"86/03/02\":print time;date\n", 1);
    assert!(t.contains(" 37230  61"), "{}", t);
    m.reset();
    m.run_for(2 * SEC);
    let t = run_basic(&mut m, "cls\nprint date$;\" \";left$(time$,5)\n", 1);
    assert!(t.contains("86/03/02 10:20"), "{}", t);
}

/// ON INTERVAL, ON TIME$ and ON KEY(n) GOSUB, through the sub system's timers and
/// PF keys; RETURN with a line
#[test]
fn event_traps_call_their_subroutines() {
    let mut m = basic();
    let t = run_basic(&mut m, "10 on interval gosub 200:interval 1:interval on
20 on time gosub 300:time$=\"10:20:30\":time \"10:20:32\":time on
30 if c<3 then 30
40 interval off:print \"end\";c;t:end
200 c=c+1:print \"I\";:return
300 t=1:print \"T\";:return
run
", 5);
    assert!(t.contains("T") && t.contains("end 3  1"), "{}", t);
    let t = run_basic(&mut m, "new\ncls\n10 on key(1) gosub 100:key(1) on
20 if k<2 then 20
30 key(1) off:print \"end\":end
100 k=k+1:print \"K\";k:return 20
run
", 1);
    assert!(t.trim_end().ends_with("run"), "waits for F1: {}", t);
    let f1 = key_code("F1").unwrap();
    for _ in 0..2 {
        m.key_event(f1, true);
        m.run_for(60 * MS);
        m.key_event(f1, false);
        m.run_for(500 * MS);
    }
    let t = text(&m);
    assert!(t.contains("K 1\nK 2\nend"), "{}", t);
}

/// PRINT USING as the F-BASIC manual has it: fixed fields, **, the yen sign (5Ch),
/// ^^^^ (D for a double), _ ; INSTR of ""
#[test]
fn print_using_formats_numbers() {
    let mut m = basic();
    let t = run_basic(&mut m, "y$=chr$(92)
print using \"######.#\";12345
print using \"#.#\";1.25;2
print using \"**##.###  \"+y$+y$+\"######\";62.35;-160
print using \"#####^^^^\";3.251e12
print using \"####^^^^\";12345.6:print using \"##.##^^^^\";-0.000123#;1234
print using \"####_!\";65537
print using \"&   &@\";\"BASIC1\";\"x\"
print instr(\"abc\",\"\");instr(2,\"abc\",\"\")
", 2);
    for s in [" 12345.0\n", "1.32.0\n", "**62.350     -\\160\n", " 3251E+09\n", " 123E+02\n-1.23D-04 1.23E+03\n", "65537!\n", "BASICx\n", " 1  2\n"] {
        assert!(t.contains(s), "{:?}: {}", s, t);
    }
}

/// ELSE after THEN's statements skips the rest of the line even when a number
/// there holds a 0 byte (ELSE Y=0, ELSE 1280 = 0500h)
#[test]
fn else_skips_numbers_with_a_zero_byte() {
    let mut m = basic();
    let t = run_basic(&mut m, "10 s=20:if s=>16 then y=16 :else y=0
20 if s>0 then z=1:else 1280
30 print \"ok\";y;z:end
1280 print \"bad\"
run
", 2);
    assert!(t.contains("ok 16  1\nReady"), "{}", t);
}

/// COLOR, then LOCATE: the colour change (SF) goes to the old cursor's cell, which
/// is empty, and must not blank the graphics there
#[test]
fn color_before_locate_keeps_the_graphics_under_the_old_cursor() {
    let mut m = basic();
    let t = run_basic(&mut m, "width 40,25:console 24,1,0,0:line(0,0)-(639,199),pset,5,bf:locate 34,15:print 50:color 6:locate 0,24:print \" *\";\n", 3);
    assert!(!t.contains("Error"), "{}", t);
    // the cursor was at column 0 of line 16 (dots 0-15, 128-135)
    assert!((0..16).all(|x| (128..136).all(|y| dot(&mut m, x, y) == 5)), "{}", t);
}

/// SCREEN waits for the text sent before it: drawn with the old planes (DEMO21's
/// LOCK, printed on the blue plane just before SCREEN 2,3)
#[test]
fn screen_lets_the_text_before_it_finish_on_the_old_planes() {
    let mut m = basic();
    let t = run_basic(&mut m, "cls:screen 1,7:locate 38,7:color 7:print \"LOCK\":screen 7,7\n", 2);
    let mut lit = 0;
    for y in 56..64 {
        for x in 304..336 {
            let c = dot(&mut m, x, y);
            assert!(c == 0 || c == 1, "dot ({}, {}) is {}: {}", x, y, c, t);
            lit += (c == 1) as u32;
        }
    }
    assert!(lit > 20, "{}", t);
}

/// POINT: -1 for a dot that is set (any colour), 0 for one that is not, and off the
/// screen (the F-BASIC manual; DEMO21's last scene waits for the -1)
#[test]
fn point_is_minus_one_for_a_set_dot() {
    let mut m = basic();
    let t = run_basic(&mut m, "cls:pset(320,100,7):pset(10,10,2):print point(320,100);point(321,100);point(10,10);point(700,0)\n", 2);
    assert!(t.contains("-1  0 -1  0"), "{}", t);
}

/// The same with a character left in that cell (INOUE's map, printed as text and
/// then erased with LINE BF): the colour change does not draw it again
#[test]
fn color_does_not_redraw_a_character_under_the_cursor() {
    let mut m = basic();
    let t = run_basic(&mut m, "width 40,25:console 24,1,0,0:locate 0,16:print chr$(&HFE);:line(0,0)-(639,199),pset,0,bf:locate 34,15:print using \"#####\";50:color 6:locate 0,24:print \" *\";\n", 3);
    assert!(!t.contains("Error"), "{}", t);
    assert!((0..16).all(|x| (128..136).all(|y| dot(&mut m, x, y) == 0)), "{}", t);
}

/// CIRCLE: 0.4495 when the ratio is left out (round on the screen), arcs from the
/// start to the end (0 right, 0.25 down), F filled; PRINT@ draws kanji
#[test]
fn circle_draws_arcs_and_fills_and_print_at_draws_kanji() {
    let mut m = basic();
    let t = run_basic(&mut m, "cls:circle(320,100),50,7\n", 2);
    assert!(!t.contains("Error"), "{}", t);
    assert_eq!((dot(&mut m, 370, 100), dot(&mut m, 320, 78), dot(&mut m, 320, 77)), (7, 7, 0));
    run_basic(&mut m, "cls:circle(320,100),50,6,,0,0.25\n", 2);
    assert_eq!((dot(&mut m, 370, 100), dot(&mut m, 320, 122), dot(&mut m, 270, 100), dot(&mut m, 320, 78)), (6, 6, 0, 0));
    run_basic(&mut m, "cls:circle(100,100),30,2,,,,f:circle(300,100),30,4,,0.75,0.25,f\n", 3);
    assert_eq!((dot(&mut m, 100, 100), dot(&mut m, 125, 100), dot(&mut m, 100, 108)), (2, 2, 2));
    assert_eq!((dot(&mut m, 320, 100), dot(&mut m, 280, 100), dot(&mut m, 300, 100)), (4, 0, 4));
    // PRINT@: 16 x 16 at the graphic position, then on to the right
    let t = run_basic(&mut m, "cls:color 5:print@(16,16),&H3441;&H2422:color 7\n", 2);
    assert!(!t.contains("Error"), "{}", t);
    let n = |m: &mut Machine, x0: u32| (16..32).flat_map(|y| (x0..x0 + 16).map(move |x| (x, y))).filter(|&(x, y)| dot(m, x, y) == 5).count();
    assert!(n(&mut m, 16) > 30 && n(&mut m, 32) > 10, "{} {}", n(&mut m, 16), n(&mut m, 32));
}

/// LINE with a string (the manual's form 1): lines and boxes of its first character
/// at text positions, with a colour and B / BF after it
#[test]
fn line_with_a_string_draws_characters() {
    let mut m = basic();
    let t = run_basic(&mut m, "cls
line@(5,10)-(15,10),\"A\"
line@-(25,17),\"BASIC\",1,B
line@(27,10)-(30,12),\"C\",4,BF
", 2);
    assert!(!t.contains("Error"), "{}", t);
    let l = lines(&m);
    assert_eq!(&l[10][5..31], "AAAAAAAAAABBBBBBBBBBB CCCC");
    assert_eq!(&l[11][15..31], "B         B CCCC");
    assert_eq!(&l[17][15..26], "BBBBBBBBBBB");
    let blue = (80..88).flat_map(|y| (120..128).map(move |x| (x, y))).filter(|&(x, y)| dot(&mut m, x, y) == 1).count();
    assert!(blue > 5, "B in blue: {}", blue);
}

/// MON: M changes bytes (RETURN keeps one), D shows them, a letter goes back
#[test]
fn mon_changes_and_shows_memory() {
    let mut m = basic();
    let t = run_basic(&mut m, "cls\nmon\nm5000\n20\n\n9\nx\nd5000\n", 2);
    assert!(t.contains("*m5000\n5000 00-20\n5001 00-\n5002 00-9\n5003 00-x\n*d5000\n5000 20 00 09 00"), "{}", t);
}

// What Fujitsu's FM-7 demonstration tape (DEMO1, DEMO2, DEMO21: programs that
// keep 30-50 bytes of string space and drive the screen hard) needs.

/// A string in the program text (a literal, a DATA item) is not copied to the
/// string space: a variable points at it, as in F-BASIC (MID$ = copies it first, so
/// the program stays as it is). A full string space is collected and used again.
#[test]
fn strings_in_the_text_take_no_string_space_and_a_full_one_is_collected() {
    let mut m = basic();
    let t = run_basic(&mut m, "10 clear 50
20 for i=1 to 20:restore 100:read a$,b$:next
30 c$=\"1234567890123456789012345678901234567890\":d$=c$
40 for i=1 to 60:e$=str$(i):next
50 print len(a$);len(b$);len(d$);fre(\"\");e$
60 mid$(c$,1,1)=\"X\":print left$(c$,3);fre(\"\")
100 data \"123456789012345678901234567890\",  ABCDEFGHIJKLMNOPQRSTUVWXYZ1234
run
list 30
", 3);
    assert!(t.contains(" 30  30  40  47  60\nX23 7\nReady"), "{}", t);
    assert!(t.contains("\n30 C$=\"1234567890123456789012345678901234567890\":D$=C$\n"), "{}", t);
}

/// WHILE with a string comparison: it finds its frame after the condition (the
/// comparison used the counter it was kept in, and WEND had no WHILE)
#[test]
fn while_compares_strings() {
    let mut m = basic();
    let t = run_basic(&mut m, "10 a$=\"\":while a$<>\"AAA\":a$=a$+\"A\":wend:print a$;len(a$)\nrun\n", 2);
    assert!(t.contains("AAA 3\nReady"), "{}", t);
}

/// \ and MOD of a real (rounding it used the divisor's place: Division By Zero)
#[test]
fn integer_division_and_mod_of_a_real() {
    let mut m = basic();
    let t = run_basic(&mut m, "x=600:print x\\256;x mod 256;-x\\7;-x mod 7;x\\2.6\n", 2);
    assert!(t.contains(" 2  88 -85 -5  200\nReady"), "{}", t);
}

/// LOCATE to the line after the last is the last line (the tape does LOCATE 0,25 on
/// 25 lines, then scrolls the screen away); one more is an error
#[test]
fn locate_takes_the_line_after_the_last() {
    let mut m = basic();
    let t = run_basic(&mut m, "width 80,25:console 0,25:locate 0,25:print \"Q\";:locate 5,0\n", 2);
    assert!(!t.contains("Error") && lines(&m)[24] == "Q", "{}", t);
    let t = run_basic(&mut m, "cls:locate 0,26\n", 2);
    assert!(t.contains("Illegal Function Call"), "{}", t);
}

/// CIRCLE's start and end past a whole turn: the whole turns go (the tape draws a
/// letter from 3 to 0.7)
#[test]
fn circle_drops_whole_turns() {
    let mut m = basic();
    let t = run_basic(&mut m, "cls:circle(320,100),50,6,,3,1.25\n", 2);
    assert!(!t.contains("Error"), "{}", t);
    assert_eq!((dot(&mut m, 370, 100), dot(&mut m, 320, 122), dot(&mut m, 270, 100), dot(&mut m, 320, 78)), (6, 6, 0, 0));
}

/// COLOR = (palette, colour): the colour's 3 bits go to the register (the tape
/// gives RND*8, which can round to 8); the palette must be 0-7
#[test]
fn palette_colours_keep_three_bits() {
    let mut m = basic();
    let t = run_basic(&mut m, "color=(1,8):color=(2,13)\n", 1);
    assert!(!t.contains("Error"), "{}", t);
    assert_eq!((m.io_read("main_io", 0xFD39).unwrap() & 7, m.io_read("main_io", 0xFD3A).unwrap() & 7), (0, 5));
    let t = run_basic(&mut m, "color=(8,1)\n", 1);
    assert!(t.contains("Illegal Function Call"), "{}", t);
}

/// LOAD shows "Found:name" as soon as it has the header, not when the program is in
#[test]
fn load_shows_the_name_it_found_at_once() {
    let rem = [0x8Cu8; 1].iter().chain([b'A'; 60].iter()).copied().collect::<Vec<u8>>();
    let ls: Vec<Vec<u8>> = (1..=30u16).map(|n| [(n * 10).to_be_bytes().as_slice(), &rem].concat()).collect();
    let lr: Vec<&[u8]> = ls.iter().map(|l| l.as_slice()).collect();
    let mut data = vec![0xFF, 0xFF, 0xFF];
    data.extend(program_text(&lr));
    let mut head = b"LONG    ".to_vec();
    head.resize(20, 0);
    let mut tape = vec![0xFF; 100];
    tape.extend(tape_block(0, &head));
    for c in data.chunks(255) {
        tape.extend(tape_block(1, c));
    }
    tape.extend(tape_block(0xFF, &[]));
    let mut m = basic();
    m.insert_media("tape", t77(&tape), "long.t77").unwrap();
    m.media_command("tape", MediaCmd::Play).unwrap();
    // the header is in after about 2 s, the 8 blocks of the program take 15 more
    let t = run_basic(&mut m, "load\n", 4);
    assert!(t.contains("load\n\nSearching\nFound:LONG") && !t.ends_with("Ready"), "{}", t);
    let t = run_basic(&mut m, "", 30);
    assert!(t.trim_end().ends_with("Found:LONG\nReady"), "{}", t);
    let t = run_basic(&mut m, "list 300\n", 2);
    assert!(t.contains("300 REMAAAAAAAAAA"), "{}", t);
}

// ---------------------------------------------------------------- disk BASIC

/// CHAIN (grammar manual p.25): ALL keeps the variables and arrays (a string from
/// the old text too), a line starts it there, without ALL they are cleared, and
/// MERGE joins an ascii file's lines after DELETE's go.
#[test]
fn chain_runs_another_program() {
    let mut m = disk_basic();
    let t = run_basic(&mut m, "new\n10 print \"A=\";a;b$;c(2);d%(1)\n20 print \"line 20\";a\nsave \"0:SUB\"\n", 3);
    assert!(!t.contains("Error"), "{}", t);
    let t = run_basic(&mut m, "new\n100 print \"m\";a;b$\nsave \"0:MRG\",a\n", 3);
    assert!(!t.contains("Error"), "{}", t);
    let t = run_basic(&mut m, "new\n10 a=123:b$=\"lit\":dim c(5):c(2)=7:d%(1)=-4\n20 chain \"0:SUB\",,all\ncls\nrun\n", 3);
    assert!(t.contains("A= 123 lit 7 -4\nline 20 123\nReady"), "all: {}", t);
    let t = run_basic(&mut m, "new\n10 a=5:chain \"0:SUB\",20\ncls\nrun\n", 3);
    assert!(t.contains("line 20 0\nReady") && !t.contains("A="), "a line, no ALL: {}", t);
    let t = run_basic(&mut m, "new\n10 a=9:b$=\"x\"+\"y\"\n20 chain merge \"0:MRG\",100,all,delete 10\ncls\nrun\n", 3);
    assert!(t.contains("m 9 xy\nReady"), "merge: {}", t);
    let t = run_basic(&mut m, "cls\nlist\n", 1);
    assert!(t.contains("20 CHAIN") && t.contains("100 PRINT") && !t.contains("10 A=9"), "merged: {}", t);
}

/// On a cassette PRINT # ends each item with a CR (the manual: no separator is
/// needed), so INPUT # reads back a string followed by numbers (BLUE-DREAM's save:
/// PRINT #1,N$,TA2,...); on a disk the program writes the commas, and a number's
/// field takes the "," after its space; ":" ends a field too.
#[test]
fn print_file_items_read_back() {
    let mut m = basic();
    m.media_command("tape", MediaCmd::NewBlank).unwrap();
    m.media_command("tape", MediaCmd::Record).unwrap();
    let t = run_basic(&mut m, "open \"o\",#1,\"D\":print #1,\"hiro\",1,2;3:close\n", 6);
    assert!(!t.contains("Error"), "{}", t);
    m.media_command("tape", MediaCmd::Rewind).unwrap();
    m.media_command("tape", MediaCmd::Play).unwrap();
    let t = run_basic(&mut m, "cls\nopen \"i\",#1,\"D\":input #1,a$,b:line input #1,c$:line input #1,d$:print a$;b;\"/\";c$;\"/\";d$;eof(1):close\n", 6);
    assert!(t.contains("hiro 1 / 2 / 3 -1"), "tape: {}", t);
    let mut m = disk_basic();
    run_basic(&mut m, "open \"o\",#1,\"0:D\":print #1,1;\",\";\"x\";\",\";2:print #1,\"p:q\":close\n", 3);
    let t = run_basic(&mut m, "cls\nopen \"i\",#1,\"0:D\":input #1,a,b$,c,d$,e$:close:print a;\"/\";b$;\"/\";c;\"/\";d$;e$\n", 3);
    assert!(t.contains(" 1 /x/ 2 /pq"), "disk: {}", t);
}

/// COMMON (COM MON, skipped when run) names what CHAIN without ALL passes: the
/// variables and the arrays ("name()"; one not there is an Illegal Function Call).
#[test]
fn common_names_what_chain_passes() {
    let mut m = disk_basic();
    let t = run_basic(&mut m, "new\n10 print a;b$;c(2);d%(1);e;f$\nsave \"0:SUB\"\n", 3);
    assert!(!t.contains("Error"), "{}", t);
    let t = run_basic(&mut m, "new\n10 common a,b$,c(),d%()\n20 a=1:b$=\"s\":dim c(3):c(2)=5:d%(1)=7:e=9:f$=\"x\"\n30 common a:chain \"0:SUB\"\ncls\nlist\nrun\n", 4);
    assert!(t.contains("10 COMMON A,B$,C(),D%()\n"), "list: {}", t);
    assert!(t.contains(" 1 s 5  7  0\nReady"), "common: {}", t);
    let t = run_basic(&mut m, "new\n10 common z()\n20 chain \"0:SUB\"\ncls\nrun\n", 3);
    assert!(t.contains("Illegal Function Call in 20"), "no array: {}", t);
    // "COM MON" is COM's, not COMMON
    let t = run_basic(&mut m, "new\n10 com mon a\ncls\nlist\nrun\n", 3);
    assert!(t.contains("10 COM MON A\n") && t.contains("Syntax Error in 10"), "com mon: {}", t);
}

/// The line input at D807h reads a line of file DEVNUM (BFh) into LBUF when that is
/// set, the carry set at the file's end (the K Compiler reads its source so).
#[test]
fn line_input_d807_reads_the_file_in_devnum() {
    let mut m = disk_basic();
    let prog = "new\n10 for i=0 to 16:read a:poke &h3000+i,a:next\n\
        20 data &hc6,1,&hf7,0,&hbf,&hbd,&hd8,7,&h1f,&ha8,&hb7,&h30,&hf0,&h7f,0,&hbf,&h39\n\
        30 open \"o\",#1,\"0:T\":print #1,\"AB\":print #1,\"CD\":close\n\
        40 open \"i\",#1,\"0:T\"\n\
        50 for j=1 to 3:poke &h43d,0:exec &h3000:print peek(&h30f0) and 1;peek(&h43d);peek(&h43e);peek(&h43f):next:close\n\
        cls\nrun\n";
    let t = run_basic(&mut m, prog, 5);
    assert!(t.contains(" 0  65  66  0\n 0  67  68  0\n 1  0  68  0\nReady"), "{}", t);
}

/// LOAD? ["name"] reads a tape file through and checks its blocks' sums (Device I/O
/// Error), keeping nothing; no name: the first file. "?" stays "?" after LOAD.
#[test]
fn load_check_reads_a_tape_file_through() {
    let mut head = b"P       ".to_vec();
    head.resize(20, 0);
    let mut data = vec![0xFF, 0xFF, 0xFF];
    data.extend_from_slice(&program_text(&[&[0x00, 0x0A, 0x82]]));
    let mut tape = vec![0xFF; 100];
    tape.extend(tape_block(0, &head));
    tape.extend(tape_block(1, &data));
    tape.extend(tape_block(0xFF, &[]));
    let mut m = basic();
    m.insert_media("tape", t77(&tape), "p.t77").unwrap();
    m.media_command("tape", MediaCmd::Play).unwrap();
    let t = run_basic(&mut m, "new\n20 print 1\nload?\"P\"\ncls\nlist\n", 6);
    assert!(t.contains("20 PRINT 1\n") && !t.contains("Error"), "{}", t);
    let t = run_basic(&mut m, "cls\n30 load?\nlist 30\n", 2);
    assert!(t.contains("30 LOAD?\n"), "list: {}", t);
    let n = tape.len();
    tape[n - 29 - 4 - 1 - 3] ^= 1; // a byte of the text (before its sum, the gap, the end block)
    m.insert_media("tape", t77(&tape), "p.t77").unwrap();
    m.media_command("tape", MediaCmd::Play).unwrap();
    let t = run_basic(&mut m, "cls\nload?\n", 6);
    assert!(t.contains("Device I/O Error"), "bad sum: {}", t);
}

/// The machine at the disk BASIC's "Ready", booted from the system disk
/// fm7_system_disk() makes, the questions answered with RETURN.
fn disk_basic() -> Machine {
    disk_basic_with("", "")
}

/// ... with these answers to "How many disk drives" and "How many disk files"
fn disk_basic_with(drives: &str, files: &str) -> Machine {
    let mut m = machine();
    m.insert_media("fdd0", emu_modules::fm7_system_disk(), "sys.d77").unwrap();
    m.reset();
    m.run_for(4 * SEC);
    let t = text(&m);
    assert!(t.starts_with("DISK VERSION\nHow many disk drives     ?"), "no question: {}", t);
    run_basic(&mut m, &format!("{}\n", drives), 1);
    let t = text(&m);
    assert!(t.contains("How many disk files(0-15)?"), "no question: {}", t);
    let t = run_basic(&mut m, &format!("{}\n", files), 1);
    assert!(t.contains("\n\nFake-BASIC Version 3.0 (Disk)\nCopyright (c) 2026 WILDTREE/CLAUDE\n"), "no disk BASIC: {}", t);
    assert!(t.contains(" Bytes Free\n\nReady"), "{}", t);
    m
}

/// The PF keys' strings in the sub system (D2C0h: 16 bytes each, its length first)
fn pf_keys(m: &mut Machine) -> Vec<String> {
    (0..10u32)
        .map(|k| {
            let a = 0xD2C0 + k * 16;
            let n = m.mem_read("sub", a).unwrap() as u32;
            (1..=n).map(|i| m.mem_read("sub", a + i).unwrap() as char).collect()
        })
        .collect()
}

/// The PF keys start as the FM-7's manual has them, in ROM mode and in DISK mode
#[test]
fn the_pf_keys_start_as_the_manual_has_them() {
    let rom = ["AUTO ", "LIST\r", "RUN\r", "CONT\r", "LLIST\r", "LOAD\r", "SAVE\"", "?DATE$,TIME$\r", "SCREEN 7,7\r", "HARDC\r"];
    let disk = ["AUTO", "LIST\r", "RUN\r", "CONT\r", "LLIST\r", "LOAD\"", "SAVE\"", "FILES", "SCREEN 7,7\r", "HARDC\r"];
    assert_eq!(pf_keys(&mut basic()), rom);
    let mut m = disk_basic();
    assert_eq!(pf_keys(&mut m), disk);
    // PF2 types LIST and RETURN
    run_basic(&mut m, "10 rem pf\n", 1);
    m.key_event(key_code("F2").unwrap(), true);
    m.run_for(50 * MS);
    m.key_event(key_code("F2").unwrap(), false);
    m.run_for(SEC);
    assert!(text(&m).contains("LIST\n10 REM pf\nReady"), "{}", text(&m));
}

/// The free bytes of the banner
fn bytes_free(t: &str) -> u32 {
    let l = t.lines().find(|l| l.ends_with(" Bytes Free")).expect("Bytes Free");
    l.trim_end_matches(" Bytes Free").trim().parse().unwrap()
}

/// The drives and files asked at the start: their buffers come off the free
/// memory, and drive and file numbers beyond them are errors
#[test]
fn the_disk_basic_asks_how_many_drives_and_files() {
    let full = bytes_free(&text(&disk_basic()));
    let mut m = disk_basic_with("1", "1");
    let t = text(&m);
    assert!(t.contains("How many disk drives     ?1\nHow many disk files(0-15)?1\n"), "{}", t);
    // 3 drives' FAT buffers (154 bytes) and 2 files' blocks (272 bytes) less
    assert_eq!(bytes_free(&t), full + 3 * 154 + 2 * 272, "{}", t);
    let t = run_basic(&mut m, "cls\nfiles \"1:\"\nopen \"o\",#2,\"X\"\nopen \"o\",#1,\"X\":print #1,1:close\nfiles\n", 4);
    assert!(t.contains("Device Unavailable\nReady\nopen \"o\",#2,\"X\"\nBad File Number\nReady"), "{}", t);
    assert!(t.contains("X        1 A S 1"), "{}", t);
    // out of range: asked again
    let mut m = machine();
    m.insert_media("fdd0", emu_modules::fm7_system_disk(), "sys.d77").unwrap();
    m.reset();
    m.run_for(4 * SEC);
    let t = run_basic(&mut m, "5\n2\n16\n0\n", 2);
    assert!(t.contains("?5\nHow many disk drives     ?2\nHow many disk files(0-15)?16\nHow many disk files(0-15)?0\n"), "{}", t);
    assert!(t.contains("Ready"), "{}", t);
}

/// DISK mode's memory map is F-BASIC V3.0's (Fujitsu's technical book, figure 2-1):
/// the file buffers before the text, the disk BASIC from 71D6h, all up to 71D5h the
/// user's, whatever the answers
#[test]
fn the_disk_basic_is_above_71d6_and_its_buffers_before_the_text() {
    let word = |m: &Machine, a: u32| (m.peek("main", a).unwrap() as u32) << 8 | m.peek("main", a + 1).unwrap() as u32;
    for (drives, files, text_at) in [("", "", 0x790 + 512 + 4 * 154 + 4 * 272 + 1), ("1", "0", 0x790 + 512 + 154 + 272 + 1), ("4", "15", 0x790 + 512 + 4 * 154 + 16 * 272 + 1)] {
        let mut m = disk_basic_with(drives, files);
        assert_eq!(word(&m, 0x71D6), 0x790, "the file buffers");
        assert_eq!(word(&m, 0x33), text_at, "the text");
        assert_eq!((word(&m, 0x45), word(&m, 0x59D)), (0x71D5, 0x71D5), "the user's last byte");
        // all the user's memory filled, to its last byte, while a file is open
        if files != "0" {
            let t = run_basic(
                &mut m,
                "new
10 clear 100,&h6000:open \"o\",#1,\"A\":print #1,\"one\"
20 for i=&h6000 to &h71d5:poke i,&ha5:next
30 print #1,\"two\":close
40 open \"i\",#1,\"A\":input #1,a$,b$:close:print a$;b$;dskf(0)
run
",
                40,
            );
            assert!(t.contains("\nonetwo "), "{:?} {:?}: {}", drives, files, t);
        }
        // a limit that leaves the program no room, or past 71D5h: it stays as it was
        let top = word(&m, 0x45);
        let t = run_basic(&mut m, "cls:clear 100,&h900\n", 1);
        assert!(t.contains("Out of Memory"), "{}", t);
        let t = run_basic(&mut m, "cls:clear 100,&h71d7\n", 1);
        assert!(t.contains("Illegal Function Call"), "{}", t);
        assert_eq!(word(&m, 0x45), top);
    }
}

/// LOADM up to 6BFFh with a random file open (THE LOST WORLD's DAT->PIC), whatever
/// the answers for the drives with 1 file, and with the default ones: the buffers of
/// the file, of the LOADM and the FATs are above it. It gave Bad File Mode, or
/// spoiled the FAT the next PUT wrote to the disk.
#[test]
fn loadm_up_to_6bff_leaves_the_disk_buffers_alone() {
    for (drives, files) in [("", ""), ("1", "1"), ("4", "1")] {
        let mut m = disk_basic_with(drives, files);
        run_basic(&mut m, "clear 256,&h2fff\n", 1);
        for a in 0x3000..0x6C00u32 {
            m.mem_write("main", a, 0x5A).unwrap();
        }
        let t = run_basic(&mut m, "savem \"GDAT0\",&h3000,&h6bff,&h3000\n", 8);
        assert!(!t.contains("Mode") && !t.contains("Error"), "{}", t);
        let before = sectors(&m.save_media("fdd0").unwrap());
        let t = run_basic(
            &mut m,
            "cls
10 open \"r\",#1,\"PICT\":field #1,4 as a$
20 k=0:loadm \"GDAT\"+chr$(48+k)
30 for i=1 to 9:lset a$=chr$(peek(&h6bff))+\"abc\":put #1,i:next:close
40 print \"ok\"
run
",
            15,
        );
        assert!(t.trim_end().ends_with("\nok\nReady"), "{:?} {:?}: {}", drives, files, t);
        let after = sectors(&m.save_media("fdd0").unwrap());
        // the FAT: only PICT's two clusters are new (the end one with 1 sector)
        let (old, new) = (&before[&(1, 0, 1)], &after[&(1, 0, 1)]);
        let diff: Vec<usize> = (0..256).filter(|&i| old[i] != new[i]).collect();
        assert_eq!(diff.len(), 2, "{:?} {:?}: {:?}", drives, files, diff);
        let (a, b) = (diff[0], diff[1]);
        assert_eq!((old[a], old[b], new[a] as usize + 5, new[b]), (0xFF, 0xFF, b, 0xC0));
        let c = a as u8 - 5;
        let pict = &after[&((c / 2 + 4) / 2, (c / 2) & 1, (c & 1) * 8 + 1)];
        assert_eq!(&pict[..4], b"Zabc");
    }
}

/// CHAIN MERGE (THE LOST WORLD's MAIN): a DELETE range with no lines yet is no
/// error, and a missing file leaves the program and the variables to ON ERROR.
#[test]
fn chain_merge_deletes_nothing_and_survives_a_missing_file() {
    let mut m = disk_basic_with("", "");
    let t = run_basic(
        &mut m,
        "new
1000 print \"part \";a;b$;:goto 100
save \"PART1\"
new
1000 print \"part two \";a;b$:goto 110
1010 rem two
save \"PART2\",a
new
10 on error goto 200
20 a=7:b$=\"x\"+\"y\"
30 chain merge \"NONE\",100,all,delete 1000-
40 print \"resumed \";err;a;b$
50 chain merge \"PART1\",1000,all,delete 1000-
100 print:chain merge \"PART2\",1000,all,delete 1000-
110 print \"end\":end
200 print \"err\";err:resume next
save \"MAIN\"
cls
run
",
        40,
    );
    assert!(t.contains("err 63"), "the missing file: {}", t);
    assert!(t.contains("resumed  63  7 xy") || t.contains("resumed  0  7 xy"), "the variables stay: {}", t);
    assert!(t.contains("part  7 xy") && t.contains("part two  7 xy"), "merged: {}", t);
    assert!(t.trim_end().ends_with("end\nReady"), "{}", t);
    let t = run_basic(&mut m, "cls\nlist\n", 5);
    assert!(t.contains("1000 PRINT \"part two") && t.contains("1010 REM") && t.contains("10 ON ERROR"), "{}", t);
    // the DELETE command itself still says so
    let t = run_basic(&mut m, "cls\ndelete 2000-3000\n", 3);
    assert!(t.contains("Illegal Function Call"), "{}", t);
}

/// The sectors of a D77 image: (C, H, R) -> data
fn sectors(d77: &[u8]) -> std::collections::HashMap<(u8, u8, u8), Vec<u8>> {
    let rd = |o: usize| u32::from_le_bytes(d77[o..o + 4].try_into().unwrap()) as usize;
    let mut out = std::collections::HashMap::new();
    for t in 0..164 {
        let mut p = rd(0x20 + t * 4);
        if p == 0 {
            continue;
        }
        let n = u16::from_le_bytes([d77[p + 4], d77[p + 5]]) as usize;
        for _ in 0..n {
            let size = u16::from_le_bytes([d77[p + 14], d77[p + 15]]) as usize;
            out.insert((d77[p], d77[p + 1], d77[p + 2]), d77[p + 16..p + 16 + size].to_vec());
            p += 16 + size;
        }
    }
    out
}

#[test]
fn the_system_disk_is_in_the_f_basic_format() {
    let s = sectors(&emu_modules::fm7_system_disk());
    assert_eq!(s.len(), 80 * 16);
    assert_eq!(s[&(0, 0, 3)][0], b'S');
    let fat = &s[&(1, 0, 1)];
    assert_eq!(fat[0], 0);
    // the utilities, a cluster each (2, 1, 6, 5, 5 and 6 sectors), then free
    assert_eq!(&fat[5..11], &[0xC1, 0xC0, 0xC5, 0xC4, 0xC4, 0xC5]);
    assert!(fat[11..5 + 152].iter().all(|&b| b == 0xFF));
    let dir = &s[&(1, 0, 4)];
    assert_eq!(&dir[..16], b"DFMCD   \0\0\0\x02\0\0\0\0");
    assert_eq!(&dir[64..80], b"SYSDSK  \0\0\0\0\xFF\0\x02\0");
    assert!(dir[6 * 32..].iter().all(|&b| b == 0xFF));
    // the boot sector checks the ROM it was made for
    assert_eq!(&s[&(0, 0, 1)][..2], &[0xFC, 0xFB]);
}

/// fm7_put_system (fm7_sysdisk --system) writes the system into a disk made with
/// another ROM: track 0 as a new system disk's, its ID sector, its files and every
/// other byte as they were, and the disk BASIC starts from it again.
#[test]
fn put_system_rewrites_only_the_system_sectors() {
    let sys = emu_modules::fm7_system_disk();
    let mut old = sys.clone();
    let offs: Vec<(u8, u8, u8, usize)> = {
        let rd = |o: usize| u32::from_le_bytes(old[o..o + 4].try_into().unwrap()) as usize;
        let mut v = vec![];
        for t in 0..4 {
            let mut p = rd(0x20 + t * 4);
            for _ in 0..16 {
                v.push((old[p], old[p + 1], old[p + 2], p + 16));
                p += 16 + 256;
            }
        }
        v
    };
    for &(c, h, r, at) in &offs {
        if c == 0 && (h, r) != (0, 3) {
            old[at..at + 256].fill(0x55); // an older ROM's system
        }
    }
    let id = offs.iter().find(|o| (o.0, o.1, o.2) == (0, 0, 3)).unwrap().3;
    old[id + 1] = 0x77;
    let file = offs.iter().find(|o| (o.0, o.1, o.2) == (1, 1, 5)).unwrap().3;
    old[file] = 0x99;
    old[0] = b'X'; // the disk's name
    let mut new = old.clone();
    assert_eq!(emu_modules::fm7_put_system(&mut new), Ok(31));
    let (a, b, n) = (sectors(&old), sectors(&new), sectors(&sys));
    for (k, v) in &b {
        if k.0 == 0 && (k.1, k.2) != (0, 3) {
            assert_eq!(v, &n[k], "{:?}", k);
        } else {
            assert_eq!(v, &a[k], "{:?}", k);
        }
    }
    assert_eq!(new[0], b'X');
    assert_eq!(new.len(), old.len());
    let mut m = machine();
    m.insert_media("fdd0", new, "old.d77").unwrap();
    m.reset();
    m.run_for(4 * SEC);
    let t = run_basic(&mut m, "\n\n", 2);
    assert!(t.contains("Fake-BASIC Version 3.0 (Disk)"), "{}", t);
    assert!(emu_modules::fm7_put_system(&mut vec![0u8; 100]).is_err());
}

/// The disk utilities the F-BASIC grammar manual describes (3.3): SYSDSK formats a
/// blank disk through DFMCD and copies the system to it, DSKINI makes its
/// directory, and it boots
#[test]
fn sysdsk_makes_a_system_disk() {
    let mut m = disk_basic();
    let t = run_basic(&mut m, "files\n", 2);
    for f in ["DFMCD    2 B S", "MCOPY    2 B S", "SYSDSK   0 A S", "VOLCOPY  0 A S", "AUTOUTY  0 A S", "PFDEF    0 A S"] {
        assert!(t.contains(f), "{}: {}", f, t);
    }
    m.media_command("fdd1", MediaCmd::NewBlank).unwrap();
    let t = run_basic(&mut m, "cls\nrun \"SYSDSK\"\n", 3);
    assert!(t.contains("*** FLOPPY DISK FORMATTING ***\n\nDISK FORMATTING ?"), "{}", t);
    run_basic(&mut m, "Y\n", 1);
    let t = run_basic(&mut m, "1\n", 2);
    assert!(t.contains("SET THE FORMATTING DISK ON DRIVE 1\nREADY ?"), "{}", t);
    let t = run_basic(&mut m, "Y\n", 40);
    assert!(t.contains("DISK FORMATTING COMPLETED !!"), "{}", t);
    assert!(t.contains("*** DISK BASIC SYSTEM COPY ***\n\n1. DRIVE 0 --> 1\n2. DRIVE 0 --> 0\n="), "{}", t);
    run_basic(&mut m, "1", 1);
    let t = run_basic(&mut m, "Y\n", 8);
    assert!(t.contains("SYSTEM CODE COPY COMPLETED !!"), "{}", t);
    assert!(t.contains("(DSKINI 1 makes its directory)\nReady"), "{}", t);
    let t = run_basic(&mut m, "cls\ndskini 1\ny\nprint dskf(1);fre(0)>5000\n", 10);
    assert!(t.contains(" 152 -1"), "{}", t);
    let d = m.save_media("fdd1").expect("a disk");
    let s = sectors(&d);
    let sys = sectors(&emu_modules::fm7_system_disk());
    for r in 1..=16 {
        for h in 0..2 {
            assert_eq!(s[&(0, h, r)], sys[&(0, h, r)], "0 {} {}", h, r);
        }
    }
    let mut m = machine();
    m.insert_media("fdd0", d, "new.d77").unwrap();
    m.reset();
    m.run_for(4 * SEC);
    let t = run_basic(&mut m, "\n\n", 2);
    assert!(t.contains("Fake-BASIC Version 3.0 (Disk)"), "{}", t);
}

/// VOLCOPY copies a whole disk through MCOPY, two tracks at a time; with one drive
/// it asks for the disks in turn
#[test]
fn volcopy_copies_a_disk() {
    let mut m = disk_basic();
    m.media_command("fdd1", MediaCmd::NewBlank).unwrap();
    run_basic(&mut m, "dskini 1\ny\n", 40);
    let t = run_basic(&mut m, "cls\nrun \"VOLCOPY\"\n", 3);
    assert!(t.contains("*** DISK COPY ***\n\n1. DRIVE 0 --> 1\n2. DRIVE 1 --> 0\n3. DRIVE 0 --> 0\n="), "{}", t);
    run_basic(&mut m, "1", 2);
    let t = run_basic(&mut m, "Y\n", 120);
    assert!(t.contains("TRACK = 38  39\nCOPY FINISHED!\nReady"), "{}", t);
    assert_eq!(sectors(&m.save_media("fdd1").unwrap()), sectors(&m.save_media("fdd0").unwrap()));
    let t = run_basic(&mut m, "cls\nfiles \"1:\"\n", 2);
    assert!(t.contains("PFDEF    0 A S"), "{}", t);
    // one drive: the destination, then the source again
    let t = run_basic(&mut m, "cls\nrun \"VOLCOPY\"\n3", 4);
    assert!(t.contains("=  3\nREADY ?"), "{}", t);
    let t = run_basic(&mut m, "Y\n", 6);
    assert!(t.contains("TRACK = 0  1\nSET THE DESTINATION DISK !!\nREADY ?"), "{}", t);
    let t = run_basic(&mut m, "Y\n", 6);
    assert!(t.contains("SET THE SOURCE DISK !!\nREADY ?"), "{}", t);
}

/// AUTOUTY's program runs when the disk BASIC starts; PFDEF's keys are set then
#[test]
fn autouty_and_pfdef_set_up_the_start() {
    let mut m = disk_basic();
    run_basic(&mut m, "new\n10 print \"auto\";6*7\nsave \"HELLO\"\ncls\nrun \"AUTOUTY\"\n0\n", 4);
    let t = run_basic(&mut m, "HELLO\n\n", 3);
    assert!(t.contains("NOW: (NONE)") && t.contains("NOW: (ASK)") && t.contains("COMPLETED !!"), "{}", t);
    let t = run_basic(&mut m, "cls\nrun \"PFDEF\"\n0\n", 4);
    assert!(t.contains("PF 1 :AUTO\n  ?"), "{}", t);
    let t = run_basic(&mut m, "print 7_\n", 2);
    assert!(t.contains("PF 2 :LIST_\n  ?"), "{}", t);
    let t = run_basic(&mut m, "\n\n\n\n\n\n\n\n\n", 6);
    assert!(t.contains("COMPLETED !!"), "{}", t);
    assert_eq!(pf_keys(&mut m)[0], "print 7\r");
    let d = m.save_media("fdd0").expect("a disk");
    let mut m = machine();
    m.insert_media("fdd0", d, "sys.d77").unwrap();
    m.reset();
    m.run_for(4 * SEC);
    let t = run_basic(&mut m, "\n\n", 4);
    assert!(t.contains(" Bytes Free\n\nauto 42\nReady"), "{}", t);
    let pf = pf_keys(&mut m);
    assert_eq!(pf[0], "print 7\r");
    assert_eq!(pf[1], "LIST\r");
    assert_eq!(pf[5], "LOAD\"");
    let t = run_basic(&mut m, "cls\nrun \"PFDEF\"\n0\n", 4);
    assert!(t.contains("PF 1 :print 7_\n"), "{}", t);
}

/// AUTOUTY's drives and files are the answers to the start's questions, which are
/// then not asked: the disk goes to its program without a key
#[test]
fn autouty_answers_the_questions_of_the_start() {
    let restart = |m: &mut Machine| {
        let d = m.save_media("fdd0").expect("a disk");
        let mut m = machine();
        m.insert_media("fdd0", d, "sys.d77").unwrap();
        m.reset();
        m.run_for(6 * SEC);
        m
    };
    let mut m = disk_basic();
    run_basic(&mut m, "new\n10 print \"auto\";6*7\nsave \"HELLO\"\ncls\nrun \"AUTOUTY\"\n0\n", 4);
    let t = run_basic(&mut m, "HELLO\n5\n2\n16\n0\n", 3);
    assert!(t.contains("COMPLETED !!"), "{}", t);
    let mut m = restart(&mut m);
    let t = text(&m);
    assert!(!t.contains("How many") && t.contains(" Bytes Free\n\nauto 42\nReady"), "{}", t);
    // the start's message is all there before the program is read
    let d = m.save_media("fdd0").expect("a disk");
    let mut r = machine();
    r.insert_media("fdd0", d, "sys.d77").unwrap();
    r.reset();
    let wait = |r: &mut Machine, s: &str| (0..600).find(|_| { r.run_for(10 * MS); text(r).contains(s) }).unwrap_or_else(|| panic!("no {}: {}", s, text(r)));
    wait(&mut r, "Fake-BASIC");
    let n = wait(&mut r, " Bytes Free\n");
    let load = wait(&mut r, "auto 42");
    assert!(n < 10 && load > 10, "{} x 10 ms for the message, {} for the program", n, load);
    // two drives, no file but #0
    let t = run_basic(&mut m, "cls\nfiles \"1:\"\nfiles \"2:\"\nopen \"o\",#1,\"X\"\n", 4);
    assert!(t.contains("files \"1:\"\nDrive Not Ready\n") && t.contains("files \"2:\"\nDevice Unavailable\n"), "{}", t);
    assert!(t.contains("Bad File Number"), "{}", t);
    // the questions again, without a program
    run_basic(&mut m, "cls\nrun \"AUTOUTY\"\n0\n", 4);
    let t = run_basic(&mut m, "\n\n", 3);
    assert!(t.contains("NOW: HELLO") && t.contains("NOW: DRIVES 2 FILES 0") && t.contains("COMPLETED !!"), "{}", t);
    let mut m = restart(&mut m);
    assert!(text(&m).trim_end().ends_with("How many disk drives     ?"), "{}", text(&m));
    let t = run_basic(&mut m, "\n\n", 4);
    assert!(t.contains(" Bytes Free\n\nReady"), "{}", t);
}

#[test]
fn the_system_disk_boots_the_disk_basic() {
    let mut m = disk_basic();
    let t = run_basic(&mut m, "files\nprint dskf(0)\n", 2);
    assert!(t.contains("146 Clusters Free"), "{}", t);
    assert!(t.contains("\n 146\nReady"), "{}", t);
    // the disk BASIC's words are reserved and listed
    let t = run_basic(&mut m, "cls\n10 field #1,2 as a$:lset a$=mki$(loc(1)):name \"a\" as \"b\"\nlist\n", 1);
    assert!(t.contains("10 FIELD #1,2 AS A$:LSET A$=MKI$(LOC(1)):NAME \"a\" AS \"b\""), "{}", t);
    // without the system disk: the ROM mode
    let mut r = basic();
    let t = run_basic(&mut r, "files\n", 1);
    assert!(!t.contains("Clusters"), "{}", t);
}

/// SAVE / LOAD in binary and ascii, FILES, NAME, KILL, and the files on the disk
/// in the F-BASIC format
#[test]
fn disk_basic_saves_loads_names_and_kills_programs() {
    let mut m = disk_basic();
    let t = run_basic(&mut m, "10 print 6*7
20 a$=\"disk\":print a$
save \"PROG\"
save \"0:ASC\",a
cls
files
", 4);
    assert!(t.contains("PROG     0 B S 1\nASC      0 A S 1\n\n144 Clusters Free"), "{}", t);
    let t = run_basic(&mut m, "cls\nnew\nload \"PROG\"\nrun\n", 3);
    assert!(t.contains(" 42\ndisk"), "binary: {}", t);
    let t = run_basic(&mut m, "cls\nnew\nload \"ASC\"\nlist\n", 3);
    assert!(t.contains("10 PRINT 6*7\n20 A$=\"disk\":PRINT A$"), "ascii: {}", t);
    let t = run_basic(&mut m, "cls\nname \"PROG\" as \"P2\"\nkill \"ASC\"\n", 3);
    assert!(t.contains("Are you sure(Y or N)?"), "{}", t);
    let t = run_basic(&mut m, "y\nfiles\nload \"PROG\"\n", 3);
    assert!(t.contains("P2       0 B S 1\n\n145 Clusters Free"), "{}", t);
    assert!(t.contains("File Not Found"), "{}", t);
    let d = m.save_media("fdd0").expect("a disk");
    let s = sectors(&d);
    let dir = &s[&(1, 0, 4)];
    // after the utilities (six entries, six clusters)
    assert_eq!(&dir[6 * 32..6 * 32 + 16], b"P2      \0\0\0\0\0\0\x06\0");
    assert_eq!(dir[7 * 32], 0, "ASC is deleted");
    let fat = &s[&(1, 0, 1)];
    assert_eq!((fat[5 + 6], fat[5 + 7]), (0xC0, 0xFF));
    let prog = &s[&(3, 1, 1)];
    assert_eq!(&prog[..3], &[0xFF, 0xFF, 0xFF], "FFh (not protected), the UNLIST line (none)");
    assert_eq!((prog[5], prog[6]), (0x00, 0x0A), "then the text");
}

/// Sequential files over more than a cluster, append, EOF, LOF, INPUT$
#[test]
fn disk_basic_reads_and_writes_data_files() {
    let mut m = disk_basic();
    // (a line at a time: keys typed while the disk is busy are lost)
    run_basic(&mut m, "open \"o\",#1,\"DAT\":for i=1 to 600:print #1,i:next:close\n", 10);
    run_basic(&mut m, "open \"a\",#2,\"DAT\":print #2,\"end\":close\n", 3);
    run_basic(&mut m, "open \"i\",#1,\"DAT\":s=0:for i=1 to 600:input #1,a:s=s+a:next:input #1,e$:print s;e$;eof(1);lof(1):close\n", 15);
    let t = run_basic(&mut m, "open \"DAT\" for input as #3:print input$(5,#3);\"/\":close\n", 3);
    assert!(t.contains(" 180300 end-1  17"), "{}", t);
    assert!(t.contains("\n 1\n\n/\nReady"), "INPUT$ takes CR LF too: {}", t);
    let t = run_basic(&mut m, "cls\nfiles\n", 2);
    assert!(t.contains("DAT      1 A S 3"), "{}", t);
}

/// Random files: FIELD, LSET / RSET, PUT / GET, MKx$ / CVx, LOC, LOF
#[test]
fn disk_basic_reads_and_writes_random_files() {
    let mut m = disk_basic();
    let t = run_basic(&mut m, "open \"r\",#1,\"RND\":field #1,2 as a$,4 as b$,8 as c$,5 as d$
lset a$=mki$(-1234):lset b$=mks$(1.5):lset c$=mkd$(1/3#):rset d$=\"ab\":put #1,3:lset d$=\"xyz\":put #1:close
open \"r\",#1,\"RND\":field #1,2 as a$,4 as b$,8 as c$,5 as d$
get #1,3:print cvi(a$);cvs(b$);cvd(c$);\"[\";d$;\"]\";loc(1);lof(1):get #1:print d$;loc(1):close
", 10);
    assert!(t.contains("-1234  1.5  .3333333333333333 [   ab] 3  4\nxyz   4"), "{}", t);
    let t = run_basic(&mut m, "cls\nfiles\n", 2);
    assert!(t.contains("RND      1 B R 1"), "{}", t);
}

/// DSKINI formats a blank disk; DSKI$ / DSKO$ read and write sectors through
/// FIELD #0
#[test]
fn dskini_formats_a_blank_disk_and_dski_dsko_reach_sectors() {
    let mut m = disk_basic();
    m.media_command("fdd1", MediaCmd::NewBlank).unwrap();
    let t = run_basic(&mut m, "dskini 1\n", 1);
    assert!(t.contains("Are you sure(Y or N)?"), "{}", t);
    let t = run_basic(&mut m, "y\nprint dskf(1)\n", 40);
    assert!(t.contains(" 152"), "{}", t);
    let t = run_basic(&mut m, "cls\nsave \"1:ONE\"\nfiles \"1:\"\n", 3);
    assert!(t.contains("ONE      0 B S 1\n\n151 Clusters Free"), "{}", t);
    let t = run_basic(&mut m, "cls\nfield #0,1 as s$,255 as r$:a$=dski$(0,0,3):print s$
lset r$=\"hello\":dsko$ 1,39,32:lset r$=\"\":a$=dski$(1,39,32):print left$(r$,5)
", 3);
    assert!(t.contains("\nS\nReady") && t.contains("\nhello\nReady"), "{}", t);
    let s = sectors(&m.save_media("fdd1").expect("a disk"));
    assert_eq!(s.len(), 80 * 16);
    assert_eq!(&s[&(39, 1, 16)][1..6], b"hello");
    assert_eq!(&s[&(0, 0, 1)][..4], &[0x4F, 0x7E, 0x84, 0x8B]);
}

/// EXEC &HEC05, PLAY's initialization (the demo tape's DEMO1 calls it after its
/// music, in a GOSUB), returns: the RETURN after it finds its GOSUB, and PLAY
/// still plays after it.
#[test]
fn exec_ec05_returns_to_basic() {
    let mut m = basic();
    let t = run_basic(&mut m, "10 gosub 100:play \"t240l16cde\":print \"back\":end\n100 interval off:exec &hec05:return\nrun\n", 3);
    assert!(t.contains("back\nReady"), "{}", t);
}

/// Out of Memory leaves the stack only a small margin, as F-BASIC does: with about
/// 440 bytes free, a subroutine's loop can still make three small arrays (SLING's
/// line 580, at FRE(0) = 391).
#[test]
fn small_free_memory_still_makes_arrays() {
    let mut m = basic();
    let t = run_basic(&mut m, "10 dim z%((fre(0)-420)/2)\n20 gosub 100:print \"ok\";fre(0):end\n100 for h=0 to 10:x(h)=h:y(h)=h:f(h)=1:next:return\nrun\n", 3);
    assert!(t.contains("ok") && !t.contains("Out of"), "{}", t);
}

/// RANDOMIZE takes a number beyond an integer (BLUE-DREAM's RPG: RANDOMIZE TIME),
/// and the same seed gives the same numbers.
#[test]
fn randomize_takes_the_time() {
    let mut m = basic();
    let t = run_basic(&mut m, "randomize time:randomize 86399:randomize -1e10:randomize 5:a=rnd(1):randomize 5:print a=rnd(1)\n", 2);
    assert!(t.contains("-1\nReady") && !t.contains("Overflow"), "{}", t);
}

/// PLAY's M (the envelope's period, up to 65535) and S (its shape) are taken.
#[test]
fn play_takes_the_envelope() {
    let mut m = basic();
    let t = run_basic(&mut m, "play \"m1000s0o6l32c\":play \"m25000s0o6l4aa\":play \"s8v15c\":print \"back\"\n", 4);
    assert!(t.contains("back\nReady") && !t.contains("Illegal"), "{}", t);
    let t = run_basic(&mut m, "play \"m0c\"\n", 1);
    assert!(t.contains("Illegal function call") || t.contains("Illegal Function Call"), "{}", t);
    let t = run_basic(&mut m, "play \"s16c\"\n", 1);
    assert!(t.contains("Illegal function call") || t.contains("Illegal Function Call"), "{}", t);
}

/// EC05h as the analysis manual's 2-3-7: the timer's IRQ masked (EC1Bh, after
/// EC14h turned it on), F and I let in, A, B, X, Y and U kept.
#[test]
fn ec05_masks_the_timer_and_keeps_the_registers() {
    let mut m = basic();
    let code = [
        0x1A, 0x50, // ORCC #50h
        0xBD, 0xEC, 0x14, // JSR EC14h (the timer's IRQ on)
        0xB6, 0x05, 0xD7, 0xB7, 0x70, 0x09, // LDA 05D7h, STA 7009h
        0xCC, 0x12, 0x34, 0x8E, 0x56, 0x78, 0x10, 0x8E, 0x9A, 0xBC, 0xCE, 0xDE, 0xF0,
        0xBD, 0xEC, 0x05, // JSR EC05h
        0x34, 0x01, // PSHS CC
        0xFD, 0x70, 0x00, 0xBF, 0x70, 0x02, 0x10, 0xBF, 0x70, 0x04, 0xFF, 0x70, 0x06,
        0x35, 0x02, 0xB7, 0x70, 0x08, // PULS A, STA 7008h
        0x39,
    ];
    for (i, v) in code.iter().enumerate() {
        m.mem_write("main", 0x6000 + i as u32, *v).unwrap();
    }
    let t = run_basic(&mut m, "exec &h6000\n", 2);
    assert!(t.trim_end().ends_with("exec &h6000\nReady"), "{}", t);
    let r: Vec<u8> = (0..10u32).map(|i| m.mem_read("main", 0x7000 + i).unwrap()).collect();
    assert_eq!(&r[..8], &[0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC, 0xDE, 0xF0]);
    assert_eq!(r[8] & 0x50, 0, "F and I let in: CC {:02X}", r[8]);
    assert_eq!(r[9], 0x04, "EC14h's mask");
    assert_eq!(m.mem_read("main", 0x05D7).unwrap(), 0x00, "the timer masked");
}

/// EC72h plays the PLAY strings at TP (D9h) and returns (ARABIAN CARPET's music
/// sets TP to its own string and calls it).
#[test]
fn ec72_plays_the_strings_at_tp_and_returns() {
    let mut m = basic();
    let code = [
        0xBE, 0x00, 0xD9, 0x34, 0x10, // LDX D9h, PSHS X (BASIC's own TP kept)
        0x8E, 0x60, 0x40, 0xBF, 0x00, 0xD9, // TP = 6040h
        0xBD, 0xEC, 0x72, // JSR EC72h
        0x35, 0x10, 0xBF, 0x00, 0xD9, // PULS X, STX D9h
        0x86, 0x5A, 0xB7, 0x70, 0x00, // LDA #5Ah, STA 7000h
        0x39,
    ];
    for (i, v) in code.iter().chain(&[0u8; 64 - 25][..]).chain(b"\"t240l64cde\"\0").enumerate() {
        m.mem_write("main", 0x6000 + i as u32, *v).unwrap();
    }
    m.mem_write("main", 0x7000, 0).unwrap();
    let t = run_basic(&mut m, "exec &h6000:print \"back\"\n", 2);
    assert!(t.contains("back\nReady"), "{}", t);
    assert_eq!(m.mem_read("main", 0x7000).unwrap(), 0x5A, "returned");
}

/// 8FE1h (the BREAK entry of GCURSOR and the like): "Break in n" with the carry
/// set, only "Ready" with it clear; CONT goes on from there either way.
#[test]
fn break_entry_8fe1_looks_at_the_carry() {
    let mut m = basic();
    // ANDCC #FEh, JMP 8FE1h / ORCC #01h, JMP 8FE1h
    for (a, c) in [(0x6000u32, 0x1Cu8), (0x6010, 0x1A)] {
        for (i, v) in [c, if c == 0x1C { 0xFE } else { 0x01 }, 0x7E, 0x8F, 0xE1].iter().enumerate() {
            m.mem_write("main", a + i as u32, *v).unwrap();
        }
    }
    let t = run_basic(&mut m, "cls:new\n10 print \"a\";:exec &h6000:print \"b\";:exec &h6010:print \"c\"\nrun\n", 2);
    assert!(t.contains("\na\nReady") && !t.contains("Break"), "{}", t);
    let t = run_basic(&mut m, "cont\n", 2);
    assert!(t.contains("\nb\nBreak in 10\nReady"), "{}", t);
    let t = run_basic(&mut m, "cont\n", 2);
    assert!(t.trim_end().ends_with("cont\nc\nReady"), "{}", t);
}

/// The code of `src` at its address, with F-BASIC's names for what it calls.
fn load_asm(m: &mut Machine, org: u32, src: &str) {
    let prog = emu_asm::assemble(&format!("        cpu 6809\n        org {}\n{}", org, src)).expect("the code assembles");
    for (i, b) in prog.bytes.iter().enumerate() {
        m.mem_write("main", org + i as u32, *b).unwrap();
    }
}

/// A ROM card read a byte at a time at FDFCh (FDFDh: the next, FDFEh: from the
/// start), as EXAS-FM's compiler: its image copied behind the BASIC ROM and run
/// there, F176h-FBFFh of the ROM copied to the RAM too and the BIOS called in that
/// copy, with nothing else of the ROM there. 8689h goes back to BASIC.
#[test]
fn a_rom_card_runs_behind_the_rom_with_a_copy_of_the_bios() {
    let mut m = basic();
    assert_eq!(m.io_read("main_io", 0xFDFC), Some(0xFF), "no card");
    let card = emu_asm::assemble(
        "        cpu 6809
        org 9000h
        ldx #rcb
        jsr 0F17Dh
        sts 6FFEh
        jmp 6F00h
rcb:    fcb 14h, 0
        fdb msg
        fdb 10
        fcb 0, 80h
msg:    fcc \"CARD\"
        fcb 0Dh, 0Ah
        fcc \"TWO\"
        fcb 0Dh
",
    )
    .expect("the card assembles")
    .bytes;
    m.insert_media("cart", card.clone(), "CARD.rom").unwrap();
    load_asm(
        &mut m,
        0x6000,
        &format!(
            "        orcc #50h
        sta 0FDFEh
        ldx #9000h              ; the card behind the ROM
.c:     lda 0FDFCh
        sta 0FDFDh
        sta ,x+
        cmpx #9000h+{}
        bne .c
        lda #3Fh                ; nothing left of the rest
.f:     sta ,x+
        cmpx #0F176h
        bne .f
        ldx #8000h
.g:     sta ,x+
        cmpx #9000h
        bne .g
        ldx #0F176h             ; the BIOS
        lda 0FD0Fh
.b:     lda ,x
        sta ,x+
        cmpx #0FC00h
        bne .b
        sta 0FD0Fh              ; the ROM off
        jmp 9000h
",
            card.len()
        ),
    );
    load_asm(&mut m, 0x6F00, "        lda 0FD0Fh\n        clra\n        tfr a,dp\n        jmp 8689h\n");
    let t = run_basic(&mut m, "cls:exec &h6000\n", 2);
    assert!(t.trim_end().ends_with("CARD\nTWO\nReady"), "{}", t);
    // again from the start of the card
    let t = run_basic(&mut m, "cls:exec &h6000\n", 2);
    assert!(t.trim_end().ends_with("CARD\nTWO\nReady"), "{}", t);
    m.eject_media("cart");
    assert_eq!(m.io_read("main_io", 0xFDFC), Some(0xFF), "no card");
}

/// What the EXAS compiler's programs take from the ROM: CHRGET in the RAM (D2h, D8h)
/// and the statements' routines at F-BASIC's addresses, returning to the caller.
#[test]
fn machine_code_calls_the_statements_at_f_basics_addresses() {
    let mut m = basic();
    load_asm(
        &mut m,
        0x6000,
        "        ldd <0D9h               ; (EXEC's own place in the program)
        std 6820h
        ldu #list
.l:     ldd ,u++                ; the parameters (- 1), the statement
        beq .e
        std <0D9h
        pshs u
        jsr <0D2h
        jsr [,u]
        puls u
        leau 2,u
        bra .l
.e:     ldx #0A447h+17          ; the second error message
        ldu #6800h
.m:     lda ,x+
        sta ,u+
        bne .m
        ldx #02F4h              ; 12:34:56
        ldd #0102h
        std ,x++
        ldd #0304h
        std ,x++
        ldd #0506h
        std ,x
        jsr 0E2E9h
        ldd #0
        std 02F4h
        std 02F6h
        jsr 0E34Dh
        ldd 02F4h
        std 6810h
        ldd 02F6h
        std 6812h
        ldx #02FAh              ; 84/04/01
        ldd #0804h
        std ,x++
        ldd #0004h
        std ,x++
        ldd #0001h
        std ,x
        jsr 0E190h
        ldd 76h
        std 6814h
        ldd #p3-1               ; CHRGET's classes: a number, a letter, the end
        std <0D9h
        ldu #6816h
        ldb #3
.g:     pshs b
        jsr <0D2h
        pshs cc
        sta ,u+
        puls a
        anda #05h
        sta ,u+
        puls b
        decb
        bne .g
        jsr 0DB98h              ; KEY LIST
        ldd 6820h
        std <0D9h
        rts
list:   fdb p1-1, 0E552h, p2-1, 0EB9Ah, 0
p1:     fcc \"(\"
        fcb 0FEh, 2, 0, 100
        fcc \",\"
        fcb 0FEh, 2, 0, 50
        fcc \"),\"
        fcb 0FEh, 2, 0, 20
        fcc \",\"
        fcb 0FEh, 2, 0, 4, 0
p2:     fcc \"X\"
        fcb 0
p3:     fcc \"1  A\"
        fcb 0
",
    );
    // without a disk BASIC, KILL is an error: it ends the machine code, the stack too
    let t = run_basic(&mut m, "cls:exec &h6000\n", 2);
    assert!(t.contains("Device Unavailable\nReady"), "{}", t);
    assert_eq!(dot(&mut m, 120, 50), 4, "CIRCLE");
    // without it, everything returns, to a program too
    for a in 0..0x200 {
        if m.mem_read("main", 0x6000 + a) == Some(0xEB) && m.mem_read("main", 0x6001 + a) == Some(0x9A) {
            m.mem_write("main", 0x5FFE + a, 0).unwrap();
            m.mem_write("main", 0x5FFF + a, 0).unwrap();
        }
    }
    let t = run_basic(&mut m, "cls:new\n10 exec &h6000\n20 print \"back\":error 5\nrun\n", 2);
    assert!(t.contains("\nSCREEN 7,7\nHARDC\nback\nIllegal Function Call in 20\nReady"), "{}", t);
    let at = |m: &mut Machine, a: u32, n: u32| (a..a + n).map(|x| m.mem_read("main", x).unwrap()).collect::<Vec<u8>>();
    assert_eq!(at(&mut m, 0x6800, 13), b"Syntax Error\0");
    assert_eq!(at(&mut m, 0x6810, 4), [1, 2, 3, 4], "the clock");
    assert_eq!(at(&mut m, 0x6814, 2), [0, 92], "1 April of a leap year");
    assert_eq!(at(&mut m, 0x6816, 6), [b'1', 1, b'A', 0, 0, 4], "CHRGET");
}

/// CLEAR (C77Bh) moves the stack and still goes back to the machine code; LOAD and
/// SAVE (CF31h, CD3Eh) are called with the M of LOADM and SAVEM; 8FD0h goes on with
/// the program.
#[test]
fn machine_code_clears_and_saves_through_the_rom() {
    let mut m = disk_basic_with("1", "1");
    assert_ne!(m.mem_read("main", 0x059F), Some(0), "DISK mode's mark");
    load_asm(
        &mut m,
        0x6800,
        "        ldd <0D9h
        pshs d
        ldd #clr-1
        std <0D9h
        jsr <0D2h
        puls d                  ; (the stack goes)
        std 6900h
        jsr 0C77Bh
        sts 6902h
        ldd #sav-1
        std <0D9h
        jsr <0D2h
        jsr 0CD3Eh
        clr 5000h
        ldd #lod-1
        std <0D9h
        jsr <0D2h
        jsr 0CF31h
        ldd 6900h
        std <0D9h
        jmp 8FD0h
clr:    fcb 0FEh, 2
        fdb 200
        fcc \",\"
        fcb 0FEh, 2
        fdb 5000h
        fcb 0
sav:    fcc \"M\"
        fcb 22h
        fcc \"ABC\"
        fcb 22h, 2Ch
        fcb 0FEh, 2
        fdb 5000h
        fcc \",\"
        fcb 0FEh, 2
        fdb 500Fh
        fcc \",\"
        fcb 0FEh, 2
        fdb 5000h
        fcb 0
lod:    fcc \"M\"
        fcb 22h
        fcc \"ABC\"
        fcb 22h
        fcb 0
",
    );
    m.mem_write("main", 0x5000, 0x77).unwrap();
    let t = run_basic(&mut m, "cls:new\n10 a=1:exec &h6800\n20 print a;peek(&h5000)\nrun\n", 12);
    assert!(t.trim_end().ends_with("\nrun\n 0  119\nReady"), "{}", t);
    let s = u16::from_be_bytes([m.mem_read("main", 0x6902).unwrap(), m.mem_read("main", 0x6903).unwrap()]);
    assert!(s <= 0x5000 - 200, "{:04X}", s);
}

/// C16Fh: a line as its words at 043Dh, ended by a 0.
#[test]
fn c16f_writes_a_line_out() {
    let mut m = basic();
    load_asm(&mut m, 0x6000, "        ldx <33h\n        stx <0A2h\n        jsr 0C16Fh\n        ldx #043Dh\n        ldu #6800h\n.c:     lda ,x+\n        sta ,u+\n        bne .c\n        clr <0A2h\n        clr <0A3h\n        rts\n");
    run_basic(&mut m, "new\n10 for i=1 to &h1f:print \"a\";i:next 'x\n", 1);
    run_basic(&mut m, "exec &h6000\n", 1);
    let s: Vec<u8> = (0x6800..0x6900u32).map(|a| m.mem_read("main", a).unwrap()).take_while(|&b| b != 0).collect();
    assert_eq!(String::from_utf8_lossy(&s), "FOR I=1 TO &H1F:PRINT \"a\";I:NEXT 'x");
}

/// The scroll area's last line is at 030Fh, and a BIOS output ends its lines with a
/// CR and an LF (05A8h has no "LF after a CR").
#[test]
fn the_console_work_area_is_f_basics() {
    let mut m = basic();
    let at = |m: &mut Machine, a: u32| m.mem_read("main", a).unwrap();
    assert_eq!((at(&mut m, 0x30E), at(&mut m, 0x30F), at(&mut m, 0x5A8) & 0x20), (0, 24, 0));
    run_basic(&mut m, "cls:console 5,10\n", 1);
    assert_eq!((at(&mut m, 0x30E), at(&mut m, 0x30F)), (5, 14));
    run_basic(&mut m, "cls:console 0\n", 1);
    assert_eq!((at(&mut m, 0x30E), at(&mut m, 0x30F)), (0, 14));
    let t = run_basic(&mut m, "cls:console 20\n", 1);
    assert!(t.contains("Illegal Function Call"), "{}", t);
}

//! Write protection of floppy disks, on the two kinds of controller (no ROMs
//! needed): the tab follows the D88 header when a disk goes in and may be turned
//! either way at any time; the controller reports it to the program (uPD765: ST3
//! bit 6 of SENSE DRIVE STATUS; MB8877: status bit 6 of type I commands) and
//! refuses writes and formats (uPD765: abnormal end with NW; MB8877: WRITE PROTECT),
//! leaving the image as it was.
use emu_modules::emu_core::{self, Machine, MediaCmd, MemFs, MS, US};

const DEF: &str = r#"
[machine]
name = "write protect"
[clock.cpu]
hz = 4000000
[[iospace]]
name = "io"
mask = 0xFF
[[device]]
name = "fdc"
type = "upd765"
drives = 2
slot_prefix = "fdd"
io = [{ space = "io", base = 0x90, reg = 0, count = 1 }, { space = "io", base = 0x92, reg = 1, count = 1 }]
outputs = { int = "fdc_int" }
[[latch]]
name = "mctl"
[[io]]
space = "io"
port = 0xFC
write = "mctl"
[[device]]
name = "mfdc"
type = "mb8877"
drives = 1
slot_prefix = "mfd"
io = { space = "io", base = 0xF8, count = 4 }
inputs = { drive = "mctl[1:0]", side = "mctl[4]", motor = "mctl[7]" }
outputs = { drq = "mfdc_drq" }
"#;

fn machine() -> Machine {
    let mut fs = MemFs::default();
    fs.files.insert("t.toml".into(), DEF.as_bytes().to_vec());
    let mut m = emu_core::build("t.toml", &fs, &emu_modules::registry()).expect("builds");
    m.reset();
    m
}

/// A 2D D88 with track 0, side 0, sector 1 (256 bytes of 11h); `protect` is the
/// header's byte at 1Ah.
fn d88(protect: u8) -> Vec<u8> {
    let mut d = vec![0u8; 0x2B0];
    d[0x1A] = protect;
    d[0x20..0x24].copy_from_slice(&0x2B0u32.to_le_bytes());
    let mut h = [0u8; 16];
    h[2] = 1; // R
    h[3] = 1; // N: 256 bytes
    h[4] = 1; // sectors in the track
    h[0x0E..0x10].copy_from_slice(&256u16.to_le_bytes());
    d.extend_from_slice(&h);
    d.extend_from_slice(&[0x11; 256]);
    let size = d.len() as u32;
    d[0x1C..0x20].copy_from_slice(&size.to_le_bytes());
    d
}

/// The first sector's data in what the slot would save.
fn sector1(m: &Machine, slot: &str) -> Vec<u8> {
    let img = m.save_media(slot).expect("an image");
    img[0x2C0..0x3C0].to_vec()
}

fn out(m: &mut Machine, port: u32, v: u8) {
    m.io_write("io", port, v).unwrap();
}
fn inp(m: &mut Machine, port: u32) -> u8 {
    m.io_read("io", port).unwrap()
}

// ---------------------------------------------------------------- uPD765

fn upd_cmd(m: &mut Machine, bytes: &[u8]) {
    for &b in bytes {
        assert_eq!(inp(m, 0x90) & 0xC0, 0x80, "ready for a command byte");
        out(m, 0x92, b);
    }
    m.run_for(MS);
}

fn upd_result(m: &mut Machine) -> Vec<u8> {
    let mut r = vec![];
    while inp(m, 0x90) & 0xD0 == 0xD0 {
        r.push(inp(m, 0x92));
    }
    r
}

fn sense_drive(m: &mut Machine, us: u8) -> u8 {
    upd_cmd(m, &[0x04, us]);
    let r = upd_result(m);
    assert_eq!(r.len(), 1);
    r[0]
}

/// WRITE DATA C0 H0 R1 N1, EOT 1, with `fill` given byte by byte as the
/// processor would (non-DMA mode). Returns the result phase.
fn upd_write(m: &mut Machine, us: u8, fill: u8) -> Vec<u8> {
    upd_cmd(m, &[0x45, us, 0, 0, 1, 1, 1, 0x1B, 0xFF]);
    let mut waited = 0;
    while inp(m, 0x90) & 0xD0 != 0xD0 && waited < 100 * MS {
        if inp(m, 0x90) & 0xE0 == 0xA0 {
            out(m, 0x92, fill);
        }
        m.run_for(8 * US);
        waited += 8 * US;
    }
    upd_result(m)
}

#[test]
fn upd765_reports_the_tab_and_refuses_writes() {
    let mut m = machine();
    // the D88 header's flag is the tab as the disk goes in
    m.insert_media("fdd0", d88(0x10), "p.d88").unwrap();
    m.insert_media("fdd1", d88(0x00), "w.d88").unwrap();
    assert!(m.media_status("fdd0").unwrap().write_protected);
    assert!(!m.media_status("fdd1").unwrap().write_protected);
    assert_eq!(sense_drive(&mut m, 0) & 0x40, 0x40, "ST3 WP, drive 0");
    assert_eq!(sense_drive(&mut m, 1) & 0x40, 0x00, "ST3 not WP, drive 1");

    // WRITE DATA on the protected disk: abnormal end, NW, nothing transferred
    let r = upd_write(&mut m, 0, 0xEE);
    assert_eq!(r.len(), 7, "{:02X?}", r);
    assert_eq!(r[0] & 0xC0, 0x40, "abnormal termination: {:02X?}", r);
    assert_eq!(r[1] & 0x02, 0x02, "ST1 NW (not writable): {:02X?}", r);
    assert_eq!(sector1(&m, "fdd0"), vec![0x11; 256]);
    assert!(!m.media_status("fdd0").unwrap().modified);
    // FORMAT TRACK too
    upd_cmd(&mut m, &[0x4D, 0, 1, 16, 0x32, 0xE5]);
    let r = upd_result(&mut m);
    assert_eq!((r[0] & 0xC0, r[1] & 0x02), (0x40, 0x02), "FORMAT refused: {:02X?}", r);
    assert_eq!(sector1(&m, "fdd0"), vec![0x11; 256]);

    // the tab turned off while the disk is in: the write goes through
    m.media_command("fdd0", MediaCmd::WriteProtect(false)).unwrap();
    assert_eq!(sense_drive(&mut m, 0) & 0x40, 0x00);
    let r = upd_write(&mut m, 0, 0xEE);
    assert_eq!(r[1] & 0x02, 0x00, "{:02X?}", r);
    assert_eq!(sector1(&m, "fdd0"), vec![0xEE; 256]);
    assert!(m.media_status("fdd0").unwrap().modified);
    // the file keeps its own flag (the tab is the session's)
    assert_eq!(m.save_media("fdd0").unwrap()[0x1A], 0x10);

    // and turned on on the other drive
    m.media_command("fdd1", MediaCmd::WriteProtect(true)).unwrap();
    assert_eq!(sense_drive(&mut m, 1) & 0x40, 0x40);
    let r = upd_write(&mut m, 1, 0xEE);
    assert_eq!(r[1] & 0x02, 0x02, "{:02X?}", r);
    assert_eq!(sector1(&m, "fdd1"), vec![0x11; 256]);
    assert_eq!(m.save_media("fdd1").unwrap()[0x1A], 0x00);
}

/// Saved to its file, a disk is no longer modified, until it is written again.
#[test]
fn saved_disk_is_not_modified_until_the_next_write() {
    let mut m = machine();
    m.insert_media("fdd0", d88(0x00), "w.d88").unwrap();
    m.insert_media("fdd1", d88(0x00), "x.d88").unwrap();
    upd_write(&mut m, 0, 0xEE);
    upd_write(&mut m, 1, 0xEE);
    let modified = |m: &Machine, s: &str| m.media_status(s).unwrap().modified;
    assert!(modified(&m, "fdd0") && modified(&m, "fdd1"));
    m.media_saved("fdd0");
    assert!(!modified(&m, "fdd0"));
    assert!(modified(&m, "fdd1"), "the other drive's disk is not saved");
    assert_eq!(sector1(&m, "fdd0"), vec![0xEE; 256]);
    upd_write(&mut m, 0, 0x22);
    assert!(modified(&m, "fdd0"));

    m.insert_media("mfd0", d88(0x00), "m.d88").unwrap();
    out(&mut m, 0xFC, 0x80); // motor on, drive 0, side 0
    mb_command(&mut m, 0xA0, 0xEE);
    assert!(modified(&m, "mfd0"));
    m.media_saved("mfd0");
    assert!(!modified(&m, "mfd0"));
}

/// Every disk of a multi-disk D88 has its own tab; `protect_all_images` (a
/// read-only file) sets them all and keeps the current one.
#[test]
fn each_image_has_its_own_tab() {
    let mut m = machine();
    let mut two = d88(0x00);
    two.extend(d88(0x10));
    m.insert_media("fdd0", two.clone(), "two.d88").unwrap();
    assert!(!m.media_status("fdd0").unwrap().write_protected);
    m.media_command("fdd0", MediaCmd::SelectImage(1)).unwrap();
    assert!(m.media_status("fdd0").unwrap().write_protected);

    m.insert_media("fdd0", two, "two.d88").unwrap();
    m.protect_all_images("fdd0").unwrap();
    let st = m.media_status("fdd0").unwrap();
    assert_eq!(st.current_image, 0);
    assert!(st.write_protected);
    m.media_command("fdd0", MediaCmd::SelectImage(1)).unwrap();
    assert!(m.media_status("fdd0").unwrap().write_protected);
}

// ---------------------------------------------------------------- MB8877

/// Run a command, giving `fill` whenever it asks for data, until BUSY drops.
/// Returns the status then and the bytes given.
fn mb_command(m: &mut Machine, cmd: u8, fill: u8) -> (u8, usize) {
    out(m, 0xFA, 1); // sector 1
    out(m, 0xF8, cmd);
    let mut given = 0;
    let mut waited = 0;
    loop {
        m.run_for(8 * US);
        waited += 8 * US;
        let st = inp(m, 0xF8);
        if st & 0x01 == 0 {
            return (st, given);
        }
        assert!(waited < 400 * MS, "BUSY never dropped");
        if st & 0x02 != 0 && given < 256 {
            out(m, 0xFB, fill);
            given += 1;
        }
    }
}

#[test]
fn mb8877_reports_the_tab_and_refuses_writes() {
    let mut m = machine();
    m.insert_media("mfd0", d88(0x10), "p.d88").unwrap();
    out(&mut m, 0xFC, 0x80); // drive 0, motor on
    m.run_for(10 * MS);
    // type I status (RESTORE): WRITE PROTECT
    let (st, _) = mb_command(&mut m, 0x00, 0);
    assert_eq!(st & 0x40, 0x40, "type I status WP: {:02X}", st);
    // WRITE SECTOR: ends at once with WRITE PROTECT, asking for no data
    let (st, given) = mb_command(&mut m, 0xA0, 0xEE);
    assert_eq!((st & 0x40, given), (0x40, 0), "write refused: {:02X}", st);
    // WRITE TRACK too
    let (st, given) = mb_command(&mut m, 0xF0, 0x4E);
    assert_eq!((st & 0x40, given), (0x40, 0), "write track refused: {:02X}", st);
    assert_eq!(sector1(&m, "mfd0"), vec![0x11; 256]);
    assert!(!m.media_status("mfd0").unwrap().modified);

    // the tab off: the status bit goes and the write is done
    m.media_command("mfd0", MediaCmd::WriteProtect(false)).unwrap();
    let (st, _) = mb_command(&mut m, 0x00, 0);
    assert_eq!(st & 0x40, 0x00, "type I status: {:02X}", st);
    let (st, given) = mb_command(&mut m, 0xA0, 0xEE);
    assert_eq!((st & 0x5C, given), (0, 256), "written: {:02X}", st);
    assert_eq!(sector1(&m, "mfd0"), vec![0xEE; 256]);
    assert_eq!(m.save_media("mfd0").unwrap()[0x1A], 0x10, "the file's flag stays");

    // on again, mid-session
    m.media_command("mfd0", MediaCmd::WriteProtect(true)).unwrap();
    let (st, given) = mb_command(&mut m, 0xA0, 0x22);
    assert_eq!((st & 0x40, given), (0x40, 0));
    assert_eq!(sector1(&m, "mfd0"), vec![0xEE; 256]);
}

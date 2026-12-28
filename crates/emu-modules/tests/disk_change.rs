//! Changing a disk without taking the old one out first ("Open" on a drive that
//! holds one): the machine finds the drive empty for a moment in between, as when a
//! person does it (no ROMs needed). The PC-6031 has no part in this: nothing in its
//! protocol tells the computer whether a disk is in. That systems then
//! read the new disk's directory: `x68000.rs`, with the real Human68k.
use emu_modules::emu_core::{self, Machine, MediaCmd, MemFs, MS};

const DEF: &str = r#"
[machine]
name = "disk change"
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
[[device]]
name = "mfdc"
type = "mb8877"
drives = 1
slot_prefix = "mfd"
io = { space = "io", base = 0xF8, count = 4 }
[[device]]
name = "quick"
type = "quickdisk"
io = { space = "io", base = 0xF4, count = 4 }
"#;

fn machine() -> Machine {
    let mut fs = MemFs::default();
    fs.files.insert("t.toml".into(), DEF.as_bytes().to_vec());
    let mut m = emu_core::build("t.toml", &fs, &emu_modules::registry()).expect("builds");
    m.reset();
    m
}

/// A 2D D88 with one sector of `fill`.
fn d88(fill: u8) -> Vec<u8> {
    let mut d = vec![0u8; 0x2B0];
    d[0x20..0x24].copy_from_slice(&0x2B0u32.to_le_bytes());
    let mut h = [0u8; 16];
    (h[2], h[3], h[4]) = (1, 1, 1);
    h[0x0E..0x10].copy_from_slice(&256u16.to_le_bytes());
    d.extend_from_slice(&h);
    d.extend_from_slice(&[fill; 256]);
    let size = d.len() as u32;
    d[0x1C..0x20].copy_from_slice(&size.to_le_bytes());
    d
}

/// A Quick Disk file: an MZF header block and its data.
fn mzf(fill: u8) -> Vec<u8> {
    let mut d = vec![0u8; 128 + 16];
    d[0] = 1;
    d[1..4].copy_from_slice(b"A\r\r");
    d[0x12] = 16;
    d[128..].fill(fill);
    d
}

/// Does the machine find a disk in the slot's drive?
fn found(m: &mut Machine, slot: &str) -> bool {
    match slot {
        "mfd0" => m.io_read("io", 0xF8).unwrap() & 0x80 == 0, // NOT READY
        "qd" => m.io_read("io", 0xF6).unwrap() & 0x08 != 0,   // DCD of channel A
        _ => {
            // SENSE DRIVE STATUS: ST3's READY
            for b in [0x04, slot.as_bytes()[3] - b'0'] {
                m.io_write("io", 0x92, b).unwrap();
            }
            m.io_read("io", 0x92).unwrap() & 0x20 != 0
        }
    }
}

fn image(slot: &str, fill: u8) -> Vec<u8> {
    if slot == "qd" { mzf(fill) } else { d88(fill) }
}

/// The drive is empty now, still is after 100 ms, and has the disk after 250 ms.
fn gap(m: &mut Machine, slot: &str, what: &str) {
    assert!(!found(m, slot), "{}, {}: the machine never sees the drive empty", slot, what);
    m.run_for(100 * MS);
    assert!(!found(m, slot), "{}, {}: too short to be seen", slot, what);
    m.run_for(150 * MS);
    assert!(found(m, slot), "{}, {}: the new disk is not in", slot, what);
}

#[test]
fn a_disk_opened_over_another_leaves_the_drive_empty_for_a_moment() {
    for slot in ["fdd0", "fdd1", "mfd0", "qd"] {
        let mut m = machine();
        m.insert_media(slot, image(slot, 0x11), "a").unwrap();
        assert!(found(&mut m, slot), "{}: into an empty drive, at once", slot);

        m.insert_media(slot, image(slot, 0x22), "b").unwrap();
        // the host sees the new disk in its slot all the time
        let st = m.media_status(slot).unwrap();
        assert!(st.loaded && st.name == "b", "{}: {:?}", slot, st);
        m.media_command(slot, MediaCmd::WriteProtect(true)).unwrap();
        assert!(m.media_status(slot).unwrap().write_protected, "{}", slot);
        gap(&mut m, slot, "opened over another");

        // taken out and put in at once (the machine paused, say)
        m.eject_media(slot);
        m.insert_media(slot, image(slot, 0x33), "c").unwrap();
        gap(&mut m, slot, "taken out, another put in at once");

        // out for a while: nothing to add
        m.eject_media(slot);
        m.run_for(1000 * MS);
        assert!(!found(&mut m, slot), "{}", slot);
        m.insert_media(slot, image(slot, 0x44), "d").unwrap();
        assert!(found(&mut m, slot), "{}", slot);

        // a new disk in the place of the old one
        m.media_command(slot, MediaCmd::NewBlank).unwrap();
        gap(&mut m, slot, "a new disk");
    }
}

/// With `poll_ready` a disk put in or taken out raises INT, and SENSE INTERRUPT STATUS
/// says which drive went ready (C0h + the drive) or not ready (C8h + the drive).
#[test]
fn a_polling_fdc_reports_the_change() {
    let def = DEF.replace("type = \"upd765\"", "type = \"upd765\"\npoll_ready = true");
    let mut fs = MemFs::default();
    fs.files.insert("t.toml".into(), def.into_bytes());
    let mut m = emu_core::build("t.toml", &fs, &emu_modules::registry()).expect("builds");
    m.insert_media("fdd0", d88(0x11), "a").unwrap();
    m.reset();
    let int = |m: &Machine| m.signal_value("fdc_int").unwrap();
    let sense = |m: &mut Machine| {
        m.io_write("io", 0x92, 0x08).unwrap();
        let st0 = m.io_read("io", 0x92).unwrap();
        if st0 != 0x80 {
            m.io_read("io", 0x92).unwrap(); // the cylinder
        }
        st0
    };
    assert_eq!(int(&m), 0, "the disk that was in at the reset is no change");
    m.insert_media("fdd1", d88(0x22), "b").unwrap();
    assert_eq!((int(&m), sense(&mut m), int(&m)), (1, 0xC1, 0));
    assert_eq!(sense(&mut m), 0x80, "told once");
    m.eject_media("fdd1");
    assert_eq!((int(&m), sense(&mut m), int(&m)), (1, 0xC9, 0));
    // over another: out, and in after the gap
    m.insert_media("fdd0", d88(0x33), "c").unwrap();
    assert_eq!((int(&m), sense(&mut m)), (1, 0xC8));
    m.run_for(250 * MS);
    assert_eq!((int(&m), sense(&mut m), int(&m)), (1, 0xC0, 0));
}

/// Saved under another name, a disk goes in again: it never left the drive.
#[test]
fn the_same_disk_again_is_no_change() {
    for slot in ["fdd0", "mfd0", "qd"] {
        let mut m = machine();
        m.insert_media(slot, image(slot, 0x11), "a").unwrap();
        let saved = m.save_media(slot).unwrap();
        m.insert_media(slot, saved, "b").unwrap();
        assert!(found(&mut m, slot), "{}", slot);
        assert_eq!(m.media_status(slot).unwrap().name, "b");
    }
}

/// The disks of a multi-disk D88 are changed like any others.
#[test]
fn another_disk_of_the_image_is_a_change() {
    for slot in ["fdd0", "mfd0"] {
        let mut m = machine();
        m.insert_media(slot, [d88(0x11), d88(0x22)].concat(), "two").unwrap();
        m.protect_all_images(slot).unwrap();
        assert!(found(&mut m, slot), "{}: tabs only", slot);
        m.media_command(slot, MediaCmd::SelectImage(0)).unwrap();
        assert!(found(&mut m, slot), "{}: the same disk", slot);
        m.media_command(slot, MediaCmd::SelectImage(1)).unwrap();
        gap(&mut m, slot, "the other disk");
        assert!(m.media_status(slot).unwrap().write_protected);
    }
}

/// A reset starts the machine with the new disk in.
#[test]
fn a_reset_finds_the_new_disk() {
    for slot in ["fdd0", "mfd0", "qd"] {
        let mut m = machine();
        m.insert_media(slot, image(slot, 0x11), "a").unwrap();
        m.insert_media(slot, image(slot, 0x22), "b").unwrap();
        m.reset();
        assert!(found(&mut m, slot), "{}", slot);
    }
}

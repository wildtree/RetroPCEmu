//! State snapshots across every machine the emulator ships with.
//!
//! Two things are checked for each machine that can be built here (one whose
//! ROMs are missing is skipped with a note):
//!
//! * every device writes some state — a chip that forgot to implement
//!   `Device::state` would silently come back wrong, so it is a test failure
//!   rather than something to notice later;
//! * saving, running on, and then loading the snapshot and running the same
//!   length of time again leaves the machine in exactly the same place.

use emu_modules::emu_core::{self, FileSystem, Machine, StateIo, StdFs, MS};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

/// Device types that really have no state of their own: pure wiring, or a
/// read-only view of a ROM region. Everything else must save something.
const STATELESS: &[&str] = &[
    // a compositor: it only asks its layers to draw, into a buffer it refills
    // every frame
    "screen",
    // a colour table recomputed from the signals that feed it
    "palette",
    // a description of where the pixels are; the pixels are in a memory region
    "bitplane",
    // the interrupt daisy chain: wiring, with nothing latched
    "z80_daisy",
    // a ROM page with ports in it, and a cartridge whose ROM is copied into a
    // memory region: nothing of their own to keep
    "rom_ports",
    "rom_cartridge",
    // the PC-6001mkII screen: everything it draws from is a memory region or a
    // signal
    "p6_video",
    // the host's gamepad, which is not part of the machine
    "joystick",
];

struct Fs(StdFs);

impl FileSystem for Fs {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        self.0.read(path)
    }
    fn read_rom(&self, _machine: &str, rom_dir: &str, file: &str) -> Result<Vec<u8>, String> {
        self.0
            .read(&format!("{}/{}", rom_dir, file))
            .or_else(|e| emu_modules::builtin_file(&format!("{}/{}", rom_dir, file)).or_else(|| emu_modules::builtin_file(file)).map(|d| d.to_vec()).ok_or(e))
    }
}

fn fs() -> Fs {
    Fs(StdFs::new(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../machines")))
}

/// Every stock machine that can be built with the ROMs present.
fn machines() -> Vec<(String, Machine)> {
    let fs = fs();
    let mut out = vec![];
    for (file, name) in emu_modules::builtin_machines() {
        match emu_core::build(file, &fs, &emu_modules::registry()) {
            Ok(m) => out.push((name, m)),
            Err(e) => eprintln!("skipping {}: {}", name, e.lines().next().unwrap_or("")),
        }
    }
    assert!(!out.is_empty(), "no machine could be built at all");
    out
}

fn digest(d: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    d.hash(&mut h);
    h.finish()
}

/// Where the machine is: emulated time, every processor's cycle count, the
/// picture on the screen, the whole of its memory and every device's own state.
fn fingerprint(m: &mut Machine) -> (u64, Vec<u64>, u64, u64, Vec<(String, u64)>) {
    let cycles = (0..m.cpu_count()).map(|i| m.cpu_view(i).map(|v| v.cycles).unwrap_or(0)).collect();
    let screen = m.screen(0).map(|f| digest(&f.pixels.iter().flat_map(|p| p.to_le_bytes()).collect::<Vec<u8>>())).unwrap_or(0);
    let mem = digest(&m.w.mem.data);
    let devs = m
        .device_names()
        .into_iter()
        .enumerate()
        .map(|(i, n)| {
            let mut s = StateIo::writer();
            m.devs[i].borrow_mut().state(&mut s);
            (n, digest(&s.into_bytes()))
        })
        .collect();
    (m.now(), cycles, screen, mem, devs)
}

type Fp = (u64, Vec<u64>, u64, u64, Vec<(String, u64)>);

/// Say which part of the machine differs, rather than printing two hashes.
/// `screen`: also compare the picture — the frame buffer is only refilled when
/// the next frame is drawn, so straight after loading it still holds the old one.
fn compare(machine: &str, when: &str, want: &Fp, got: &Fp, screen: bool) {
    assert_eq!(got.0, want.0, "{}, {}: emulated time", machine, when);
    assert_eq!(got.1, want.1, "{}, {}: CPU cycles", machine, when);
    assert_eq!(got.3, want.3, "{}, {}: memory", machine, when);
    let bad: Vec<&str> = got.4.iter().zip(&want.4).filter(|(a, b)| a.1 != b.1).map(|(a, _)| a.0.as_str()).collect();
    assert!(bad.is_empty(), "{}, {}: these devices came back different: {}", machine, when, bad.join(", "));
    if screen {
        assert_eq!(got.2, want.2, "{}, {}: the picture on the screen", machine, when);
    }
}

#[test]
fn every_device_saves_its_state() {
    let mut missing: Vec<String> = vec![];
    let mut seen: Vec<String> = vec![];
    for (_, mut m) in machines() {
        for (dev, ty, bytes) in m.state_report() {
            seen.push(ty.clone());
            if bytes == 0 && !STATELESS.contains(&ty.as_str()) {
                missing.push(format!("{} (as {})", ty, dev));
            }
        }
    }
    missing.sort();
    missing.dedup_by(|a, b| a.split(' ').next() == b.split(' ').next());
    seen.sort();
    seen.dedup();
    eprintln!("{} device types seen in all", seen.len());
    assert!(missing.is_empty(), "{} device types save no state:\n  {}", missing.len(), missing.join("\n  "));
}

#[test]
fn every_machine_comes_back_from_a_snapshot() {
    for (name, mut m) in machines() {
        m.set_audio_rate(48000.0);
        m.run_for(400 * MS);
        let snap = m.save_state();
        let at_save = fingerprint(&mut m);
        let _ = m.take_audio();

        m.run_for(200 * MS);
        let want = fingerprint(&mut m);
        // if nothing moved in those 200ms the comparison below would prove nothing
        assert_ne!(at_save, want, "{} did nothing at all in 200ms", name);

        // somewhere quite different, then back
        m.run_for(700 * MS);
        let notes = m.load_state(&snap).unwrap_or_else(|e| panic!("{}: {}", name, e));
        assert_eq!(notes, Vec::<String>::new(), "{}: {:?}", name, notes);
        let loaded = fingerprint(&mut m);
        compare(&name, "straight after loading", &at_save, &loaded, false);
        m.run_for(200 * MS);
        let got = fingerprint(&mut m);
        compare(&name, "after running on 200ms", &want, &got, true);
    }
}

#[test]
fn a_snapshot_of_one_machine_is_refused_by_another() {
    let all = machines();
    if all.len() < 2 {
        return;
    }
    let mut it = all.into_iter();
    let (_, mut a) = it.next().unwrap();
    let (name_b, mut b) = it.next().unwrap();
    let snap = a.save_state();
    let e = b.load_state(&snap).unwrap_err();
    assert!(e.contains(&name_b), "{}", e);
}

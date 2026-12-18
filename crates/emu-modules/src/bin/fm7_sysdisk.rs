//! Writes a Fake-BASIC system disk (.d77) for FM-7-COMPAT:
//! `cargo run -p emu-modules --bin fm7_sysdisk -- FILE.d77`. Booted with the
//! built-in F-BASIC compatible ROM, it starts the disk BASIC.
//!
//! `fm7_sysdisk --system FILE.d77` writes only the system (track 0 but its ID
//! sector) into an existing disk, its files kept: a system disk made with an older
//! ROM starts the disk BASIC again. The disk as it was is kept next to it first, in
//! a file of its own (FILE.d77.sysbak, .sysbak2, ...).

fn fail(msg: String) -> ! {
    eprintln!("{}", msg);
    std::process::exit(1);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match &args[1..] {
        [path] if !path.starts_with('-') => {
            if let Err(e) = std::fs::write(path, emu_modules::fm7_system_disk()) {
                fail(format!("{}: {}", path, e));
            }
            println!("{}: the Fake-BASIC system disk", path);
        }
        [opt, path] if opt == "--system" => {
            let mut img = std::fs::read(path).unwrap_or_else(|e| fail(format!("{}: {}", path, e)));
            let orig = img.clone();
            let n = emu_modules::fm7_put_system(&mut img).unwrap_or_else(|e| fail(format!("{}: {}", path, e)));
            if img == orig {
                println!("{}: the system is already this one", path);
                return;
            }
            let bak = (1..)
                .map(|i| if i == 1 { format!("{}.sysbak", path) } else { format!("{}.sysbak{}", path, i) })
                .find(|b| !std::path::Path::new(b).exists())
                .unwrap();
            // create_new: never over a file already there
            let w = std::fs::OpenOptions::new().write(true).create_new(true).open(&bak).and_then(|mut f| std::io::Write::write_all(&mut f, &orig));
            if let Err(e) = w {
                fail(format!("{}: {}", bak, e));
            }
            if let Err(e) = std::fs::write(path, &img) {
                fail(format!("{}: {} (the disk as it was is in {})", path, e, bak));
            }
            println!("{}: the system written ({} sectors), the disk as it was in {}", path, n, bak);
        }
        _ => {
            eprintln!("usage: fm7_sysdisk FILE.d77            a new system disk");
            eprintln!("       fm7_sysdisk --system FILE.d77   the system written into a disk, its files kept");
            std::process::exit(2);
        }
    }
}

//! Writes a Fake-BASIC system disk (.d77) for FM-7-COMPAT:
//! `cargo run -p emu-modules --bin fm7_sysdisk -- FILE.d77`. Booted with the
//! built-in F-BASIC compatible ROM, it starts the disk BASIC.

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, path] = &args[..] else {
        eprintln!("usage: fm7_sysdisk FILE.d77");
        std::process::exit(2);
    };
    if let Err(e) = std::fs::write(path, emu_modules::fm7_system_disk()) {
        eprintln!("{}: {}", path, e);
        std::process::exit(1);
    }
    println!("{}: the Fake-BASIC system disk", path);
}

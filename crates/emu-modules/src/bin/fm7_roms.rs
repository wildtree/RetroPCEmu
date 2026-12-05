//! Writes FM-7-COMPAT's built-in ROMs as files into a folder:
//! `cargo run -p emu-modules --bin fm7_roms -- FOLDER`. They have the FM-7's file
//! names (boot_bas.rom, boot_dos.rom, fbasic30.rom, subsys_c.rom, KANJI.ROM), so the
//! folder can also be the FM-7's ROM folder (<data dir>/FM-7/ROM).

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, dir] = &args[..] else {
        eprintln!("usage: fm7_roms FOLDER");
        std::process::exit(2);
    };
    let dir = std::path::Path::new(dir);
    if let Err(e) = std::fs::create_dir_all(dir) {
        eprintln!("{}: {}", dir.display(), e);
        std::process::exit(1);
    }
    for (name, data) in emu_modules::fm7_compat_roms() {
        let path = dir.join(name);
        if let Err(e) = std::fs::write(&path, data) {
            eprintln!("{}: {}", path.display(), e);
            std::process::exit(1);
        }
        println!("{} ({} bytes)", path.display(), data.len());
    }
}

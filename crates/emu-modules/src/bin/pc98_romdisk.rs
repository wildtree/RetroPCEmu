//! Writes the PC-98 ROM dump disk, a raw 1.44MB image:
//! `cargo run -p emu-modules --bin pc98_romdisk -- ROMDUMP.IMG`. Boot a PC-9801 /
//! PC-9821 from it and it saves BIOS.ROM, FONT.ROM, SOUND.ROM and the rest as files
//! on the same disk (see README.TXT on it, or machines/roms/pc98/romdump.asm).

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, path] = &args[..] else {
        eprintln!("usage: pc98_romdisk FILE.IMG");
        std::process::exit(2);
    };
    if let Err(e) = std::fs::write(path, emu_modules::pc98_romdump_disk()) {
        eprintln!("{}: {}", path, e);
        std::process::exit(1);
    }
    println!("{}: the PC-98 ROM dump disk (1.44MB)", path);
}

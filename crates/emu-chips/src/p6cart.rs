//! PC-6001 cartridge slot: plain ROM cartridges and the bank-switched
//! 戦士のカートリッジ (soldier cartridge, original / mkII / mkIII), after PC6001VX.
//!
//! The machine definition maps the slot with `@<name>` rules whose offset tells
//! what is accessed (bits 16-19) and the CPU address (bits 0-15):
//!
//! | kind | access |
//! |---|---|
//! | 0, 1 | read of external ROM, first / second 8KB half (ports F0h/F1h) |
//! | 2 | read or write of external RAM (bank value 14 / port F2h) |
//! | 3 | every write to 6000h-7FFFh (the original soldier cartridge also catches these) |
//!
//! Kinds 2 and 3 fall through to the machine's own RAM regions (`ram`, `exram`;
//! input `f2` = port F2h, bit 2 chooses main RAM for 4000h-7FFFh) unless the
//! cartridge takes them.
//!
//! The type follows the image size: up to 16KB a plain ROM (4000h-7FFFh), up to
//! 128KB the soldier cartridge (8KB ROM banks at 4000h from port 7Fh, 32KB RAM at
//! 6000h-BFFFh), up to 512KB mkII (bank registers for each 8KB page at ports
//! 30h-37h, 128KB RAM), larger mkIII (8MB / 512KB, bank set at port 07h). The
//! mkII's SCC sound is not emulated (reads FFh).

use emu_core::memory::RegionId;
use emu_core::{state_enum, BuildCtx, Ctx, Device, MediaInfo, MediaKind, MediaStatus, SigId, StateIo};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Empty,
    Plain,
    Sol1,
    Sol2,
    Sol3,
}

const ROM: u8 = 0x00;
const RAM: u8 = 0x40;
const NONE: u8 = 0xC0;

/// What a page of the soldier cartridge shows: an 8KB bank of its ROM or RAM.
enum Shown {
    Rom(usize),
    Ram(usize),
    Nothing,
}

state_enum!(Kind { Kind::Empty, Kind::Plain, Kind::Sol1, Kind::Sol2, Kind::Sol3 });

pub struct P6Cartridge {
    ram: RegionId,
    exram: RegionId,
    f2: SigId,
    kind: Kind,
    rom: Vec<u8>,
    cram: Vec<u8>,
    banks: [u8; 8],
    bank_set: usize,
    name: String,
}

impl P6Cartridge {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(P6Cartridge {
            ram: bc.region("ram")?,
            exram: bc.region("exram")?,
            f2: bc.input("f2", 0x50),
            kind: Kind::Empty,
            rom: vec![],
            cram: vec![],
            banks: [NONE; 8],
            bank_set: 0,
            name: String::new(),
        })
    }

    fn soldier(&self) -> bool {
        matches!(self.kind, Kind::Sol1 | Kind::Sol2 | Kind::Sol3)
    }

    /// Does the cartridge answer external-RAM accesses at this page?
    fn owns_exram(&self, page: usize) -> bool {
        match self.kind {
            Kind::Sol1 => (3..=5).contains(&page),
            Kind::Sol2 | Kind::Sol3 => true,
            _ => false,
        }
    }

    fn set_bank(&mut self, page: usize, v: u8) {
        self.banks[page & 7] = v;
        // mkII: a ROM bank's bits 5-4 hold for the ROM pages of the whole cartridge
        if self.kind == Kind::Sol2 && v & 0xC0 == ROM {
            self.bank_set = (v & 0x30) as usize;
        }
    }

    /// What the 8KB page of `addr` shows, and the byte in it.
    fn target(&self, addr: u32) -> (Shown, usize) {
        let (page, byte) = (addr as usize >> 13 & 7, addr as usize & 0x1FFF);
        let bank = self.banks[page];
        let big = self.kind == Kind::Sol3;
        // how many banks the register counts: 16, or 64 on the mkIII, whose ROM takes
        // bit 7 as one more bit and port 07h as the three above
        let n = (bank & if big { 0x3F } else { 0x0F }) as usize;
        let shown = match bank >> 6 {
            _ if !self.soldier() => Shown::Nothing,
            0 if !big => Shown::Rom(self.bank_set + n),
            0 | 2 if big => Shown::Rom(self.bank_set * 128 + (bank >> 7) as usize * 64 + n),
            1 => Shown::Ram(n),
            _ => Shown::Nothing, // the mkII's SCC
        };
        (shown, byte)
    }

    fn sol_read(&self, addr: u32) -> u8 {
        let at = |mem: &[u8], bank: usize, byte: usize| mem[(bank * 0x2000 + byte) % mem.len()];
        match self.target(addr) {
            (Shown::Rom(b), byte) => at(&self.rom, b, byte),
            (Shown::Ram(b), byte) => at(&self.cram, b, byte),
            (Shown::Nothing, _) => 0xFF,
        }
    }

    fn sol_write(&mut self, addr: u32, v: u8) {
        if let (Shown::Ram(b), byte) = self.target(addr) {
            let i = (b * 0x2000 + byte) % self.cram.len();
            self.cram[i] = v;
        }
    }

    fn reset_banks(&mut self) {
        self.bank_set = 0;
        if self.soldier() {
            for (p, b) in [NONE, NONE, ROM, RAM | 3, RAM | 4, RAM | 5, NONE, NONE].into_iter().enumerate() {
                self.set_bank(p, b);
            }
        }
    }
}

impl Device for P6Cartridge {
    fn reset(&mut self, _ctx: &mut Ctx) {
        self.reset_banks();
    }

    fn mem_read(&mut self, off: u32, ctx: &mut Ctx) -> u8 {
        let addr = off & 0xFFFF;
        match off >> 16 {
            half @ (0 | 1) => match self.kind {
                Kind::Plain => self.rom[half as usize * 0x2000 + (addr as usize & 0x1FFF)],
                Kind::Empty => 0xFF,
                _ => self.sol_read(addr),
            },
            _ => {
                if self.owns_exram(addr as usize >> 13) {
                    self.sol_read(addr)
                } else {
                    ctx.w.mem.region(self.exram)[addr as usize]
                }
            }
        }
    }

    fn mem_write(&mut self, off: u32, v: u8, ctx: &mut Ctx) {
        let addr = off & 0xFFFF;
        let page = addr as usize >> 13;
        let to_exram = match off >> 16 {
            2 => true,
            // 6000h-7FFFh: main RAM or external RAM as port F2h says, and the
            // original soldier cartridge's RAM in any case
            _ => {
                if self.kind == Kind::Sol1 {
                    self.sol_write(addr, v);
                }
                ctx.signal(self.f2) & 0x04 == 0
            }
        };
        if !to_exram {
            ctx.w.mem.region_mut(self.ram)[addr as usize] = v;
        } else if self.owns_exram(page) {
            self.sol_write(addr, v);
        } else {
            ctx.w.mem.region_mut(self.exram)[addr as usize] = v;
        }
    }

    // regs 0-7: ports 30h-37h, 8: 7Fh, 9: 06h, 10: 07h
    fn io_regs(&self) -> u32 {
        11
    }
    fn io_read(&mut self, _reg: u32, _ctx: &mut Ctx) -> u8 {
        0xFF
    }
    fn io_write(&mut self, reg: u32, v: u8, _ctx: &mut Ctx) {
        match (self.kind, reg) {
            (Kind::Sol1 | Kind::Sol2 | Kind::Sol3, 8) => self.set_bank(2, ROM | (v & 0x0F)),
            (Kind::Sol2 | Kind::Sol3, 0..=7) => self.set_bank(reg as usize, v),
            (Kind::Sol3, 10) => self.bank_set = (v & 7) as usize,
            _ => {}
        }
    }

    fn media_slots(&self) -> Vec<String> {
        vec!["cart".into()]
    }
    fn media_info(&self, _slot: usize) -> MediaInfo {
        MediaInfo { kind: MediaKind::Other, label: "Extension ROM".into(), extensions: vec!["rom".into(), "bin".into(), "60".into(), "62".into()] }
    }
    fn media_insert(&mut self, _slot: usize, data: Vec<u8>, name: &str, _ctx: &mut Ctx) -> Result<(), String> {
        let (kind, rom_size, ram_size) = match data.len() {
            0 => return Err("empty ROM image".into()),
            n if n <= 0x4000 => (Kind::Plain, 0x4000, 0),
            n if n <= 0x20000 => (Kind::Sol1, 0x20000, 0x8000),
            n if n <= 0x80000 => (Kind::Sol2, 0x80000, 0x20000),
            n if n <= 0x800000 => (Kind::Sol3, 0x800000, 0x80000),
            _ => return Err("ROM image larger than 8MB".into()),
        };
        let mut rom = data;
        rom.resize(rom_size, 0xFF);
        self.rom = rom;
        self.cram = vec![0; ram_size];
        self.kind = kind;
        self.name = name.to_string();
        self.reset_banks();
        Ok(())
    }
    fn media_eject(&mut self, _slot: usize, _ctx: &mut Ctx) -> Option<Vec<u8>> {
        self.kind = Kind::Empty;
        self.rom.clear();
        self.cram.clear();
        self.name.clear();
        None
    }
    fn media_status(&self, _slot: usize) -> MediaStatus {
        MediaStatus { loaded: self.kind != Kind::Empty, name: self.name.clone(), ..Default::default() }
    }
    fn debug_state(&self) -> String {
        format!("kind={:?} banks={:02X?} set={}", self.kind, self.banks, self.bank_set)
    }

    /// The bank registers and the cartridge's own RAM. The ROM image is the medium.
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.kind);
        s.f(&mut self.banks);
        s.f(&mut self.bank_set);
        s.block(&mut self.cram);
    }
}

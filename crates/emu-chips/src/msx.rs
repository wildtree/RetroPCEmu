//! Parts of the MSX standard that are not single chips: the cartridge slot (with
//! the common MegaROM mappers and Konami's SCC), the secondary slot register of an
//! expanded slot, the kanji ROM interface and the cassette interface. Plus
//! `rom_ports`, a ROM page with I/O registers inside it (disk ROMs).

use emu_core::audio::StreamId;
use emu_core::media::{TapeState, TapeStatus};
use emu_core::memory::{RegionId, SpaceId};
use emu_core::state::StateField;
use emu_core::{BuildCtx, ClockId, Ctx, DevId, Device, Freq, MediaCmd, MediaInfo, MediaKind, MediaStatus, SigId, StateIo, Time, NS, US};

// ====================================================================== cartridge

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mapper {
    /// up to 64KB, placed by its header
    Plain,
    Ascii8,
    Ascii16,
    Konami,
    KonamiScc,
}

impl Mapper {
    fn name(self) -> &'static str {
        match self {
            Mapper::Plain => "plain",
            Mapper::Ascii8 => "ASCII 8KB",
            Mapper::Ascii16 => "ASCII 16KB",
            Mapper::Konami => "Konami",
            Mapper::KonamiScc => "Konami SCC",
        }
    }
}

/// Guess the mapper of a MegaROM from the bank register addresses its code
/// writes to (`LD (nnnn),A`), as fMSX does.
pub fn guess_mapper(rom: &[u8]) -> Mapper {
    if rom.len() <= 0x10000 {
        return Mapper::Plain;
    }
    // KonamiScc, Konami, Ascii8, Ascii16
    let mut votes = [0u32; 4];
    for i in 0..rom.len().saturating_sub(2) {
        if rom[i] != 0x32 {
            continue;
        }
        match rom[i + 1] as u16 | (rom[i + 2] as u16) << 8 {
            0x5000 | 0x9000 | 0xB000 => votes[0] += 1,
            0x4000 | 0x8000 | 0xA000 => votes[1] += 1,
            0x6800 | 0x7800 => votes[2] += 1,
            0x6000 => {
                votes[1] += 1;
                votes[2] += 1;
                votes[3] += 1;
            }
            0x7000 => {
                votes[0] += 1;
                votes[2] += 1;
                votes[3] += 1;
            }
            0x77FF => votes[3] += 1,
            _ => {}
        }
    }
    // ties go to the earlier one, except that nothing at all means ASCII 8KB
    let mut best = 2;
    for k in [0, 1, 2, 3] {
        if votes[k] > votes[best] {
            best = k;
        }
    }
    [Mapper::KonamiScc, Mapper::Konami, Mapper::Ascii8, Mapper::Ascii16][best]
}

/// The mapper a file name states, as ROM sets and Nextor's builds name them
/// ("...ASCII16.ROM", "[ASCII8]"): it wins over the guess, which cannot tell a
/// ROM that switches only through 6000h (Nextor's ASCII 16KB build) from a Konami one.
pub fn mapper_from_name(name: &str) -> Option<Mapper> {
    let n: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    if n.contains("ascii16") {
        Some(Mapper::Ascii16)
    } else if n.contains("ascii8") {
        Some(Mapper::Ascii8)
    } else {
        None
    }
}

/// Konami SCC: five wavetable channels (32 signed samples each; the fifth plays
/// the fourth's waveform).
struct Scc {
    wave: [[i8; 32]; 4],
    period: [u16; 5],
    vol: [u8; 5],
    enable: u8,
    pos: [f64; 5],
}

impl Scc {
    fn new() -> Scc {
        Scc { wave: [[0; 32]; 4], period: [0; 5], vol: [0; 5], enable: 0, pos: [0.0; 5] }
    }
    fn write(&mut self, a: u8, v: u8) {
        match a {
            0x00..=0x7F => self.wave[(a >> 5) as usize][(a & 31) as usize] = v as i8,
            0x80..=0x9F => match a & 0x0F {
                r @ 0x0..=0x9 => {
                    let ch = (r >> 1) as usize;
                    self.period[ch] = if r & 1 == 0 { (self.period[ch] & 0xF00) | v as u16 } else { (self.period[ch] & 0xFF) | ((v as u16 & 15) << 8) };
                }
                r @ 0xA..=0xE => self.vol[(r - 0xA) as usize] = v & 15,
                _ => self.enable = v & 0x1F,
            },
            _ => {}
        }
    }
    fn read(&self, a: u8) -> u8 {
        match a {
            0x00..=0x7F => self.wave[(a >> 5) as usize][(a & 31) as usize] as u8,
            0xA0..=0xBF => self.wave[3][(a & 31) as usize] as u8,
            _ => 0xFF,
        }
    }
    /// One output sample; `clocks` chip clocks passed since the previous one.
    fn sample(&mut self, clocks: f64) -> f32 {
        let mut v = 0i32;
        for ch in 0..5 {
            if self.enable & (1 << ch) == 0 || self.period[ch] < 9 {
                continue;
            }
            self.pos[ch] = (self.pos[ch] + clocks / (self.period[ch] as f64 + 1.0)) % 32.0;
            let w = self.wave[ch.min(3)][self.pos[ch] as usize] as i32;
            v += w * self.vol[ch] as i32;
        }
        v as f32 / (128.0 * 15.0 * 5.0)
    }
}

const SCC_DIV: u64 = 64;

/// A cartridge slot of the MSX. Map each 16KB page of the slot with
/// `rw = "@<name>"` and `offset` = the page's CPU address, so the device sees CPU
/// addresses. The mapper follows the image (see [`guess_mapper`]); plain ROMs of up
/// to 64KB are placed by their "AB" header.
///
/// params:  slot (media slot name, "cart"), label, clock (for the SCC; the CPU clock)
impl StateField for Scc {
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.wave);
        s.f(&mut self.period);
        s.f(&mut self.vol);
        s.f(&mut self.enable);
        s.f(&mut self.pos);
    }
}

pub struct MsxCartridge {
    slot: String,
    label: String,
    rom: Vec<u8>,
    name: String,
    mapper: Mapper,
    /// plain ROMs: CPU address of the first byte
    base: u32,
    /// 8KB bank of each of 4000h, 6000h, 8000h, A000h (ASCII 16KB: in 8KB units)
    banks: [usize; 4],
    scc_on: bool,
    scc: Scc,
    stream: StreamId,
    clock: ClockId,
}

impl MsxCartridge {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let clock = bc.clock()?;
        Ok(MsxCartridge {
            slot: bc.str("slot").unwrap_or("cart").to_string(),
            label: bc.str("label").unwrap_or("Cartridge").to_string(),
            rom: vec![],
            name: String::new(),
            mapper: Mapper::Plain,
            base: 0x4000,
            banks: [0, 1, 2, 3],
            scc_on: false,
            scc: Scc::new(),
            stream: bc.add_stream(Freq::from_hz(3_579_545.0 / SCC_DIV as f64)),
            clock,
        })
    }

    fn setup(&mut self) {
        let named = if self.rom.len() > 0x8000 { mapper_from_name(&self.name) } else { None };
        self.mapper = named.unwrap_or_else(|| guess_mapper(&self.rom));
        self.banks = [0, 1, 2, 3];
        self.scc_on = false;
        self.scc = Scc::new();
        if self.mapper == Mapper::Plain {
            let n = self.rom.len();
            let hdr = |o: usize| self.rom.len() >= o + 16 && &self.rom[o..o + 2] == b"AB";
            let word = |o: usize| self.rom[o] as u32 | (self.rom[o + 1] as u32) << 8;
            self.base = if n > 0x8000 {
                0x0000
            } else if hdr(0) {
                // where the INIT / STATEMENT / DEVICE / TEXT pointers lead
                let ptrs = [word(2), word(4), word(6), word(8)];
                match ptrs.iter().copied().find(|&p| p != 0) {
                    Some(p) if (0x8000..0xC000).contains(&p) && n <= 0x4000 => 0x8000,
                    Some(p) if p < 0x4000 && n <= 0x4000 => 0x0000,
                    _ => 0x4000,
                }
            } else {
                0x4000
            };
        }
    }

    fn rom_at(&self, off: usize) -> u8 {
        if self.rom.is_empty() { 0xFF } else { self.rom[off % self.rom.len()] }
    }

    fn render(&mut self, until: Time, ctx: &mut Ctx) {
        let n = ctx.stream_due(self.stream, until);
        for _ in 0..n {
            let v = if self.scc_on || self.scc.enable != 0 { self.scc.sample(SCC_DIV as f64) } else { 0.0 };
            ctx.stream_push(self.stream, v, v);
        }
    }
}

impl Device for MsxCartridge {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.on_clock_change(ctx);
        let now = ctx.now();
        self.render(now, ctx);
        self.banks = [0, 1, 2, 3];
        self.scc_on = false;
        self.scc = Scc::new();
    }
    fn mem_read(&mut self, a: u32, _ctx: &mut Ctx) -> u8 {
        if self.rom.is_empty() {
            return 0xFF;
        }
        let a = a & 0xFFFF;
        match self.mapper {
            Mapper::Plain => {
                let n = self.rom.len() as u32;
                if n <= 0x2000 && (0x4000..0x8000).contains(&a) && self.base == 0x4000 {
                    return self.rom_at((a & 0x1FFF) as usize);
                }
                if a >= self.base && a - self.base < n.max(0x4000) {
                    self.rom_at((a - self.base) as usize)
                } else {
                    0xFF
                }
            }
            _ if !(0x4000..0xC000).contains(&a) => 0xFF,
            Mapper::KonamiScc if self.scc_on && (0x9800..0xA000).contains(&a) => self.scc.read(a as u8),
            _ => {
                let page = ((a - 0x4000) >> 13) as usize;
                self.rom_at(self.banks[page] * 0x2000 + (a & 0x1FFF) as usize)
            }
        }
    }
    fn mem_write(&mut self, a: u32, v: u8, ctx: &mut Ctx) {
        let a = a & 0xFFFF;
        let v = v as usize;
        match self.mapper {
            Mapper::Plain => {}
            Mapper::Ascii8 => {
                if (0x6000..0x8000).contains(&a) {
                    self.banks[((a >> 11) & 3) as usize] = v;
                }
            }
            Mapper::Ascii16 => {
                if (0x6000..0x6800).contains(&a) {
                    self.banks[0] = v * 2;
                    self.banks[1] = v * 2 + 1;
                } else if (0x7000..0x7800).contains(&a) {
                    self.banks[2] = v * 2;
                    self.banks[3] = v * 2 + 1;
                }
            }
            Mapper::Konami => match a {
                0x6000..=0x7FFF => self.banks[1] = v,
                0x8000..=0x9FFF => self.banks[2] = v,
                0xA000..=0xBFFF => self.banks[3] = v,
                _ => {}
            },
            Mapper::KonamiScc => match a {
                0x5000..=0x57FF => self.banks[0] = v,
                0x7000..=0x77FF => self.banks[1] = v,
                0x9000..=0x97FF => {
                    self.banks[2] = v;
                    self.scc_on = v & 0x3F == 0x3F;
                }
                0x9800..=0x9FFF if self.scc_on => {
                    let now = ctx.now();
                    self.render(now, ctx);
                    self.scc.write(a as u8, v as u8);
                }
                0xB000..=0xB7FF => self.banks[3] = v,
                _ => {}
            },
        }
    }
    fn on_clock_change(&mut self, ctx: &mut Ctx) {
        let f = ctx.clock_freq(self.clock);
        if !f.is_stopped() {
            ctx.set_stream_rate(self.stream, Freq(f.0 / SCC_DIV));
        }
    }
    fn sound_update(&mut self, until: Time, ctx: &mut Ctx) {
        self.render(until, ctx);
    }
    fn media_slots(&self) -> Vec<String> {
        vec![self.slot.clone()]
    }
    fn media_info(&self, _slot: usize) -> MediaInfo {
        MediaInfo { kind: MediaKind::Other, label: self.label.clone(), extensions: vec!["rom".into(), "mx1".into(), "mx2".into(), "bin".into()] }
    }
    fn media_insert(&mut self, _slot: usize, data: Vec<u8>, name: &str, _ctx: &mut Ctx) -> Result<(), String> {
        if data.is_empty() {
            return Err("empty ROM image".into());
        }
        if data.len() > 8 << 20 {
            return Err("ROM image too large".into());
        }
        self.rom = data;
        self.name = name.to_string();
        self.setup();
        Ok(())
    }
    fn media_eject(&mut self, _slot: usize, _ctx: &mut Ctx) -> Option<Vec<u8>> {
        self.rom.clear();
        self.name.clear();
        None
    }
    fn media_status(&self, _slot: usize) -> MediaStatus {
        MediaStatus { loaded: !self.rom.is_empty(), name: self.name.clone(), ..Default::default() }
    }
    fn debug_state(&self) -> String {
        format!("{} {}KB mapper={} base={:04X} banks={:?} scc={}", self.name, self.rom.len() / 1024, self.mapper.name(), self.base, self.banks, self.scc_on)
    }

    /// The mapper's banks and the SCC. The ROM image is the medium.
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.banks);
        s.f(&mut self.scc_on);
        s.f(&mut self.scc);
    }
}

// ====================================================================== expanded slot

/// Secondary slot register of an expanded slot, at FFFFh of the slot (reads back
/// inverted). Map the last page of the expanded slot (FF00h-FFFFh, `offset` =
/// 0xFF00) to this device; the other bytes of that page are passed on to the
/// `through` space, which maps the same page as the slot would without the register.
///
/// params:  through (space)
/// outputs: reg (the register: bits 2n+1..2n = secondary slot of page n)
pub struct MsxSlotReg {
    through: SpaceId,
    out: SigId,
    reg: u8,
}

impl MsxSlotReg {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(MsxSlotReg { through: bc.space("through")?, out: bc.output("reg"), reg: 0 })
    }
}

impl Device for MsxSlotReg {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.reg = 0;
        ctx.set_signal(self.out, 0);
    }
    fn mem_read(&mut self, a: u32, ctx: &mut Ctx) -> u8 {
        if a & 0xFF == 0xFF { !self.reg } else { ctx.read(self.through, 0xFF00 | (a & 0xFF)) }
    }
    fn mem_write(&mut self, a: u32, v: u8, ctx: &mut Ctx) {
        if a & 0xFF == 0xFF {
            self.reg = v;
            ctx.set_signal(self.out, v as u32);
        } else {
            ctx.write(self.through, 0xFF00 | (a & 0xFF), v);
        }
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.reg);
    }
}

// ====================================================================== ROM with registers

/// A ROM page with I/O registers inside it (as the FDC registers at the end of a
/// disk ROM). Map the page with `rw = "@<name>"`; accesses at offsets in `ports`
/// go to the I/O space (the offset is the port number), the rest read the region.
///
/// params:  region, offset (added to the device offset to index the region; 0),
///          iospace, ports = [first, last]
pub struct RomPorts {
    region: RegionId,
    offset: u32,
    io: emu_core::io::IoId,
    ports: (u32, u32),
}

impl RomPorts {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        let p = bc.int_list("ports");
        if p.len() != 2 {
            return Err(format!("rom_ports '{}': ports = [first, last]", bc.name));
        }
        Ok(RomPorts { region: bc.region("region")?, offset: bc.int("offset", 0) as u32, io: bc.iospace("iospace")?, ports: (p[0] as u32, p[1] as u32) })
    }
}

impl Device for RomPorts {
    fn mem_read(&mut self, a: u32, ctx: &mut Ctx) -> u8 {
        if (self.ports.0..=self.ports.1).contains(&a) {
            return ctx.io_read(self.io, a);
        }
        let r = ctx.w.mem.region(self.region);
        r[(a.wrapping_add(self.offset) as usize) % r.len()]
    }
    fn mem_write(&mut self, a: u32, v: u8, ctx: &mut Ctx) {
        if (self.ports.0..=self.ports.1).contains(&a) {
            ctx.io_write(self.io, a, v);
        }
    }
}

// ====================================================================== kanji ROM

/// MSX kanji ROM interface: ports D8h/D9h (JIS level 1) and DAh/DBh (level 2).
/// reg 0 / 2: write the low 6 address bits, reg 1 / 3: write the high 6 bits;
/// reading reg 1 / 3 returns the 32 bytes of the character one after another.
///
/// params:  region (128KB level 1, then 128KB level 2)
pub struct MsxKanji {
    region: RegionId,
    addr: [u32; 2],
    count: [u32; 2],
}

impl MsxKanji {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(MsxKanji { region: bc.region("region")?, addr: [0; 2], count: [0; 2] })
    }
}

impl Device for MsxKanji {
    fn io_regs(&self) -> u32 {
        4
    }
    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        if reg & 1 == 0 {
            return 0xFF;
        }
        let k = (reg >> 1) as usize;
        let rom = ctx.w.mem.region(self.region);
        let a = (k as u32 * 0x20000 + self.addr[k] * 32 + self.count[k]) as usize;
        self.count[k] = (self.count[k] + 1) & 31;
        rom.get(a).copied().unwrap_or(0xFF)
    }
    fn io_write(&mut self, reg: u32, v: u8, _ctx: &mut Ctx) {
        let k = (reg >> 1) as usize;
        let v = (v & 0x3F) as u32;
        self.addr[k] = if reg & 1 == 0 { (self.addr[k] & 0xFC0) | v } else { (self.addr[k] & 0x3F) | (v << 6) };
        self.count[k] = 0;
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.addr);
        s.f(&mut self.count);
    }
}

// ====================================================================== cassette

const CAS_HEADER: [u8; 8] = [0x1F, 0xA6, 0xDE, 0xBA, 0xCC, 0x13, 0x7D, 0x74];

/// Split a .cas image into its blocks.
pub fn cas_blocks(d: &[u8]) -> Vec<&[u8]> {
    let mut starts = vec![];
    let mut i = 0;
    while i + 8 <= d.len() {
        if d[i..i + 8] == CAS_HEADER {
            starts.push(i);
            i += 8;
        } else {
            i += 1;
        }
    }
    let mut out = vec![];
    for (k, &s) in starts.iter().enumerate() {
        let end = starts.get(k + 1).copied().unwrap_or(d.len());
        out.push(&d[s + 8..end]);
    }
    out
}

/// A block that starts a file (10 bytes of D3h BASIC / EAh ASCII / D0h binary).
fn file_header(b: &[u8]) -> bool {
    b.len() >= 16 && [0xD3, 0xEA, 0xD0].contains(&b[0]) && b[..10].iter().all(|&x| x == b[0])
}

/// The signal of a .cas image at 1200 baud: (duration, level) pairs. A 0 bit is
/// one cycle of 1200 Hz, a 1 bit two cycles of 2400 Hz; each byte is a 0 start bit,
/// 8 data bits from bit 0 and two 1 stop bits. Blocks that start a file get a long
/// leader of 2400 Hz, the others a short one.
pub fn encode_cas(d: &[u8]) -> Result<Vec<(Time, bool)>, String> {
    let blocks = cas_blocks(d);
    if blocks.is_empty() {
        return Err("not a CAS image (no block header)".into());
    }
    let half0 = SEC_T / 2400;
    let half1 = SEC_T / 4800;
    let mut out: Vec<(Time, bool)> = vec![];
    let cycle = |out: &mut Vec<(Time, bool)>, h: Time| {
        out.push((h, true));
        out.push((h, false));
    };
    for b in blocks {
        let long = file_header(b);
        out.push((if long { 1000 } else { 300 } * MS_T, false));
        for _ in 0..if long { 8000 } else { 2000 } {
            cycle(&mut out, half1);
        }
        for &byte in b {
            cycle(&mut out, half0);
            for k in 0..8 {
                if byte & (1 << k) != 0 {
                    cycle(&mut out, half1);
                    cycle(&mut out, half1);
                } else {
                    cycle(&mut out, half0);
                }
            }
            for _ in 0..4 {
                cycle(&mut out, half1);
            }
        }
    }
    out.push((100 * MS_T, false));
    Ok(out)
}

const SEC_T: Time = 1_000_000_000_000;
const MS_T: Time = 1_000_000_000;

/// Turn recorded half-periods (microseconds between edges) back into a .cas
/// image. A 0 bit is two long halves, a 1 bit four short ones; a run of hundreds
/// of short halves is a leader that starts a new block, and a half far too long
/// for data (the motor stopped) ends one.
pub fn decode_cas(halves: &[u32]) -> Vec<u8> {
    if halves.len() < 200 {
        return vec![];
    }
    let mut sorted: Vec<u32> = halves.iter().copied().filter(|&c| c > 0).collect();
    sorted.sort_unstable();
    let short = sorted[sorted.len() / 2].max(1);
    let long_min = short * 3 / 2;
    let gap = short * 6;
    let n = halves.len();
    let is_short = |i: usize| i < n && halves[i] < long_min;
    let is_long = |i: usize| i < n && halves[i] >= long_min && halves[i] < gap;
    let mut out = vec![];
    let mut i = 0;
    while i < n {
        // a leader
        let mut run = 0;
        while is_short(i) {
            run += 1;
            i += 1;
        }
        if i >= n {
            break;
        }
        if run < 400 || !is_long(i) {
            i += 1;
            continue;
        }
        while out.len() % 8 != 0 {
            out.push(0);
        }
        out.extend_from_slice(&CAS_HEADER);
        // bytes until a gap or the next leader
        loop {
            if !(is_long(i) && is_long(i + 1)) {
                break;
            }
            i += 2;
            let mut byte = 0u8;
            let mut ok = true;
            for k in 0..8 {
                if is_long(i) && is_long(i + 1) {
                    i += 2;
                } else if (0..4).all(|j| is_short(i + j)) {
                    i += 4;
                    byte |= 1 << k;
                } else {
                    ok = false;
                    break;
                }
            }
            if !ok {
                break;
            }
            out.push(byte);
            // stop bits and idle ones, unless they are the next leader
            let mut ones = 0;
            while is_short(i) {
                ones += 1;
                i += 1;
            }
            if ones >= 200 {
                i -= ones;
                break;
            }
        }
    }
    out
}

/// The MSX cassette interface: the signal is written with a port bit and read back
/// through another (on the MSX: PPI port C bit 5 and PSG port A bit 7).
///
/// inputs:  motor (the deck runs while non-zero), wdata (level written when recording)
/// outputs: rdata
/// params:  label
///
/// Images: .cas. Recording measures the half-periods written on `wdata` and adds the
/// decoded blocks to the image.
pub struct MsxTape {
    id: DevId,
    motor: SigId,
    rdata: SigId,
    label: String,
    sig: Vec<(Time, bool)>,
    total: Time,
    name: String,
    loaded: bool,
    state: TapeState,
    pos: usize,
    pos_t: Time,
    running: bool,
    cas: Vec<u8>,
    last_edge: Option<Time>,
    rec: Vec<u32>,
    modified: bool,
    /// how much of `rec` the last save had
    rec_saved: usize,
}

impl MsxTape {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        bc.input_listen("wdata", 0, 1);
        Ok(MsxTape {
            id: bc.id,
            motor: bc.input_listen("motor", 1, 0),
            rdata: bc.output("rdata"),
            label: bc.str("label").unwrap_or("Data recorder").to_string(),
            sig: vec![],
            total: 0,
            name: String::new(),
            loaded: false,
            state: TapeState::Stopped,
            pos: 0,
            pos_t: 0,
            running: false,
            cas: vec![],
            last_edge: None,
            rec: vec![],
            modified: false,
            rec_saved: 0,
        })
    }

    fn contents(&self) -> Vec<u8> {
        let mut v = self.cas.clone();
        let add = decode_cas(&self.rec);
        if !add.is_empty() {
            while v.len() % 8 != 0 {
                v.push(0);
            }
            v.extend(add);
        }
        v
    }

    fn flush_recording(&mut self) {
        let add = decode_cas(&self.rec);
        let unsaved = self.rec.len() > std::mem::take(&mut self.rec_saved);
        self.rec.clear();
        self.last_edge = None;
        if !add.is_empty() {
            while self.cas.len() % 8 != 0 {
                self.cas.push(0);
            }
            self.cas.extend(add);
            self.modified |= unsaved;
            if let Ok(s) = encode_cas(&self.cas) {
                self.sig = s;
                self.total = self.sig.iter().map(|x| x.0).sum();
            }
        }
    }

    fn update(&mut self, ctx: &mut Ctx) {
        let run = self.loaded && self.state == TapeState::Playing && ctx.signal(self.motor) != 0 && self.pos < self.sig.len();
        if run == self.running {
            return;
        }
        self.running = run;
        if run {
            ctx.schedule_in(self.id, 0, 1);
        } else {
            ctx.cancel(self.id, 0);
            ctx.set_signal(self.rdata, 0);
        }
    }
}

impl Device for MsxTape {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.running = false;
        ctx.set_signal(self.rdata, 0);
        self.update(ctx);
    }
    fn on_signal(&mut self, input: u32, _value: u32, ctx: &mut Ctx) {
        if input == 1 {
            if self.state == TapeState::Recording && ctx.signal(self.motor) != 0 {
                let now = ctx.now();
                if let Some(t) = self.last_edge {
                    self.rec.push(((now - t) / US).min(u32::MAX as u64) as u32);
                }
                self.last_edge = Some(now);
            }
            return;
        }
        if self.state == TapeState::Recording && ctx.signal(self.motor) == 0 {
            // motor off between blocks: a gap
            self.last_edge = None;
            self.rec.push(u32::MAX);
        }
        self.update(ctx);
    }
    fn on_event(&mut self, _tag: u32, ctx: &mut Ctx) {
        if !self.running {
            return;
        }
        let Some(&(d, level)) = self.sig.get(self.pos) else {
            self.state = TapeState::Stopped;
            self.running = false;
            ctx.set_signal(self.rdata, 0);
            return;
        };
        ctx.set_signal(self.rdata, level as u32);
        self.pos += 1;
        self.pos_t += d;
        ctx.schedule_in(self.id, 0, d.max(NS));
    }
    fn media_slots(&self) -> Vec<String> {
        vec!["tape".into()]
    }
    fn media_info(&self, _slot: usize) -> MediaInfo {
        MediaInfo { kind: MediaKind::Tape, label: self.label.clone(), extensions: vec!["cas".into()] }
    }
    fn media_insert(&mut self, _slot: usize, data: Vec<u8>, name: &str, ctx: &mut Ctx) -> Result<(), String> {
        self.sig = encode_cas(&data)?;
        self.total = self.sig.iter().map(|x| x.0).sum();
        self.cas = data;
        self.rec.clear();
        self.rec_saved = 0;
        self.modified = false;
        self.name = name.to_string();
        self.loaded = true;
        self.pos = 0;
        self.pos_t = 0;
        self.state = TapeState::Playing;
        self.running = false;
        self.update(ctx);
        Ok(())
    }
    fn media_eject(&mut self, _slot: usize, ctx: &mut Ctx) -> Option<Vec<u8>> {
        self.flush_recording();
        let out = if self.modified && !self.cas.is_empty() { Some(std::mem::take(&mut self.cas)) } else { None };
        self.loaded = false;
        self.sig.clear();
        self.cas.clear();
        self.modified = false;
        self.name.clear();
        self.state = TapeState::Stopped;
        self.update(ctx);
        out
    }
    fn media_saved(&mut self, _slot: usize) {
        // a recording under way stays in `rec`; only what comes after counts as a change
        self.modified = false;
        self.rec_saved = self.rec.len();
    }
    fn media_save(&self, _slot: usize) -> Option<Vec<u8>> {
        let v = self.contents();
        if self.loaded && !v.is_empty() { Some(v) } else { None }
    }
    fn media_status(&self, _slot: usize) -> MediaStatus {
        MediaStatus {
            loaded: self.loaded,
            name: self.name.clone(),
            modified: self.modified || self.rec.len() > self.rec_saved.max(100),
            tape: Some(TapeStatus {
                state: self.state,
                moving: self.running,
                position_s: self.pos_t as f64 / SEC_T as f64,
                length_s: self.total as f64 / SEC_T as f64,
            }),
            ..Default::default()
        }
    }
    fn media_command(&mut self, _slot: usize, cmd: MediaCmd, ctx: &mut Ctx) -> Result<(), String> {
        match cmd {
            MediaCmd::Play => {
                if !self.loaded {
                    return Err("no tape".into());
                }
                self.flush_recording();
                if self.pos >= self.sig.len() {
                    self.pos = 0;
                    self.pos_t = 0;
                }
                self.state = TapeState::Playing;
            }
            MediaCmd::Stop => {
                self.flush_recording();
                self.state = TapeState::Stopped;
            }
            MediaCmd::Rewind => {
                self.flush_recording();
                self.pos = 0;
                self.pos_t = 0;
                self.state = TapeState::Stopped;
            }
            MediaCmd::Record | MediaCmd::NewBlank => {
                self.flush_recording();
                if !self.loaded || cmd == MediaCmd::NewBlank {
                    self.cas.clear();
                    self.sig.clear();
                    self.total = 0;
                    self.name.clear();
                    self.loaded = true;
                    self.modified = false;
                }
                self.pos = self.sig.len();
                self.pos_t = self.total;
                self.state = if cmd == MediaCmd::Record { TapeState::Recording } else { TapeState::Stopped };
            }
            _ => return Err("not supported by a cassette deck".into()),
        }
        self.running = false;
        ctx.cancel(self.id, 0);
        self.update(ctx);
        Ok(())
    }
    fn debug_state(&self) -> String {
        format!("state={:?} running={} pos={}/{} recorded={} edges", self.state, self.running, self.pos, self.sig.len(), self.rec.len())
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.state);
        s.f(&mut self.pos);
        s.f(&mut self.pos_t);
        s.f(&mut self.running);
        s.f(&mut self.last_edge);
        s.f(&mut self.rec);
        // the state's recording is not what was saved
        if s.loading() {
            self.rec_saved = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cas_signal_decodes_back() {
        let mut cas = CAS_HEADER.to_vec();
        cas.extend([0xD0; 10]);
        cas.extend(b"HELLO ");
        cas.extend([0u8; 0]);
        while cas.len() % 8 != 0 {
            cas.push(0);
        }
        cas.extend(CAS_HEADER);
        cas.extend([0x00, 0xC0, 0x05, 0xC0, 0x00, 0xC0, 1, 2, 3, 4, 5, 0xFF]);
        let sig = encode_cas(&cas).unwrap();
        // time between edges
        let mut cycles = vec![];
        let mut run: Time = 0;
        let mut level = false;
        for (d, l) in sig {
            if l != level {
                cycles.push((run / US) as u32);
                run = 0;
                level = l;
            }
            run += d;
        }
        let back = decode_cas(&cycles);
        let a = cas_blocks(&cas);
        let b = cas_blocks(&back);
        assert_eq!(a.len(), b.len());
        for (x, y) in a.iter().zip(b.iter()) {
            assert!(y.starts_with(x.strip_suffix(&[0][..]).unwrap_or(x)) || y.starts_with(x), "{:02X?} vs {:02X?}", x, y);
        }
    }

    #[test]
    fn mapper_guess_from_bank_writes() {
        let mut rom = vec![0u8; 0x20000];
        for (i, a) in [0x5000u16, 0x7000, 0x9000, 0xB000].iter().enumerate() {
            rom[i * 3] = 0x32;
            rom[i * 3 + 1] = *a as u8;
            rom[i * 3 + 2] = (*a >> 8) as u8;
        }
        assert_eq!(guess_mapper(&rom), Mapper::KonamiScc);
        let mut rom = vec![0u8; 0x20000];
        for (i, a) in [0x6000u16, 0x6800, 0x7000, 0x7800].iter().enumerate() {
            rom[i * 3] = 0x32;
            rom[i * 3 + 1] = *a as u8;
            rom[i * 3 + 2] = (*a >> 8) as u8;
        }
        assert_eq!(guess_mapper(&rom), Mapper::Ascii8);
    }

    /// Nextor's ASCII 16KB build switches only through 6000h, which the guess
    /// counts for Konami too (and a stray write or two to 8000h / A000h tips it);
    /// its file name says which it is.
    #[test]
    fn mapper_named_in_the_file_name_wins() {
        let mut rom = vec![0u8; 0x20000];
        for (i, a) in [0x6000u16, 0x6000, 0x6000, 0x8000, 0xA000].iter().enumerate() {
            rom[i * 3] = 0x32;
            rom[i * 3 + 1] = *a as u8;
            rom[i * 3 + 2] = (*a >> 8) as u8;
        }
        assert_eq!(guess_mapper(&rom), Mapper::Konami);
        assert_eq!(mapper_from_name("Nextor-3.0.1.StandaloneASCII16.ROM"), Some(Mapper::Ascii16));
        assert_eq!(mapper_from_name("game [ASCII 8].rom"), Some(Mapper::Ascii8));
        assert_eq!(mapper_from_name("Gradius 2.rom"), None);
    }
}

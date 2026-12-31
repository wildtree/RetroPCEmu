use super::*;
use crate::m68k::M68k;

/// 64KB of RAM repeated up to 0x800000, a bus error above it (24 address lines).
#[derive(Clone)]
pub(super) struct Ram {
    mem: Vec<u8>,
    berr: bool,
    ipl: u8,
    /// The writes that hit nothing.
    log: Vec<(u32, u8)>,
    limit: u64,
    touched: bool,
    /// Bytes read.
    reads: u32,
}

/// An address that is not plain memory.
const DEVICE: u32 = 0x5000;

impl Ram {
    fn new(prog: &[u16]) -> Ram {
        let mut mem = vec![0u8; 0x10000];
        // ISP 8000h, PC 1000h; vector n goes to 2000h + 10h * n
        for n in 0..256usize {
            mem[n * 4..n * 4 + 4].copy_from_slice(&(0x2000 + 0x10 * n as u32).to_be_bytes());
        }
        mem[0..8].copy_from_slice(&[0, 0, 0x80, 0, 0, 0, 0x10, 0]);
        let mut r = Ram { mem, berr: false, ipl: 0, log: vec![], limit: u64::MAX, touched: true, reads: 0 };
        r.put(0x1000, prog);
        r
    }
    fn put(&mut self, at: usize, words: &[u16]) {
        for (i, w) in words.iter().enumerate() {
            self.mem[at + i * 2..at + i * 2 + 2].copy_from_slice(&w.to_be_bytes());
        }
    }
    pub fn w32(&mut self, a: usize, v: u32) {
        self.mem[a..a + 4].copy_from_slice(&v.to_be_bytes());
    }
    pub fn r16(&self, a: u32) -> u16 {
        u16::from_be_bytes(self.mem[a as usize..a as usize + 2].try_into().unwrap())
    }
    pub fn r32(&self, a: u32) -> u32 {
        u32::from_be_bytes(self.mem[a as usize..a as usize + 4].try_into().unwrap())
    }
}

impl M68kBus for Ram {
    fn read8(&mut self, addr: u32) -> u8 {
        if addr & 0x80_0000 != 0 {
            self.berr = true;
            return 0xFF;
        }
        self.reads += 1;
        self.touched |= addr == DEVICE;
        self.mem[(addr & 0xFFFF) as usize]
    }
    fn write8(&mut self, addr: u32, v: u8) {
        if addr & 0x80_0000 != 0 {
            self.berr = true;
            self.log.push((addr, v));
            return;
        }
        let m = &mut self.mem[(addr & 0xFFFF) as usize];
        self.touched |= *m != v;
        *m = v;
    }
    fn take_bus_error(&mut self) -> bool {
        std::mem::take(&mut self.berr)
    }
    fn ipl(&self) -> u8 {
        self.ipl
    }
    fn int_ack(&mut self, _level: u8, _c: u64) -> Option<u8> {
        self.ipl = 0;
        None
    }
    fn limit(&self) -> u64 {
        self.limit
    }
    fn touched(&mut self) -> bool {
        std::mem::take(&mut self.touched)
    }
}

pub(super) fn cpu(prog: &[u16]) -> (M68030, Ram) {
    let mut b = Ram::new(prog);
    let mut c = M68030::new();
    c.reset(&mut b);
    (c, b)
}

/// Run a program of `n` instructions from registers set by `init`.
fn run(prog: &[u16], n: usize, init: impl FnOnce(&mut M68030, &mut Ram)) -> (M68030, Ram) {
    let (mut c, mut b) = cpu(prog);
    init(&mut c, &mut b);
    for _ in 0..n {
        c.step(&mut b);
    }
    (c, b)
}

fn vec_pc(n: u32) -> u32 {
    0x2000 + 0x10 * n
}

/// Every opcode of the 68000 does the same on both cores.
#[test]
fn every_68000_instruction_agrees_with_the_68000_core() {
    let mut seed = 0x1234_5678_9ABC_DEFFu64;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 16) as u32
    };
    let mut same = 0;
    let base = Ram::new(&[]);
    let mut b0 = base.clone();
    let mut b3 = base.clone();
    for round in 0..12 {
        for op in 0..=0xFFFFu32 {
            let op = op as u16;
            if op == 0x4E72 || op & 0xF0FF == 0x60FF {
                continue; // STOP; a branch by -1 is the long form
            }
            // extension words: brief, not scaled, with even displacements
            let prog = [op, rnd() as u16 & 0xF8FE, rnd() as u16 & 0xF8FE, rnd() as u16 & 0xF8FE, rnd() as u16 & 0xF8FE];
            let mut c0 = M68k::new();
            let mut c3 = M68030::new();
            for i in 0..8 {
                c0.d[i] = match rnd() % 4 {
                    0 => rnd() & 0xFF,
                    1 => (rnd() as i16) as u32,
                    2 => 0x8000_0000u32.wrapping_add(rnd() % 3).wrapping_sub(1),
                    _ => rnd(),
                };
                c0.a[i] = 0x4000 + (rnd() & 0x7FFE);
            }
            c3.d = c0.d;
            c3.a = c0.a;
            c0.set_sr(0x2700 | (rnd() as u16 & 0x1F));
            c3.sr = c0.sr;
            c0.pc = 0x1000;
            c3.pc = 0x1000;
            for b in [&mut b0, &mut b3] {
                b.mem[..0x400].copy_from_slice(&base.mem[..0x400]);
                b.put(0x1000, &prog);
            }
            let before = c0.a;
            c0.step(&mut b0);
            c3.step(&mut b3);
            let took = |pc: u32| (0x2000..0x3000).contains(&pc).then(|| (pc - 0x2000) / 0x10);
            let what = format!("round {} {:04X?} a={:X?}\n 68000: d={:X?} a={:X?} pc={:X} sr={:X}\n 68030: d={:X?} a={:X?} pc={:X} sr={:X}", round, prog, before, c0.d, c0.a, c0.pc, c0.sr, c3.d, c3.a, c3.pc, c3.sr);
            let v0 = took(c0.pc);
            let skip = match v0 {
                // illegal, line A / F, bus and address errors: the frames and the
                // instruction sets differ
                Some(V_BUS_ERROR | V_ADDRESS_ERROR | V_ILLEGAL | V_LINE_F) => true,
                Some(v) => {
                    assert_eq!(took(c3.pc), Some(v), "{}", what);
                    true
                }
                None => false,
            };
            // MOVEM to -(An) with An in the list, RTE: different by design
            let own = op & 0xFFB8 == 0x48A0 && prog[1] & (0x80 >> (op & 7)) != 0;
            // T0 and M exist only here
            let master = c3.sr & SR_M != 0;
            c3.sr &= !SR_T0;
            if skip || own || master || op == 0x4E73 {
                b0 = base.clone();
                b3 = base.clone();
                continue;
            }
            assert_eq!((c0.d, c0.a, c0.pc, c0.sr), (c3.d, c3.a, c3.pc, c3.sr), "{}", what);
            if b0.mem != b3.mem {
                let at = (0..0x10000).find(|i| b0.mem[*i] != b3.mem[*i]).unwrap();
                panic!("memory at {:X}: {:02X} {:02X}\n{}", at, b0.mem[at], b3.mem[at], what);
            }
            same += 1;
        }
    }
    assert!(same > 400_000, "only {} compared", same);
}

#[test]
fn full_extension_words() {
    let init = |c: &mut M68030, b: &mut Ram| {
        c.a[0] = 0x4000;
        c.d[1] = 0xFFFF_0003; // 3 as a word
        b.w32(0x4100, 0x5000);
        b.w32(0x410C, 0x6000);
        b.w32(0x400C, 0x1111_1111);
        b.w32(0x4110, 0x2222_2222);
        b.w32(0x5010, 0x3333_3333);
        b.w32(0x6004, 0x4444_4444);
        b.w32(0x700C, 0x5555_5555);
    };
    let load = |ext: &[u16]| {
        // MOVE.L (ext),D0
        let mut p = vec![0x2030];
        p.extend(ext);
        let (c, _) = run(&p, 1, init);
        assert_eq!(c.pc, 0x1000 + 2 * p.len() as u32);
        c.d[0]
    };
    assert_eq!(load(&[0x1400]), 0x1111_1111); // (0,A0,D1.W*4)
    assert_eq!(load(&[0x1520, 0x0104]), 0x2222_2222); // ($104,A0,D1.W*4)
    assert_eq!(load(&[0x1526, 0x0100, 0x0004]), 0x3333_3333); // ([$100,A0],D1.W*4,4)
    assert_eq!(load(&[0x1522, 0x0100, 0x0004]), 0x4444_4444); // ([$100,A0,D1.W*4],4)
    assert_eq!(load(&[0x15B0, 0x0000, 0x7000]), 0x5555_5555); // ($7000.L,D1.W*4), no base
    assert_eq!(load(&[0x01F0, 0x0000, 0x700C]), 0x5555_5555); // ($700C.L), neither
    // (4,PC,D1.W*4): the base is the extension word's address
    let (c, _) = run(&[0x203B, 0x1404, 0, 0, 0, 0, 0, 0, 0, 0xABCD, 0x1234], 1, |c, _| c.d[1] = 3);
    assert_eq!(c.d[0], 0xABCD_1234);
}

#[test]
fn misaligned_data() {
    // MOVE.L (A0),D0 / MOVE.W D0,(A1)
    let (c, b) = run(&[0x2010, 0x3280], 2, |c, b| {
        c.a[0] = 0x4001;
        c.a[1] = 0x4011;
        b.mem[0x4001..0x4005].copy_from_slice(&[1, 2, 3, 4]);
    });
    assert_eq!(c.d[0], 0x0102_0304);
    assert_eq!(&b.mem[0x4010..0x4014], &[0, 3, 4, 0]);
}

#[test]
fn long_multiply_and_divide() {
    let flags = |c: &M68030| c.sr & 0x1F;
    // MULU.L D1,D2:D0
    let (c, _) = run(&[0x4C01, 0x0402], 1, |c, _| (c.d[0], c.d[1]) = (0xFFFF_FFFF, 0x10));
    assert_eq!((c.d[2], c.d[0], flags(&c)), (0xF, 0xFFFF_FFF0, 0));
    // MULS.L D1,D0 : overflow
    let (c, _) = run(&[0x4C01, 0x0800], 1, |c, _| (c.d[0], c.d[1]) = (0x4000_0000, 2));
    assert_eq!((c.d[0], flags(&c)), (0x8000_0000, SR_V | SR_N));
    let (c, _) = run(&[0x4C01, 0x0800], 1, |c, _| (c.d[0], c.d[1]) = (-5i32 as u32, 7));
    assert_eq!((c.d[0], flags(&c)), (-35i32 as u32, SR_N));
    // DIVU.L D1,D2:D0 (64 / 32)
    let (c, _) = run(&[0x4C41, 0x0402], 1, |c, _| (c.d[2], c.d[0], c.d[1]) = (1, 5, 0x10));
    assert_eq!((c.d[2], c.d[0], flags(&c)), (5, 0x1000_0000, 0));
    // DIVSL.L D1,D2:D0 (32 / 32, remainder kept)
    let (c, _) = run(&[0x4C41, 0x0802], 1, |c, _| (c.d[0], c.d[1]) = (-17i32 as u32, 5));
    assert_eq!((c.d[2], c.d[0], flags(&c)), (-2i32 as u32, -3i32 as u32, SR_N));
    // DIVS.L D1,D0 (one register: the quotient)
    let (c, _) = run(&[0x4C41, 0x0800], 1, |c, _| (c.d[0], c.d[1]) = (100, 7));
    assert_eq!(c.d[0], 14);
    // the most negative number by -1 does not fit
    let (c, _) = run(&[0x4C41, 0x0800], 1, |c, _| (c.d[0], c.d[1]) = (0x8000_0000, !0));
    assert_eq!((c.d[0], c.sr & SR_V), (0x8000_0000, SR_V));
    // by zero: a format 2 frame with the instruction's address
    let (c, b) = run(&[0x4C41, 0x0800], 1, |c, _| c.d[1] = 0);
    assert_eq!(c.pc, vec_pc(5));
    let sp = c.a[7];
    assert_eq!((sp, b.r32(sp + 2), b.r16(sp + 6), b.r32(sp + 8)), (0x7FF4, 0x1004, 0x2014, 0x1000));
}

#[test]
fn bit_fields() {
    // BFEXTU D0{4:8},D1 / BFEXTS D0{4:8},D2
    let (c, _) = run(&[0xE9C0, 0x1108, 0xEBC0, 0x2108], 2, |c, _| c.d[0] = 0x1F23_4567);
    assert_eq!((c.d[1], c.d[2]), (0xF2, 0xFFFF_FFF2));
    assert_eq!(c.sr & 0xF, SR_N);
    // a register field runs round the end: D0{28:8}
    let (c, _) = run(&[0xE9C0, 0x1708], 1, |c, _| c.d[0] = 0xA000_000B);
    assert_eq!(c.d[1], 0xBA);
    // memory: (A0){-3:15} with the offset in D3: 40 bits are not needed, 3 bytes are
    let (c, _) = run(&[0xE9D0, 0x18CF], 1, |c, b| {
        c.a[0] = 0x4001;
        c.d[3] = -3i32 as u32;
        b.mem[0x4000..0x4003].copy_from_slice(&[0b1111_1101, 0b0110_1001, 0b1010_1111]);
    });
    assert_eq!(c.d[1], 0b101_0110_1001_1010);
    // BFINS D1,(A0){7:32}: five bytes; the bits around stay
    let (c, b) = run(&[0xEFD0, 0x11C0], 1, |c, b| {
        c.a[0] = 0x4000;
        c.d[1] = 0;
        b.mem[0x4000..0x4005].fill(0xFF);
    });
    assert_eq!(&b.mem[0x4000..0x4005], &[0xFE, 0, 0, 0, 0x01]);
    assert_eq!(c.sr & 0xF, SR_Z);
    // BFFFO D0{8:16},D1; none set: offset + width
    let (c, _) = run(&[0xEDC0, 0x1210], 1, |c, _| c.d[0] = 0xFF00_1000);
    assert_eq!(c.d[1], 19);
    let (c, _) = run(&[0xEDC0, 0x1210], 1, |c, _| c.d[0] = 0xFF00_00FF);
    assert_eq!(c.d[1], 24);
    // BFCHG, BFCLR, BFSET D0{4:4}: the flags are those of the old field
    let (c, _) = run(&[0xEAC0, 0x0104, 0xECC0, 0x0204, 0xEEC0, 0x0304], 3, |c, _| c.d[0] = 0x0FF0_0000);
    assert_eq!((c.d[0], c.sr & 0xF), (0x000F_0000, SR_Z));
}

#[test]
fn compare_and_swap() {
    // CAS.W D0,D1,(A0)
    let init = |v: u16| {
        move |c: &mut M68030, b: &mut Ram| {
            c.a[0] = 0x4000;
            (c.d[0], c.d[1]) = (0x1111_1234, 0x5678);
            b.put(0x4000, &[v]);
        }
    };
    let (c, b) = run(&[0x0CD0, 0x0040], 1, init(0x1234));
    assert_eq!((b.r16(0x4000), c.d[0], c.sr & SR_Z), (0x5678, 0x1111_1234, SR_Z));
    let (c, b) = run(&[0x0CD0, 0x0040], 1, init(0x4321));
    assert_eq!((b.r16(0x4000), c.d[0], c.sr & SR_Z), (0x4321, 0x1111_4321, 0));
    // CAS2.L D0:D1,D2:D3,(A0):(A1)
    let two = |second: u32| {
        run(&[0x0EFC, 0x8080, 0x90C1], 1, move |c, b| {
            (c.a[0], c.a[1]) = (0x4000, 0x4010);
            (c.d[0], c.d[1], c.d[2], c.d[3]) = (1, 2, 11, 12);
            b.w32(0x4000, 1);
            b.w32(0x4010, second);
        })
    };
    let (_, b) = two(2);
    assert_eq!((b.r32(0x4000), b.r32(0x4010)), (11, 12));
    let (c, b) = two(3);
    assert_eq!((b.r32(0x4000), b.r32(0x4010), c.d[0], c.d[1]), (1, 3, 1, 3));
}

#[test]
fn bounds() {
    // CMP2.B (A0),D0 with bounds -5..5, then CHK2.W (A0),A1
    let cmp2 = |v: u32| {
        let (c, _) = run(&[0x00D0, 0x0000], 1, move |c, b| {
            c.a[0] = 0x4000;
            c.d[0] = v;
            b.mem[0x4000..0x4002].copy_from_slice(&[0xFB, 5]);
        });
        c.sr & (SR_Z | SR_C)
    };
    assert_eq!(cmp2(0x1200), 0);
    assert_eq!(cmp2(5), SR_Z);
    assert_eq!(cmp2(0xFB), SR_Z);
    assert_eq!(cmp2(6), SR_C);
    assert_eq!(cmp2(0x80), SR_C);
    let (c, b) = run(&[0x02D0, 0x9800], 1, |c, b| {
        (c.a[0], c.a[1]) = (0x4000, 0x1_0010);
        b.put(0x4000, &[0, 0x20]);
    });
    assert_eq!((c.pc, b.r16(c.a[7] + 6)), (vec_pc(6), 0x2018)); // the whole of A1
}

#[test]
fn small_additions() {
    // EXTB.L D0
    assert_eq!(run(&[0x49C0], 1, |c, _| c.d[0] = 0x80).0.d[0], 0xFFFF_FF80);
    // LINK.L A6,#-$10000 / UNLK A6
    let (c, _) = run(&[0x480E, 0xFFFF, 0x0000], 1, |c, _| c.a[7] = 0x3_0000);
    assert_eq!((c.a[6], c.a[7]), (0x2_FFFC, 0x1_FFFC));
    // BRA.L
    assert_eq!(run(&[0x60FF, 0x0001, 0x0000], 1, |_, _| {}).0.pc, 0x1_1002);
    // PACK D0,D1,#0 / UNPK D1,D2,#$3030
    let (c, _) = run(&[0x8340, 0x0000, 0x8581, 0x3030], 2, |c, _| c.d[0] = 0x3739);
    assert_eq!((c.d[1], c.d[2]), (0x79, 0x3739));
    // UNPK -(A0),-(A1),#$3030
    let (c, b) = run(&[0x8388, 0x3030], 1, |c, b| {
        (c.a[0], c.a[1]) = (0x4001, 0x4012);
        b.mem[0x4000] = 0x42;
    });
    assert_eq!((b.r16(0x4010), c.a[0], c.a[1]), (0x3432, 0x4000, 0x4010));
    // RTD #8
    let (c, _) = run(&[0x4E74, 0x0008], 1, |c, b| {
        c.a[7] = 0x4000;
        b.w32(0x4000, 0x5000);
    });
    assert_eq!((c.pc, c.a[7]), (0x5000, 0x400C));
    // TRAPNE.W #n: taken (the PC after the operand), and not
    let (c, b) = run(&[0x56FA, 0x1234], 1, |c, _| c.sr = 0x2700);
    assert_eq!((c.pc, b.r32(c.a[7] + 2)), (vec_pc(7), 0x1004));
    assert_eq!(run(&[0x56FA, 0x1234], 1, |c, _| c.sr = 0x2704).0.pc, 0x1004);
    // TST.L A0, CMPI.W #1,(d16,PC)
    assert_eq!(run(&[0x4A88], 1, |c, _| c.a[0] = 0).0.sr & SR_Z, SR_Z);
    assert_eq!(run(&[0x0C7A, 0x0001, 0x0002, 0x0001], 1, |_, _| {}).0.sr & SR_Z, SR_Z);
    // MOVE CCR,D0 in user mode; MOVE SR,D0 is privileged
    let (c, b) = run(&[0x42C0, 0x40C0], 2, |c, _| c.set_sr(0x001F));
    assert_eq!((c.d[0], c.pc, b.r32(c.a[7] + 2)), (0x1F, vec_pc(8), 0x1002));
    // MOVEM.L A0,-(A0) stores A0 - 4
    let (_, b) = run(&[0x48E0, 0x0080], 1, |c, _| c.a[0] = 0x4004);
    assert_eq!(b.r32(0x4000), 0x4000);
}

#[test]
fn control_registers_and_the_vector_base() {
    // MOVEC D0,VBR / MOVEC VBR,A1 / TRAP #0
    let (c, b) = run(&[0x4E7B, 0x0801, 0x4E7A, 0x9801, 0x4E40], 3, |c, b| {
        c.d[0] = 0x6000;
        b.w32(0x6080, 0x4444);
    });
    assert_eq!((c.a[1], c.pc, b.r16(c.a[7] + 6)), (0x6000, 0x4444, 0x0080));
    // the caches' clear bits read as 0
    let (c, _) = run(&[0x4E7B, 0x0002, 0x4E7A, 0x1002], 2, |c, _| c.d[0] = 0xFFFF_FFFF);
    assert_eq!(c.d[1], 0x3313);
    // an unknown one is illegal
    assert_eq!(run(&[0x4E7B, 0x0805], 1, |_, _| {}).0.pc, vec_pc(4));
    // MOVES to and from memory; a coprocessor interface register is a bus error
    let (c, _) = run(&[0x0E90, 0x0800, 0x0E90, 0x1000], 2, |c, _| {
        c.a[0] = 0x4000;
        c.d[0] = 0x1234_5678;
    });
    assert_eq!(c.d[1], 0x1234_5678);
    let (c, b) = run(&[0x0E50, 0x1000], 1, |c, _| {
        c.sfc = 7;
        c.a[0] = 0x2_2000;
    });
    assert_eq!((c.pc, b.r32(c.a[7] + 0x10)), (vec_pc(2), 0x2_2000));
}

#[test]
fn master_stack_and_throwaway_frame() {
    // an interrupt from the master stack; RTE goes back to it
    let (mut c, mut b) = cpu(&[0x4E71, 0x4E71]);
    c.set_sp(2, 0x7000);
    c.set_sr(0x3000);
    assert_eq!(c.a[7], 0x7000);
    b.ipl = 3;
    b.put(vec_pc(27) as usize, &[0x4E73]);
    c.step(&mut b);
    assert_eq!((c.sr, c.a[7], c.pc), (0x2300, 0x7FF8, vec_pc(27)));
    assert_eq!((b.r16(0x7FF8), b.r16(0x7FFE)), (0x3000, 0x106C));
    assert_eq!((b.r16(0x6FF8), b.r32(0x6FFA), b.r16(0x6FFE)), (0x3000, 0x1000, 0x006C));
    c.step(&mut b);
    assert_eq!((c.sr, c.a[7], c.sp(1), c.pc), (0x3000, 0x7000, 0x8000, 0x1000));
}

#[test]
fn a_bus_error_undoes_the_instruction() {
    // MOVE.L (A0)+,D0 from nowhere
    let (mut c, mut b) = run(&[0x2018, 0x4E71], 1, |c, _| {
        c.a[0] = 0x90_0000;
        c.d[0] = 0x55;
    });
    let sp = c.a[7];
    assert_eq!((c.pc, c.a[0], c.d[0], sp), (vec_pc(2), 0x90_0000, 0x55, 0x8000 - 92));
    assert_eq!((b.r16(sp), b.r32(sp + 2), b.r16(sp + 6), b.r32(sp + 0x10)), (0x2700, 0x1000, 0xB008, 0x90_0000));
    assert_eq!(b.r16(sp + 0x0A), SSW_DF | SSW_READ | 5);
    // the handler gives the data and says it is done: the instruction goes on
    b.put(sp as usize + 0x0A, &[SSW_READ | 5]);
    b.w32(sp as usize + 0x2C, 0xCAFE_F00D);
    b.put(vec_pc(2) as usize, &[0x4E73]);
    c.step(&mut b);
    assert_eq!((c.pc, c.a[7]), (0x1000, 0x8000));
    c.step(&mut b);
    assert_eq!((c.pc, c.a[0], c.d[0]), (0x1002, 0x90_0004, 0xCAFE_F00D));
    // left alone, the instruction runs again and fails again
    let (mut c, mut b) = run(&[0x2018], 1, |c, _| c.a[0] = 0x90_0000);
    b.put(vec_pc(2) as usize, &[0x4E73]);
    c.step(&mut b);
    c.step(&mut b);
    assert_eq!((c.pc, c.a[7]), (vec_pc(2), 0x8000 - 92));
    // a jump to nowhere: format A
    let (c, b) = run(&[0x4ED0], 2, |c, _| c.a[0] = 0x90_0000);
    assert_eq!((c.a[7], b.r16(c.a[7] + 6), b.r32(c.a[7] + 2)), (0x8000 - 32, 0xA008, 0x90_0000));
    // and with no stack to put the frame on, a halt
    let (c, _) = run(&[0x2018], 1, |c, _| (c.a[0], c.a[7]) = (0x90_0000, 0xA0_0000));
    assert!(c.halted);
}

#[test]
fn line_f_and_the_mmu() {
    // a DOS call, an FPU instruction: line F, the PC at the word
    for op in [0xFF09, 0xF200, 0xF310] {
        let (c, b) = run(&[op], 1, |_, _| {});
        assert_eq!((c.pc, b.r32(c.a[7] + 2), b.r16(c.a[7] + 6)), (vec_pc(11), 0x1000, 0x002C));
    }
    // PMOVE (A0),TT0 / PMOVE TT0,(A1)
    let (_, b) = run(&[0xF010, 0x0800, 0xF011, 0x0A00], 2, |c, b| {
        (c.a[0], c.a[1]) = (0x4000, 0x4010);
        b.w32(0x4000, 0x1234_5678);
    });
    assert_eq!(b.r32(0x4010), 0x1234_5678);
}

#[test]
fn traces() {
    // T1: after every instruction; T0: only after a change of flow
    let (c, b) = run(&[0x4E71], 1, |c, _| c.sr = 0xA700);
    assert_eq!((c.pc, b.r32(c.a[7] + 2), b.r32(c.a[7] + 8), c.sr), (vec_pc(9), 0x1002, 0x1000, 0x2700));
    let (c, b) = run(&[0x4E71, 0x6002], 2, |c, _| c.sr = 0x6700);
    assert_eq!((c.pc, b.r32(c.a[7] + 2), b.r32(c.a[7] + 8)), (vec_pc(9), 0x1006, 0x1002));
}

#[test]
fn the_caches_make_a_loop_faster() {
    // 100 times MOVE.L (A0),D1 / DBRA D0
    let time = |cacr: u32| {
        let (mut c, mut b) = cpu(&[0x2210, 0x51C8, 0xFFFC, 0x4E71]);
        c.a[0] = 0x4000;
        c.d[0] = 99;
        c.areas[0].cycles = 5;
        c.set_cacr(cacr);
        let t = c.cycles;
        while c.pc != 0x1006 {
            c.step(&mut b);
        }
        c.cycles - t
    };
    let (none, insn, both) = (time(0), time(CACR_EI), time(CACR_EI | CACR_ED));
    assert!(none > insn + 500 && insn > both + 200, "{} {} {}", none, insn, both);
}

/// A program that waits in a loop is not executed lap by lap, and nobody can tell.
#[test]
fn a_waiting_loop_ends_as_if_it_had_been_executed() {
    // a handler counts at 4000h, as a timer's does; the loop waits until it is 30h
    let handler = [0x5278, 0x4000, 0x4E73]; // ADDQ.W #1,$4000 / RTE
    let loops: [(&str, &[u16], bool); 5] = [
        ("reads", &[0x3839, 0, 0x4000, 0x3004, 0x9048, 0x0C40, 0x30, 0x6DF0, 0x4E72, 0x2000, 0x60FA], true), // as SlimeDungeon's
        ("calls", &[0x610C, 0x0C40, 0x30, 0x6DF8, 0x4E72, 0x2000, 0x60FA, 0x3038, 0x4000, 0x4E75], true),
        ("counts", &[0x5281, 0x0C78, 0x30, 0x4000, 0x6DF6, 0x4E72, 0x2000, 0x60FA], false),
        ("writes", &[0x5278, 0x4002, 0x0C78, 0x30, 0x4000, 0x6DF4, 0x4E72, 0x2000, 0x60FA], false),
        ("reads a device", &[0x1238, DEVICE as u16, 0x0C78, 0x30, 0x4000, 0x6DF4, 0x4E72, 0x2000, 0x60FA], false),
    ];
    for (name, code, skips) in loops {
        for cacr in [0, CACR_EI, CACR_EI | CACR_ED | CACR_WA] {
            let run = |whole: bool| {
                let (mut c, mut b) = cpu(code);
                b.put(0x2000 + 0x10 * 30, &handler);
                c.set_sr(0x2000);
                c.areas[0].cycles = 5;
                c.set_cacr(cacr);
                let mut at = vec![];
                for i in 0..100u64 {
                    // time passes in pieces of many lengths, with an interrupt after some
                    b.limit = c.cycles + 400 + i * 37 % 2000;
                    if i % 2 == 1 {
                        b.ipl = 6;
                    }
                    if whole {
                        c.run(&mut b);
                    } else {
                        while c.cycles < b.limit {
                            c.step(&mut b);
                        }
                    }
                    at.push(((c.cycles, c.bus_free, c.pc, c.sr, c.fetched), (c.d, c.a), (c.icache, c.dcache), b.r16(0x4000)));
                }
                (at, b.reads)
            };
            let ((a, n), (b, all)) = (run(true), run(false));
            for (i, (x, y)) in a.iter().zip(&b).enumerate() {
                assert_eq!(x, y, "{}, CACR {:X}: piece {}", name, cacr, i);
            }
            assert_eq!(a[99].3, 50, "{}: the interrupts", name);
            assert_eq!(n * 2 < all, skips, "{}, CACR {:X}: {} bytes read for {}", name, cacr, n, all);
        }
    }
}

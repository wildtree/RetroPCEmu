//! The debugger: breakpoints, stepping, disassembly and state snapshots.
//!
//! Most of it runs on a machine defined here — a Z80 with 64KB of RAM and a
//! known little program in it — so that every expectation is exact. The
//! multi-CPU and snapshot tests then use the PC-8801FH-IPL machine, whose ROMs
//! are built in (and which has a sub-CPU in its disk unit).

use emu_modules::emu_core::{self, Bp, BpKind, FileSystem, InsnKind, Machine, MemFs, StdFs, StepAction, MS};
use std::path::PathBuf;

/// A Z80 with RAM everywhere and nothing else.
const PLAIN: &str = r#"
[machine]
name = "debugger test"
description = "a Z80 and 64KB of RAM"

[clock.cpu]
hz = 4000000

[[region]]
name = "ram"
size = 0x10000

[[space]]
name = "main"

[[map]]
space = "main"
range = [0x0000, 0xFFFF]
rw = "ram"

[[iospace]]
name = "io"

[[device]]
name = "cpu"
type = "z80"
clock = "cpu"
space = "main"
iospace = "io"
"#;

/// ```text
/// 0000  31 00 80   LD SP,8000h
/// 0003  3E 05      LD A,05h
/// 0005  CD 10 00   CALL 0010h
/// 0008  32 00 40   LD (4000h),A
/// 000B  C3 05 00   JP 0005h
/// 0010  3C         INC A
/// 0011  C9         RET
/// ```
const PROGRAM: &[(u16, &[u8])] = &[
    (0x0000, &[0x31, 0x00, 0x80, 0x3E, 0x05, 0xCD, 0x10, 0x00, 0x32, 0x00, 0x40, 0xC3, 0x05, 0x00]),
    (0x0010, &[0x3C, 0xC9]),
];

/// The plain machine with the program loaded, the debugger on and stopped at
/// the first instruction.
fn plain() -> Machine {
    let mut fs = MemFs::default();
    fs.files.insert("m.toml".into(), PLAIN.as_bytes().to_vec());
    let mut m = emu_core::build("m.toml", &fs, &emu_modules::registry()).expect("the test machine builds");
    for (at, bytes) in PROGRAM {
        for (i, b) in bytes.iter().enumerate() {
            m.mem_write("main", *at as u32 + i as u32, *b).unwrap();
        }
    }
    m.set_debug_active(true);
    m.debug_break();
    m
}

/// Carry out a step and wait for it to finish, as a frontend's frame loop does.
fn step(m: &mut Machine, a: StepAction) {
    m.debug_step(0, a);
    for _ in 0..200 {
        if m.debug_stopped() {
            return;
        }
        m.run_for(MS);
    }
    panic!("the step never finished");
}

/// Let the machine run until it stops of its own accord.
fn run_until_stopped(m: &mut Machine) {
    for _ in 0..200 {
        if m.debug_stopped() {
            return;
        }
        m.run_for(MS);
    }
    panic!("the machine never stopped");
}

fn pc(m: &Machine) -> u32 {
    m.cpu_view(0).unwrap().pc
}

fn reg(m: &Machine, name: &str) -> u32 {
    m.cpu_view(0).unwrap().regs.iter().find(|r| r.name == name).unwrap().value
}

#[test]
fn the_debugger_sees_the_processor_and_its_registers() {
    let m = plain();
    assert_eq!(m.cpu_count(), 1);
    assert_eq!(m.cpu_name(0), Some("cpu"));
    let v = m.cpu_view(0).unwrap();
    assert_eq!((v.arch, v.addr_bits, v.pc, v.space_name.as_str()), ("Z80", 16, 0, "main"));
    assert_eq!(v.iospace_name, "io");
    // the registers the view offers, and the ones the disassembly and stack follow
    assert!(v.regs.iter().any(|r| r.is_pc && r.name == "PC"));
    assert!(v.regs.iter().any(|r| r.is_sp && r.name == "SP"));
    assert!(v.regs.iter().any(|r| r.name == "F" && r.flags == Some("SZYHXPNC")));
    for want in ["AF", "BC", "DE", "HL", "IX", "IY", "AF'", "I", "R", "IM", "IFF1"] {
        assert!(v.regs.iter().any(|r| r.name == want), "no {} register", want);
    }
}

#[test]
fn registers_can_be_changed_from_the_debugger() {
    let mut m = plain();
    assert!(m.set_cpu_reg(0, "HL", 0x1234));
    assert_eq!(reg(&m, "HL"), 0x1234);
    assert!(m.set_cpu_reg(0, "PC", 0x0010));
    assert_eq!(pc(&m), 0x0010);
    assert!(!m.set_cpu_reg(0, "ZZ", 1), "an unknown register is refused");
}

#[test]
fn the_program_disassembles() {
    let m = plain();
    let text: Vec<String> = m.disasm(0, 0, 5).into_iter().map(|i| format!("{:04X} {}", i.addr, i.text)).collect();
    assert_eq!(text, ["0000 LD SP,8000h", "0003 LD A,05h", "0005 CALL 0010h", "0008 LD (4000h),A", "000B JP 0005h"]);
    // the kinds and targets the stepping logic relies on
    let i = &m.disasm(0, 5, 1)[0];
    assert_eq!((i.kind, i.target, i.len, i.hex().as_str()), (InsnKind::Call, Some(0x0010), 3, "CD 10 00"));
    assert_eq!(m.disasm(0, 0x11, 1)[0].kind, InsnKind::Ret);
    // and a start that lines the given address up some rows down
    assert_eq!(m.disasm_start(0, 0x0008, 2), 0x0003);
}

#[test]
fn stepping_runs_one_instruction_at_a_time() {
    let mut m = plain();
    assert_eq!(pc(&m), 0x0000);
    step(&mut m, StepAction::Into);
    assert_eq!(pc(&m), 0x0003);
    assert_eq!(reg(&m, "SP"), 0x8000);
    step(&mut m, StepAction::Into);
    assert_eq!((pc(&m), reg(&m, "AF") >> 8), (0x0005, 0x05));
    // into the subroutine
    step(&mut m, StepAction::Into);
    assert_eq!(pc(&m), 0x0010);
    // and a count of instructions at once
    step(&mut m, StepAction::Count(2));
    assert_eq!(pc(&m), 0x0008, "INC A then RET");
    assert_eq!(m.stop_reason().unwrap(), "step");
}

#[test]
fn step_over_runs_a_call_to_its_end() {
    let mut m = plain();
    step(&mut m, StepAction::Count(2));
    assert_eq!(pc(&m), 0x0005, "at the CALL");
    step(&mut m, StepAction::Over);
    assert_eq!(pc(&m), 0x0008, "after the CALL");
    assert_eq!(reg(&m, "AF") >> 8, 0x06, "the subroutine ran");
    // over an ordinary instruction it is just one step
    step(&mut m, StepAction::Over);
    assert_eq!(pc(&m), 0x000B);
}

#[test]
fn step_out_returns_from_the_subroutine() {
    let mut m = plain();
    step(&mut m, StepAction::Count(3));
    assert_eq!(pc(&m), 0x0010, "inside the subroutine");
    step(&mut m, StepAction::Out);
    assert_eq!(pc(&m), 0x0008, "back after the CALL");
}

#[test]
fn an_execute_breakpoint_stops_before_its_instruction() {
    let mut m = plain();
    let id = m.debug_mut().add_bp(Bp::exec(0x0010));
    m.debug_resume();
    run_until_stopped(&mut m);
    assert_eq!(pc(&m), 0x0010);
    assert!(m.stop_reason().unwrap().contains(&format!("breakpoint {}", id)), "{:?}", m.stop_reason());
    assert_eq!(m.debug().bps[0].hits, 1);
    // resuming does not break again on the very instruction it stopped at
    m.debug_resume();
    run_until_stopped(&mut m);
    assert_eq!((pc(&m), m.debug().bps[0].hits), (0x0010, 2), "it comes round the loop again");
    // and once it is gone the machine runs on
    m.debug_mut().remove_bp(id);
    m.debug_resume();
    m.run_for(MS);
    assert!(!m.debug_stopped());
}

#[test]
fn a_breakpoint_can_wait_for_a_number_of_passes() {
    let mut m = plain();
    let id = m.debug_mut().add_bp(Bp::exec(0x0010));
    m.debug_mut().bp_mut(id).unwrap().pass = 4;
    m.debug_resume();
    run_until_stopped(&mut m);
    assert_eq!(pc(&m), 0x0010);
    assert_eq!(m.debug().bps[0].hits, 5, "four passes let through, the fifth stops");
}

#[test]
fn run_to_cursor_stops_once_and_takes_itself_away() {
    let mut m = plain();
    m.debug_run_to(0, 0x000B);
    run_until_stopped(&mut m);
    assert_eq!(pc(&m), 0x000B);
    assert!(m.debug().bps.is_empty(), "the one-shot breakpoint is gone");
}

#[test]
fn a_write_watchpoint_stops_after_the_write() {
    let mut m = plain();
    let space = m.cpu_view(0).unwrap().space;
    m.debug_mut().add_bp(Bp::new(BpKind::Write, space, 0x4000));
    assert!(m.debug().access_bps, "the cached flag is kept up to date");
    m.debug_resume();
    run_until_stopped(&mut m);
    // the instruction that wrote has finished: the value is in memory
    assert_eq!(m.peek("main", 0x4000), Some(0x06));
    assert_eq!(pc(&m), 0x000B, "stopped after LD (4000h),A");
    let r = m.stop_reason().unwrap();
    assert!(r.contains("write 4000") && r.contains("= 06"), "{}", r);
}

#[test]
fn a_watchpoint_can_wait_for_one_value() {
    let mut m = plain();
    let space = m.cpu_view(0).unwrap().space;
    let id = m.debug_mut().add_bp(Bp::new(BpKind::Write, space, 0x4000));
    // the loop writes 6, 7, 8... : stop at the fourth time round
    m.debug_mut().bp_mut(id).unwrap().value = Some(0x09);
    m.debug_resume();
    run_until_stopped(&mut m);
    assert_eq!(m.peek("main", 0x4000), Some(0x09));
}

#[test]
fn a_read_watchpoint_and_an_io_watchpoint() {
    // reads: the opcode fetch of the very next instruction counts as one
    let mut m = plain();
    let space = m.cpu_view(0).unwrap().space;
    m.debug_mut().add_bp(Bp::new(BpKind::Read, space, 0x0010));
    m.debug_resume();
    run_until_stopped(&mut m);
    assert!(m.stop_reason().unwrap().contains("read 0010"), "{:?}", m.stop_reason());

    // I/O: OUT (40h),A at the top of RAM
    let mut m = plain();
    for (i, b) in [0x3E, 0x99, 0xD3, 0x40, 0x76].iter().enumerate() {
        m.mem_write("main", 0x0200 + i as u32, *b).unwrap();
    }
    m.set_cpu_reg(0, "PC", 0x0200);
    let io = m.cpu_view(0).unwrap().iospace.unwrap();
    m.debug_mut().add_bp(Bp::new(BpKind::IoWrite, io, 0x40));
    m.debug_resume();
    run_until_stopped(&mut m);
    let r = m.stop_reason().unwrap();
    assert!(r.contains("out 0040") && r.contains("= 99"), "{}", r);
}

#[test]
fn a_disabled_breakpoint_is_ignored() {
    let mut m = plain();
    let id = m.debug_mut().add_bp(Bp::exec(0x0010));
    m.debug_mut().bp_mut(id).unwrap().enabled = false;
    m.debug_mut().refresh();
    m.debug_resume();
    m.run_for(MS);
    assert!(!m.debug_stopped());
}

#[test]
fn switching_the_debugger_off_lets_the_machine_run() {
    let mut m = plain();
    m.debug_mut().add_bp(Bp::exec(0x0010));
    m.set_debug_active(false);
    assert!(!m.debug_stopped(), "switching it off resumes");
    let c0 = m.cpu_cycles("cpu").unwrap();
    m.run_for(MS);
    assert!(m.cpu_cycles("cpu").unwrap() > c0 + 3000, "the machine ran at full speed");
    assert!(!m.debug_stopped(), "and the breakpoint was not looked at");
}

#[test]
fn a_stopped_machine_does_not_move() {
    let mut m = plain();
    let (c0, t0) = (m.cpu_cycles("cpu").unwrap(), m.now());
    m.run_for(10 * MS);
    assert_eq!((m.cpu_cycles("cpu").unwrap(), m.now()), (c0, t0));
}

#[test]
fn the_stack_and_the_pc_history_are_visible() {
    let mut m = plain();
    m.debug_mut().keep_history = true;
    step(&mut m, StepAction::Count(3));
    assert_eq!(pc(&m), 0x0010);
    // the CALL pushed the return address
    let stack = m.cpu_stack(0, 2);
    assert_eq!(stack[0], (0x7FFE, 0x0008));
    // only the instructions that really ran, not the one it stopped before
    assert_eq!(m.cpu_history(0), [0x0000, 0x0003, 0x0005]);
}

#[test]
fn memory_can_be_looked_at_and_changed() {
    let mut m = plain();
    let space = m.cpu_view(0).unwrap().space;
    assert_eq!(m.peek_at(space, 0x0003), 0x3E);
    assert!(m.poke_at(space, 0x0003, 0x3F));
    assert_eq!(m.peek_at(space, 0x0003), 0x3F);
    assert_eq!(m.space_names(), ["main"]);
    assert_eq!(m.space_id("main"), Some(space));
    assert_eq!(m.space_mask(space), 0xFFFF);
    assert!(m.page_desc(space, 0x0003).starts_with("r/w ram+"), "{}", m.page_desc(space, 0x0003));
}

// ------------------------------------------------------------------- snapshots

#[test]
fn a_snapshot_puts_the_machine_back_where_it_was() {
    let mut m = plain();
    m.set_debug_active(false);
    m.run_for(5 * MS);
    let snap = m.save_state();

    // where it got to another 5ms on
    m.run_for(5 * MS);
    let after = (m.cpu_cycles("cpu").unwrap(), m.now(), m.peek("main", 0x4000), m.cpu_view(0).unwrap().pc);

    // ... run on much further, then put it back and do those 5ms again
    m.run_for(500 * MS);
    assert_eq!(m.load_state(&snap).unwrap(), Vec::<String>::new(), "no notes");
    m.run_for(5 * MS);
    assert_eq!((m.cpu_cycles("cpu").unwrap(), m.now(), m.peek("main", 0x4000), m.cpu_view(0).unwrap().pc), after);
}

#[test]
fn a_snapshot_says_what_it_is_and_refuses_the_wrong_machine() {
    let mut m = plain();
    let snap = m.save_state();
    let h = Machine::state_header(&snap).unwrap();
    assert_eq!(h.machine, "debugger test");
    assert_eq!(h.emu_version, env!("CARGO_PKG_VERSION"));
    assert_eq!(h.now, m.now());

    assert!(Machine::state_header(b"not a snapshot at all").is_err());
    assert!(Machine::state_header(&snap[..20]).is_err(), "a truncated header is refused");
    // a snapshot of another machine is refused rather than half-loaded
    let mut other = ipl_machine();
    let e = other.load_state(&snap).unwrap_err();
    assert!(e.contains("debugger test"), "{}", e);
}

#[test]
fn a_damaged_snapshot_is_refused() {
    let mut m = plain();
    let snap = m.save_state();
    let e = m.load_state(&snap[..snap.len() / 2]).unwrap_err();
    assert!(e.contains("truncated") || e.contains("past the end"), "{}", e);
}

// ------------------------------------------------- a machine with a sub-CPU

/// The stock files, and ROMs from the built-in set only.
struct BuiltinRoms(StdFs);

impl FileSystem for BuiltinRoms {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        self.0.read(path)
    }
    fn read_rom(&self, _machine: &str, rom_dir: &str, file: &str) -> Result<Vec<u8>, String> {
        emu_modules::builtin_file(&format!("{}/{}", rom_dir, file)).map(|d| d.to_vec()).ok_or_else(|| format!("{}: not built in", file))
    }
}

fn ipl_machine() -> Machine {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let fs = BuiltinRoms(StdFs::new(root.join("machines")));
    emu_core::build("pc8801fh_ipl.toml", &fs, &emu_modules::registry()).expect("machine builds")
}

#[test]
fn every_processor_of_the_machine_can_be_debugged() {
    let mut m = ipl_machine();
    // the PC-8801 and the Z80 inside its disk unit
    assert_eq!(m.cpu_count(), 2);
    let names: Vec<String> = (0..m.cpu_count()).map(|i| m.cpu_name(i).unwrap().to_string()).collect();
    assert_eq!(names, ["maincpu", "disk.cpu"]);
    let views: Vec<_> = (0..2).map(|i| m.cpu_view(i).unwrap()).collect();
    assert!(views.iter().all(|v| v.arch == "Z80"));
    // each looks at its own memory, so the same address is a different place
    assert_ne!(views[0].space, views[1].space);
    assert_eq!(views[0].space_name, "main");
    assert_eq!(views[1].space_name, "disk.mem");

    // a breakpoint in the sub-CPU's own address space stops the whole machine
    m.set_debug_active(true);
    m.run_for(MS);
    let sub = m.cpu_view(1).unwrap();
    let there = m.disasm(1, sub.pc, 2)[1].addr;
    m.debug_mut().add_bp(Bp::exec(there));
    run_until_stopped(&mut m);
    assert_eq!(m.cpu_view(1).unwrap().pc, there);
    // and the main CPU is held with it
    let main_cycles = m.cpu_cycles("maincpu").unwrap();
    m.run_for(MS);
    assert_eq!(m.cpu_cycles("maincpu").unwrap(), main_cycles);
}

#[test]
fn a_whole_machine_round_trips_through_a_snapshot() {
    let mut m = ipl_machine();
    m.set_audio_rate(48000.0);
    m.run_for(300 * MS);
    let snap = m.save_state();

    let fingerprint = |m: &mut Machine| {
        m.run_for(200 * MS);
        let screen: Vec<u8> = (0xF300u32..0x10000).step_by(7).map(|a| m.peek("textdma", a).unwrap_or(0)).collect();
        let ram: Vec<u8> = (0u32..0x10000).step_by(101).map(|a| m.peek("main", a).unwrap_or(0)).collect();
        (m.now(), m.cpu_cycles("maincpu").unwrap(), m.cpu_cycles("disk.cpu").unwrap(), screen, ram)
    };
    let want = fingerprint(&mut m);

    // put the machine somewhere quite different, then load the snapshot back
    m.run_for(SEC_HALF);
    let notes = m.load_state(&snap).expect("the snapshot loads");
    assert_eq!(notes, Vec::<String>::new(), "every device saved its state");
    assert_eq!(fingerprint(&mut m), want, "the machine did not come back to the same place");
}

const SEC_HALF: u64 = 500 * MS;


#[test]
fn a_watchpoint_only_watches_while_the_debugger_is_on() {
    let mut m = plain();
    let space = m.cpu_view(0).unwrap().space;
    m.debug_mut().add_bp(Bp::new(BpKind::Write, space, 0x4000));

    // switched off, the space is not watched and the machine runs at full speed
    m.set_debug_active(false);
    m.run_for(MS);
    assert!(!m.debug_stopped());
    assert!(!m.w.spaces[space as usize].watched, "the space is still marked watched");

    // and on again it fires as before
    m.set_debug_active(true);
    m.debug_resume();
    run_until_stopped(&mut m);
    assert!(m.w.spaces[space as usize].watched);
    assert!(m.stop_reason().unwrap().contains("write 4000"), "{:?}", m.stop_reason());
}

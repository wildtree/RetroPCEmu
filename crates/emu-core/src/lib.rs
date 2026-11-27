//! emu-core: a component framework for building retro computer emulators from
//! declarative machine definitions.
//!
//! * [`signal`]  – named values wiring devices together (lines, latches, switches)
//! * [`expr`]    – the expression language used in definitions
//! * [`memory`]  – regions and page-table address spaces with rule-based banking
//! * [`io`]      – I/O port spaces
//! * [`device`]  – the `Device` trait and runtime `Ctx`
//! * [`build`]   – machine construction from TOML
//! * [`machine`] – the scheduler loop and host API

pub mod audio;
pub mod build;
pub mod config;
pub mod device;
pub mod expr;
pub mod host;
pub mod io;
pub mod machine;
pub mod media;
pub mod memory;
pub mod registry;
pub mod sched;
pub mod signal;
pub mod time;

pub use build::{build, BuildCtx};
pub use device::{ClockId, Ctx, DevId, Device};
pub use host::{key_code, key_name, DataLayout, FileSystem, Frame, KeyCode, MemFs, StdFs};
pub use machine::Machine;
pub use media::{MediaCmd, MediaInfo, MediaKind, MediaStatus, TapeState, TapeStatus};
pub use registry::Registry;
pub use signal::SigId;
pub use time::{Freq, Time, MS, NS, SEC, US};

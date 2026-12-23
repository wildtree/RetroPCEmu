//! A disk changed in a drive, as the machine sees it.
//!
//! The host puts one image in the place of another in no time at all, but the
//! machine must find the drive empty in between, as it does while a person changes
//! the disk: that is how systems notice. (The X68000 looks at its drives every 50 ms
//! or so and Human68k reads the directory again only after it has seen one empty.)
//! So a disk that takes the place of another, or comes soon after one was taken
//! out (at once, with the machine paused), is held back for [`GAP`]: the drive
//! stands empty for the machine, while the host sees the new disk in the slot.

use emu_core::{Ctx, DevId, Time, MS};

/// How long a drive stands empty between two disks: enough for the X68000 (it takes
/// 60 ms), and over before a command typed at once reaches the drive.
pub const GAP: Time = 200 * MS;

/// Event tag (+ the drive) that ends the gap.
pub const EV_SWAP: u32 = 0x100;

/// A disk leaves drive `n`. The answer goes into the drive's `empty`.
pub fn begin(id: DevId, n: usize, ctx: &mut Ctx) -> bool {
    ctx.schedule_in(id, EV_SWAP + n as u32, GAP);
    true
}

/// Still in the gap after a reset? A reset of the machine drops the events and
/// with them the gap (the machine starts with the new disk in); one of the
/// controller alone does not.
pub fn after_reset(empty: bool, id: DevId, n: usize, ctx: &Ctx) -> bool {
    empty && ctx.is_scheduled(id, EV_SWAP + n as u32)
}

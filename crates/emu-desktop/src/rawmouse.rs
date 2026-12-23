//! The host mouse's motion on Windows, read from the raw input messages themselves.
//!
//! winit (0.30) hands on the numbers of every raw report as a motion. But a remote-control
//! device (a KVM over IP, a remote desktop, a virtual machine) or a pen tablet reports where
//! the pointer is, 0 to 65535 across the screen: taken as a motion that throws the machine's
//! cursor into the bottom right corner, where it stays. Here such positions become the
//! distance between two of them, in screen pixels.

use std::cell::RefCell;
use std::ffi::c_void;

const WM_INPUT: u32 = 0xFF;
const RID_INPUT: u32 = 0x1000_0003;
const RIM_TYPEMOUSE: u32 = 0;
const MOUSE_MOVE_ABSOLUTE: u16 = 1;
const MOUSE_VIRTUAL_DESKTOP: u16 = 2;
const SM_CXSCREEN: i32 = 0;
const SM_CYSCREEN: i32 = 1;
const SM_CXVIRTUALSCREEN: i32 = 78;
const SM_CYVIRTUALSCREEN: i32 = 79;

#[repr(C)]
struct Msg {
    hwnd: *mut c_void,
    message: u32,
    wparam: usize,
    lparam: isize,
}

#[repr(C)]
#[derive(Default)]
struct Header {
    kind: u32,
    size: u32,
    device: isize,
    wparam: usize,
}

/// RAWINPUT with its mouse part, padded to the size of the largest fixed part.
#[repr(C)]
#[derive(Default)]
struct RawMouse {
    header: Header,
    flags: u16,
    buttons: u32,
    raw_buttons: u32,
    x: i32,
    y: i32,
    extra: u32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetRawInputData(input: isize, command: u32, data: *mut c_void, size: *mut u32, header: u32) -> u32;
    fn GetSystemMetrics(index: i32) -> i32;
}

/// Motion not taken yet, and where the last device reporting positions was.
#[derive(Default)]
struct Motion {
    d: (f64, f64),
    at: Option<(isize, i32, i32)>,
}

impl Motion {
    /// One report. `screen`: the size in pixels of what the positions span.
    fn report(&mut self, device: isize, flags: u16, x: i32, y: i32, screen: (i32, i32)) {
        if flags & MOUSE_MOVE_ABSOLUTE == 0 {
            self.d.0 += x as f64;
            self.d.1 += y as f64;
            return;
        }
        // the first position of a device tells no motion yet
        if let Some((dev, px, py)) = self.at {
            if dev == device {
                self.d.0 += (x - px) as f64 * screen.0 as f64 / 65536.0;
                self.d.1 += (y - py) as f64 * screen.1 as f64 / 65536.0;
            }
        }
        self.at = Some((device, x, y));
    }
}

thread_local! {
    static MOTION: RefCell<Motion> = RefCell::default();
}

/// winit's message hook: every message before winit sees it (always left to winit).
pub fn hook(msg: *const c_void) -> bool {
    // SAFETY: winit passes a pointer to the MSG it is about to dispatch
    let msg = unsafe { &*(msg as *const Msg) };
    if msg.message != WM_INPUT {
        return false;
    }
    let mut r = RawMouse::default();
    let mut size = size_of::<RawMouse>() as u32;
    // SAFETY: `size` is the buffer's; a longer report (not a mouse's) fails, writing nothing
    let n = unsafe { GetRawInputData(msg.lparam, RID_INPUT, &mut r as *mut _ as *mut c_void, &mut size, size_of::<Header>() as u32) };
    if n == u32::MAX || n == 0 || r.header.kind != RIM_TYPEMOUSE {
        return false;
    }
    let (w, h) = if r.flags & MOUSE_VIRTUAL_DESKTOP != 0 { (SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN) } else { (SM_CXSCREEN, SM_CYSCREEN) };
    let screen = unsafe { (GetSystemMetrics(w), GetSystemMetrics(h)) };
    MOTION.with_borrow_mut(|m| m.report(r.header.device, r.flags, r.x, r.y, screen));
    false
}

/// The motion since the last call, in pixels.
pub fn take() -> (f64, f64) {
    MOTION.with_borrow_mut(|m| std::mem::take(&mut m.d))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD: (i32, i32) = (1920, 1080);

    #[test]
    fn the_report_has_windows_layout() {
        let head = 8 + 2 * size_of::<usize>();
        assert_eq!(size_of::<Header>(), head);
        assert_eq!(std::mem::offset_of!(RawMouse, flags), head);
        assert_eq!(std::mem::offset_of!(RawMouse, x), head + 12);
        assert_eq!(size_of::<RawMouse>(), head + 24);
    }

    #[test]
    fn a_mouse_reports_motion() {
        let mut m = Motion::default();
        m.report(1, 0, 3, -2, HD);
        m.report(1, 0, 4, 1, HD);
        assert_eq!(m.d, (7.0, -1.0));
    }

    #[test]
    fn a_remote_pointer_reports_positions() {
        let mut m = Motion::default();
        // where it is first says nothing, and a click without motion moves nothing
        m.report(1, MOUSE_MOVE_ABSOLUTE, 32768, 32768, HD);
        m.report(1, MOUSE_MOVE_ABSOLUTE, 32768, 32768, HD);
        assert_eq!(m.d, (0.0, 0.0));
        // an eighth of the screen left, a quarter up, and back
        m.report(1, MOUSE_MOVE_ABSOLUTE, 24576, 16384, HD);
        assert_eq!(std::mem::take(&mut m.d), (-240.0, -270.0));
        m.report(1, MOUSE_MOVE_ABSOLUTE, 32768, 32768, HD);
        assert_eq!(std::mem::take(&mut m.d), (240.0, 270.0));
        // a second device starts at a place of its own; a plain mouse goes on as ever
        m.report(2, MOUSE_MOVE_ABSOLUTE, 0, 0, HD);
        m.report(3, 0, 5, 5, HD);
        assert_eq!(m.d, (5.0, 5.0));
    }
}

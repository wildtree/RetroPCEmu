//! Host gamepads, reduced to the emulator's `PAD_*` bit set (four directions and
//! eight buttons: A, B, X, Y, L, R, Select, Start). The left stick counts as the
//! d-pad.
//!
//! Windows / macOS: gilrs. Linux: the kernel joystick interface (/dev/input/js*),
//! read directly so no extra libraries are needed to build or run.
//!
//! EMU_PAD_LOG=1 reports connections and re-scans on stderr; =2 also every raw
//! button / axis event gilrs delivers.

use emu_modules::emu_core::host::{PAD_B0, PAD_DOWN, PAD_LEFT, PAD_RIGHT, PAD_UP};

const STICK: f32 = 0.5;

/// One connected host pad.
pub struct PadInfo {
    /// stays the same while the pad is connected
    pub id: String,
    pub name: String,
    /// `PAD_*` bits
    pub state: u32,
}

pub struct Pads {
    #[cfg(any(windows, target_os = "macos"))]
    gilrs: Option<gilrs::Gilrs>,
    #[cfg(all(unix, not(target_os = "macos")))]
    js: linux::Js,
}

fn pad_log() -> bool {
    std::env::var_os("EMU_PAD_LOG").is_some()
}

#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn pad_log_raw() -> bool {
    std::env::var("EMU_PAD_LOG").is_ok_and(|v| v == "2")
}

/// The gilrs context, with what it finds listed when logging.
#[cfg(any(windows, target_os = "macos"))]
fn open_gilrs(why: &str) -> Option<gilrs::Gilrs> {
    let g = match gilrs::Gilrs::new() {
        Ok(g) => g,
        Err(gilrs::Error::NotImplemented(g)) => g,
        Err(e) => {
            if pad_log() {
                eprintln!("pads: {}: cannot open the gamepad library: {}", why, e);
            }
            return None;
        }
    };
    if pad_log() {
        let list: Vec<String> = g.gamepads().map(|(id, p)| format!("#{} \"{}\" mapping {:?}", usize::from(id), p.name(), p.mapping_source())).collect();
        eprintln!("pads: {}: {} pad(s) {:?}", why, list.len(), list);
    }
    Some(g)
}

impl Pads {
    pub fn new() -> Pads {
        Pads {
            #[cfg(any(windows, target_os = "macos"))]
            gilrs: open_gilrs("start"),
            #[cfg(all(unix, not(target_os = "macos")))]
            js: linux::Js::default(),
        }
    }

    /// Forget every pad and look for them again (menu "re-scan").
    pub fn rescan(&mut self) {
        if pad_log() {
            eprintln!("pads: re-scan");
        }
        #[cfg(any(windows, target_os = "macos"))]
        {
            self.gilrs = None; // stop the old event thread first
            self.gilrs = open_gilrs("re-scan");
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            self.js = linux::Js::default();
        }
    }

    /// Current state of every connected pad, in connection order.
    #[cfg(any(windows, target_os = "macos"))]
    pub fn poll(&mut self) -> Vec<PadInfo> {
        use gilrs::{Axis, Button, EventType};
        let Some(g) = self.gilrs.as_mut() else { return vec![] };
        while let Some(ev) = g.next_event() {
            match ev.event {
                EventType::Connected | EventType::Disconnected => {
                    if pad_log() {
                        let p = g.gamepad(ev.id);
                        eprintln!("pads: {:?} #{} \"{}\" mapping {:?}", ev.event, usize::from(ev.id), p.name(), p.mapping_source());
                    }
                }
                e if pad_log_raw() => eprintln!("pads: #{} {:?}", usize::from(ev.id), e),
                _ => {}
            }
        }
        let buttons = [Button::South, Button::East, Button::West, Button::North, Button::LeftTrigger, Button::RightTrigger, Button::Select, Button::Start];
        g.gamepads()
            .map(|(id, p)| {
                let mut s = 0;
                let x = p.value(Axis::LeftStickX);
                let y = p.value(Axis::LeftStickY);
                if p.is_pressed(Button::DPadUp) || y > STICK {
                    s |= PAD_UP;
                }
                if p.is_pressed(Button::DPadDown) || y < -STICK {
                    s |= PAD_DOWN;
                }
                if p.is_pressed(Button::DPadLeft) || x < -STICK {
                    s |= PAD_LEFT;
                }
                if p.is_pressed(Button::DPadRight) || x > STICK {
                    s |= PAD_RIGHT;
                }
                for (i, b) in buttons.iter().enumerate() {
                    if p.is_pressed(*b) {
                        s |= PAD_B0 << i;
                    }
                }
                // A pad gilrs has no layout for (home-made and many generic HID pads)
                // reports its buttons and stick as "unknown": use them in the pad's own
                // order instead, button 1 = A, 2 = B, 3 = X, 4 = Y, 5 = L, 6 = R,
                // 7 = Select, 8 = Start; axis 0/1 = stick X/Y (down positive).
                if p.mapping_source() == gilrs::MappingSource::None {
                    for (code, data) in p.state().buttons() {
                        let c = code.into_u32();
                        if data.is_pressed() && c >> 16 == 0 && (c & 0xFFFF) < 8 {
                            s |= PAD_B0 << (c & 0xFFFF);
                        }
                    }
                    for (code, data) in p.state().axes() {
                        let (kind, index, v) = (code.into_u32() >> 16, code.into_u32() & 0xFFFF, data.value());
                        match (kind, index) {
                            (1, 0) if v < -STICK => s |= PAD_LEFT,
                            (1, 0) if v > STICK => s |= PAD_RIGHT,
                            (1, 1) if v < -STICK => s |= PAD_UP,
                            (1, 1) if v > STICK => s |= PAD_DOWN,
                            _ => {}
                        }
                    }
                }
                PadInfo { id: format!("g{}", usize::from(id)), name: p.name().to_string(), state: s }
            })
            .collect()
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    pub fn poll(&mut self) -> Vec<PadInfo> {
        self.js.poll()
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod linux {
    use super::*;
    use std::fs::File;
    use std::io::Read;
    use std::time::{Duration, Instant};

    /// One /dev/input/jsN device: raw button/axis values.
    struct Dev {
        file: File,
        name: String,
        buttons: Vec<bool>,
        axes: Vec<i16>,
    }

    #[derive(Default)]
    pub struct Js {
        devs: Vec<(u32, Dev)>,
        last_scan: Option<Instant>,
    }

    impl Js {
        fn scan(&mut self) {
            use std::os::unix::fs::OpenOptionsExt;
            for n in 0..8u32 {
                if self.devs.iter().any(|d| d.0 == n) {
                    continue;
                }
                let path = format!("/dev/input/js{}", n);
                // O_NONBLOCK = 0o4000 on Linux
                if let Ok(file) = std::fs::OpenOptions::new().read(true).custom_flags(0o4000).open(&path) {
                    let name = std::fs::read_to_string(format!("/sys/class/input/js{}/device/name", n))
                        .map(|s| s.trim().to_string())
                        .unwrap_or_else(|_| path.clone());
                    self.devs.push((n, Dev { file, name, buttons: vec![], axes: vec![] }));
                }
            }
            self.devs.sort_by_key(|d| d.0);
        }

        pub fn poll(&mut self) -> Vec<PadInfo> {
            // pick up pads plugged in later, without scanning every frame
            if self.last_scan.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
                self.scan();
                self.last_scan = Some(Instant::now());
            }
            let mut gone = vec![];
            for (i, (_, d)) in self.devs.iter_mut().enumerate() {
                let mut ev = [0u8; 8];
                loop {
                    match d.file.read(&mut ev) {
                        Ok(8) => {
                            // struct js_event { u32 time; s16 value; u8 type; u8 number; }
                            let value = i16::from_le_bytes([ev[4], ev[5]]);
                            let kind = ev[6] & !0x80; // 0x80: initial state
                            let num = ev[7] as usize;
                            match kind {
                                1 => {
                                    if d.buttons.len() <= num {
                                        d.buttons.resize(num + 1, false);
                                    }
                                    d.buttons[num] = value != 0;
                                }
                                2 => {
                                    if d.axes.len() <= num {
                                        d.axes.resize(num + 1, 0);
                                    }
                                    d.axes[num] = value;
                                }
                                _ => {}
                            }
                        }
                        Ok(_) => break,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                        Err(_) => {
                            gone.push(i);
                            break;
                        }
                    }
                }
            }
            for i in gone.into_iter().rev() {
                self.devs.remove(i);
            }
            self.devs.iter().map(|(n, d)| PadInfo { id: format!("js{}", n), name: d.name.clone(), state: state(d) }).collect()
        }
    }

    /// Typical layout of the kernel's gamepad driver (xpad and most USB pads):
    /// axes 0/1 left stick, 6/7 d-pad hat; buttons A B X Y L R Select Start.
    fn state(d: &Dev) -> u32 {
        let lim = (STICK * 32767.0) as i16;
        let ax = |n: usize| d.axes.get(n).copied().unwrap_or(0);
        let (x, y) = (ax(0), ax(1));
        let (hx, hy) = (ax(6), ax(7));
        let mut s = 0;
        if y < -lim || hy < -lim {
            s |= PAD_UP;
        }
        if y > lim || hy > lim {
            s |= PAD_DOWN;
        }
        if x < -lim || hx < -lim {
            s |= PAD_LEFT;
        }
        if x > lim || hx > lim {
            s |= PAD_RIGHT;
        }
        for i in 0..8 {
            if d.buttons.get(i).copied().unwrap_or(false) {
                s |= PAD_B0 << i;
            }
        }
        s
    }
}

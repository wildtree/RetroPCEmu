//! A machine's serial port on one of this computer's (Web Serial; the work is done in
//! js/glue.js). A port is known by its key there: what kind it is, as the browser does
//! not tell a page its name.

use crate::glue;
use emu_modules::emu_core::serial::{Parity, SerialFormat, SerialIn, SerialOut};

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    Opening,
    Open,
    /// not there, or the page may not use it (any more)
    Missing,
    Failed(String),
}

pub struct Link {
    pub key: String,
    id: u32,
    sent: Option<(SerialFormat, SerialOut)>,
}

impl Link {
    pub fn new(key: &str) -> Link {
        Link { key: key.into(), id: glue::serial_open(key), sent: None }
    }

    pub fn state(&self) -> State {
        match glue::serial_state(self.id) & 3 {
            0 => State::Opening,
            1 => State::Open,
            2 => State::Missing,
            _ => State::Failed(glue::serial_error(self.id)),
        }
    }

    /// The other side's lines (all on where there are none).
    pub fn lines(&self) -> SerialIn {
        let s = glue::serial_state(self.id);
        SerialIn { cts: s & 0x10 != 0, dsr: s & 0x20 != 0, cd: s & 0x40 != 0 }
    }

    /// The port cannot do the format the machine wants (it goes on with another).
    pub fn refused(&self) -> bool {
        glue::serial_state(self.id) & 4 != 0
    }

    /// How the machine set its port up (passed on when it changes).
    pub fn setup(&mut self, f: SerialFormat, l: SerialOut) {
        if self.sent.map(|s| s.0) != Some(f) {
            let parity = match f.parity {
                Parity::None => "none",
                Parity::Odd => "odd",
                Parity::Even => "even",
            };
            glue::serial_format(self.id, f.usual_baud(), f.data_bits, parity, if f.stop_half_bits > 2 { 2 } else { 1 });
        }
        if self.sent.map(|s| s.1) != Some(l) {
            glue::serial_lines(self.id, l.rts, l.dtr, l.brk);
        }
        self.sent = Some((f, l));
    }

    pub fn send(&self, data: &[u8]) {
        if !data.is_empty() {
            glue::serial_send(self.id, data.into());
        }
    }

    /// Up to `max` bytes that came in.
    pub fn receive(&self, max: usize) -> Vec<u8> {
        glue::serial_take(self.id, max as u32)
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        glue::serial_close(self.id);
    }
}

/// A port's key for the screen: "USB 0403:6001 (FTDI)".
pub fn shown(key: &str, ja: bool) -> String {
    let (kind, n) = key.split_once('#').map_or((key, String::new()), |(k, n)| (k, format!(" #{}", n)));
    let name = match kind.strip_prefix("usb:") {
        Some(id) => {
            let maker = match id.split(':').next() {
                Some("0403") => " (FTDI)",
                Some("067b") => " (Prolific)",
                Some("10c4") => " (Silicon Labs)",
                Some("1a86") => " (WCH)",
                Some("2341") => " (Arduino)",
                _ => "",
            };
            format!("USB {}{}", id, maker)
        }
        None if kind == "bluetooth" => "Bluetooth".into(),
        None => if ja { "シリアルポート" } else { "Serial port" }.into(),
    };
    name + &n
}

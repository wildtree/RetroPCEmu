//! A machine's serial ports (RS-232C) as the host sees them.
//!
//! A device (`serial_port`) owns each [`SerialPlug`]: it takes the characters that came
//! from outside at the pace of the machine's own speed, and leaves there what the
//! machine sent. The frontend carries both to wherever the plug leads (a serial port of
//! the host, a TCP connection) with [`Machine::serial_connect`] and its neighbours.
//! Neither side ever waits for the other.
//!
//! [`Machine::serial_connect`]: crate::Machine::serial_connect

use crate::device::DevId;
use std::collections::VecDeque;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Parity {
    #[default]
    None,
    Odd,
    Even,
}

/// How the machine's software set the port up.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SerialFormat {
    /// bits per second
    pub baud: u32,
    pub data_bits: u8,
    pub parity: Parity,
    /// in half bits: 2, 3 (one and a half) or 4
    pub stop_half_bits: u8,
}

impl Default for SerialFormat {
    fn default() -> Self {
        SerialFormat { baud: 9600, data_bits: 8, parity: Parity::None, stop_half_bits: 2 }
    }
}

impl SerialFormat {
    /// One signal's worth, as a UART puts it out (without the speed): bits 3-0 data
    /// bits, 5-4 parity (0 none, 1 odd, 2 even), 8-6 stop bits in halves.
    pub fn pack(&self) -> u32 {
        self.data_bits as u32 | (self.parity as u32) << 4 | (self.stop_half_bits as u32) << 6
    }

    /// The other way round. A UART not set up yet (0) counts as 9600 baud 8N1.
    pub fn unpack(v: u32, baud: u32) -> SerialFormat {
        let d = SerialFormat::default();
        SerialFormat {
            baud: if baud == 0 { d.baud } else { baud },
            data_bits: if v & 0xF == 0 { d.data_bits } else { (v & 0xF) as u8 },
            parity: match v >> 4 & 3 {
                1 => Parity::Odd,
                2 => Parity::Even,
                _ => Parity::None,
            },
            stop_half_bits: if v >> 6 & 7 == 0 { d.stop_half_bits } else { (v >> 6 & 7) as u8 },
        }
    }

    /// The usual speed this one stands for, when it is within 2.5% of one: a machine
    /// divides its own clock and gets 9615 or 9765 for 9600. For a port of the host's.
    pub fn usual_baud(&self) -> u32 {
        const USUAL: [u32; 17] = [75, 110, 150, 300, 600, 1200, 2400, 4800, 9600, 14400, 19200, 28800, 31250, 38400, 57600, 76800, 115200];
        USUAL.into_iter().find(|&b| b.abs_diff(self.baud) <= b / 40).unwrap_or(self.baud)
    }

    /// Half bit times one character takes, its start bit included.
    pub fn half_bits(&self) -> u32 {
        2 + self.data_bits as u32 * 2 + if self.parity == Parity::None { 0 } else { 2 } + self.stop_half_bits as u32
    }

    /// The time one character takes.
    pub fn char_time(&self) -> crate::Time {
        (crate::SEC as u128 * self.half_bits() as u128 / 2 / self.baud.max(1) as u128) as crate::Time
    }
}

/// "9600 8N1"
impl std::fmt::Display for SerialFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let p = match self.parity {
            Parity::None => 'N',
            Parity::Odd => 'O',
            Parity::Even => 'E',
        };
        let s = match self.stop_half_bits {
            2 => "1",
            3 => "1.5",
            _ => "2",
        };
        write!(f, "{} {}{}{}", self.baud, self.data_bits, p, s)
    }
}

/// The lines the machine drives.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct SerialOut {
    pub rts: bool,
    pub dtr: bool,
    /// the transmit line is held at "space"
    pub brk: bool,
}

/// The lines the other side drives.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct SerialIn {
    pub cts: bool,
    pub dsr: bool,
    pub cd: bool,
}

impl SerialIn {
    /// What a cable without these lines counts as: ready all the time.
    pub const READY: SerialIn = SerialIn { cts: true, dsr: true, cd: true };
}

/// One serial port of the machine.
pub struct SerialPlug {
    /// the device it belongs to, and that device's name
    pub dev: DevId,
    pub name: String,
    pub label: String,
    pub label_ja: String,
    /// something is plugged in (set by the frontend)
    pub connected: bool,
    pub lines_in: SerialIn,
    /// the machine's XOFF (13h) and XON (11h) stop and start what comes in right here,
    /// for another side that does not know them
    pub xon_xoff: bool,
    /// characters on their way into the machine, and out of it
    pub rx: VecDeque<u8>,
    pub tx: Vec<u8>,
    pub format: SerialFormat,
    pub lines_out: SerialOut,
}

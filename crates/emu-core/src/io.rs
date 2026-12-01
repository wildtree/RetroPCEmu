//! I/O port spaces. Each port can be bound to a device register, to a latch
//! (signal assignment with an optional value expression) or, for reads, to an
//! expression (DIP switches, status ports composed of several signals).

use crate::signal::SigId;

pub type IoId = u32;

/// Added to the port number when an I/O hook (`[[iospace]] hook`) passes an access
/// to its device instead of the port's own handler.
pub const IO_HOOK: u32 = 0x8000_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IoRead {
    None,
    Dev { dev: u32, reg: u32 },
    Expr(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IoWrite {
    None,
    Dev { dev: u32, reg: u32 },
    /// Assign the value of expression `expr` (vars: data, port, old) to `sig`.
    Assign { sig: SigId, expr: u32 },
}

pub struct IoSpace {
    pub name: String,
    pub mask: u32,
    pub unmapped: u8,
    pub read: Vec<IoRead>,
    pub write: Vec<IoWrite>,
    /// wait states added to every port access (`[[iospace]] wait`), and its value
    pub wait: Option<crate::expr::Expr>,
    pub wait_val: u32,
    /// While the signal is non-zero, every write goes to the device (as register
    /// `IO_HOOK | port`) instead of the port's handler, and every read is shown to
    /// it first (`io_read(IO_HOOK | port)`, result unused) before the normal read.
    pub hook: Option<(u32, SigId)>,
}

impl IoSpace {
    pub fn new(name: &str, mask: u32, unmapped: u8) -> IoSpace {
        let n = mask as usize + 1;
        IoSpace { name: name.to_string(), mask, unmapped, read: vec![IoRead::None; n], write: vec![IoWrite::None; n], wait: None, wait_val: 0, hook: None }
    }

    pub fn bind_read(&mut self, port: u32, h: IoRead) -> Result<(), String> {
        let p = (port & self.mask) as usize;
        if self.read[p] != IoRead::None {
            return Err(format!("{}: read port {:#04x} bound twice", self.name, port));
        }
        self.read[p] = h;
        Ok(())
    }

    pub fn bind_write(&mut self, port: u32, h: IoWrite) -> Result<(), String> {
        let p = (port & self.mask) as usize;
        if self.write[p] != IoWrite::None {
            return Err(format!("{}: write port {:#04x} bound twice", self.name, port));
        }
        self.write[p] = h;
        Ok(())
    }
}

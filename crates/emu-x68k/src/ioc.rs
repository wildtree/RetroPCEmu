//! X68000 I/O controller (the interrupts of the floppy controller, the floppy
//! drives, the hard disk and the printer, on level 1) and the floppy drives'
//! control ports.
//!
//! regs:    0 IOC status / enable (E9C001h: r bit 7 FDC, 6 FDD, 4 HDD interrupt
//!          requests, bit 5 printer busy; bits 3-0 the enables: HDD, FDC, FDD,
//!          printer), 1 vector (E9C003h, w: bits 7-2; FDC + 0, FDD + 1, HDD + 2,
//!          printer + 3), 2 drive status / control (E94005h: w bits 3-0 the drives
//!          whose status to read, bit 5 eject, bit 6 eject inhibit, bit 7 the LED
//!          blinks; r bit 7 a disk is in, bit 6 none in although asked), 3 access
//!          drive (E94007h, w: bit 7 the motor, bit 4 2DD mode, bits 1-0 the drive)
//! inputs:  fdc, hdd, prn (the interrupt requests)
//! outputs: int (level 1), ready (0Fh while the access drive holds a disk and
//!          its motor turns at speed, else 0: the drives share one READY line,
//!          which the FDC sees on all four of its unit numbers)
//! params:  fdc (the floppy controller, asked `disk<n>` for what the drives hold),
//!          drives (2), spin_up_ms (500: from the motor on to the drives ready)
//!
//! The FDC's request is noted when its line rises and dropped when the line
//! falls or the CPU takes the interrupt for it (the handler then asks the FDC
//! what happened). A disk put in or taken out raises the FDD interrupt; it is
//! cleared when the CPU takes it.

use emu_core::{BuildCtx, Ctx, DevId, Device, SigId, StateIo, MS};

const EV_POLL: u32 = 0;
const EV_SPUN_UP: u32 = 1;

pub struct X68kIoc {
    id: DevId,
    fdc_dev: Option<DevId>,
    drives: usize,
    fdc: SigId,
    hdd: SigId,
    prn: SigId,
    int_out: SigId,
    ready_out: SigId,
    spun: bool,
    enable: u8,
    vector: u8,
    fdd_int: bool,
    fdc_int: bool,
    sel: u8,
    access: u8,
    present: u8,
    spin_up: emu_core::Time,
}

impl X68kIoc {
    pub fn new(bc: &mut BuildCtx) -> Result<Self, String> {
        Ok(X68kIoc {
            id: bc.id,
            fdc_dev: bc.device("fdc")?,
            drives: bc.int("drives", 2).clamp(1, 4) as usize,
            fdc: bc.input_listen("fdc", 0, 0),
            hdd: bc.input_listen("hdd", 0, 1),
            prn: bc.input_listen("prn", 0, 2),
            int_out: bc.output("int"),
            ready_out: bc.output("ready"),
            spun: false,
            enable: 0,
            vector: 0,
            fdd_int: false,
            fdc_int: false,
            sel: 0,
            access: 0,
            present: 0,
            spin_up: (bc.float("spin_up_ms", 500.0) * MS as f64) as emu_core::Time,
        })
    }

    fn disks(&self, ctx: &Ctx) -> u8 {
        let Some(f) = self.fdc_dev else { return 0 };
        (0..self.drives).fold(0, |m, d| m | if ctx.query(f, &format!("disk{}", d)).unwrap_or(0) != 0 { 1 << d } else { 0 })
    }

    /// The READY line: the access drive (E94007h) holds a disk and turns at speed.
    fn update_ready(&mut self, ctx: &mut Ctx) {
        let d = self.access & 3;
        let ready = self.spun && self.access & 0x80 != 0 && self.present >> d & 1 != 0;
        ctx.set_signal(self.ready_out, if ready { 0x0F } else { 0 });
    }

    /// The pending requests in priority order: FDC, FDD, HDD, printer.
    fn requests(&self, ctx: &Ctx) -> [bool; 4] {
        [
            self.fdc_int && self.enable & 4 != 0,
            self.fdd_int && self.enable & 2 != 0,
            ctx.signal(self.hdd) != 0 && self.enable & 8 != 0,
            ctx.signal(self.prn) != 0 && self.enable & 1 != 0,
        ]
    }

    fn update_int(&self, ctx: &mut Ctx) {
        let on = self.requests(ctx).iter().any(|&r| r);
        ctx.set_signal(self.int_out, on as u32);
    }

    fn reg_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        match reg {
            0 => {
                (self.fdc_int as u8) << 7
                    | (self.fdd_int as u8) << 6
                    | ((ctx.signal(self.hdd) != 0) as u8) << 4
                    | (self.enable & 15)
            }
            1 => self.vector,
            2 => {
                let present = self.disks(ctx);
                let asked = self.sel & 15;
                if asked == 0 {
                    return 0;
                }
                if present & asked != 0 { 0x80 } else { 0 }
            }
            _ => 0xFF,
        }
    }

    fn reg_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        match reg {
            0 => {
                self.enable = v & 15;
                self.update_int(ctx);
            }
            1 => self.vector = v & 0xFC,
            2 => self.sel = v,
            3 => {
                let was = self.access & 0x80 != 0;
                self.access = v;
                if v & 0x80 == 0 {
                    ctx.cancel(self.id, EV_SPUN_UP);
                    self.spun = false;
                } else if !was {
                    // the drives are ready once the disk turns at speed
                    if self.spin_up == 0 {
                        self.spun = true;
                    } else {
                        ctx.schedule_in(self.id, EV_SPUN_UP, self.spin_up);
                    }
                }
                self.update_ready(ctx);
            }
            _ => {}
        }
    }
}

impl Device for X68kIoc {
    fn reset(&mut self, ctx: &mut Ctx) {
        self.enable = 0;
        self.vector = 0;
        self.fdd_int = false;
        self.fdc_int = ctx.signal(self.fdc) != 0;
        self.sel = 0;
        self.access = 0;
        self.present = self.disks(ctx);
        self.spun = false;
        self.update_ready(ctx);
        self.update_int(ctx);
        ctx.cancel(self.id, EV_SPUN_UP);
        ctx.cancel(self.id, EV_POLL);
        ctx.schedule_in(self.id, EV_POLL, 50 * MS);
    }

    fn io_regs(&self) -> u32 {
        4
    }

    fn io_read(&mut self, reg: u32, ctx: &mut Ctx) -> u8 {
        self.reg_read(reg, ctx)
    }

    fn io_write(&mut self, reg: u32, v: u8, ctx: &mut Ctx) {
        self.reg_write(reg, v, ctx)
    }

    fn on_signal(&mut self, input: u32, value: u32, ctx: &mut Ctx) {
        if input == 0 {
            self.fdc_int = value != 0;
        }
        self.update_int(ctx);
    }

    fn on_event(&mut self, tag: u32, ctx: &mut Ctx) {
        if tag == EV_SPUN_UP {
            self.spun = true;
            self.update_ready(ctx);
            return;
        }
        let now = self.disks(ctx);
        if now != self.present {
            self.present = now;
            self.fdd_int = true;
            self.update_int(ctx);
            self.update_ready(ctx);
        }
        ctx.schedule_in(self.id, EV_POLL, 50 * MS);
    }

    fn int_ack(&mut self, ctx: &mut Ctx) -> u8 {
        let r = self.requests(ctx);
        let n = r.iter().position(|&x| x).unwrap_or(0) as u8;
        match n {
            0 => self.fdc_int = false,
            1 => self.fdd_int = false,
            _ => {}
        }
        self.update_int(ctx);
        self.vector | n
    }

    fn query(&self, key: &str) -> Option<i64> {
        match key {
            "enable" => Some(self.enable as i64),
            "vector" => Some(self.vector as i64),
            "fdd_int" => Some(self.fdd_int as i64),
            _ => None,
        }
    }

    fn debug_state(&self) -> String {
        format!("enable={:X} vector={:02X} fdd_int={} sel={:02X} access={:02X} disks={:02b}", self.enable, self.vector, self.fdd_int, self.sel, self.access, self.present)
    }

    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.enable);
        s.f(&mut self.vector);
        s.f(&mut self.fdd_int);
        s.f(&mut self.fdc_int);
        s.f(&mut self.sel);
        s.f(&mut self.access);
        s.f(&mut self.present);
        s.f(&mut self.spun);
    }
}

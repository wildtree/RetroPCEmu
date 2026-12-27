//! Where a machine's serial port leads: a serial port of this computer (Windows, Linux), or a
//! TCP connection, made to another program or taken from one. The bytes are passed on
//! as they are.
//!
//! A thread of its own looks after each [`Link`], so that a slow or missing other side
//! never holds the machine up. What fails is tried again until the link is dropped: a
//! USB adapter can be pulled out and put back.

use emu_modules::emu_core::serial::{SerialFormat, SerialIn, SerialOut};
use std::collections::VecDeque;
use std::io::{self, ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::sync::mpsc::{channel, sync_channel, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What to connect to, as written in the settings: `COM3` (Linux: `/dev/ttyUSB0`),
/// `tcp:host:port`, `listen:address:port`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Target {
    Com(String),
    Connect(String),
    Listen(String),
}

impl Target {
    pub fn parse(s: &str) -> Option<Target> {
        let s = s.trim();
        if let Some(a) = s.strip_prefix("tcp:") {
            return Target::connect(a);
        }
        if let Some(a) = s.strip_prefix("listen:") {
            return Target::listen(a);
        }
        if cfg!(target_os = "linux") && s.strip_prefix("/dev/").is_some_and(|n| !n.is_empty()) {
            return Some(Target::Com(s.to_string()));
        }
        let n = s.get(..3).filter(|p| p.eq_ignore_ascii_case("COM")).map(|_| &s[3..])?;
        n.parse::<u32>().ok().map(|n| Target::Com(format!("COM{}", n)))
    }

    /// `host:port`
    pub fn connect(s: &str) -> Option<Target> {
        let s = s.trim();
        let (host, port) = s.rsplit_once(':')?;
        (!host.is_empty() && port.parse::<u16>().is_ok_and(|p| p != 0)).then(|| Target::Connect(s.to_string()))
    }

    /// `port` (programs on this computer only) or `address:port`
    pub fn listen(s: &str) -> Option<Target> {
        let s = s.trim();
        if s.parse::<u16>().is_ok_and(|p| p != 0) {
            return Some(Target::Listen(format!("127.0.0.1:{}", s)));
        }
        s.parse::<std::net::SocketAddr>().ok().map(|a| Target::Listen(a.to_string()))
    }

    pub fn is_com(&self) -> bool {
        matches!(self, Target::Com(_))
    }

    /// Without the settings' prefix, for the screen.
    pub fn shown(&self) -> String {
        match self {
            Target::Com(s) => s.clone(),
            Target::Connect(s) | Target::Listen(s) => format!("TCP {}", s),
        }
    }
}

impl std::fmt::Display for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Target::Com(s) => write!(f, "{}", s),
            Target::Connect(s) => write!(f, "tcp:{}", s),
            Target::Listen(s) => write!(f, "listen:{}", s),
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    Opening,
    /// listening, and nobody there yet
    Waiting,
    Open,
    /// did not open, or broke off (tried again by itself)
    Failed(ErrorKind, String),
}

enum Cmd {
    Send(Vec<u8>),
    Format(SerialFormat),
    Lines(SerialOut),
}

struct Shared {
    state: State,
    lines: SerialIn,
    /// a format the port refused (it goes on with the one before)
    refused: Option<SerialFormat>,
}

pub struct Link {
    pub target: Target,
    cmds: Sender<Cmd>,
    data: Receiver<Vec<u8>>,
    left: VecDeque<u8>,
    shared: Arc<Mutex<Shared>>,
    sent: Option<(SerialFormat, SerialOut)>,
}

impl Link {
    pub fn new(target: Target) -> Link {
        let (cmds, rx) = channel();
        let (tx, data) = sync_channel(16);
        let shared = Arc::new(Mutex::new(Shared { state: State::Opening, lines: SerialIn::READY, refused: None }));
        let w = Worker { target: target.clone(), cmds: rx, data: tx, shared: shared.clone(), format: SerialFormat::default(), lines: SerialOut::default(), out: VecDeque::new(), held: None };
        let _ = std::thread::Builder::new().name("serial".into()).spawn(move || w.run());
        Link { target, cmds, data, left: VecDeque::new(), shared, sent: None }
    }

    pub fn state(&self) -> State {
        self.shared.lock().map(|s| s.state.clone()).unwrap_or(State::Opening)
    }

    /// The other side's lines, as last seen (all on where there are none).
    pub fn lines(&self) -> SerialIn {
        self.shared.lock().map(|s| s.lines).unwrap_or(SerialIn::READY)
    }

    /// The format the machine wants and the port cannot do.
    pub fn refused(&self) -> Option<SerialFormat> {
        self.shared.lock().ok().and_then(|s| s.refused)
    }

    /// How the machine set its port up (passed on when it changes).
    pub fn setup(&mut self, f: SerialFormat, l: SerialOut) {
        if self.sent.map(|s| s.0) != Some(f) {
            let _ = self.cmds.send(Cmd::Format(f));
        }
        if self.sent.map(|s| s.1) != Some(l) {
            let _ = self.cmds.send(Cmd::Lines(l));
        }
        self.sent = Some((f, l));
    }

    pub fn send(&self, data: Vec<u8>) {
        if !data.is_empty() {
            let _ = self.cmds.send(Cmd::Send(data));
        }
    }

    /// Up to `max` bytes that came in.
    pub fn receive(&mut self, max: usize) -> Vec<u8> {
        while self.left.len() < max {
            match self.data.try_recv() {
                Ok(d) => self.left.extend(d),
                Err(_) => break,
            }
        }
        let n = max.min(self.left.len());
        self.left.drain(..n).collect()
    }
}

// ------------------------------------------------------------------ the thread

/// Something open. Neither call waits longer than a moment.
trait Port {
    /// 0: nothing there now
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize>;
    /// 0: no room now
    fn write(&mut self, data: &[u8]) -> io::Result<usize>;
    fn set_format(&mut self, _f: SerialFormat) -> io::Result<()> {
        Ok(())
    }
    fn set_lines(&mut self, _l: SerialOut) -> io::Result<()> {
        Ok(())
    }
    fn lines(&mut self) -> io::Result<SerialIn> {
        Ok(SerialIn::READY)
    }
}

struct Worker {
    target: Target,
    cmds: Receiver<Cmd>,
    data: SyncSender<Vec<u8>>,
    shared: Arc<Mutex<Shared>>,
    format: SerialFormat,
    lines: SerialOut,
    /// bytes not written yet
    out: VecDeque<u8>,
    /// bytes read that the machine has no room for yet
    held: Option<Vec<u8>>,
}

/// The [`Link`] was dropped: the thread ends.
struct Gone;

const RETRY: Duration = Duration::from_millis(700);
const IDLE: Duration = Duration::from_millis(2);

impl Worker {
    fn set(&self, state: State) {
        if let Ok(mut s) = self.shared.lock() {
            s.state = state;
        }
    }

    fn run(mut self) {
        let mut listener = None;
        loop {
            let r = match self.target.clone() {
                Target::Com(name) => com::open(&name, self.lines).map(|p| self.serve(p)),
                Target::Connect(addr) => connect(&addr).and_then(Tcp::new).map(|p| self.serve(p)),
                Target::Listen(addr) => match self.accept(&addr, &mut listener) {
                    Ok(Ok(p)) => Ok(self.serve(p)),
                    Ok(Err(Gone)) => return,
                    Err(e) => Err(e),
                },
            };
            let e = match r {
                Ok(Err(Gone)) => return,
                Ok(Ok(e)) | Err(e) => e,
            };
            // whoever called hung up: the next one may
            let hung_up = listener.is_some();
            if !hung_up {
                self.set(State::Failed(e.kind(), e.to_string()));
                if self.wait(RETRY).is_err() {
                    return;
                }
            }
        }
    }

    /// Nothing open: what the machine sends meanwhile is lost, how it sets the port up is not.
    fn wait(&mut self, d: Duration) -> Result<(), Gone> {
        self.out.clear();
        self.held = None;
        let end = Instant::now() + d;
        loop {
            match self.cmds.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok(Cmd::Format(f)) => self.format = f,
                Ok(Cmd::Lines(l)) => self.lines = l,
                Ok(Cmd::Send(_)) => {}
                Err(RecvTimeoutError::Timeout) => return Ok(()),
                Err(RecvTimeoutError::Disconnected) => return Err(Gone),
            }
        }
    }

    fn accept(&mut self, addr: &str, listener: &mut Option<TcpListener>) -> io::Result<Result<Tcp, Gone>> {
        if listener.is_none() {
            let l = TcpListener::bind(addr)?;
            l.set_nonblocking(true)?;
            *listener = Some(l);
        }
        self.set(State::Waiting);
        loop {
            // (one that hung up again while it waited its turn is passed over)
            if let Some(p) = listener.as_ref().and_then(|l| l.accept().ok()).and_then(|(s, _)| Tcp::new(s).ok()) {
                return Ok(Ok(p));
            }
            if self.wait(Duration::from_millis(50)).is_err() {
                return Ok(Err(Gone));
            }
        }
    }

    /// Pass bytes both ways until the port fails (the error) or the link is dropped.
    fn serve(&mut self, mut p: impl Port) -> Result<io::Error, Gone> {
        self.out.clear();
        self.held = None;
        self.apply(&mut p);
        self.set(State::Open);
        loop {
            match self.pass(&mut p) {
                Ok(true) => {}
                Ok(false) => std::thread::sleep(IDLE),
                Err(Some(e)) => return Ok(e),
                Err(None) => return Err(Gone),
            }
        }
    }

    /// A machine that is just setting its UART up may ask for the impossible for a moment.
    fn apply(&mut self, p: &mut impl Port) {
        let bad = p.set_format(self.format).is_err();
        if let Ok(mut s) = self.shared.lock() {
            s.refused = bad.then_some(self.format);
        }
    }

    /// One round: true when something moved.
    fn pass(&mut self, p: &mut impl Port) -> Result<bool, Option<io::Error>> {
        let mut moved = false;
        // a change of the format waits for what was sent before it
        while self.out.is_empty() {
            match self.cmds.try_recv() {
                Ok(Cmd::Send(d)) => self.out.extend(d),
                Ok(Cmd::Format(f)) => {
                    self.format = f;
                    self.apply(p);
                }
                Ok(Cmd::Lines(l)) => {
                    self.lines = l;
                    p.set_lines(l).map_err(Some)?;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Err(None),
            }
        }
        if !self.out.is_empty() {
            let n = p.write(self.out.make_contiguous()).map_err(Some)?;
            self.out.drain(..n);
            moved |= n > 0;
        }
        if self.held.is_none() {
            let mut buf = [0u8; 256];
            let n = p.read(&mut buf).map_err(Some)?;
            if n > 0 {
                self.held = Some(buf[..n].to_vec());
            }
        }
        if let Some(d) = self.held.take() {
            match self.data.try_send(d) {
                Ok(()) => moved = true,
                Err(TrySendError::Full(d)) => self.held = Some(d),
                Err(TrySendError::Disconnected(_)) => return Err(None),
            }
        }
        let l = p.lines().map_err(Some)?;
        if let Ok(mut s) = self.shared.lock() {
            s.lines = l;
        }
        Ok(moved)
    }
}

// ------------------------------------------------------------------ TCP

fn connect(addr: &str) -> io::Result<TcpStream> {
    let mut last = io::Error::from(ErrorKind::NotFound);
    for a in addr.to_socket_addrs()? {
        match TcpStream::connect_timeout(&a, Duration::from_secs(5)) {
            Ok(s) => return Ok(s),
            Err(e) => last = e,
        }
    }
    Err(last)
}

struct Tcp(TcpStream);

impl Tcp {
    fn new(s: TcpStream) -> io::Result<Tcp> {
        s.set_nonblocking(true)?;
        let _ = s.set_nodelay(true);
        Ok(Tcp(s))
    }
}

fn or_none(r: io::Result<usize>) -> io::Result<usize> {
    match r {
        Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => Ok(0),
        r => r,
    }
}

impl Port for Tcp {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self.0.read(buf) {
            Ok(0) => Err(ErrorKind::ConnectionAborted.into()),
            r => or_none(r),
        }
    }
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        or_none(self.0.write(data))
    }
}

// ------------------------------------------------------------------ serial ports

/// The serial ports this computer has now, in order.
pub fn com_ports() -> Vec<String> {
    in_order(com::names())
}

fn in_order(mut v: Vec<String>) -> Vec<String> {
    v.retain(|n| Target::parse(n).is_some());
    // the number at the end as a number: ttyUSB2 before ttyUSB10
    v.sort_by_cached_key(|n| {
        let name = n.trim_end_matches(|c: char| c.is_ascii_digit());
        (name.to_string(), n[name.len()..].parse::<u32>().unwrap_or(0))
    });
    v.dedup();
    v
}

/// Can this program use serial ports here at all?
pub const HAS_COM: bool = cfg!(any(windows, target_os = "linux"));

#[cfg(not(any(windows, target_os = "linux")))]
mod com {
    use super::*;

    pub fn names() -> Vec<String> {
        vec![]
    }
    pub fn open(_: &str, _: SerialOut) -> io::Result<Tcp> {
        Err(ErrorKind::Unsupported.into())
    }
}

#[cfg(target_os = "linux")]
mod com {
    use super::*;
    use emu_modules::emu_core::serial::Parity;
    use std::fs::File;
    use std::os::fd::{AsRawFd, RawFd};
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::Path;

    pub fn names() -> Vec<String> {
        names_in(Path::new("/sys/class/tty"))
    }

    /// The terminals with hardware behind them. The PC's ttyS0-ttyS31 are there with or
    /// without it; those without have the type 0.
    pub(super) fn names_in(class: &Path) -> Vec<String> {
        let Ok(dir) = std::fs::read_dir(class) else { return vec![] };
        dir.flatten()
            .filter(|e| {
                let absent = std::fs::read_to_string(e.path().join("type")).is_ok_and(|t| t.trim() == "0");
                // (a Bluetooth port has a device only while it is connected)
                !absent && (e.path().join("device").exists() || e.file_name().to_string_lossy().starts_with("rfcomm"))
            })
            .map(|e| format!("/dev/{}", e.file_name().to_string_lossy()))
            .collect()
    }

    pub struct Com(File);

    fn ok(r: i32) -> io::Result<()> {
        if r < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    pub fn open(name: &str, l: SerialOut) -> io::Result<Com> {
        // (without O_NONBLOCK the open would wait for a carrier)
        let file = std::fs::OpenOptions::new().read(true).write(true).custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK).open(name)?;
        // SAFETY: the descriptor is open, no memory is passed
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } < 0 {
            return Err(ErrorKind::ResourceBusy.into());
        }
        let mut c = Com(file);
        // nothing is written to what is not a terminal
        c.get()?;
        // SAFETY: as above
        ok(unsafe { libc::ioctl(c.fd(), libc::TIOCEXCL as _) })?;
        let _ = c.set_format(SerialFormat::default());
        // SAFETY: as above
        unsafe { libc::ioctl(c.fd(), libc::TCFLSH as _, libc::TCIFLUSH) };
        c.set_lines(l)?;
        Ok(c)
    }

    /// A virtual port lives on with its other side, and would stay closed to everyone.
    impl Drop for Com {
        fn drop(&mut self) {
            // SAFETY: the descriptor is open, no memory is passed
            unsafe { libc::ioctl(self.fd(), libc::TIOCNXCL as _) };
        }
    }

    /// The state for a format, everything the terminal could do with the characters off.
    /// One and a half stop bits are there only with five data bits; two do for the others.
    pub(super) fn termios(t: &mut libc::termios2, f: SerialFormat) {
        t.c_iflag = libc::IGNBRK;
        t.c_oflag = 0;
        t.c_lflag = 0;
        // no flow control by the driver: the machine's own software sees to that
        t.c_cflag = libc::BOTHER | libc::CREAD | libc::CLOCAL | libc::HUPCL;
        t.c_cflag |= match f.data_bits {
            5 => libc::CS5,
            6 => libc::CS6,
            7 => libc::CS7,
            _ => libc::CS8,
        };
        t.c_cflag |= match f.parity {
            Parity::None => 0,
            Parity::Odd => libc::PARENB | libc::PARODD,
            Parity::Even => libc::PARENB,
        };
        if f.stop_half_bits > 2 {
            t.c_cflag |= libc::CSTOPB;
        }
        t.c_ispeed = f.usual_baud();
        t.c_ospeed = f.usual_baud();
        // a read without a byte is "try again"; one that gives nothing is the end
        t.c_cc[libc::VMIN] = 1;
        t.c_cc[libc::VTIME] = 0;
    }

    /// The driver takes any state and does what it can of it: is that what was asked?
    pub(super) fn done(asked: &libc::termios2, got: &libc::termios2) -> bool {
        let what = libc::CSIZE | libc::PARENB | libc::PARODD | libc::CSTOPB;
        asked.c_cflag & what == got.c_cflag & what && got.c_ospeed.abs_diff(asked.c_ospeed) <= asked.c_ospeed / 40
    }

    impl Com {
        fn fd(&self) -> RawFd {
            self.0.as_raw_fd()
        }

        fn get(&self) -> io::Result<libc::termios2> {
            // SAFETY: all zeros are a valid state, and the kernel fills in no more than it
            unsafe {
                let mut t: libc::termios2 = std::mem::zeroed();
                ok(libc::ioctl(self.fd(), libc::TCGETS2 as _, &mut t))?;
                Ok(t)
            }
        }
    }

    impl Port for Com {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            match self.0.read(buf) {
                Ok(0) => Err(ErrorKind::NotFound.into()),
                r => or_none(r),
            }
        }
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            // a little at a time, so that a change of the format does not wait long
            let mut waiting: libc::c_int = 0;
            // SAFETY: the kernel writes one int
            unsafe { libc::ioctl(self.fd(), libc::TIOCOUTQ as _, &mut waiting) };
            if waiting > 32 {
                return Ok(0);
            }
            or_none(self.0.write(&data[..data.len().min(32)]))
        }
        fn set_format(&mut self, f: SerialFormat) -> io::Result<()> {
            let mut t = self.get()?;
            termios(&mut t, f);
            // SAFETY: the structure is the kernel's. (W: once what was written is out)
            ok(unsafe { libc::ioctl(self.fd(), libc::TCSETSW2 as _, &t) })?;
            if done(&t, &self.get()?) { Ok(()) } else { Err(ErrorKind::InvalidInput.into()) }
        }
        fn set_lines(&mut self, l: SerialOut) -> io::Result<()> {
            for (on, line) in [(l.rts, libc::TIOCM_RTS), (l.dtr, libc::TIOCM_DTR)] {
                // (a virtual port may have no such lines)
                // SAFETY: the kernel reads one int
                unsafe { libc::ioctl(self.fd(), if on { libc::TIOCMBIS } else { libc::TIOCMBIC } as _, &line) };
            }
            // SAFETY: no memory is passed
            unsafe { libc::ioctl(self.fd(), if l.brk { libc::TIOCSBRK } else { libc::TIOCCBRK } as _) };
            Ok(())
        }
        fn lines(&mut self) -> io::Result<SerialIn> {
            let mut s: libc::c_int = 0;
            // SAFETY: the kernel writes one int
            match ok(unsafe { libc::ioctl(self.fd(), libc::TIOCMGET as _, &mut s) }) {
                Ok(()) => Ok(SerialIn { cts: s & libc::TIOCM_CTS != 0, dsr: s & libc::TIOCM_DSR != 0, cd: s & libc::TIOCM_CAR != 0 }),
                Err(e) if matches!(e.raw_os_error(), Some(libc::ENOTTY | libc::EINVAL)) => Ok(SerialIn::READY),
                Err(e) => Err(e),
            }
        }
    }
}

#[cfg(windows)]
mod com {
    use super::*;
    use emu_modules::emu_core::serial::Parity;
    use std::ffi::c_void;
    use std::fs::File;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;

    #[repr(C)]
    #[derive(Default)]
    pub(super) struct Dcb {
        length: u32,
        baud: u32,
        flags: u32,
        reserved: u16,
        xon_lim: u16,
        xoff_lim: u16,
        byte_size: u8,
        parity: u8,
        stop_bits: u8,
        chars: [u8; 5],
        reserved1: u16,
    }

    #[repr(C)]
    struct Timeouts {
        read_interval: u32,
        read_multiplier: u32,
        read_constant: u32,
        write_multiplier: u32,
        write_constant: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCommState(h: *mut c_void, dcb: *mut Dcb) -> i32;
        fn SetCommState(h: *mut c_void, dcb: *const Dcb) -> i32;
        fn SetCommTimeouts(h: *mut c_void, t: *const Timeouts) -> i32;
        fn SetupComm(h: *mut c_void, input: u32, output: u32) -> i32;
        fn EscapeCommFunction(h: *mut c_void, f: u32) -> i32;
        fn GetCommModemStatus(h: *mut c_void, status: *mut u32) -> i32;
    }
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegOpenKeyExW(key: isize, sub: *const u16, options: u32, access: u32, out: *mut isize) -> i32;
        fn RegEnumValueW(key: isize, index: u32, name: *mut u16, name_len: *mut u32, reserved: *mut u32, kind: *mut u32, data: *mut u8, len: *mut u32) -> i32;
        fn RegCloseKey(key: isize) -> i32;
    }

    const HKEY_LOCAL_MACHINE: isize = 0x8000_0002u32 as i32 as isize;
    const KEY_QUERY_VALUE: u32 = 1;
    const REG_SZ: u32 = 1;

    /// Windows lists the ports there are in HKLM\HARDWARE\DEVICEMAP\SERIALCOMM.
    pub fn names() -> Vec<String> {
        let sub: Vec<u16> = "HARDWARE\\DEVICEMAP\\SERIALCOMM\0".encode_utf16().collect();
        let mut key = 0isize;
        let mut v = vec![];
        // SAFETY: the buffers are as long as the lengths passed with them
        unsafe {
            if RegOpenKeyExW(HKEY_LOCAL_MACHINE, sub.as_ptr(), 0, KEY_QUERY_VALUE, &mut key) != 0 {
                return v; // no port was ever there
            }
            for i in 0..256 {
                let (mut name, mut data) = ([0u16; 256], [0u16; 64]);
                let (mut nl, mut dl, mut kind) = (name.len() as u32, size_of_val(&data) as u32, 0u32);
                if RegEnumValueW(key, i, name.as_mut_ptr(), &mut nl, std::ptr::null_mut(), &mut kind, data.as_mut_ptr() as *mut u8, &mut dl) != 0 {
                    break;
                }
                if kind == REG_SZ {
                    v.push(String::from_utf16_lossy(&data[..dl as usize / 2]).trim_end_matches('\0').to_string());
                }
            }
            RegCloseKey(key);
        }
        v
    }

    pub struct Com(File);

    fn ok(r: i32) -> io::Result<()> {
        if r == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    pub fn open(name: &str, l: SerialOut) -> io::Result<Com> {
        let file = std::fs::OpenOptions::new().read(true).write(true).share_mode(0).open(format!(r"\\.\{}", name))?;
        let mut c = Com(file);
        // a read gives what is there, or waits 4ms for a byte; a write gives up after a while
        let t = Timeouts { read_interval: u32::MAX, read_multiplier: u32::MAX, read_constant: 4, write_multiplier: 0, write_constant: 200 };
        // SAFETY: the handle is open, and the structure Windows'
        unsafe {
            SetupComm(c.handle(), 4096, 4096);
            ok(SetCommTimeouts(c.handle(), &t))?;
        }
        c.set_lines(l)?;
        Ok(c)
    }

    /// The state for a format, everything else (flow control by the driver, characters
    /// with a meaning) off: the machine's own software sees to that.
    pub(super) fn dcb(d: &mut Dcb, f: SerialFormat) {
        d.length = size_of::<Dcb>() as u32;
        d.baud = f.usual_baud();
        // fBinary; the DTR and RTS controls (bits 4-5, 12-13) stay as they are
        d.flags = d.flags & 0x3030 | 1 | ((f.parity != Parity::None) as u32) << 1;
        d.byte_size = f.data_bits;
        d.parity = f.parity as u8;
        d.stop_bits = match f.stop_half_bits {
            2 => 0,
            3 => 1,
            _ => 2,
        };
    }

    impl Com {
        fn handle(&self) -> *mut c_void {
            self.0.as_raw_handle()
        }
    }

    impl Port for Com {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0.read(buf)
        }
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            // a little at a time: the thread waits while it goes out
            self.0.write(&data[..data.len().min(32)])
        }
        fn set_format(&mut self, f: SerialFormat) -> io::Result<()> {
            let mut d = Dcb { length: size_of::<Dcb>() as u32, ..Default::default() };
            // SAFETY: as in `open`
            unsafe {
                ok(GetCommState(self.handle(), &mut d))?;
                dcb(&mut d, f);
                ok(SetCommState(self.handle(), &d))
            }
        }
        fn set_lines(&mut self, l: SerialOut) -> io::Result<()> {
            // SETRTS 3 / CLRRTS 4, SETDTR 5 / CLRDTR 6, SETBREAK 8 / CLRBREAK 9
            for f in [if l.rts { 3 } else { 4 }, if l.dtr { 5 } else { 6 }, if l.brk { 8 } else { 9 }] {
                // (a virtual port may have no such lines)
                // SAFETY: no memory is passed
                unsafe { EscapeCommFunction(self.handle(), f) };
            }
            Ok(())
        }
        fn lines(&mut self) -> io::Result<SerialIn> {
            let mut s = 0;
            // SAFETY: as in `open`
            ok(unsafe { GetCommModemStatus(self.handle(), &mut s) })?;
            Ok(SerialIn { cts: s & 0x10 != 0, dsr: s & 0x20 != 0, cd: s & 0x80 != 0 })
        }
    }

    #[test]
    fn the_state_has_windows_layout() {
        assert_eq!(size_of::<Dcb>(), 28);
        assert_eq!((std::mem::offset_of!(Dcb, byte_size), std::mem::offset_of!(Dcb, reserved1)), (18, 26));
        let mut d = Dcb { flags: 0xFFFF_FFFF, ..Default::default() };
        dcb(&mut d, SerialFormat { baud: 4800, data_bits: 7, parity: Parity::Even, stop_half_bits: 4 });
        assert_eq!((d.baud, d.flags, d.byte_size, d.parity, d.stop_bits), (4800, 0x3033, 7, 2, 2));
        for (baud, want) in [(9765, 9600), (9615, 9600), (4735, 4800), (17361, 17361), (31250, 31250)] {
            dcb(&mut d, SerialFormat { baud, ..Default::default() });
            assert_eq!(d.baud, want);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn until(what: &str, mut f: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !f() {
            assert!(Instant::now() < end, "{}", what);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn targets_are_written_and_read() {
        for (s, want) in [("COM3", "COM3"), ("com12", "COM12"), ("tcp:bbs.example:23", "tcp:bbs.example:23"), ("listen:2323", "listen:127.0.0.1:2323"), ("listen:0.0.0.0:2323", "listen:0.0.0.0:2323")] {
            assert_eq!(Target::parse(s).map(|t| t.to_string()).as_deref(), Some(want));
        }
        for s in ["", "COM", "COMx", "LPT1", "tcp:host", "tcp::23", "tcp:host:0", "tcp:host:99999", "listen:0", "listen:here:1", "コム3"] {
            assert_eq!(Target::parse(s), None, "{}", s);
        }
    }

    /// Bytes both ways, whole and in order, more than the queues hold; and a caller that
    /// hangs up leaves the port to the next.
    #[test]
    fn a_listening_link_takes_one_caller_after_another() {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut l = Link::new(Target::listen(&port.to_string()).unwrap());
        until("does not listen", || l.state() == State::Waiting);
        for round in 0..2u8 {
            let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
            until("does not answer", || l.state() == State::Open);
            let text: Vec<u8> = (0..60_000u32).map(|i| (i % 251) as u8 ^ round).collect();
            let (mut w, all) = (c.try_clone().unwrap(), text.clone());
            let sender = std::thread::spawn(move || w.write_all(&all).unwrap());
            let mut got = vec![];
            until("bytes are missing", || {
                got.extend(l.receive(100));
                got.len() >= text.len()
            });
            sender.join().unwrap();
            assert!(got == text, "changed on the way in");
            l.send(text.clone());
            let mut back = vec![0; text.len()];
            c.read_exact(&mut back).unwrap();
            assert!(back == text, "changed on the way out");
            drop(c);
            until("does not wait for the next", || l.state() == State::Waiting);
        }
    }

    #[test]
    fn a_calling_link_tries_again() {
        let s = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = s.local_addr().unwrap().to_string();
        drop(s);
        let l = Link::new(Target::connect(&addr).unwrap());
        until("no failure reported", || matches!(l.state(), State::Failed(..)));
        let s = TcpListener::bind(&addr).unwrap();
        let (c, _) = s.accept().unwrap();
        until("not connected", || l.state() == State::Open);
        drop(c);
        until("the end was not noticed", || matches!(l.state(), State::Failed(..)));
    }

    /// The thread ends with its link, and lets go of the port.
    #[test]
    fn dropping_a_link_frees_its_port() {
        let addr = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
        let l = Link::new(Target::listen(&addr).unwrap());
        until("does not listen", || l.state() == State::Waiting);
        drop(l);
        until("still taken", || TcpListener::bind(&addr).is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn a_missing_com_port_is_reported() {
        let l = Link::new(Target::parse("COM255").unwrap());
        until("no failure reported", || matches!(l.state(), State::Failed(ErrorKind::NotFound, _)));
        assert!(!com_ports().contains(&"COM255".to_string()));
    }

    #[cfg(target_os = "linux")]
    mod linux {
        use super::*;
        use emu_modules::emu_core::serial::Parity;
        use std::fs::File;
        use std::os::fd::{AsRawFd, FromRawFd};

        /// A pseudo terminal: the other side, and the name of the port.
        fn pty() -> (File, String) {
            let mut name = [0u8; 64];
            // SAFETY: the descriptor is new and handed to the File; the buffer is as long as said
            let f = unsafe {
                let fd = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY | libc::O_NONBLOCK);
                assert!(fd >= 0 && libc::grantpt(fd) == 0 && libc::unlockpt(fd) == 0);
                assert_eq!(libc::ptsname_r(fd, name.as_mut_ptr() as _, name.len()), 0);
                File::from_raw_fd(fd)
            };
            let n = name.iter().position(|b| *b == 0).unwrap();
            (f, String::from_utf8(name[..n].to_vec()).unwrap())
        }

        fn link(name: &str) -> Link {
            let t = Target::parse(name).unwrap();
            assert_eq!((t.to_string().as_str(), t.shown().as_str(), t.is_com()), (name, name, true));
            Link::new(t)
        }

        /// Every byte as it is, both ways: nothing echoed, changed or taken as a command.
        #[test]
        fn a_port_passes_every_byte() {
            let (mut other, name) = pty();
            let mut l = link(&name);
            until("does not open", || l.state() == State::Open);
            let text: Vec<u8> = (0..20_000u32).map(|i| (i * 7 / 3) as u8).collect();
            let (mut got, mut left) = (vec![], &text[..]);
            until("bytes are missing on the way in", || {
                left = &left[other.write(&left[..left.len().min(100)]).unwrap_or(0)..];
                got.extend(l.receive(300));
                got.len() >= text.len()
            });
            assert!(got == text, "changed on the way in");
            l.send(text.clone());
            let (mut back, mut buf) = (Vec::new(), [0u8; 500]);
            until("bytes are missing on the way out", || {
                let n = other.read(&mut buf).unwrap_or(0);
                back.extend_from_slice(&buf[..n]);
                back.len() >= text.len()
            });
            assert!(back == text, "changed on the way out");
            assert_eq!(l.receive(10), b"", "an echo");
            // no lines there: they count as on
            assert_eq!(l.lines(), SerialIn::READY);
        }

        /// The speed reaches the driver, odd ones too; a format it does not do is said so.
        #[test]
        fn a_port_gets_the_machines_format() {
            let (other, name) = pty();
            let mut l = link(&name);
            until("does not open", || l.state() == State::Open);
            let speed = || {
                // SAFETY: the kernel fills in the structure
                unsafe {
                    let mut t: libc::termios2 = std::mem::zeroed();
                    assert_eq!(libc::ioctl(other.as_raw_fd(), libc::TCGETS2 as _, &mut t), 0);
                    t.c_ospeed
                }
            };
            for (baud, want) in [(9765, 9600), (17361, 17361), (19200, 19200)] {
                l.setup(SerialFormat { baud, ..Default::default() }, SerialOut::default());
                until("the speed did not change", || speed() == want);
                assert_eq!(l.refused(), None);
            }
            // a pseudo terminal has eight bits and no parity, whatever it is told
            let f = SerialFormat { data_bits: 7, parity: Parity::Even, ..Default::default() };
            l.setup(f, SerialOut::default());
            until("not refused", || l.refused() == Some(f));
            l.setup(SerialFormat::default(), SerialOut::default());
            until("still refused", || l.refused().is_none());
        }

        #[test]
        fn a_port_is_ours_alone_and_its_end_is_noticed() {
            let (other, name) = pty();
            let l = link(&name);
            until("does not open", || l.state() == State::Open);
            let second = link(&name);
            until("opened twice", || matches!(second.state(), State::Failed(ErrorKind::ResourceBusy, _)));
            drop(l);
            until("not free again", || second.state() == State::Open);
            drop(other);
            until("the end was not noticed", || matches!(second.state(), State::Failed(..)));
            // no port at all, and something that is not one
            let l = link("/dev/ttyUSB255");
            until("no failure reported", || matches!(l.state(), State::Failed(ErrorKind::NotFound, _)));
            let l = link("/dev/null");
            until("opened what is no terminal", || matches!(l.state(), State::Failed(..)));
        }

        #[test]
        fn the_state_is_what_was_asked_for() {
            // SAFETY: all zeros are a valid state
            let mut t: libc::termios2 = unsafe { std::mem::zeroed() };
            com::termios(&mut t, SerialFormat { baud: 4735, data_bits: 7, parity: Parity::Odd, stop_half_bits: 4 });
            assert_eq!((t.c_ispeed, t.c_ospeed), (4800, 4800));
            let what = libc::CSIZE | libc::PARENB | libc::PARODD | libc::CSTOPB | libc::CRTSCTS;
            assert_eq!(t.c_cflag & what, libc::CS7 | libc::PARENB | libc::PARODD | libc::CSTOPB);
            let mut got = t;
            got.c_ospeed = 4808;
            assert!(com::done(&t, &got));
            got.c_ospeed = 9600;
            assert!(!com::done(&t, &got));
        }

        #[test]
        fn only_ports_with_hardware_are_listed() {
            let dir = std::env::temp_dir().join(format!("emu-tty-{}", std::process::id()));
            for (name, device, kind) in [("ttyS0", true, "4"), ("ttyS1", true, "0"), ("ttyUSB10", true, ""), ("ttyUSB2", true, ""), ("ttyACM0", true, ""), ("tty1", false, ""), ("ptmx", false, ""), ("rfcomm0", false, "")] {
                std::fs::create_dir_all(dir.join(name)).unwrap();
                if device {
                    std::fs::create_dir(dir.join(name).join("device")).unwrap();
                }
                if !kind.is_empty() {
                    std::fs::write(dir.join(name).join("type"), format!("{}\n", kind)).unwrap();
                }
            }
            let v = in_order(com::names_in(&dir));
            std::fs::remove_dir_all(&dir).unwrap();
            assert_eq!(v, ["/dev/rfcomm0", "/dev/ttyACM0", "/dev/ttyS0", "/dev/ttyUSB2", "/dev/ttyUSB10"]);
        }
    }
}

//! Machine state snapshots: one visitor that both writes and reads.
//!
//! A device describes its state once, in [`Device::state`](crate::Device::state),
//! by handing each of its fields to a [`StateIo`]:
//!
//! ```ignore
//! fn state(&mut self, s: &mut StateIo) {
//!     s.f(&mut self.command);
//!     s.f(&mut self.counter);
//!     s.f(&mut self.buf);          // Vec<u8>, length-prefixed
//! }
//! ```
//!
//! The same code saves and restores, so the two can never drift apart. Each
//! device's bytes are stored as a named, length-prefixed chunk, so a state file
//! still loads when a device has been added, removed or renamed; the devices that
//! could not be matched are reported.
//!
//! Media images (disks, tapes) are *not* part of a snapshot — only the drive's own
//! state is. The names of the inserted media are recorded so that loading a
//! snapshot taken with other disks can say so.

use crate::time::{Freq, Time};

pub const MAGIC: &[u8; 8] = b"emu-stat";
/// Snapshot format version. Bump when the layout of the common part changes.
pub const VERSION: u32 = 1;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Save,
    Load,
}

/// The reader/writer handed to [`Device::state`](crate::Device::state).
pub struct StateIo {
    mode: Mode,
    buf: Vec<u8>,
    pos: usize,
    /// Set once something went wrong; every later call becomes a no-op.
    err: Option<String>,
    /// Things that loaded but did not quite fit (a device the machine no longer has).
    warnings: Vec<String>,
    /// Loading: the end of the chunk being read. A field past it (one a newer
    /// version added at the end of a device's state) keeps the value it has.
    end: usize,
    /// Loading: a field ran past the end of its chunk (everything after it in
    /// the chunk is missing too).
    short: bool,
}

impl StateIo {
    pub fn writer() -> StateIo {
        StateIo { mode: Mode::Save, buf: vec![], pos: 0, err: None, warnings: vec![], end: usize::MAX, short: false }
    }
    pub fn reader(data: &[u8]) -> StateIo {
        StateIo { mode: Mode::Load, buf: data.to_vec(), pos: 0, err: None, warnings: vec![], end: usize::MAX, short: false }
    }
    pub fn warn(&mut self, msg: impl Into<String>) {
        self.warnings.push(msg.into());
    }
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }
    pub fn take_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.warnings)
    }
    pub fn mode(&self) -> Mode {
        self.mode
    }
    pub fn saving(&self) -> bool {
        self.mode == Mode::Save
    }
    pub fn loading(&self) -> bool {
        self.mode == Mode::Load
    }
    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }
    pub fn error(&self) -> Option<&str> {
        self.err.as_deref()
    }
    pub fn fail(&mut self, msg: impl Into<String>) {
        if self.err.is_none() {
            self.err = Some(msg.into());
        }
    }
    /// Bytes left to read.
    pub fn left(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    // ------------------------------------------------------------ primitives

    fn put(&mut self, b: &[u8]) {
        self.buf.extend_from_slice(b);
    }
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        if self.err.is_none() && (self.short || self.pos + n > self.end) && self.end <= self.buf.len() {
            // past the end of the chunk: a field the snapshot is too old to have
            self.pos = self.end;
            self.short = true;
            return None;
        }
        if self.err.is_some() || self.pos + n > self.buf.len() {
            if self.err.is_none() {
                self.err = Some(format!("state truncated (wanted {} bytes at {})", n, self.pos));
            }
            return None;
        }
        let s = &self.buf[self.pos..self.pos + n];
        self.pos += n;
        Some(s)
    }

    /// Visit one field: works for the integer and float types, `bool`, `String`,
    /// `Vec<T>`, `Option<T>`, arrays and anything else implementing [`StateField`].
    #[inline]
    pub fn f<T: StateField + ?Sized>(&mut self, v: &mut T) {
        v.state(self);
    }

    /// Visit a slice of fields (a fixed-size array or a buffer whose length the
    /// device decides itself).
    pub fn slice<T: StateField>(&mut self, v: &mut [T]) {
        for x in v.iter_mut() {
            x.state(self);
        }
    }

    /// Visit raw bytes of a fixed, known length (no length prefix).
    pub fn raw(&mut self, v: &mut [u8]) {
        if self.saving() {
            let b = v.to_vec();
            self.put(&b);
        } else if let Some(s) = self.take(v.len()) {
            v.copy_from_slice(s);
        }
    }

    /// A length-prefixed block of bytes whose size may differ from what the
    /// device currently has (a disk buffer, a resized RAM).
    pub fn block(&mut self, v: &mut Vec<u8>) {
        if self.saving() {
            let n = v.len() as u32;
            self.f(&mut { n });
            let b = std::mem::take(v);
            self.put(&b);
            *v = b;
        } else {
            let mut n = 0u32;
            self.f(&mut n);
            if self.short {
                return;
            }
            if let Some(s) = self.take(n as usize) {
                *v = s.to_vec();
            }
        }
    }

    /// A chunk of named sub-state: the length is stored, so loading can skip a
    /// chunk it does not understand.
    pub fn chunk(&mut self, name: &str, body: impl FnOnce(&mut StateIo)) {
        let mut n = name.to_string();
        self.f(&mut n);
        if self.saving() {
            let here = self.buf.len();
            self.put(&[0, 0, 0, 0]);
            body(self);
            let len = (self.buf.len() - here - 4) as u32;
            self.buf[here..here + 4].copy_from_slice(&len.to_le_bytes());
        } else {
            if n != name {
                self.fail(format!("state: expected the '{}' section, found '{}'", name, n));
                return;
            }
            let mut len = 0u32;
            self.f(&mut len);
            let end = self.pos + len as usize;
            if end > self.buf.len() {
                self.fail(format!("chunk '{}' runs past the end of the state", n));
                return;
            }
            let outer = std::mem::replace(&mut self.end, end);
            self.short = false;
            body(self);
            self.end = outer;
            self.short = false;
            // whatever the body read, carry on at the chunk's end
            self.pos = end;
        }
    }

    /// Read the name and length of the next chunk without entering it.
    pub fn peek_chunk(&mut self) -> Option<(String, usize)> {
        let keep = self.pos;
        let mut name = String::new();
        self.f(&mut name);
        let mut len = 0u32;
        self.f(&mut len);
        if self.err.is_some() {
            self.pos = keep;
            return None;
        }
        self.pos = keep;
        Some((name, len as usize))
    }

    /// Skip the next chunk whole.
    pub fn skip_chunk(&mut self) {
        let mut name = String::new();
        self.f(&mut name);
        let mut len = 0u32;
        self.f(&mut len);
        self.pos = (self.pos + len as usize).min(self.buf.len());
    }
}

/// Anything a device can hand to [`StateIo::f`].
pub trait StateField {
    fn state(&mut self, s: &mut StateIo);
}

macro_rules! prim {
    ($($t:ty),+) => { $(
        impl StateField for $t {
            fn state(&mut self, s: &mut StateIo) {
                const N: usize = std::mem::size_of::<$t>();
                if s.saving() {
                    let b = self.to_le_bytes();
                    s.put(&b);
                } else if let Some(x) = s.take(N) {
                    let mut a = [0u8; N];
                    a.copy_from_slice(x);
                    *self = <$t>::from_le_bytes(a);
                }
            }
        }
    )+ };
}
prim!(u8, u16, u32, u64, u128, i8, i16, i32, i64, f32, f64);

impl StateField for bool {
    fn state(&mut self, s: &mut StateIo) {
        let mut b = *self as u8;
        s.f(&mut b);
        if s.loading() {
            *self = b != 0;
        }
    }
}

impl StateField for usize {
    fn state(&mut self, s: &mut StateIo) {
        let mut v = *self as u64;
        s.f(&mut v);
        if s.loading() {
            *self = v as usize;
        }
    }
}

impl StateField for char {
    fn state(&mut self, s: &mut StateIo) {
        let mut v = *self as u32;
        s.f(&mut v);
        if s.loading() {
            *self = char::from_u32(v).unwrap_or('\0');
        }
    }
}

impl StateField for String {
    fn state(&mut self, s: &mut StateIo) {
        if s.saving() {
            let b = self.as_bytes().to_vec();
            let n = b.len() as u32;
            s.f(&mut { n });
            s.put(&b);
        } else {
            let mut n = 0u32;
            s.f(&mut n);
            if s.short {
                return;
            }
            if n > 1 << 24 {
                s.fail("state: absurd string length");
                return;
            }
            if let Some(b) = s.take(n as usize) {
                *self = String::from_utf8_lossy(b).into_owned();
            }
        }
    }
}

impl StateField for Freq {
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.0);
    }
}

impl<T: StateField + Default> StateField for Vec<T> {
    fn state(&mut self, s: &mut StateIo) {
        if s.saving() {
            let n = self.len() as u32;
            s.f(&mut { n });
            for x in self.iter_mut() {
                x.state(s);
            }
        } else {
            let mut n = 0u32;
            s.f(&mut n);
            if s.short {
                return;
            }
            // a plausible length: the longest thing a device keeps is a disk track
            if n as usize > 1 << 26 {
                s.fail("state: absurd vector length");
                return;
            }
            self.clear();
            self.reserve(n as usize);
            for _ in 0..n {
                let mut x = T::default();
                x.state(s);
                if s.error().is_some() {
                    return;
                }
                self.push(x);
            }
        }
    }
}

impl<T: StateField + Default> StateField for std::collections::VecDeque<T> {
    fn state(&mut self, s: &mut StateIo) {
        if s.saving() {
            let n = self.len() as u32;
            s.f(&mut { n });
            for x in self.iter_mut() {
                x.state(s);
            }
        } else {
            let mut n = 0u32;
            s.f(&mut n);
            if s.short {
                return;
            }
            if n as usize > 1 << 26 {
                s.fail("state: absurd queue length");
                return;
            }
            self.clear();
            for _ in 0..n {
                let mut x = T::default();
                x.state(s);
                if s.error().is_some() {
                    return;
                }
                self.push_back(x);
            }
        }
    }
}

impl<T: StateField, const N: usize> StateField for [T; N] {
    fn state(&mut self, s: &mut StateIo) {
        for x in self.iter_mut() {
            x.state(s);
        }
    }
}

impl<T: StateField + Default> StateField for Option<T> {
    fn state(&mut self, s: &mut StateIo) {
        let mut some = self.is_some() as u8;
        s.f(&mut some);
        if s.loading() {
            *self = if some != 0 { Some(T::default()) } else { None };
        }
        if let Some(x) = self {
            x.state(s);
        }
    }
}

impl<A: StateField, B: StateField> StateField for (A, B) {
    fn state(&mut self, s: &mut StateIo) {
        self.0.state(s);
        self.1.state(s);
    }
}

/// Give a plain C-like enum a snapshot representation (by variant order).
///
/// ```ignore
/// state_enum!(TapeState { Stopped, Playing, Recording });
/// ```
#[macro_export]
macro_rules! state_enum {
    ($t:ty { $($v:path),+ $(,)? }) => {
        impl $crate::state::StateField for $t {
            fn state(&mut self, s: &mut $crate::state::StateIo) {
                const VARIANTS: &[$t] = &[$($v),+];
                let mut i = VARIANTS.iter().position(|x| x == self).unwrap_or(0) as u8;
                s.f(&mut i);
                if s.loading() {
                    *self = VARIANTS.get(i as usize).copied().unwrap_or(VARIANTS[0]);
                }
            }
        }
    };
}

/// What a snapshot says about the machine it came from.
#[derive(Clone, Debug, Default)]
pub struct StateHeader {
    pub version: u32,
    /// The machine definition's `name`, so a snapshot is not loaded into another machine.
    pub machine: String,
    /// Emulator version that wrote it.
    pub emu_version: String,
    /// When it was taken (emulated time, picoseconds).
    pub now: Time,
    /// Real-world time, as seconds since the Unix epoch (0 when unknown).
    pub wall: u64,
    /// Media in each slot when it was taken: (slot, name).
    pub media: Vec<(String, String)>,
}

impl StateField for StateHeader {
    fn state(&mut self, s: &mut StateIo) {
        s.f(&mut self.version);
        s.f(&mut self.machine);
        s.f(&mut self.emu_version);
        s.f(&mut self.now);
        s.f(&mut self.wall);
        s.f(&mut self.media);
    }
}

#[cfg(test)]
mod tests {
    /// A field a newer version added at the end of a device's state keeps its
    /// value when an older snapshot, which lacks it, is loaded, and does not read
    /// into the next chunk.
    #[test]
    fn fields_past_the_end_of_a_chunk_keep_their_values() {
        let mut w = StateIo::writer();
        w.chunk("old", |s| s.f(&mut 7u8));
        w.chunk("next", |s| s.f(&mut 0x55u8));
        let data = w.into_bytes();
        let mut r = StateIo::reader(&data);
        let (mut a, mut b, mut v, mut name) = (0u8, 0x1234u32, vec![1u8, 2], String::from("kept"));
        r.chunk("old", |s| {
            s.f(&mut a);
            s.f(&mut b);
            s.block(&mut v);
            s.f(&mut name);
        });
        let mut next = 0u8;
        r.chunk("next", |s| s.f(&mut next));
        assert_eq!((a, b, v, name.as_str(), next), (7, 0x1234, vec![1, 2], "kept", 0x55));
        assert!(r.error().is_none());
    }

    use super::*;

    #[derive(Default)]
    struct Thing {
        a: u8,
        b: u16,
        c: Vec<u8>,
        d: String,
        e: [u16; 3],
        f: Option<u32>,
        g: bool,
    }
    impl Thing {
        fn state(&mut self, s: &mut StateIo) {
            s.f(&mut self.a);
            s.f(&mut self.b);
            s.f(&mut self.c);
            s.f(&mut self.d);
            s.f(&mut self.e);
            s.f(&mut self.f);
            s.f(&mut self.g);
        }
    }

    #[test]
    fn round_trips() {
        let mut t = Thing { a: 0x5A, b: 0x1234, c: vec![1, 2, 3], d: "hello".into(), e: [9, 8, 7], f: Some(0xDEADBEEF), g: true };
        let mut w = StateIo::writer();
        t.state(&mut w);
        let bytes = w.into_bytes();
        let mut r = StateIo::reader(&bytes);
        let mut u = Thing::default();
        u.state(&mut r);
        assert!(r.error().is_none());
        assert_eq!(r.left(), 0);
        assert_eq!((u.a, u.b, u.c, u.d, u.e, u.f, u.g), (t.a, t.b, t.c.clone(), t.d.clone(), t.e, t.f, t.g));
    }

    #[test]
    fn a_short_state_fails_instead_of_panicking() {
        let mut t = Thing { b: 1, ..Default::default() };
        let mut w = StateIo::writer();
        t.state(&mut w);
        let bytes = w.into_bytes();
        let mut r = StateIo::reader(&bytes[..3]);
        let mut u = Thing::default();
        u.state(&mut r);
        assert!(r.error().is_some());
    }

    #[test]
    fn chunks_can_be_skipped() {
        let mut w = StateIo::writer();
        w.chunk("one", |s| {
            s.f(&mut 1u32);
            s.f(&mut 2u32);
        });
        w.chunk("two", |s| s.f(&mut 3u32));
        let bytes = w.into_bytes();
        let mut r = StateIo::reader(&bytes);
        assert_eq!(r.peek_chunk().unwrap(), ("one".to_string(), 8));
        r.skip_chunk();
        let mut v = 0u32;
        r.chunk("two", |s| s.f(&mut v));
        assert_eq!(v, 3);
        assert_eq!(r.left(), 0);
    }
}

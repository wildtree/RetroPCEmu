//! Removable media as seen by frontends: floppy drives, cassette decks, ...
//!
//! A device exposes slots (`Device::media_slots`); for each slot it describes what fits
//! (`MediaInfo`), reports its state (`MediaStatus`) and accepts transport/drive commands
//! (`MediaCmd`). Frontends build their menus purely from this information.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Floppy,
    Tape,
    /// Sharp Quick Disk (saved back to the file it came from, like a floppy)
    QuickDisk,
    /// A hard disk drive (saved back to its file in the image's own format; a new
    /// one is made in one of the sizes the device lists, `Device::media_blank_sizes`)
    HardDisk,
    Other,
}

#[derive(Clone, Debug)]
pub struct MediaInfo {
    pub kind: MediaKind,
    /// Human-readable name of the slot ("Drive 1", "Data recorder").
    pub label: String,
    /// File extensions accepted (lower case, without dot). The first is the save format.
    pub extensions: Vec<String>,
}

impl Default for MediaInfo {
    fn default() -> Self {
        MediaInfo { kind: MediaKind::Other, label: String::new(), extensions: vec![] }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TapeState {
    #[default]
    Stopped,
    Playing,
    Recording,
}

crate::state_enum!(TapeState {
    TapeState::Stopped,
    TapeState::Playing,
    TapeState::Recording,
});

#[derive(Clone, Debug, Default)]
pub struct TapeStatus {
    pub state: TapeState,
    /// Transport is actually moving (play/record pressed and the machine's motor is on).
    pub moving: bool,
    pub position_s: f64,
    pub length_s: f64,
}

#[derive(Clone, Debug, Default)]
pub struct MediaStatus {
    pub loaded: bool,
    /// File name the media was loaded from.
    pub name: String,
    /// Images inside the file (e.g. several disks in one D88); empty when not applicable.
    pub images: Vec<String>,
    pub current_image: usize,
    /// Contents changed since loading (should be written back).
    pub modified: bool,
    /// The write-protect tab of the current image (a floppy's, a Quick Disk's, the
    /// erase-protect tab of a tape).
    pub write_protected: bool,
    /// Increments on every access (drive LED).
    pub activity: u64,
    pub tape: Option<TapeStatus>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MediaCmd {
    Play,
    Stop,
    Rewind,
    /// Start recording; on an empty slot this creates a blank tape.
    Record,
    /// Choose an image inside a multi-image file.
    SelectImage(usize),
    /// Set or clear the current image's write-protect tab; the controller then
    /// reports it to the software and refuses writes and formats.
    WriteProtect(bool),
    /// The tabs of all the disks of a multi-disk image.
    WriteProtectAll(bool),
    /// Insert a blank (unformatted) medium.
    NewBlank,
    /// Insert a new, empty hard disk of this many megabytes (one of the device's
    /// `media_blank_sizes`).
    NewHardDisk(u32),
}

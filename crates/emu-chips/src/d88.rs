//! D88 floppy image format (the de-facto standard for Japanese PCs), plus raw
//! sector dumps (.2d, .hdm, 1.44MB .img etc.) and FDI images (a raw dump behind a
//! header giving its geometry) converted on load.

#[derive(Clone, Debug)]
pub struct Sector {
    pub c: u8,
    pub h: u8,
    pub r: u8,
    pub n: u8,
    /// 0x00 = MFM (double density), 0x40 = FM (single density)
    pub density: u8,
    pub deleted: bool,
    /// FDC status recorded in the image (0 = OK, 0xB0 = data CRC error, ...)
    pub status: u8,
    /// How long a byte takes, in thousandths of the usual time; 0 = as usual. A copy
    /// protection may have written one sector slower than another, and measures it.
    pub rate: u16,
    pub data: Vec<u8>,
}

impl Sector {
    /// The rate in a D88 sector header. The format has no place for it, so it is ours: of
    /// the five unused bytes, 09h-0Ah "RT" and 0Bh-0Ch the number. (Some files have
    /// rubbish there, hence the mark.)
    fn rate_of(h: &[u8]) -> u16 {
        let rate = rd16(h, 0x0B) as u16;
        if &h[9..11] == b"RT" && (500..=2000).contains(&rate) { rate } else { 0 }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Track {
    pub sectors: Vec<Sector>,
}

#[derive(Clone, Debug)]
pub struct Disk {
    pub name: String,
    /// The drive's write-protect tab: writes and formats are refused. It starts as
    /// the D88 header says (or off), and the user may turn it either way.
    pub write_protect: bool,
    /// The D88 header's write-protect byte (1Ah) as read: written back as it was,
    /// so turning the tab off for a session does not unprotect the file for good.
    pub protect_byte: u8,
    pub media: u8,
    pub tracks: Vec<Track>,
    pub dirty: bool,
    /// a raw image's header (FDI, DIM), written back in front of it by `to_raw`
    pub header: Vec<u8>,
}

pub const MAX_TRACKS: usize = 164;

/// Size of a raw N88-BASIC(86) 2HD disk (also what Greaseweazle's `pc98.n88basic.hd`
/// writes): track 0 of 26 sectors of 128 bytes, 153 tracks of 26 of 256.
const N88_2HD: usize = 26 * 128 + 153 * 26 * 256;

fn rd16(b: &[u8], o: usize) -> usize {
    b[o] as usize | (b[o + 1] as usize) << 8
}
fn rd32(b: &[u8], o: usize) -> usize {
    rd16(b, o) | rd16(b, o + 2) << 16
}

/// The entries of a D88's track table: the first track's offset tells how many there are.
fn table_len(img: &[u8]) -> usize {
    let mut n = MAX_TRACKS;
    for t in 0..MAX_TRACKS {
        let off = rd32(img, 0x20 + t * 4);
        if (0x20..0x20 + MAX_TRACKS * 4).contains(&off) {
            n = n.min((off - 0x20) / 4);
        }
    }
    n
}

/// Whether what should be a D88's track table is one: most of its offsets lead to a
/// track in the file (or are 0, for no track). The size in the header alone is no proof:
/// the boot sector of a raw dump may have a number there that fits as well. (And `img` is
/// all of the file from here on: a D88 whose header tells less than it holds is one too.)
fn has_track_table(img: &[u8]) -> bool {
    let (mut good, mut bad) = (0, 0);
    for off in (0..table_len(img)).map(|t| rd32(img, 0x20 + t * 4)).filter(|off| *off != 0) {
        let track = off >= 0x20 && off + 16 <= img.len() && (rd16(img, off + 4) == 0 || off + 16 + rd16(img, off + 14) <= img.len());
        *if track { &mut good } else { &mut bad } += 1;
    }
    bad == 0 || good > bad
}

impl Disk {
    pub fn blank(media: u8) -> Disk {
        Disk { name: String::new(), write_protect: false, protect_byte: 0, media, tracks: vec![Track::default(); MAX_TRACKS], dirty: false, header: vec![] }
    }

    /// A disk of 80 tracks per side kept at 2t (a 1DD disk: media byte 10h, as
    /// PC6001VX writes it, or anything recorded past cylinder 41).
    pub fn double_track(&self) -> bool {
        self.media == 0x10 || self.tracks.iter().skip(84).any(|t| !t.sectors.is_empty())
    }

    /// Parse every disk in a (possibly multi-disk) D88 file.
    pub fn parse_d88(data: &[u8]) -> Result<Vec<Disk>, String> {
        let mut disks = vec![];
        let mut pos = 0;
        while pos + 0x2B0 <= data.len() {
            let img = &data[pos..];
            let size = rd32(img, 0x1C);
            if size < 0x2A0 || size > img.len() || !has_track_table(img) {
                if disks.is_empty() {
                    return Err("not a D88 image".into());
                }
                break;
            }
            let img = &img[..size];
            let name_end = img[..17].iter().position(|&b| b == 0).unwrap_or(17);
            let name = String::from_utf8_lossy(&img[..name_end]).to_string();
            let mut disk = Disk::blank(img[0x1B]);
            disk.name = name;
            disk.protect_byte = img[0x1A];
            disk.write_protect = img[0x1A] & 0x10 != 0;
            for t in 0..table_len(img) {
                let mut off = rd32(img, 0x20 + t * 4);
                if off == 0 || off >= size {
                    continue;
                }
                let mut track = Track::default();
                let mut remaining = None;
                while off + 16 <= size {
                    let h = &img[off..off + 16];
                    let nsec = rd16(h, 4);
                    let left = *remaining.get_or_insert(nsec);
                    if left == 0 {
                        break;
                    }
                    let len = rd16(h, 0x0E);
                    if off + 16 + len > size {
                        break;
                    }
                    track.sectors.push(Sector {
                        c: h[0],
                        h: h[1],
                        r: h[2],
                        n: h[3],
                        density: h[6],
                        deleted: h[7] != 0,
                        status: h[8],
                        rate: Sector::rate_of(h),
                        data: img[off + 16..off + 16 + len].to_vec(),
                    });
                    off += 16 + len;
                    remaining = Some(left - 1);
                }
                disk.tracks[t] = track;
            }
            disks.push(disk);
            pos += size;
        }
        if disks.is_empty() {
            return Err("not a D88 image".into());
        }
        Ok(disks)
    }

    /// A 1.44MB disk: more on a track than the 2HD disks of 360rpm hold.
    pub fn is_144(&self) -> bool {
        self.media == 0x20 && self.tracks.iter().take(4).any(|t| t.sectors.iter().filter(|s| s.n == 2).count() > 16)
    }

    /// Raw sector dump: guess geometry from the size (PC-88 2D: 40x2x16x256;
    /// MSX 2DD: 80x2x9x512 and 1DD: 80x1x9x512, one side only; N88-BASIC(86) 2HD:
    /// 77x2x26x256 with a single density track 0 of 26x128).
    pub fn parse_raw(data: &[u8]) -> Option<Disk> {
        if data.len() == N88_2HD {
            return Some(Self::n88_2hd(data));
        }
        let (cyl, heads, secs, size, media) = match data.len() {
            327_680 => (40, 2, 16, 256, 0x00),
            655_360 => (80, 2, 16, 256, 0x10),
            1_261_568 => (77, 2, 8, 1024, 0x20),
            1_474_560 => (80, 2, 18, 512, 0x20),
            737_280 => (80, 2, 9, 512, 0x10),
            368_640 => (80, 1, 9, 512, 0x10),
            _ => return None,
        };
        Self::raw_geometry(data, cyl, heads, secs, size, media)
    }

    /// An FDI image (Anex86): a header (FDD type at 4, header size at 8, image
    /// size at 0Ch, sector size at 10h, sectors at 14h, heads at 18h, cylinders at
    /// 1Ch, little-endian 32-bit words) and a raw dump.
    pub fn parse_fdi(data: &[u8]) -> Option<Disk> {
        if data.len() < 0x20 || rd32(data, 0) != 0 {
            return None;
        }
        let (hdr, len) = (rd32(data, 8), rd32(data, 0x0C));
        let (size, secs, heads, cyl) = (rd32(data, 0x10), rd32(data, 0x14), rd32(data, 0x18), rd32(data, 0x1C));
        if hdr < 0x20 || hdr + len != data.len() || ![128, 256, 512, 1024].contains(&size) || !(1..=2).contains(&heads) || cyl == 0 || cyl > 84 || secs == 0 || secs > 64 || cyl * heads * secs * size != len {
            return None;
        }
        // FDD type 10h / 30h / 90h: 2HD; otherwise 2DD
        let media = if rd32(data, 4) & 0x30 == 0x10 || rd32(data, 4) & 0xF0 == 0x90 || rd32(data, 4) & 0xF0 == 0x30 { 0x20 } else { 0x10 };
        let mut d = Self::raw_geometry(&data[hdr..], cyl, heads, secs, size, media)?;
        d.header = data[..hdr].to_vec();
        Some(d)
    }

    /// A DIM image: byte 0 the media (0 2HD 77x2x8x1024, 1 2HS 80x2x9x1024, 2 2HC
    /// 80x2x15x512, 3 2HDE 80x2x9x1024, 9 2HQ 80x2x18x512), bytes 1-AAh 1 for each
    /// track whose sectors follow the header, "DIFC HEADER" at ABh. A track that is
    /// not in the image stays without sectors (and is not written back).
    pub fn parse_dim(data: &[u8]) -> Option<Disk> {
        if data.len() < 0x100 || &data[0xAB..0xB6] != b"DIFC HEADER" {
            return None;
        }
        let (cyl, secs, size, first) = match data[0] {
            0 => (77, 8, 1024, 1),
            1 | 3 => (80, 9, 1024, 1),
            2 => (80, 15, 512, 1),
            9 => (80, 18, 512, 1),
            _ => return None,
        };
        let n = if size == 1024 { 3 } else { 2 };
        let mut disk = Disk::blank(0x20);
        let mut off = 0x100;
        for t in 0..cyl * 2 {
            if data[1 + t] == 0 {
                continue;
            }
            if off + secs * size > data.len() {
                return None;
            }
            let track = &mut disk.tracks[t];
            for r in 0..secs {
                track.sectors.push(Sector {
                    c: (t / 2) as u8,
                    h: (t % 2) as u8,
                    r: (first + r) as u8,
                    n,
                    density: 0,
                    deleted: false,
                    status: 0,
                    rate: 0,
                    data: data[off..off + size].to_vec(),
                });
                off += size;
            }
        }
        disk.header = data[..0x100].to_vec();
        Some(disk)
    }

    fn n88_2hd(data: &[u8]) -> Disk {
        let mut disk = Disk::blank(0x20);
        let mut rest = data;
        for t in 0..77 * 2 {
            let (n, density) = if t == 0 { (0, 0x40) } else { (1, 0) };
            for r in 1..=26 {
                let (sector, tail) = rest.split_at(128 << n);
                rest = tail;
                disk.tracks[t].sectors.push(Sector { c: (t / 2) as u8, h: (t % 2) as u8, r, n, density, deleted: false, status: 0, rate: 0, data: sector.to_vec() });
            }
        }
        disk
    }

    fn raw_geometry(data: &[u8], cyl: usize, heads: usize, secs: usize, size: usize, media: u8) -> Option<Disk> {
        let n = match size {
            128 => 0,
            256 => 1,
            512 => 2,
            _ => 3,
        };
        let mut disk = Disk::blank(media);
        let mut off = 0;
        for c in 0..cyl {
            for h in 0..heads {
                let t = &mut disk.tracks[c * 2 + h];
                for r in 1..=secs {
                    t.sectors.push(Sector {
                        c: c as u8,
                        h: h as u8,
                        r: r as u8,
                        n,
                        density: 0,
                        deleted: false,
                        status: 0,
                        rate: 0,
                        data: data[off..off + size].to_vec(),
                    });
                    off += size;
                }
            }
        }
        Some(disk)
    }

    pub fn load(data: &[u8]) -> Result<Vec<Disk>, String> {
        match Disk::parse_d88(data) {
            Ok(d) => Ok(d),
            Err(e) => Disk::parse_fdi(data).or_else(|| Disk::parse_dim(data)).or_else(|| Disk::parse_raw(data)).map(|d| vec![d]).ok_or(e),
        }
    }

    /// Plain sector dump (tracks in order, sectors sorted by R) for raw-format images.
    pub fn to_raw(&self) -> Vec<u8> {
        let mut out = self.header.clone();
        for t in &self.tracks {
            let mut secs: Vec<&Sector> = t.sectors.iter().collect();
            secs.sort_by_key(|s| s.r);
            for s in secs {
                out.extend_from_slice(&s.data);
            }
        }
        out
    }

    pub fn to_d88(&self) -> Vec<u8> {
        let mut out = vec![0u8; 0x20 + MAX_TRACKS * 4];
        let nb = self.name.as_bytes();
        out[..nb.len().min(16)].copy_from_slice(&nb[..nb.len().min(16)]);
        out[0x1A] = self.protect_byte;
        out[0x1B] = self.media;
        for (t, track) in self.tracks.iter().enumerate() {
            if track.sectors.is_empty() {
                continue;
            }
            let off = out.len() as u32;
            out[0x20 + t * 4..0x24 + t * 4].copy_from_slice(&off.to_le_bytes());
            for s in &track.sectors {
                let mut h = [0u8; 16];
                h[0] = s.c;
                h[1] = s.h;
                h[2] = s.r;
                h[3] = s.n;
                h[4..6].copy_from_slice(&(track.sectors.len() as u16).to_le_bytes());
                h[6] = s.density;
                h[7] = if s.deleted { 0x10 } else { 0 };
                h[8] = s.status;
                if s.rate != 0 {
                    h[9..11].copy_from_slice(b"RT");
                    h[0x0B..0x0D].copy_from_slice(&s.rate.to_le_bytes());
                }
                h[0x0E..0x10].copy_from_slice(&(s.data.len() as u16).to_le_bytes());
                out.extend_from_slice(&h);
                out.extend_from_slice(&s.data);
            }
        }
        let size = out.len() as u32;
        out[0x1C..0x20].copy_from_slice(&size.to_le_bytes());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-sector D88 (track 0, R = 1, 256 bytes of 5Ah) with the given 1Ah byte.
    fn d88(protect: u8) -> Vec<u8> {
        let mut d = Disk::blank(0x00);
        d.protect_byte = protect;
        d.tracks[0].sectors.push(Sector { c: 0, h: 0, r: 1, n: 1, density: 0, deleted: false, status: 0, rate: 0, data: vec![0x5A; 256] });
        d.to_d88()
    }

    #[test]
    fn the_header_flag_is_the_initial_write_protect() {
        let on = Disk::parse_d88(&d88(0x10)).unwrap();
        assert!(on[0].write_protect, "1Ah = 10h: protected");
        let off = Disk::parse_d88(&d88(0x00)).unwrap();
        assert!(!off[0].write_protect, "1Ah = 00h: writable");
        // raw dumps and FDI images have no flag: they start writable
        let raw = Disk::load(&vec![0xE5; 327_680]).unwrap();
        assert!(!raw[0].write_protect);
    }

    #[test]
    fn a_raw_n88_basic_2hd_disk_has_an_fm_track_0() {
        let mut raw = vec![0u8; 1_021_696];
        raw[127] = 1; // C 0 H 0 R 1
        raw[26 * 128] = 2; // C 0 H 1 R 1
        raw[1_021_695] = 3; // C 76 H 1 R 26
        let d = &Disk::load(&raw).unwrap()[0];
        assert_eq!(d.media, 0x20);
        let id = |t: usize, i: usize| { let s = &d.tracks[t].sectors[i]; (s.c, s.h, s.r, s.n, s.density, s.data.len()) };
        assert_eq!((id(0, 0), id(1, 0), id(153, 25)), ((0, 0, 1, 0, 0x40, 128), (0, 1, 1, 1, 0, 256), (76, 1, 26, 1, 0, 256)));
        assert_eq!((d.tracks[0].sectors[0].data[127], d.tracks[1].sectors[0].data[0], d.tracks[153].sectors[25].data[255]), (1, 2, 3));
        assert!((0..154).all(|t| d.tracks[t].sectors.len() == 26) && d.tracks[154].sectors.is_empty());
        assert!(d.to_raw() == raw);
    }

    /// A boot sector may have a number where a D88 has its size.
    #[test]
    fn a_sectors_rate_is_kept_in_the_header() {
        let mut d = Disk::blank(0x20);
        for (r, rate) in [(1, 1053), (2, 0), (3, 950)] {
            d.tracks[2].sectors.push(Sector { c: 1, h: 0, r, n: 1, density: 0, deleted: false, status: 0, rate, data: vec![r; 256] });
        }
        let img = d.to_d88();
        let rates = |img: &[u8]| Disk::parse_d88(img).unwrap()[0].tracks[2].sectors.iter().map(|s| s.rate).collect::<Vec<_>>();
        assert_eq!(rates(&img), [1053, 0, 950]);
        // rubbish in the unused bytes is no rate
        let mut odd = img.clone();
        odd[0x2B0 + 9..0x2B0 + 14].fill(0xFF);
        assert_eq!(rates(&odd), [0, 0, 950]);
    }

    #[test]
    fn a_raw_dump_is_not_a_d88_by_its_size_field_alone() {
        let mut raw = vec![0xE5u8; 1_261_568];
        // code and text as on a game's disk, and 720896 at 1Ch
        for (i, b) in raw[..0x400].iter_mut().enumerate() {
            *b = (i * 37 % 251) as u8;
        }
        raw[0x1C..0x20].copy_from_slice(&[0, 0, 0x0B, 0]);
        // some of the "offsets" do lead into the image
        raw[0x20..0x28].copy_from_slice(&[3, 1, 2, 0, 0, 6, 0, 0]);
        assert!(Disk::parse_d88(&raw).is_err());
        let d = &Disk::load(&raw).unwrap()[0];
        assert_eq!((d.media, d.tracks[0].sectors.len(), d.tracks[0].sectors[0].data.len()), (0x20, 8, 1024));
        assert!(d.to_raw() == raw);
        // a D88 with a track cut off at the end, or with none at all, still is one
        let mut two = Disk::blank(0x20);
        for t in 0..2 {
            two.tracks[t].sectors.push(Sector { c: 0, h: t as u8, r: 1, n: 1, density: 0, deleted: false, status: 0, rate: 0, data: vec![1; 256] });
        }
        two.tracks[2] = two.tracks[0].clone();
        let mut cut = two.to_d88();
        cut.truncate(cut.len() - 100);
        let n = cut.len() as u32;
        cut[0x1C..0x20].copy_from_slice(&n.to_le_bytes());
        assert_eq!(Disk::parse_d88(&cut).unwrap()[0].tracks.iter().filter(|t| !t.sectors.is_empty()).count(), 2);
        assert!(Disk::parse_d88(&Disk::blank(0).to_d88()).is_ok());
        // and one whose header tells less than half of its size
        let mut long = Disk::blank(0);
        for t in 0..80 {
            long.tracks[t] = two.tracks[0].clone();
        }
        let mut long = long.to_d88();
        let n = long.len() as u32 * 2 / 5;
        long[0x1C..0x20].copy_from_slice(&n.to_le_bytes());
        assert!(Disk::parse_d88(&long).is_ok());
    }

    /// The tab is the session's: the file keeps its own flag when saved.
    #[test]
    fn turning_the_tab_keeps_the_header_flag() {
        let mut d = Disk::parse_d88(&d88(0x10)).unwrap().remove(0);
        d.write_protect = false;
        assert_eq!(d.to_d88()[0x1A], 0x10);
        let mut d = Disk::parse_d88(&d88(0x00)).unwrap().remove(0);
        d.write_protect = true;
        assert_eq!(d.to_d88()[0x1A], 0x00);
        // in a file of several disks, each keeps its own
        let mut two = d88(0x10);
        two.extend(d88(0x00));
        let disks = Disk::parse_d88(&two).unwrap();
        assert_eq!(disks.iter().map(|d| d.write_protect).collect::<Vec<_>>(), [true, false]);
        let out: Vec<u8> = disks.iter().flat_map(|d| d.to_d88()).collect();
        assert_eq!(out, two);
    }
}

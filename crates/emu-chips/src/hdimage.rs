//! Hard disk images: the formats PC-98 and X68000 emulators use, read into one flat
//! array of sectors and written back in the format they came in.
//!
//! Formats (all little-endian):
//!   HDI  Anex86: a 32-byte header (0, type, header size, data size, sector size,
//!        sectors, heads, cylinders), the sectors from `header size` on
//!   NHD  T98-Next: "T98HDDIMAGE.R0\0", a comment, then at 110h the header size,
//!        cylinders (32 bits), heads, sectors, sector size (16 bits each)
//!   THD  T98: the cylinder count (16 bits) in a 256-byte header; 8 heads, 33
//!        sectors of 256 bytes
//!   raw  the sectors alone ("ベタ"): the geometry is guessed from the size, or given
//!        by the caller
//!
//! Sector numbers are linear (LBA): (cylinder * heads + head) * sectors + sector.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HdFormat {
    Raw,
    Hdi,
    Nhd,
    Thd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    pub cylinders: u32,
    pub heads: u32,
    pub sectors: u32,
    pub sector_size: u32,
}

impl Geometry {
    pub const fn new(cylinders: u32, heads: u32, sectors: u32, sector_size: u32) -> Self {
        Geometry { cylinders, heads, sectors, sector_size }
    }
    pub fn total_sectors(&self) -> u32 {
        self.cylinders * self.heads * self.sectors
    }
    pub fn bytes(&self) -> usize {
        self.total_sectors() as usize * self.sector_size as usize
    }
}

/// A new disk a host offers to make: its menu size (MB), shape and file format.
#[derive(Clone, Copy, Debug)]
pub struct BlankSpec {
    pub mb: u32,
    pub geometry: Geometry,
    pub format: HdFormat,
}

pub struct HardDisk {
    pub format: HdFormat,
    pub geometry: Geometry,
    /// the file's header, kept as it was (empty for raw images)
    header: Vec<u8>,
    /// the sectors
    pub data: Vec<u8>,
    pub dirty: bool,
    pub write_protect: bool,
}

fn le16(d: &[u8], o: usize) -> u32 {
    d.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as u32).unwrap_or(0)
}
fn le32(d: &[u8], o: usize) -> u32 {
    d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0)
}

const NHD_SIG: &[u8] = b"T98HDDIMAGE.R0\0";

impl HardDisk {
    /// Read an image. `name` (its file name) picks the format by extension; NHD is
    /// also known by its signature. `raw_guess` gives a raw image its geometry from
    /// its size (None: not a size this host knows).
    pub fn load(data: &[u8], name: &str, raw_guess: &dyn Fn(usize) -> Option<Geometry>) -> Result<HardDisk, String> {
        let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
        let (format, geometry, hsize) = if data.starts_with(NHD_SIG) {
            let g = Geometry::new(le32(data, 0x114), le16(data, 0x118), le16(data, 0x11A), le16(data, 0x11C));
            (HdFormat::Nhd, g, le32(data, 0x110) as usize)
        } else if ext == "hdi" {
            let g = Geometry::new(le32(data, 28), le32(data, 24), le32(data, 20), le32(data, 16));
            (HdFormat::Hdi, g, le32(data, 8) as usize)
        } else if ext == "thd" {
            (HdFormat::Thd, Geometry::new(le16(data, 0), 8, 33, 256), 256)
        } else if data.starts_with(b"VHD") {
            return Err("Virtual98 VHD images are not supported".into());
        } else {
            let g = raw_guess(data.len()).ok_or_else(|| format!("{} bytes: not the size of a hard disk this machine knows", data.len()))?;
            (HdFormat::Raw, g, 0)
        };
        let g = geometry;
        if g.cylinders == 0 || g.heads == 0 || g.sectors == 0 || !matches!(g.sector_size, 128 | 256 | 512 | 1024 | 2048) {
            return Err(format!("not a hard disk image (geometry {}x{}x{}, {} bytes a sector)", g.cylinders, g.heads, g.sectors, g.sector_size));
        }
        if hsize > data.len() {
            return Err("the image is shorter than its header".into());
        }
        // the sectors the geometry promises; a short file is filled up with zeros
        let mut body = data[hsize..].to_vec();
        if body.len() > g.bytes() {
            body.truncate(g.bytes());
        }
        if body.len() < g.bytes() {
            body.resize(g.bytes(), 0);
        }
        Ok(HardDisk { format, geometry: g, header: data[..hsize].to_vec(), data: body, dirty: false, write_protect: false })
    }

    /// A new, empty disk (every byte zero, as an unformatted drive reads).
    pub fn blank(spec: &BlankSpec) -> HardDisk {
        let g = spec.geometry;
        let header = match spec.format {
            HdFormat::Raw => vec![],
            HdFormat::Hdi => {
                let mut h = vec![0u8; 4096];
                let words = [0, 0, 4096, g.bytes() as u32, g.sector_size, g.sectors, g.heads, g.cylinders];
                for (i, w) in words.iter().enumerate() {
                    h[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
                }
                h
            }
            HdFormat::Nhd => {
                let mut h = vec![0u8; 512];
                h[..NHD_SIG.len()].copy_from_slice(NHD_SIG);
                h[0x110..0x114].copy_from_slice(&512u32.to_le_bytes());
                h[0x114..0x118].copy_from_slice(&g.cylinders.to_le_bytes());
                h[0x118..0x11A].copy_from_slice(&(g.heads as u16).to_le_bytes());
                h[0x11A..0x11C].copy_from_slice(&(g.sectors as u16).to_le_bytes());
                h[0x11C..0x11E].copy_from_slice(&(g.sector_size as u16).to_le_bytes());
                h
            }
            HdFormat::Thd => {
                let mut h = vec![0u8; 256];
                h[0..2].copy_from_slice(&(g.cylinders as u16).to_le_bytes());
                h
            }
        };
        HardDisk { format: spec.format, geometry: g, header, data: vec![0; g.bytes()], dirty: true, write_protect: false }
    }

    /// The file: its header as read, then the sectors.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(self.header.len() + self.data.len());
        v.extend_from_slice(&self.header);
        v.extend_from_slice(&self.data);
        v
    }

    pub fn total_sectors(&self) -> u32 {
        (self.data.len() / self.geometry.sector_size as usize) as u32
    }

    /// Sector `lba`, or None past the end.
    pub fn sector(&self, lba: u32) -> Option<&[u8]> {
        let n = self.geometry.sector_size as usize;
        let o = lba as usize * n;
        self.data.get(o..o + n)
    }

    /// Write sector `lba` (bytes beyond `v` are zero). False past the end.
    pub fn write_sector(&mut self, lba: u32, v: &[u8]) -> bool {
        let n = self.geometry.sector_size as usize;
        let o = lba as usize * n;
        let Some(s) = self.data.get_mut(o..o + n) else { return false };
        let k = v.len().min(n);
        s[..k].copy_from_slice(&v[..k]);
        s[k..].fill(0);
        self.dirty = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const G: Geometry = Geometry::new(10, 2, 33, 256);

    #[test]
    fn every_format_reads_back_what_it_wrote() {
        for format in [HdFormat::Raw, HdFormat::Hdi, HdFormat::Nhd, HdFormat::Thd] {
            let g = if format == HdFormat::Thd { Geometry::new(10, 8, 33, 256) } else { G };
            let mut d = HardDisk::blank(&BlankSpec { mb: 0, geometry: g, format });
            assert!(d.write_sector(5, &[1, 2, 3]));
            let name = match format {
                HdFormat::Raw => "a.img",
                HdFormat::Hdi => "a.hdi",
                HdFormat::Nhd => "a.nhd",
                HdFormat::Thd => "a.thd",
            };
            let bytes = d.to_bytes();
            let e = HardDisk::load(&bytes, name, &|n| (n == G.bytes()).then_some(G)).unwrap();
            assert_eq!(e.format, format);
            assert_eq!(e.geometry, g);
            assert_eq!(&e.sector(5).unwrap()[..4], &[1, 2, 3, 0]);
            assert_eq!(e.to_bytes(), bytes);
        }
    }

    #[test]
    fn a_raw_image_of_an_unknown_size_is_refused() {
        assert!(HardDisk::load(&[0; 1000], "x.img", &|_| None).is_err());
    }
}

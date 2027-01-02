//! DDS texture reader: header parsing, surface layout and (optionally) CPU decoding.
//!
//! Zero-copy: [`Dds`] borrows the file bytes and [`Dds::surface`] returns slices into them.

#[cfg(feature = "decode")]
mod decode;
#[cfg(feature = "decode")]
pub use decode::decode_surface;

use thiserror::Error;

pub type Result<T> = std::result::Result<T, DdsError>;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum DdsError {
    #[error("file too short: need {needed} bytes, have {have}")]
    Truncated { needed: u64, have: usize },
    #[error("bad magic (not a DDS file)")]
    BadMagic,
    #[error("bad header: {0}")]
    BadHeader(&'static str),
    #[error("unsupported format: {0}")]
    Unsupported(String),
    #[error("face {face} / mip {mip} out of range")]
    OutOfRange { face: u32, mip: u32 },
}

/// Pixel format of a DDS surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Format {
    Bc1,
    /// DXT3
    Bc2,
    /// DXT5
    Bc3,
    /// ATI1 / BC4U
    Bc4,
    /// ATI2 / BC5U
    Bc5,
    Bc6hUf16,
    Bc6hSf16,
    Bc7,
    /// Bytes in memory: R, G, B, A.
    Rgba8,
    /// Bytes in memory: B, G, R, A.
    Bgra8,
    /// R, G, B, unused.
    Rgbx8,
    /// B, G, R, unused.
    Bgrx8,
    /// Bytes in memory: R, G, B.
    Rgb8,
    /// Bytes in memory: B, G, R.
    Bgr8,
    /// Single 8-bit luminance.
    L8,
    /// Single 8-bit alpha.
    A8,
    /// Single 8-bit red (DXGI R8_UNORM).
    R8,
}

impl Format {
    /// Block dimension in pixels (4 for BCn, 1 otherwise).
    pub fn block_dim(self) -> u32 {
        if self.is_compressed() { 4 } else { 1 }
    }

    pub fn is_compressed(self) -> bool {
        matches!(
            self,
            Format::Bc1
                | Format::Bc2
                | Format::Bc3
                | Format::Bc4
                | Format::Bc5
                | Format::Bc6hUf16
                | Format::Bc6hSf16
                | Format::Bc7
        )
    }

    /// Bytes per block (compressed) or per pixel (uncompressed).
    pub fn block_bytes(self) -> u32 {
        match self {
            Format::Bc1 | Format::Bc4 => 8,
            Format::Bc2
            | Format::Bc3
            | Format::Bc5
            | Format::Bc6hUf16
            | Format::Bc6hSf16
            | Format::Bc7 => 16,
            Format::Rgba8 | Format::Bgra8 | Format::Rgbx8 | Format::Bgrx8 => 4,
            Format::Rgb8 | Format::Bgr8 => 3,
            Format::L8 | Format::A8 | Format::R8 => 1,
        }
    }

    /// Size in bytes of one mip level of the given pixel dimensions.
    pub fn surface_size(self, width: u32, height: u32) -> u64 {
        let bd = self.block_dim();
        let bw = u64::from(width.div_ceil(bd).max(1));
        let bh = u64::from(height.div_ceil(bd).max(1));
        bw * bh * u64::from(self.block_bytes())
    }
}

const MAGIC: &[u8; 4] = b"DDS ";
const HEADER_SIZE: usize = 124;
const DX10_SIZE: usize = 20;
const MAX_DIM: u32 = 1 << 15;
const MAX_MIPS: u32 = 32;

const DDSD_MIPMAPCOUNT: u32 = 0x20000;
const DDPF_ALPHAPIXELS: u32 = 0x1;
const DDPF_ALPHA: u32 = 0x2;
const DDPF_FOURCC: u32 = 0x4;
const DDPF_RGB: u32 = 0x40;
const DDPF_LUMINANCE: u32 = 0x20000;
const DDSCAPS2_CUBEMAP: u32 = 0x200;
const DDSCAPS2_FACES: u32 = 0xFC00;
const DDSCAPS2_VOLUME: u32 = 0x200000;
const DX10_MISC_CUBE: u32 = 0x4;

fn u32_at(d: &[u8], off: usize) -> u32 {
    d.get(off..off + 4)
        .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// A parsed DDS file borrowing its bytes.
#[derive(Debug, Clone)]
pub struct Dds<'a> {
    format: Format,
    srgb: bool,
    width: u32,
    height: u32,
    depth: u32,
    mips: u32,
    faces: u32,
    cubemap: bool,
    /// `(offset, len)` into `data`, indexed `face * mips + mip`.
    surfaces: Vec<(usize, usize)>,
    data: &'a [u8],
}

impl<'a> Dds<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Dds<'a>> {
        if data.len() < 4 + HEADER_SIZE {
            if data.len() >= 4 && &data[..4] != MAGIC {
                return Err(DdsError::BadMagic);
            }
            return Err(DdsError::Truncated {
                needed: (4 + HEADER_SIZE) as u64,
                have: data.len(),
            });
        }
        if &data[..4] != MAGIC {
            return Err(DdsError::BadMagic);
        }
        if u32_at(data, 4) != HEADER_SIZE as u32 {
            return Err(DdsError::BadHeader("header size != 124"));
        }
        let flags = u32_at(data, 8);
        let height = u32_at(data, 12);
        let width = u32_at(data, 16);
        let mut mips = u32_at(data, 28);
        if width == 0 || height == 0 || width > MAX_DIM || height > MAX_DIM {
            return Err(DdsError::BadHeader("invalid dimensions"));
        }
        if flags & DDSD_MIPMAPCOUNT == 0 || mips == 0 {
            mips = 1;
        }
        if mips > MAX_MIPS {
            return Err(DdsError::BadHeader("too many mips"));
        }
        let caps2 = u32_at(data, 112);
        let mut volume = caps2 & DDSCAPS2_VOLUME != 0;
        if u32_at(data, 76) != 32 {
            return Err(DdsError::BadHeader("pixel format size != 32"));
        }
        let pf_flags = u32_at(data, 80);
        let fourcc = &data[84..88];
        let bpp = u32_at(data, 88);
        let masks = [
            u32_at(data, 92),
            u32_at(data, 96),
            u32_at(data, 100),
            u32_at(data, 104),
        ];

        let mut data_off = 4 + HEADER_SIZE;
        let mut array_size = 1u32;
        let mut cubemap = caps2 & DDSCAPS2_CUBEMAP != 0;
        let mut legacy_faces = true;
        let (format, srgb);
        if pf_flags & DDPF_FOURCC != 0 && fourcc == b"DX10" {
            if data.len() < data_off + DX10_SIZE {
                return Err(DdsError::Truncated {
                    needed: (data_off + DX10_SIZE) as u64,
                    have: data.len(),
                });
            }
            let dxgi = u32_at(data, data_off);
            let dim = u32_at(data, data_off + 4);
            let misc = u32_at(data, data_off + 8);
            array_size = u32_at(data, data_off + 12);
            volume |= dim == 4;
            if array_size == 0 {
                return Err(DdsError::BadHeader("array size 0"));
            }
            cubemap = misc & DX10_MISC_CUBE != 0;
            legacy_faces = false;
            (format, srgb) = format_from_dxgi(dxgi)?;
            data_off += DX10_SIZE;
        } else if pf_flags & DDPF_FOURCC != 0 {
            (format, srgb) = (format_from_fourcc(fourcc)?, false);
        } else {
            (format, srgb) = (format_from_masks(pf_flags, bpp, masks)?, false);
        }

        let depth = if volume {
            u32_at(data, 24).clamp(1, MAX_DIM)
        } else {
            1
        };
        if volume {
            cubemap = false;
            array_size = 1;
        }
        let faces = if cubemap {
            let per = if legacy_faces {
                match (caps2 & DDSCAPS2_FACES).count_ones() {
                    0 => 6,
                    n => n,
                }
            } else {
                6
            };
            per.checked_mul(array_size)
                .ok_or(DdsError::BadHeader("face count overflow"))?
        } else {
            array_size
        };

        let count = u64::from(faces) * u64::from(mips);
        let body = (data.len() - data_off) as u64;
        if count > body {
            return Err(DdsError::Truncated {
                needed: data_off as u64 + count,
                have: data.len(),
            });
        }
        let mut surfaces = Vec::with_capacity(count as usize);
        let mut off = data_off as u64;
        for _ in 0..faces {
            for m in 0..mips {
                let w = (width >> m).max(1);
                let h = (height >> m).max(1);
                let sz = format.surface_size(w, h) * u64::from((depth >> m).max(1));
                let end = off + sz;
                if end > data.len() as u64 {
                    return Err(DdsError::Truncated {
                        needed: end,
                        have: data.len(),
                    });
                }
                surfaces.push((off as usize, sz as usize));
                off = end;
            }
        }
        Ok(Dds {
            format,
            srgb,
            width,
            height,
            depth,
            mips,
            faces,
            cubemap,
            surfaces,
            data,
        })
    }

    pub fn format(&self) -> Format {
        self.format
    }
    /// True when the DX10 header names an `_SRGB` format.
    pub fn is_srgb(&self) -> bool {
        self.srgb
    }
    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
    /// Depth in slices (1 unless this is a volume texture). For volumes, a surface holds
    /// all slices of that mip back to back.
    pub fn depth(&self) -> u32 {
        self.depth
    }
    pub fn mips(&self) -> u32 {
        self.mips
    }
    /// Number of faces/slices: 1 for a plain 2D texture, 6 for a cubemap, times array size.
    ///
    /// Note: a legacy (non-DX10) cubemap with only some `DDSCAPS2_*` face flags set reports
    /// the number of flagged faces; face indices then map to the present faces in
    /// +X, -X, +Y, -Y, +Z, -Z order, not to fixed face identities.
    pub fn faces(&self) -> u32 {
        self.faces
    }
    pub fn is_cubemap(&self) -> bool {
        self.cubemap
    }
    /// Depth (slice count) of a mip level; 1 for non-volume textures.
    pub fn mip_depth(&self, mip: u32) -> u32 {
        (self.depth >> mip.min(31)).max(1)
    }
    /// Pixel dimensions of a mip level.
    pub fn mip_dims(&self, mip: u32) -> (u32, u32) {
        let s = mip.min(31);
        ((self.width >> s).max(1), (self.height >> s).max(1))
    }
    /// Raw bytes of one surface (zero-copy).
    pub fn surface(&self, face: u32, mip: u32) -> Result<&'a [u8]> {
        if face >= self.faces || mip >= self.mips {
            return Err(DdsError::OutOfRange { face, mip });
        }
        let idx = u64::from(face) * u64::from(self.mips) + u64::from(mip);
        let (off, len) = usize::try_from(idx)
            .ok()
            .and_then(|i| self.surfaces.get(i).copied())
            .ok_or(DdsError::OutOfRange { face, mip })?;
        self.data
            .get(off..off + len)
            .ok_or(DdsError::OutOfRange { face, mip })
    }
}

fn format_from_fourcc(cc: &[u8]) -> Result<Format> {
    Ok(match cc {
        b"DXT1" => Format::Bc1,
        b"DXT3" => Format::Bc2,
        b"DXT5" => Format::Bc3,
        b"ATI1" | b"BC4U" => Format::Bc4,
        b"ATI2" | b"BC5U" => Format::Bc5,
        _ => {
            return Err(DdsError::Unsupported(format!(
                "fourcc {:?}",
                String::from_utf8_lossy(cc)
            )));
        }
    })
}

fn format_from_dxgi(d: u32) -> Result<(Format, bool)> {
    Ok(match d {
        70 | 71 => (Format::Bc1, false),
        72 => (Format::Bc1, true),
        73 | 74 => (Format::Bc2, false),
        75 => (Format::Bc2, true),
        76 | 77 => (Format::Bc3, false),
        78 => (Format::Bc3, true),
        79 | 80 => (Format::Bc4, false),
        81 => return Err(DdsError::Unsupported("BC4_SNORM".into())),
        82 | 83 => (Format::Bc5, false),
        84 => return Err(DdsError::Unsupported("BC5_SNORM".into())),
        94 | 95 => (Format::Bc6hUf16, false),
        96 => (Format::Bc6hSf16, false),
        97 | 98 => (Format::Bc7, false),
        99 => (Format::Bc7, true),
        27 | 28 => (Format::Rgba8, false),
        29 => (Format::Rgba8, true),
        87 | 90 => (Format::Bgra8, false),
        91 => (Format::Bgra8, true),
        88 | 92 => (Format::Bgrx8, false),
        93 => (Format::Bgrx8, true),
        61 => (Format::R8, false),
        65 => (Format::A8, false),
        n => return Err(DdsError::Unsupported(format!("DXGI format {n}"))),
    })
}

fn format_from_masks(flags: u32, bpp: u32, m: [u32; 4]) -> Result<Format> {
    let [r, g, b, a] = m;
    let has_a = flags & DDPF_ALPHAPIXELS != 0 && a != 0;
    let unsupported = || {
        DdsError::Unsupported(format!(
            "pixel format flags {flags:#x} bpp {bpp} masks {m:x?}"
        ))
    };
    if flags & DDPF_RGB != 0 {
        return match (bpp, r, g, b) {
            (32, 0xff, 0xff00, 0xff0000) if has_a && a == 0xff00_0000 => Ok(Format::Rgba8),
            (32, 0xff, 0xff00, 0xff0000) if !has_a => Ok(Format::Rgbx8),
            (32, 0xff0000, 0xff00, 0xff) if has_a && a == 0xff00_0000 => Ok(Format::Bgra8),
            (32, 0xff0000, 0xff00, 0xff) if !has_a => Ok(Format::Bgrx8),
            (24, 0xff, 0xff00, 0xff0000) => Ok(Format::Rgb8),
            (24, 0xff0000, 0xff00, 0xff) => Ok(Format::Bgr8),
            _ => Err(unsupported()),
        };
    }
    if flags & DDPF_LUMINANCE != 0 && bpp == 8 && flags & DDPF_ALPHAPIXELS == 0 {
        return Ok(Format::L8);
    }
    if flags & DDPF_ALPHA != 0 && bpp == 8 {
        return Ok(Format::A8);
    }
    Err(unsupported())
}

#[cfg(test)]
mod tests;

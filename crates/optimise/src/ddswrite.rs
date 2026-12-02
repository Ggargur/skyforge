//! Minimal DDS writer: BC1, BC7 and two uncompressed 32-bit layouts.

use sky_dds::Format;

/// Pixel formats the writer can emit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutFormat {
    Bc1,
    Bc7,
    Bgra8,
    Bgrx8,
}

impl OutFormat {
    /// The `sky_dds` format this maps to when parsed back.
    pub fn as_dds(self) -> Format {
        match self {
            OutFormat::Bc1 => Format::Bc1,
            OutFormat::Bc7 => Format::Bc7,
            OutFormat::Bgra8 => Format::Bgra8,
            OutFormat::Bgrx8 => Format::Bgrx8,
        }
    }

    fn dxgi(self, srgb: bool) -> u32 {
        match (self, srgb) {
            (OutFormat::Bc1, false) => 71,
            (OutFormat::Bc1, true) => 72,
            (OutFormat::Bc7, false) => 98,
            (OutFormat::Bc7, true) => 99,
            (OutFormat::Bgra8, false) => 87,
            (OutFormat::Bgra8, true) => 91,
            (OutFormat::Bgrx8, false) => 88,
            (OutFormat::Bgrx8, true) => 93,
        }
    }
}

/// A texture to serialise. `surfaces` is face-major, then mip (`face * mips + mip`).
pub struct DdsImage<'a> {
    pub format: OutFormat,
    pub srgb: bool,
    pub width: u32,
    pub height: u32,
    pub mips: u32,
    pub cubemap: bool,
    pub surfaces: &'a [Vec<u8>],
}

fn put(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

impl DdsImage<'_> {
    /// Serialise. Non-sRGB BC1 gets a legacy `DXT1` header; everything else a DX10 header.
    pub fn to_bytes(&self) -> Vec<u8> {
        let legacy = self.format == OutFormat::Bc1 && !self.srgb;
        let mips = self.mips.max(1);
        let mut flags = 0x1 | 0x2 | 0x4 | 0x1000 | 0x8_0000;
        if mips > 1 {
            flags |= 0x2_0000;
        }
        let mut caps = 0x1000;
        if mips > 1 || self.cubemap {
            caps |= 0x8;
        }
        if mips > 1 {
            caps |= 0x40_0000;
        }
        let caps2 = if self.cubemap { 0x200 | 0xFC00 } else { 0 };
        let linear = self.surfaces.first().map_or(0, Vec::len) as u32;
        let total: usize = self.surfaces.iter().map(Vec::len).sum();
        let mut out = Vec::with_capacity(148 + total);
        out.extend_from_slice(b"DDS ");
        put(&mut out, 124);
        put(&mut out, flags);
        put(&mut out, self.height);
        put(&mut out, self.width);
        put(&mut out, linear);
        put(&mut out, 0);
        put(&mut out, mips);
        for _ in 0..11 {
            put(&mut out, 0);
        }
        put(&mut out, 32);
        put(&mut out, 4);
        out.extend_from_slice(if legacy { b"DXT1" } else { b"DX10" });
        for _ in 0..5 {
            put(&mut out, 0);
        }
        put(&mut out, caps);
        put(&mut out, caps2);
        for _ in 0..3 {
            put(&mut out, 0);
        }
        if !legacy {
            put(&mut out, self.format.dxgi(self.srgb));
            put(&mut out, 3);
            put(&mut out, if self.cubemap { 4 } else { 0 });
            put(&mut out, 1);
            put(&mut out, 0);
        }
        for s in self.surfaces {
            out.extend_from_slice(s);
        }
        out
    }
}

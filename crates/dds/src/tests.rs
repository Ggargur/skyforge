use super::*;

pub(crate) struct Hdr {
    pub w: u32,
    pub h: u32,
    pub mips: u32,
    pub pf_flags: u32,
    pub fourcc: [u8; 4],
    pub bpp: u32,
    pub masks: [u32; 4],
    pub caps2: u32,
    pub dx10: Option<(u32, u32, u32)>, // dxgi, misc, array
}

impl Hdr {
    pub fn fourcc(cc: &[u8; 4], w: u32, h: u32, mips: u32) -> Hdr {
        Hdr {
            w,
            h,
            mips,
            pf_flags: DDPF_FOURCC,
            fourcc: *cc,
            bpp: 0,
            masks: [0; 4],
            caps2: 0,
            dx10: None,
        }
    }
    pub fn bytes(&self) -> Vec<u8> {
        let mut v = Vec::new();
        let p = |v: &mut Vec<u8>, x: u32| v.extend_from_slice(&x.to_le_bytes());
        v.extend_from_slice(b"DDS ");
        p(&mut v, 124);
        p(&mut v, 0x1007 | DDSD_MIPMAPCOUNT);
        p(&mut v, self.h);
        p(&mut v, self.w);
        p(&mut v, 0);
        p(&mut v, 0);
        p(&mut v, self.mips);
        for _ in 0..11 {
            p(&mut v, 0);
        }
        p(&mut v, 32);
        p(&mut v, self.pf_flags);
        v.extend_from_slice(&self.fourcc);
        p(&mut v, self.bpp);
        for m in self.masks {
            p(&mut v, m);
        }
        p(&mut v, 0x1000);
        p(&mut v, self.caps2);
        for _ in 0..3 {
            p(&mut v, 0);
        }
        if let Some((dxgi, misc, arr)) = self.dx10 {
            p(&mut v, dxgi);
            p(&mut v, 3);
            p(&mut v, misc);
            p(&mut v, arr);
            p(&mut v, 0);
        }
        v
    }
}

pub(crate) fn with_body(mut h: Vec<u8>, n: usize) -> Vec<u8> {
    h.extend((0..n).map(|i| i as u8));
    h
}

#[test]
fn header_is_128_bytes() {
    assert_eq!(Hdr::fourcc(b"DXT1", 4, 4, 1).bytes().len(), 128);
}

#[test]
fn dxt1_mip_chain() {
    let f = with_body(Hdr::fourcc(b"DXT1", 8, 8, 4).bytes(), 32 + 8 + 8 + 8);
    let d = Dds::parse(&f).unwrap();
    assert_eq!(
        (d.format(), d.width(), d.height(), d.mips(), d.faces()),
        (Format::Bc1, 8, 8, 4, 1)
    );
    assert_eq!(d.surface(0, 0).unwrap().len(), 32);
    assert_eq!(d.surface(0, 1).unwrap().len(), 8);
    assert_eq!(d.surface(0, 3).unwrap().len(), 8); // 1x1 still one block
    assert_eq!(d.surface(0, 1).unwrap()[0], 32);
    assert!(d.surface(1, 0).is_err());
    assert!(d.surface(0, 4).is_err());
}

#[test]
fn fourcc_variants() {
    for (cc, fmt, sz) in [
        (b"DXT3", Format::Bc2, 16),
        (b"DXT5", Format::Bc3, 16),
        (b"ATI1", Format::Bc4, 8),
        (b"BC4U", Format::Bc4, 8),
        (b"ATI2", Format::Bc5, 16),
        (b"BC5U", Format::Bc5, 16),
    ] {
        let f = with_body(Hdr::fourcc(cc, 4, 4, 1).bytes(), sz);
        let d = Dds::parse(&f).unwrap();
        assert_eq!(d.format(), fmt);
        assert_eq!(d.surface(0, 0).unwrap().len(), sz);
    }
}

#[test]
fn dx10_bc7_srgb_array() {
    let mut h = Hdr::fourcc(b"DX10", 4, 4, 1);
    h.dx10 = Some((99, 0, 3));
    let f = with_body(h.bytes(), 48);
    let d = Dds::parse(&f).unwrap();
    assert_eq!(
        (d.format(), d.is_srgb(), d.faces(), d.is_cubemap()),
        (Format::Bc7, true, 3, false)
    );
    assert_eq!(d.surface(2, 0).unwrap().len(), 16);
}

#[test]
fn dx10_cubemap() {
    let mut h = Hdr::fourcc(b"DX10", 4, 4, 1);
    h.dx10 = Some((98, DX10_MISC_CUBE, 1));
    let f = with_body(h.bytes(), 96);
    let d = Dds::parse(&f).unwrap();
    assert_eq!((d.faces(), d.is_cubemap()), (6, true));
}

#[test]
fn legacy_cubemap_face_major_order() {
    let mut h = Hdr::fourcc(b"DXT1", 8, 8, 2);
    h.caps2 = DDSCAPS2_CUBEMAP | DDSCAPS2_FACES;
    let f = with_body(h.bytes(), 6 * 40);
    let d = Dds::parse(&f).unwrap();
    assert_eq!(d.faces(), 6);
    assert_eq!(d.surface(1, 0).unwrap()[0], 40);
    assert_eq!(d.surface(1, 1).unwrap()[0], 72);
}

#[test]
fn uncompressed_masks() {
    let mk = |flags, bpp, m: [u32; 4], n| {
        let h = Hdr {
            w: 2,
            h: 2,
            mips: 1,
            pf_flags: flags,
            fourcc: [0; 4],
            bpp,
            masks: m,
            caps2: 0,
            dx10: None,
        };
        let f = with_body(h.bytes(), n);
        Dds::parse(&f).map(|d| (d.format(), d.surface(0, 0).unwrap().len()))
    };
    let rgba = DDPF_RGB | DDPF_ALPHAPIXELS;
    assert_eq!(
        mk(rgba, 32, [0xff0000, 0xff00, 0xff, 0xff000000], 16),
        Ok((Format::Bgra8, 16))
    );
    assert_eq!(
        mk(rgba, 32, [0xff, 0xff00, 0xff0000, 0xff000000], 16),
        Ok((Format::Rgba8, 16))
    );
    assert_eq!(
        mk(DDPF_RGB, 32, [0xff0000, 0xff00, 0xff, 0], 16),
        Ok((Format::Bgrx8, 16))
    );
    assert_eq!(
        mk(DDPF_RGB, 24, [0xff0000, 0xff00, 0xff, 0], 12),
        Ok((Format::Bgr8, 12))
    );
    assert_eq!(
        mk(DDPF_LUMINANCE, 8, [0xff, 0, 0, 0], 4),
        Ok((Format::L8, 4))
    );
    assert!(matches!(
        mk(DDPF_RGB, 16, [0xf800, 0x7e0, 0x1f, 0], 8),
        Err(DdsError::Unsupported(_))
    ));
}

#[test]
fn errors_not_panics() {
    assert!(matches!(Dds::parse(&[]), Err(DdsError::Truncated { .. })));
    assert_eq!(Dds::parse(b"NOPE").unwrap_err(), DdsError::BadMagic);
    let good = with_body(
        Hdr::fourcc(b"DXT5", 16, 16, 5).bytes(),
        256 + 64 + 16 + 16 + 16,
    );
    assert!(Dds::parse(&good).is_ok());
    for n in 0..good.len() {
        assert!(Dds::parse(&good[..n]).is_err(), "len {n}");
    }
    let mut h = Hdr::fourcc(b"DXT1", 0, 4, 1);
    assert!(Dds::parse(&h.bytes()).is_err());
    h.w = u32::MAX;
    assert!(Dds::parse(&h.bytes()).is_err());
    assert!(matches!(
        Dds::parse(&with_body(Hdr::fourcc(b"XXXX", 4, 4, 1).bytes(), 64)),
        Err(DdsError::Unsupported(_))
    ));
    let mut h = Hdr::fourcc(b"DX10", 4, 4, 1);
    h.dx10 = Some((98, 0, u32::MAX));
    assert!(Dds::parse(&with_body(h.bytes(), 64)).is_err());
    h.dx10 = Some((98, DX10_MISC_CUBE, u32::MAX));
    assert!(Dds::parse(&with_body(h.bytes(), 64)).is_err());
    h.dx10 = Some((9999, 0, 1));
    assert!(Dds::parse(&with_body(h.bytes(), 64)).is_err());
}

#[test]
fn garbage_never_panics() {
    let mut s = 0x1234_5678u32;
    let base = with_body(Hdr::fourcc(b"DXT1", 8, 8, 4).bytes(), 80);
    for _ in 0..5000 {
        let mut b = base.clone();
        for _ in 0..4 {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            let i = (s >> 8) as usize % 148.min(b.len());
            b[i] = (s >> 24) as u8;
        }
        if let Ok(d) = Dds::parse(&b) {
            for f in 0..d.faces().min(8) {
                for m in 0..d.mips() {
                    let _ = d.surface(f, m);
                }
            }
        }
    }
}

#[test]
fn volume_texture_layout() {
    // 4x4x4 DXT1 volume with 3 mips: 4 slices * 8, 2 slices * 8, 1 slice * 8
    let mut h = Hdr::fourcc(b"DXT1", 4, 4, 3);
    h.caps2 = DDSCAPS2_VOLUME;
    let mut b = h.bytes();
    b[24..28].copy_from_slice(&4u32.to_le_bytes());
    let f = with_body(b, 32 + 16 + 8);
    let d = Dds::parse(&f).unwrap();
    assert_eq!((d.depth(), d.faces()), (4, 1));
    assert_eq!(d.surface(0, 0).unwrap().len(), 32);
    assert_eq!(d.surface(0, 1).unwrap().len(), 16);
    assert_eq!(d.surface(0, 2).unwrap().len(), 8);
}

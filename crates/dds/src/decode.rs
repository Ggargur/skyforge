//! CPU decoding to RGBA8 (feature `decode`). BCn block decoding is done by `bcdec_rs`.

use crate::{Dds, DdsError, Format, Result};

impl Dds<'_> {
    /// Decode one surface to tightly packed RGBA8 (`width * height * 4` bytes of the mip).
    ///
    /// Channel conventions: BC4/R8/L8 expand to grey, BC5 yields `(r, g, 0, 255)`,
    /// BC6H is clamped to `[0, 1]` and scaled (alpha 255), A8 yields `(0, 0, 0, a)`.
    pub fn decode_rgba8(&self, face: u32, mip: u32) -> Result<Vec<u8>> {
        self.decode_rgba8_slice(face, mip, 0)
    }

    /// Like [`decode_rgba8`](Self::decode_rgba8) but selects a depth slice of a volume
    /// texture (`slice < mip_depth(mip)`; use 0 for non-volume textures).
    pub fn decode_rgba8_slice(&self, face: u32, mip: u32, slice: u32) -> Result<Vec<u8>> {
        let whole = self.surface(face, mip)?;
        let depth = self.mip_depth(mip);
        if slice >= depth {
            return Err(DdsError::OutOfRange { face, mip });
        }
        let per = whole.len() / depth as usize;
        let src = &whole[per * slice as usize..per * (slice as usize + 1)];
        let (w, h) = self.mip_dims(mip);
        decode_surface(self.format(), w, h, src)
    }
}

/// Decodes one tightly packed `w`×`h` surface of `format` (block rows of
/// whole blocks for compressed formats) to RGBA8, with the channel
/// conventions of [`Dds::decode_rgba8`].
pub fn decode_surface(format: Format, w: u32, h: u32, src: &[u8]) -> Result<Vec<u8>> {
    let (w, h) = (w as usize, h as usize);
    let need = format.surface_size(w as u32, h as u32);
    if (src.len() as u64) < need {
        return Err(DdsError::Truncated {
            needed: need,
            have: src.len(),
        });
    }
    let out_len = w
        .checked_mul(h)
        .and_then(|n| n.checked_mul(4))
        .ok_or(DdsError::BadHeader("surface too large"))?;
    let mut out = vec![0u8; out_len];
    if format.is_compressed() {
        decode_blocks(format, w, h, src, &mut out);
    } else {
        let bpp = format.block_bytes() as usize;
        for (i, px) in src.chunks_exact(bpp).take(w * h).enumerate() {
            let o = &mut out[i * 4..i * 4 + 4];
            o.copy_from_slice(&match format {
                Format::Rgba8 => [px[0], px[1], px[2], px[3]],
                Format::Bgra8 => [px[2], px[1], px[0], px[3]],
                Format::Rgbx8 => [px[0], px[1], px[2], 255],
                Format::Bgrx8 => [px[2], px[1], px[0], 255],
                Format::Rgb8 => [px[0], px[1], px[2], 255],
                Format::Bgr8 => [px[2], px[1], px[0], 255],
                Format::L8 | Format::R8 => [px[0], px[0], px[0], 255],
                _ => [0, 0, 0, px[0]], // A8
            });
        }
    }
    Ok(out)
}

fn decode_blocks(format: Format, w: usize, h: usize, src: &[u8], out: &mut [u8]) {
    let bw = w.div_ceil(4).max(1);
    let bb = format.block_bytes() as usize;
    for (i, block) in src.chunks_exact(bb).enumerate() {
        let (bx, by) = ((i % bw) * 4, (i / bw) * 4);
        if by >= h {
            break;
        }
        let mut px = [0u8; 64];
        match format {
            Format::Bc1 => bcdec_rs::bc1(block, &mut px, 16),
            Format::Bc2 => bcdec_rs::bc2(block, &mut px, 16),
            Format::Bc3 => bcdec_rs::bc3(block, &mut px, 16),
            Format::Bc7 => bcdec_rs::bc7(block, &mut px, 16),
            Format::Bc4 => {
                let mut r = [0u8; 16];
                bcdec_rs::bc4(block, &mut r, 4, false);
                for (k, v) in r.iter().enumerate() {
                    px[k * 4..k * 4 + 4].copy_from_slice(&[*v, *v, *v, 255]);
                }
            }
            Format::Bc5 => {
                let mut rg = [0u8; 32];
                bcdec_rs::bc5(block, &mut rg, 8, false);
                for k in 0..16 {
                    px[k * 4..k * 4 + 4].copy_from_slice(&[rg[k * 2], rg[k * 2 + 1], 0, 255]);
                }
            }
            _ => {
                // BC6H
                let mut f = [0f32; 48];
                bcdec_rs::bc6h_float(block, &mut f, 12, format == Format::Bc6hSf16);
                for k in 0..16 {
                    let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                    px[k * 4..k * 4 + 4].copy_from_slice(&[
                        c(f[k * 3]),
                        c(f[k * 3 + 1]),
                        c(f[k * 3 + 2]),
                        255,
                    ]);
                }
            }
        }
        for row in 0..4 {
            let y = by + row;
            if y >= h {
                break;
            }
            let n = 4.min(w - bx);
            let dst = (y * w + bx) * 4;
            out[dst..dst + n * 4].copy_from_slice(&px[row * 16..row * 16 + n * 4]);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Dds;
    use crate::tests::{Hdr, with_body};
    use crate::{DdsError, Format};

    fn dec(h: Hdr, body: &[u8], mip: u32) -> Vec<u8> {
        let f = with_body_exact(h.bytes(), body);
        Dds::parse(&f).unwrap().decode_rgba8(0, mip).unwrap()
    }
    fn with_body_exact(mut h: Vec<u8>, b: &[u8]) -> Vec<u8> {
        h.extend_from_slice(b);
        h
    }

    #[test]
    fn volume_slices_decode_independently() {
        // 4x4x2 DXT1 volume: slice 0 solid red, slice 1 solid green
        let mut h = Hdr::fourcc(b"DXT1", 4, 4, 1);
        h.caps2 = 0x200000;
        let mut b = h.bytes();
        b[24..28].copy_from_slice(&2u32.to_le_bytes());
        b.extend_from_slice(&[0x00, 0xF8, 0, 0, 0, 0, 0, 0, 0xE0, 0x07, 0, 0, 0, 0, 0, 0]);
        let d = Dds::parse(&b).unwrap();
        assert_eq!(
            d.decode_rgba8_slice(0, 0, 0).unwrap()[..4],
            [255, 0, 0, 255]
        );
        assert_eq!(
            d.decode_rgba8_slice(0, 0, 1).unwrap()[..4],
            [0, 255, 0, 255]
        );
        assert_eq!(d.decode_rgba8(0, 0).unwrap()[..4], [255, 0, 0, 255]);
        assert!(d.decode_rgba8_slice(0, 0, 2).is_err());
    }

    #[test]
    fn short_surface_is_err() {
        for f in [
            Format::Bc1,
            Format::Bc3,
            Format::Bc7,
            Format::Bgra8,
            Format::Rgb8,
        ] {
            for n in 0..f.surface_size(8, 8) as usize {
                let r = super::decode_surface(f, 8, 8, &vec![0xFF; n]);
                assert!(matches!(r, Err(DdsError::Truncated { .. })), "{f:?} {n}");
            }
        }
    }

    #[test]
    fn hostile_files_never_panic() {
        let mut s = 0xdead_beefu32;
        let mut rnd = move || {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            s >> 8
        };
        for round in 0..3000 {
            let mut h = Hdr::fourcc(b"DX10", 8, 8, 4);
            h.dx10 = Some((
                [71u32, 74, 77, 80, 83, 95, 96, 98, 28, 87, 61, 65][round % 12],
                (rnd() & 4),
                1 + rnd() % 2,
            ));
            let mut b = with_body(h.bytes(), 600);
            for x in b[128 + 20..].iter_mut() {
                *x = rnd() as u8;
            }
            for _ in 0..(rnd() % 4) {
                let i = rnd() as usize % b.len();
                b[i] = rnd() as u8;
            }
            let cut = b.len() - (rnd() as usize % 300);
            if let Ok(d) = Dds::parse(&b[..cut]) {
                for f in 0..d.faces().min(12) {
                    for m in 0..d.mips() {
                        for sl in 0..d.mip_depth(m).min(4) {
                            let _ = d.decode_rgba8_slice(f, m, sl);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn bc1_solid_red_with_edge_clipping() {
        // 5x2 -> 2 blocks wide; both solid red (color0 = 0xF800, indices 0)
        let blk = [0x00, 0xF8, 0, 0, 0, 0, 0, 0];
        let body = [blk, blk].concat();
        let px = dec(Hdr::fourcc(b"DXT1", 5, 2, 1), &body, 0);
        assert_eq!(px.len(), 5 * 2 * 4);
        assert!(px.chunks(4).all(|p| p == [255, 0, 0, 255]));
    }

    #[test]
    fn bc3_alpha_and_bc4_grey() {
        // alpha0=alpha1=0x80 indices 0 -> alpha 0x80; colour solid green 0x07E0
        let bc3 = [0x80, 0x80, 0, 0, 0, 0, 0, 0, 0xE0, 0x07, 0, 0, 0, 0, 0, 0];
        let px = dec(Hdr::fourcc(b"DXT5", 4, 4, 1), &bc3, 0);
        assert_eq!(&px[..4], [0, 255, 0, 0x80]);
        let bc4 = [200, 200, 0, 0, 0, 0, 0, 0];
        let px = dec(Hdr::fourcc(b"ATI1", 4, 4, 1), &bc4, 0);
        assert_eq!(&px[..4], [200, 200, 200, 255]);
        let bc5 = [10, 10, 0, 0, 0, 0, 0, 0, 20, 20, 0, 0, 0, 0, 0, 0];
        let px = dec(Hdr::fourcc(b"ATI2", 4, 4, 1), &bc5, 0);
        assert_eq!(&px[..4], [10, 20, 0, 255]);
    }

    #[test]
    fn bc7_and_bc6h_do_not_panic_on_any_block() {
        for (dxgi, bytes) in [(98u32, 0u8), (95, 0)] {
            for seed in 0..=255u8 {
                let mut h = Hdr::fourcc(b"DX10", 4, 4, 1);
                h.dx10 = Some((dxgi, 0, 1));
                let blk: Vec<u8> = (0..16)
                    .map(|i| seed.wrapping_mul(i as u8 + 1).wrapping_add(bytes))
                    .collect();
                let px = dec(h, &blk, 0);
                assert_eq!(px.len(), 64);
            }
        }
    }

    #[test]
    fn uncompressed_swizzle() {
        let h = Hdr {
            w: 1,
            h: 1,
            mips: 1,
            pf_flags: 0x41,
            fourcc: [0; 4],
            bpp: 32,
            masks: [0xff0000, 0xff00, 0xff, 0xff000000],
            caps2: 0,
            dx10: None,
        };
        assert_eq!(dec(h, &[1, 2, 3, 4], 0), [3, 2, 1, 4]);
    }

    #[test]
    fn small_mips_decode() {
        let body = [[0x00, 0xF8, 0, 0, 0, 0, 0, 0]; 2].concat();
        let px = dec(Hdr::fourcc(b"DXT1", 4, 4, 2), &body, 1);
        assert_eq!(px, [255, 0, 0, 255].repeat(4));
    }
}

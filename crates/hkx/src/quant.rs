//! Quantized quaternions of spline-compressed animations.
//!
//! Formats by their `RotationQuantization` value (bits 2..=5 of a track's
//! quantization byte). The "three component" formats drop the largest
//! component (its magnitude follows from unit length) and store the other
//! three in `[-1/sqrt2, 1/sqrt2]`, plus the index of the dropped one and
//! its sign:
//!
//! * `THREECOMP40` (5 bytes, a little-endian 40-bit word): components in
//!   bits 0..12, 12..24, 24..36 as `(c - 2047) * sqrt(0.5) / 2047`, the
//!   dropped index in bits 36..38, its sign in bit 38.
//! * `THREECOMP48` (6 bytes, three `u16`): the low 15 bits of each as
//!   `(c - 16383) * sqrt(0.5) / 16383`; bit 15 of the first and second
//!   words are the low and high bits of the dropped index, bit 15 of the
//!   third its sign.
//! * `POLAR32` (4 bytes): bits 0..18 hold `phi^2 + theta` on a triangular
//!   grid (`phi = floor(sqrt(v))`, `theta = pi/4 * (v - phi^2) / phi`,
//!   then `phi *= (pi/2) / 511`), bits 18..28 `r` with `w = 1 - (r /
//!   1023)^2`, bits 28..32 the signs of x, y, z, w; the vector part is
//!   `(sin phi cos theta, sin phi sin theta, cos phi) * sqrt(1 - w^2)`.
//! * `UNCOMPRESSED` (16 bytes): four `f32`.
//!
//! `THREECOMP24` and `STRAIGHT16` are recognised but not decoded (no
//! description was found).
//!
//! TODO(unverified): where these descriptions come from cannot be told (see
//! [`crate::spline`]). Only `THREECOMP40` occurs in the vanilla animations
//! (every one of the 6028 spline animations with rotation data uses it, see
//! the crate's real-data tests). The files confirm it: the skeleton NIF's
//! bone rotations and lengths (`tests/it/real_data.rs`) and blocks that
//! agree on their shared frame, which they do not with the sign bit
//! ignored (`tests/it/spline_real.rs`). `THREECOMP48`, `POLAR32` and
//! `UNCOMPRESSED` are checked only by round trips through this module's own
//! encoder, so a misreading of them would go unnoticed.

/// Rotation quantization formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RotationFormat {
    Polar32,
    ThreeComp40,
    ThreeComp48,
    ThreeComp24,
    Straight16,
    Uncompressed,
}

impl RotationFormat {
    pub fn from_bits(v: u8) -> Option<RotationFormat> {
        Some(match v {
            0 => RotationFormat::Polar32,
            1 => RotationFormat::ThreeComp40,
            2 => RotationFormat::ThreeComp48,
            3 => RotationFormat::ThreeComp24,
            4 => RotationFormat::Straight16,
            5 => RotationFormat::Uncompressed,
            _ => return None,
        })
    }

    pub fn bits(self) -> u8 {
        match self {
            RotationFormat::Polar32 => 0,
            RotationFormat::ThreeComp40 => 1,
            RotationFormat::ThreeComp48 => 2,
            RotationFormat::ThreeComp24 => 3,
            RotationFormat::Straight16 => 4,
            RotationFormat::Uncompressed => 5,
        }
    }

    /// Bytes per quaternion.
    pub fn size(self) -> usize {
        match self {
            RotationFormat::Polar32 => 4,
            RotationFormat::ThreeComp40 => 5,
            RotationFormat::ThreeComp48 => 6,
            RotationFormat::ThreeComp24 => 3,
            RotationFormat::Straight16 => 2,
            RotationFormat::Uncompressed => 16,
        }
    }

    /// Alignment of the first quaternion of a track.
    pub fn align(self) -> usize {
        match self {
            RotationFormat::Polar32 | RotationFormat::Uncompressed => 4,
            RotationFormat::ThreeComp48 | RotationFormat::Straight16 => 2,
            RotationFormat::ThreeComp40 | RotationFormat::ThreeComp24 => 1,
        }
    }
}

const HALF_SQRT2: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// Puts the reconstructed component `w` at `index`, the other three in
/// order around it.
fn insert_largest(rest: [f32; 3], index: usize, sign: bool) -> [f32; 4] {
    let sq: f32 = rest.iter().map(|c| c * c).sum();
    let mut big = (1.0 - sq).max(0.0).sqrt();
    if sign {
        big = -big;
    }
    let mut out = [0.0; 4];
    let mut k = 0;
    for (i, o) in out.iter_mut().enumerate() {
        if i == index {
            *o = big;
        } else {
            *o = rest[k];
            k += 1;
        }
    }
    out
}

/// Decodes one quaternion `[x, y, z, w]`; `None` for an unsupported
/// format or short input.
pub fn decode(format: RotationFormat, b: &[u8]) -> Option<[f32; 4]> {
    let b = b.get(..format.size())?;
    match format {
        RotationFormat::ThreeComp40 => {
            let mut w = [0u8; 8];
            w[..5].copy_from_slice(b);
            let v = u64::from_le_bytes(w);
            let c = |s: u32| ((v >> s) & 0xFFF) as f32 - 2047.0;
            let scale = HALF_SQRT2 / 2047.0;
            let rest = [c(0) * scale, c(12) * scale, c(24) * scale];
            Some(insert_largest(
                rest,
                ((v >> 36) & 3) as usize,
                (v >> 38) & 1 == 1,
            ))
        }
        RotationFormat::ThreeComp48 => {
            let w = |i: usize| u16::from_le_bytes([b[2 * i], b[2 * i + 1]]);
            let (x, y, z) = (w(0), w(1), w(2));
            let scale = HALF_SQRT2 / 16383.0;
            let c = |v: u16| (f32::from(v & 0x7FFF) - 16383.0) * scale;
            let index = usize::from(((y >> 14) & 2) | (x >> 15));
            Some(insert_largest([c(x), c(y), c(z)], index, z >> 15 == 1))
        }
        RotationFormat::Polar32 => {
            let v = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            let r = ((v >> 18) & 0x3FF) as f32 / 1023.0;
            let w = 1.0 - r * r;
            let pt = (v & 0x3FFFF) as f32;
            let mut phi = pt.sqrt().floor();
            let mut theta = 0.0;
            if phi > 0.0 {
                theta = std::f32::consts::FRAC_PI_4 * (pt - phi * phi) / phi;
                phi *= std::f32::consts::FRAC_PI_2 / 511.0;
            }
            let mag = (1.0 - w * w).max(0.0).sqrt();
            let mut q = [
                phi.sin() * theta.cos() * mag,
                phi.sin() * theta.sin() * mag,
                phi.cos() * mag,
                w,
            ];
            for (i, c) in q.iter_mut().enumerate() {
                if v & (0x1000_0000 << i) != 0 {
                    *c = -*c;
                }
            }
            Some(q)
        }
        RotationFormat::Uncompressed => {
            let f =
                |i: usize| f32::from_le_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]]);
            Some([f(0), f(1), f(2), f(3)])
        }
        RotationFormat::ThreeComp24 | RotationFormat::Straight16 => None,
    }
}

/// The index and sign of the largest-magnitude component and the other
/// three in order (encoders).
#[cfg(any(test, feature = "writer"))]
fn split_largest(q: [f32; 4]) -> (usize, bool, [f32; 3]) {
    let mut index = 0;
    for i in 1..4 {
        if q[i].abs() > q[index].abs() {
            index = i;
        }
    }
    let mut rest = [0.0; 3];
    let mut k = 0;
    for (i, &c) in q.iter().enumerate() {
        if i != index {
            rest[k] = c;
            k += 1;
        }
    }
    (index, q[index] < 0.0, rest)
}

/// Encodes a unit quaternion (the inverse of [`decode`]); `None` for the
/// formats [`decode`] does not support.
#[cfg(any(test, feature = "writer"))]
pub fn encode(format: RotationFormat, q: [f32; 4]) -> Option<Vec<u8>> {
    let (index, sign, rest) = split_largest(q);
    let quant = |c: f32, half: f32| -> u64 {
        ((c / HALF_SQRT2 * half).round() + half).clamp(0.0, 2.0 * half) as u64
    };
    match format {
        RotationFormat::ThreeComp40 => {
            let mut v = 0u64;
            for (k, &c) in rest.iter().enumerate() {
                v |= quant(c, 2047.0) << (12 * k);
            }
            v |= (index as u64) << 36;
            v |= u64::from(sign) << 38;
            Some(v.to_le_bytes()[..5].to_vec())
        }
        RotationFormat::ThreeComp48 => {
            let mut w = rest.map(|c| quant(c, 16383.0) as u16);
            w[0] |= ((index & 1) as u16) << 15;
            w[1] |= ((index >> 1) as u16) << 15;
            w[2] |= u16::from(sign) << 15;
            Some(w.iter().flat_map(|x| x.to_le_bytes()).collect())
        }
        RotationFormat::Polar32 => {
            let w = q[3].abs();
            let r = ((1.0 - w).max(0.0).sqrt() * 1023.0).round() as u32;
            let mag = (1.0 - w * w).max(0.0).sqrt();
            let (x, y, z) = (q[0].abs(), q[1].abs(), q[2].abs());
            let phi = if mag > 0.0 {
                (z / mag).clamp(-1.0, 1.0).acos()
            } else {
                0.0
            };
            let phi_q = (phi / (std::f32::consts::FRAC_PI_2 / 511.0)).round() as u32;
            let theta = y.atan2(x);
            let theta_q = ((theta / std::f32::consts::FRAC_PI_4) * phi_q as f32).round() as u32;
            let mut v = (phi_q * phi_q + theta_q.min(2 * phi_q)) | (r.min(1023) << 18);
            for (i, &c) in q.iter().enumerate() {
                if c < 0.0 {
                    v |= 0x1000_0000 << i;
                }
            }
            Some(v.to_le_bytes().to_vec())
        }
        RotationFormat::Uncompressed => Some(q.iter().flat_map(|c| c.to_le_bytes()).collect()),
        RotationFormat::ThreeComp24 | RotationFormat::Straight16 => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn norm(q: [f32; 4]) -> [f32; 4] {
        let l = q.iter().map(|c| c * c).sum::<f32>().sqrt();
        q.map(|c| c / l)
    }

    /// Same rotation (q and -q are the same rotation).
    fn close(a: [f32; 4], b: [f32; 4], tol: f32) -> bool {
        let d: f32 = a.iter().zip(&b).map(|(x, y)| x * y).sum();
        1.0 - d.abs() < tol
    }

    fn samples() -> Vec<[f32; 4]> {
        vec![
            [0.0, 0.0, 0.0, 1.0],
            [0.0, 0.0, 0.0, -1.0],
            norm([0.1, -0.7, 0.3, 0.6]),
            norm([-0.9, 0.2, 0.1, 0.05]),
            norm([0.2, 0.3, -0.85, -0.1]),
            norm([0.5, 0.5, 0.5, 0.5]),
            norm([0.01, 0.99, -0.02, 0.0]),
        ]
    }

    #[test]
    fn identity_bits_decode_to_identity() {
        // 40-bit: three zero components (2047 each), index 3, positive.
        let v: u64 = 2047 | (2047 << 12) | (2047 << 24) | (3 << 36);
        let q = decode(RotationFormat::ThreeComp40, &v.to_le_bytes()[..5]).unwrap();
        assert_eq!(q, [0.0, 0.0, 0.0, 1.0]);
        // 48-bit: index 3 = bit 15 of x and y.
        let w = [16383u16 | 0x8000, 16383 | 0x8000, 16383];
        let b: Vec<u8> = w.iter().flat_map(|x| x.to_le_bytes()).collect();
        assert_eq!(
            decode(RotationFormat::ThreeComp48, &b).unwrap(),
            [0.0, 0.0, 0.0, 1.0]
        );
        // Polar: everything zero.
        assert_eq!(
            decode(RotationFormat::Polar32, &[0; 4]).unwrap(),
            [0.0, 0.0, 0.0, 1.0]
        );
    }

    #[test]
    fn dropped_component_goes_to_its_index() {
        // 48-bit, index 0 (x dropped), negative: the stored three are y, z, w.
        let c = |f: f32| ((f / HALF_SQRT2 * 16383.0).round() + 16383.0) as u16;
        let w = [c(0.0), c(0.0), c(0.6) | 0x8000];
        let b: Vec<u8> = w.iter().flat_map(|x| x.to_le_bytes()).collect();
        let q = decode(RotationFormat::ThreeComp48, &b).unwrap();
        assert!((q[0] + 0.8).abs() < 1e-3, "{q:?}");
        assert!((q[3] - 0.6).abs() < 1e-4, "{q:?}");
    }

    #[test]
    fn round_trips_within_quantization_error() {
        for (f, tol) in [
            (RotationFormat::ThreeComp40, 1e-5),
            (RotationFormat::ThreeComp48, 1e-7),
            (RotationFormat::Polar32, 1e-4),
            (RotationFormat::Uncompressed, 1e-7),
        ] {
            for q in samples() {
                let b = encode(f, q).unwrap();
                assert_eq!(b.len(), f.size());
                let d = decode(f, &b).unwrap();
                assert!(close(q, d, tol), "{f:?}: {q:?} -> {d:?}");
                let len: f32 = d.iter().map(|c| c * c).sum();
                assert!((len - 1.0).abs() < 2e-3, "{f:?} {d:?} not unit");
            }
        }
    }

    #[test]
    fn short_input_and_unknown_formats_fail() {
        assert_eq!(decode(RotationFormat::ThreeComp40, &[0; 4]), None);
        assert_eq!(decode(RotationFormat::ThreeComp24, &[0; 3]), None);
        assert_eq!(RotationFormat::from_bits(6), None);
        for v in 0..6 {
            assert_eq!(RotationFormat::from_bits(v).unwrap().bits(), v);
        }
    }
}

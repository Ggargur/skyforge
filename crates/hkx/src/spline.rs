//! Spline-compressed animation (`hkaSplineCompressedAnimation`) decoding
//! and sampling.
//!
//! # Data layout
//!
//! The animation is cut into blocks of at most `maxFramesPerBlock` frames;
//! consecutive blocks share their boundary frame, so a block lasts
//! `(maxFramesPerBlock - 1) * frameDuration`. `blockOffsets[b]` is where
//! block `b` starts in the `data` byte array. A block holds, in order:
//!
//! 1. one 4-byte mask per transform track: the quantization byte
//!    (translation format in bits 0..2: 0 = 8 bit, 1 = 16 bit; rotation
//!    format in bits 2..6, see [`crate::quant`]; scale format in bits
//!    6..8), then one flags byte each for translation, rotation and
//!    scale. Flag bits 0..4 mark x, y, z (w) as *static*, bits 4..8 as
//!    *spline*; a component with neither keeps its default (0 for
//!    translation, 1 for scale, identity for rotation). Then one
//!    quantization byte per float track; `maskAndQuantizationSize` is the
//!    size of this header, and the track data starts after it, aligned to
//!    four bytes.
//! 2. per transform track, the translation, rotation and scale data.
//!    A vector channel with spline components is: `u16` control point
//!    count minus one (`n`), `u8` degree (`p`), `n + p + 2` knots (`u8`,
//!    in frames from the block start), padding to 4, then per component
//!    `x, y, z` either `min, max` (`f32`, spline) or the value (`f32`,
//!    static), then `n + 1` control points holding the spline components
//!    only, each quantized to 8 or 16 bits over `[min, max]`, then
//!    padding to 4. Without spline components it is just the static
//!    values. A rotation spline is the same header, padding to the
//!    format's alignment and `n + 1` quantized quaternions; a static
//!    rotation is padding and one quaternion; both are followed by padding
//!    to 4.
//! 3. float track data (not decoded: Skyrim drives no float slot this
//!    renderer uses yet).
//!
//! Padding is relative to the start of the `data` array, which the
//! packfile aligns to 16.
//!
//! # Evaluation
//!
//! A channel is a clamped B-spline of degree `p` over its knots,
//! evaluated with de Boor's algorithm at `u = (t - blockStart) /
//! frameDuration`. Rotations are blended componentwise and normalised.
//!
//! # Where the description comes from
//!
//! TODO(unverified): no public page can be named that this description
//! rests on and whose author says how they learned it, so it cannot be
//! told whether it comes from documentation or, in the end, from Havok's
//! or the game's programs (`docs/clean-room.md` asks for a named source).
//! It was credited to notes of HavokLib / HavokMax and a forum, with no
//! page and no record of what was read. What was looked at since (#348):
//! the README and commit messages of HavokLib and HavokMax
//! (github.com/PredatorCZ) and the comments of HavokLib's decompressor say
//! nothing of how the format was learned (its one reference, The NURBS
//! Book, is for evaluating B-splines); the forum threads were not read.
//!
//! So only the vanilla files speak for it. `tests/it/spline_real.rs` reads
//! all 6126 spline animations (6505 blocks) and finds:
//!
//! * the header is `maskAndQuantizationSize` = four bytes per transform
//!   track and one per float track, up to a multiple of 4;
//! * `blockDuration`, `numBlocks` and `duration` follow from the frames as
//!   above, and every block's transform data, read this way, ends exactly
//!   where `floatBlockOffsets` points (float tracks or not);
//! * every spline's knots begin with `p + 1` zeros and end with `p + 1`
//!   times its block's last frame, with no more control points than frames;
//! * two blocks give the same pose for their shared frame (rotations within
//!   0.0005 of `1 - |dot|`, translations within 0.2 %), each from its own
//!   control points and ranges, and 99.8 % of neighbouring rotation control
//!   points lie within `|dot| > 0.9` of each other.
//!
//! Not confirmed, TODO(unverified):
//!
//! * the files hold only 16-bit translations and scales, `THREECOMP40`
//!   rotations and degrees 1 and 3: nothing checks 8-bit values or the
//!   other rotation formats ([`crate::quant`]);
//! * the evaluation between the ends of a block (de Boor, rotations blended
//!   componentwise) is the textbook's for a clamped B-spline, not shown to
//!   be Havok's: the files hold control points, not the poses between;
//! * the defaults of a component that is neither static nor spline;
//! * the float track data, which is not read.

use crate::error::{HkxError, Result};
use crate::quant::{self, RotationFormat};

/// Translation, rotation (`[x, y, z, w]`) and scale, as `hkQsTransform`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QsTransform {
    pub translation: [f32; 3],
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
}

impl QsTransform {
    pub const IDENTITY: QsTransform = QsTransform {
        translation: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: [1.0; 3],
    };
}

impl Default for QsTransform {
    fn default() -> Self {
        QsTransform::IDENTITY
    }
}

/// A clamped B-spline with knots in frames.
#[derive(Debug, Clone, PartialEq)]
pub struct Spline<const N: usize> {
    pub degree: usize,
    pub knots: Vec<f32>,
    pub points: Vec<[f32; N]>,
}

/// Degrees above this are rejected (Havok writes 1..=3).
pub const MAX_DEGREE: usize = 7;

impl<const N: usize> Spline<N> {
    /// Checks the knot count against the points and degree.
    pub fn new(degree: usize, knots: Vec<f32>, points: Vec<[f32; N]>) -> Result<Spline<N>> {
        if degree > MAX_DEGREE
            || points.len() < degree + 1
            || knots.len() != points.len() + degree + 1
            || knots
                .windows(2)
                .any(|w| w[0].partial_cmp(&w[1]).is_none_or(|o| o.is_gt()))
        {
            return Err(HkxError::Animation(format!(
                "spline of degree {degree} with {} knots and {} points",
                knots.len(),
                points.len()
            )));
        }
        Ok(Spline {
            degree,
            knots,
            points,
        })
    }

    /// The knot span holding `u`: the largest `i` in `p..m` with
    /// `knots[i] <= u` (`m` control points).
    fn span(&self, u: f32) -> usize {
        let p = self.degree;
        let m = self.points.len();
        let (mut lo, mut hi) = (p, m);
        // Invariant: knots[lo] <= u (or lo == p), u < knots[hi] (or hi == m).
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            if self.knots[mid] <= u {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        lo
    }

    /// The point at `u` (frames), clamped to the knot range.
    pub fn eval(&self, u: f32) -> [f32; N] {
        let p = self.degree;
        let m = self.points.len();
        let u = u.clamp(self.knots[p], self.knots[m]);
        let k = self.span(u);
        let mut d = [[0.0f32; N]; MAX_DEGREE + 1];
        for (j, dj) in d.iter_mut().enumerate().take(p + 1) {
            *dj = self.points[k - p + j];
        }
        for r in 1..=p {
            for j in (r..=p).rev() {
                let i = k - p + j;
                let den = self.knots[i + p + 1 - r] - self.knots[i];
                let a = if den > 0.0 {
                    (u - self.knots[i]) / den
                } else {
                    0.0
                };
                for c in 0..N {
                    d[j][c] = (1.0 - a) * d[j - 1][c] + a * d[j][c];
                }
            }
        }
        d[p]
    }
}

/// One animated quantity within a block.
#[derive(Debug, Clone, PartialEq)]
pub enum Channel<const N: usize> {
    Const([f32; N]),
    Spline(Spline<N>),
}

impl<const N: usize> Channel<N> {
    pub fn eval(&self, u: f32) -> [f32; N] {
        match self {
            Channel::Const(v) => *v,
            Channel::Spline(s) => s.eval(u),
        }
    }
}

/// A transform track within one block.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackBlock {
    pub translation: Channel<3>,
    pub rotation: Channel<4>,
    pub scale: Channel<3>,
}

impl TrackBlock {
    pub fn eval(&self, u: f32) -> QsTransform {
        let q = self.rotation.eval(u);
        let len = q.iter().map(|c| c * c).sum::<f32>().sqrt();
        QsTransform {
            translation: self.translation.eval(u),
            rotation: if len > 1e-6 {
                q.map(|c| c / len)
            } else {
                [0.0, 0.0, 0.0, 1.0]
            },
            scale: self.scale.eval(u),
        }
    }
}

/// The header fields of an `hkaSplineCompressedAnimation`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplineParams {
    pub transform_tracks: usize,
    pub float_tracks: usize,
    pub num_frames: usize,
    pub num_blocks: usize,
    pub max_frames_per_block: usize,
    pub mask_and_quantization_size: usize,
    pub block_duration: f32,
    pub frame_duration: f32,
    pub duration: f32,
}

/// A decoded spline-compressed animation, ready to sample.
#[derive(Debug, Clone, PartialEq)]
pub struct SplineAnimation {
    pub params: SplineParams,
    /// `blocks[b][track]`.
    pub blocks: Vec<Vec<TrackBlock>>,
    /// Where each block starts and where its transform track data ends
    /// in `data` (consistency checks).
    pub block_spans: Vec<(usize, usize)>,
    /// Bit `f` set when a track stores rotations in format `f`
    /// ([`RotationFormat::bits`]); statistics.
    pub rotation_formats: u8,
}

/// Upper bound on transform tracks (vanilla skeletons have under 300).
pub const MAX_TRACKS: usize = 4096;

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Cursor<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8]> {
        let s = self
            .data
            .get(self.pos..self.pos.saturating_add(n))
            .ok_or(HkxError::Truncated {
                what: "spline data",
                offset: self.pos,
            })?;
        self.pos += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn f32(&mut self) -> Result<f32> {
        let b = self.take(4)?;
        Ok(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn align(&mut self, n: usize) {
        self.pos = self.pos.next_multiple_of(n.max(1));
    }
}

/// `n` (control points minus one), degree and knots of a spline channel.
fn spline_header(c: &mut Cursor<'_>) -> Result<(usize, usize, Vec<f32>)> {
    let n = usize::from(c.u16()?);
    let degree = usize::from(c.u8()?);
    let knots = c
        .take(n + degree + 2)?
        .iter()
        .map(|&k| f32::from(k))
        .collect();
    Ok((n, degree, knots))
}

/// Reads a translation or scale channel.
fn read_vector(c: &mut Cursor<'_>, flags: u8, bits16: bool, default: f32) -> Result<Channel<3>> {
    let spline = (flags >> 4) & 7;
    let fixed = flags & 7;
    if spline == 0 {
        let mut v = [default; 3];
        for (i, x) in v.iter_mut().enumerate() {
            if fixed & (1 << i) != 0 {
                *x = c.f32()?;
            }
        }
        return Ok(Channel::Const(v));
    }
    let (n, degree, knots) = spline_header(c)?;
    c.align(4);
    let mut lo = [default; 3];
    let mut hi = [default; 3];
    for i in 0..3 {
        if spline & (1 << i) != 0 {
            lo[i] = c.f32()?;
            hi[i] = c.f32()?;
        } else if fixed & (1 << i) != 0 {
            lo[i] = c.f32()?;
            hi[i] = lo[i];
        }
    }
    let max = if bits16 { 65535.0 } else { 255.0 };
    let count = (0..3).filter(|i| spline & (1 << i) != 0).count();
    let size = if bits16 { 2 } else { 1 };
    // Bounds-check the whole run before allocating for it.
    let raw = c.take((n + 1) * count * size)?;
    let mut points = Vec::with_capacity(n + 1);
    let mut at = 0;
    for _ in 0..=n {
        let mut p = lo;
        for i in 0..3 {
            if spline & (1 << i) != 0 {
                let q = if bits16 {
                    f32::from(u16::from_le_bytes([raw[at], raw[at + 1]]))
                } else {
                    f32::from(raw[at])
                };
                at += size;
                p[i] = lo[i] + (hi[i] - lo[i]) * (q / max);
            }
        }
        points.push(p);
    }
    c.align(4);
    Ok(Channel::Spline(Spline::new(degree, knots, points)?))
}

fn quat(c: &mut Cursor<'_>, format: RotationFormat) -> Result<[f32; 4]> {
    let b = c.take(format.size())?;
    quant::decode(format, b)
        .ok_or_else(|| HkxError::Animation(format!("rotation format {format:?} not supported")))
}

fn read_rotation(c: &mut Cursor<'_>, flags: u8, format: RotationFormat) -> Result<Channel<4>> {
    let out = if flags & 0xF0 != 0 {
        let (n, degree, knots) = spline_header(c)?;
        c.align(format.align());
        // Bounds-check before allocating.
        let raw = c.take((n + 1) * format.size())?;
        let mut points = Vec::with_capacity(n + 1);
        for b in raw.chunks_exact(format.size()) {
            points.push(quant::decode(format, b).ok_or_else(|| {
                HkxError::Animation(format!("rotation format {format:?} not supported"))
            })?);
        }
        // Neighbouring control points in one hemisphere, so blending
        // takes the short way (q and -q are the same rotation).
        for i in 1..points.len() {
            let d: f32 = points[i]
                .iter()
                .zip(&points[i - 1])
                .map(|(a, b)| a * b)
                .sum();
            if d < 0.0 {
                points[i] = points[i].map(|x| -x);
            }
        }
        Channel::Spline(Spline::new(degree, knots, points)?)
    } else if flags & 0x0F != 0 {
        c.align(format.align());
        Channel::Const(quat(c, format)?)
    } else {
        Channel::Const([0.0, 0.0, 0.0, 1.0])
    };
    c.align(4);
    Ok(out)
}

impl SplineAnimation {
    /// Decodes every block of `data` (the animation's byte array).
    /// `budget` caps the bytes all decodes of one file may read (blocks or
    /// animations sharing bytes would otherwise multiply the work); what
    /// this one reads is taken from it.
    pub fn decode(
        params: SplineParams,
        block_offsets: &[u32],
        data: &[u8],
        budget: &mut usize,
    ) -> Result<SplineAnimation> {
        let tracks = params.transform_tracks;
        if tracks > MAX_TRACKS || params.float_tracks > MAX_TRACKS {
            return Err(HkxError::Animation(format!("{tracks} tracks")));
        }
        if params.num_blocks == 0 || params.num_blocks > block_offsets.len() {
            return Err(HkxError::Animation(format!(
                "{} blocks, {} offsets",
                params.num_blocks,
                block_offsets.len()
            )));
        }
        if !(params.frame_duration > 0.0 && params.block_duration > 0.0)
            || !params.duration.is_finite()
        {
            return Err(HkxError::Animation(format!(
                "frame duration {}, block duration {}",
                params.frame_duration, params.block_duration
            )));
        }
        if params.mask_and_quantization_size < 4 * tracks + params.float_tracks {
            return Err(HkxError::Animation(format!(
                "mask size {} for {tracks} tracks",
                params.mask_and_quantization_size
            )));
        }
        let mut blocks = Vec::with_capacity(params.num_blocks);
        let mut block_spans = Vec::with_capacity(params.num_blocks);
        let mut rotation_formats = 0u8;
        for &start in &block_offsets[..params.num_blocks] {
            let start = start as usize;
            let masks =
                data.get(start..start.saturating_add(4 * tracks))
                    .ok_or(HkxError::Truncated {
                        what: "track masks",
                        offset: start,
                    })?;
            let mut c = Cursor {
                data,
                pos: start + params.mask_and_quantization_size,
            };
            c.align(4);
            let mut block = Vec::with_capacity(tracks);
            for m in masks.as_chunks::<4>().0 {
                let q = m[0];
                let rot = RotationFormat::from_bits((q >> 2) & 0xF).ok_or_else(|| {
                    HkxError::Animation(format!("rotation format {}", (q >> 2) & 0xF))
                })?;
                let translation = read_vector(&mut c, m[1], q & 3 == 1, 0.0)?;
                let rotation = read_rotation(&mut c, m[2], rot)?;
                if m[2] != 0 {
                    rotation_formats |= 1 << rot.bits();
                }
                let scale = read_vector(&mut c, m[3], (q >> 6) & 3 == 1, 1.0)?;
                block.push(TrackBlock {
                    translation,
                    rotation,
                    scale,
                });
            }
            *budget = budget
                .checked_sub(c.pos - start)
                .ok_or_else(|| HkxError::Animation("blocks or animations share data".into()))?;
            blocks.push(block);
            block_spans.push((start, c.pos));
        }
        Ok(SplineAnimation {
            params,
            blocks,
            block_spans,
            rotation_formats,
        })
    }

    /// The block and frame position (`u`, frames from the block start) of
    /// time `t`, clamped to the animation.
    pub fn locate(&self, t: f32) -> (usize, f32) {
        let p = &self.params;
        let t = if t.is_finite() {
            t.clamp(0.0, p.duration.max(0.0))
        } else {
            0.0
        };
        let last = self.blocks.len().saturating_sub(1);
        let b = ((t / p.block_duration) as usize).min(last);
        let local = t - b as f32 * p.block_duration;
        (b, local / p.frame_duration)
    }

    /// Writes every track's transform at time `t` into `out` (one per
    /// track; extra entries are left alone).
    pub fn sample(&self, t: f32, out: &mut [QsTransform]) {
        let (b, u) = self.locate(t);
        if let Some(block) = self.blocks.get(b) {
            for (o, track) in out.iter_mut().zip(block) {
                *o = track.eval(u);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(points: Vec<[f32; 1]>, degree: usize) -> Spline<1> {
        // Clamped, uniform interior knots.
        let m = points.len();
        let mut knots = vec![0.0; degree + 1];
        let inner = m - degree;
        for i in 1..inner {
            knots.push(i as f32);
        }
        knots.extend(std::iter::repeat_n(inner as f32, degree + 1));
        Spline::new(degree, knots, points).unwrap()
    }

    #[test]
    fn clamped_splines_interpolate_their_ends() {
        let s = line(vec![[1.0], [5.0], [-2.0], [3.0], [7.0]], 3);
        assert_eq!(s.eval(0.0), [1.0]);
        assert!((s.eval(2.0)[0] - 7.0).abs() < 1e-6);
        assert!((s.eval(99.0)[0] - 7.0).abs() < 1e-6, "clamped");
        assert_eq!(s.eval(-1.0), [1.0]);
    }

    #[test]
    fn linear_control_points_give_a_linear_cubic() {
        // Linear precision: control points at their Greville abscissae
        // (mean of knots i+1..=i+p) give back the line u -> u.
        let mut s = line(vec![[0.0]; 7], 3);
        for i in 0..7 {
            let g = (s.knots[i + 1] + s.knots[i + 2] + s.knots[i + 3]) / 3.0;
            s.points[i] = [g];
        }
        for k in 0..=16 {
            let u = k as f32 * 0.25;
            assert!((s.eval(u)[0] - u).abs() < 1e-5, "u {u}: {:?}", s.eval(u));
        }
    }

    #[test]
    fn degree_one_is_piecewise_linear() {
        let s = line(vec![[0.0], [10.0], [4.0]], 1);
        assert_eq!(s.eval(0.5), [5.0]);
        assert_eq!(s.eval(1.0), [10.0]);
        assert_eq!(s.eval(1.25), [8.5]);
    }

    #[test]
    fn constant_points_stay_constant_and_bad_splines_are_rejected() {
        let s = line(vec![[3.0]; 6], 2);
        for k in 0..20 {
            assert!((s.eval(k as f32 * 0.25)[0] - 3.0).abs() < 1e-6);
        }
        assert!(
            Spline::<1>::new(3, vec![0.0; 4], vec![[0.0]; 2]).is_err(),
            "too few points"
        );
        assert!(
            Spline::<1>::new(1, vec![0.0, 1.0, 0.5, 2.0], vec![[0.0]; 2]).is_err(),
            "decreasing"
        );
        assert!(
            Spline::<1>::new(9, vec![0.0; 20], vec![[0.0]; 10]).is_err(),
            "degree"
        );
    }
}

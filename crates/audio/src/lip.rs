//! `.lip` files: the lip-sync and face animation of a voice line, the
//! first part of a FUZ file ([`crate::fuz`]).
//!
//! Layout (public format notes; all little-endian):
//!
//! * header, 12 bytes: `u32` version (1), `u32` expanded size (the
//!   expanded body plus 16), `u32` active curve count (13 in humanoid
//!   files, 9 in creature ones; not needed here);
//! * the body is zero-run compressed: a `00` byte is followed by a `u16`
//!   count and the three bytes stand for that many zero bytes, every
//!   other byte is literal (a run may end inside a float);
//! * the expanded body is a `u32` frame count, an `i32` first frame, a
//!   `u32` target count, then `frame count * slots` `f32` values, one row
//!   of slots per frame at 30 frames per second.
//!
//! A humanoid row has 33 slots: 16 phonemes (`Aah`, `BigAah`, `BMP`,
//! `ChJSh`, `DST`, `Eee`, `Eh`, `FV`, `I`, `K`, `N`, `Oh`, `OohQ`, `R`,
//! `Th`, `W`), 14 modifiers (`BlinkLeft`, `BlinkRight`, `BrowDownLeft`,
//! `BrowDownRight`, `BrowInLeft`, `BrowInRight`, `BrowUpLeft`,
//! `BrowUpRight`, `LookDown`, `LookLeft`, `LookRight`, `LookUp`,
//! `SquintLeft`, `SquintRight`) and the head's pitch, roll and yaw in
//! radians. Creature files have 8 slots, which this crate does not read
//! further. The row for audio time `t` is `t * 30 - first frame`, rows
//! blend linearly and the ends hold. The slot names are inferred from the
//! morph names of the head files (TODO(unverified): the order, and the
//! signs of the head angles).

use crate::error::{AudioError, Result};

/// Frames per second of the grid.
pub const FPS: f32 = 30.0;
/// Slots of a humanoid row.
pub const SLOTS: usize = 33;

/// The phoneme morphs, slots 0 to 15.
pub const PHONEMES: [&str; 16] = [
    "Aah", "BigAah", "BMP", "ChJSh", "DST", "Eee", "Eh", "FV", "I", "K", "N", "Oh", "OohQ", "R",
    "Th", "W",
];

/// The modifier morphs, slots 16 to 29.
pub const MODIFIERS: [&str; 14] = [
    "BlinkLeft",
    "BlinkRight",
    "BrowDownLeft",
    "BrowDownRight",
    "BrowInLeft",
    "BrowInRight",
    "BrowUpLeft",
    "BrowUpRight",
    "LookDown",
    "LookLeft",
    "LookRight",
    "LookUp",
    "SquintLeft",
    "SquintRight",
];

/// A parsed lip file of a humanoid.
#[derive(Debug, Clone, PartialEq)]
pub struct Lip {
    /// The audio frame of the first row (mostly negative or zero).
    pub first_frame: i32,
    frames: usize,
    grid: Vec<f32>,
}

/// The face at one moment of a line.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LipFrame {
    /// Weights of [`PHONEMES`].
    pub phonemes: [f32; 16],
    /// Weights of [`MODIFIERS`].
    pub modifiers: [f32; 14],
    /// Head pitch, roll and yaw, radians.
    pub head: [f32; 3],
}

impl LipFrame {
    /// The morphs of the frame as `(name, weight)`: the phonemes and
    /// modifiers with a weight above zero.
    pub fn morphs(&self) -> Vec<(&'static str, f32)> {
        PHONEMES
            .iter()
            .zip(&self.phonemes)
            .chain(MODIFIERS.iter().zip(&self.modifiers))
            .filter(|(_, w)| **w > 0.0)
            .map(|(n, w)| (*n, *w))
            .collect()
    }
}

/// Expands the zero-run compression of `body` to `size` bytes.
fn expand(body: &[u8], size: usize) -> Result<Vec<u8>> {
    // A body byte stands for at most 21845 bytes (a 3-byte run of 65535).
    let mut out = Vec::with_capacity(size.min(body.len().saturating_mul(21845)));
    let mut i = 0;
    while i < body.len() {
        if body[i] == 0 {
            let n = body
                .get(i + 1..i + 3)
                .ok_or(AudioError::Format("lip zero run cut off"))?;
            let n = usize::from(u16::from_le_bytes([n[0], n[1]]));
            if out.len() + n > size {
                return Err(AudioError::Format("lip zero run past the size"));
            }
            out.resize(out.len() + n, 0);
            i += 3;
        } else {
            if out.len() >= size {
                return Err(AudioError::Format("lip body past the size"));
            }
            out.push(body[i]);
            i += 1;
        }
    }
    if out.len() != size {
        return Err(AudioError::Format("lip body shorter than its size"));
    }
    Ok(out)
}

impl Lip {
    /// Parses the lip part of a FUZ file. Creature files (8 slots) and
    /// empty ones are errors: the caller does without lips.
    pub fn parse(b: &[u8]) -> Result<Lip> {
        let word = |at: usize| -> Result<u32> {
            b.get(at..at + 4)
                .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
                .ok_or(AudioError::Format("lip header cut off"))
        };
        if word(0)? != 1 {
            return Err(AudioError::Format("lip version is not 1"));
        }
        let size = (word(4)? as usize)
            .checked_sub(16)
            .filter(|s| (12..(64 << 20)).contains(s))
            .ok_or(AudioError::Format("lip size out of range"))?;
        let body = expand(
            b.get(12..)
                .ok_or(AudioError::Format("lip header cut off"))?,
            size,
        )?;
        let at = |i: usize| u32::from_le_bytes([body[i], body[i + 1], body[i + 2], body[i + 3]]);
        let frames = at(0) as usize;
        let first_frame = at(4) as i32;
        let grid = &body[12..];
        if frames == 0 || grid.len() != frames * SLOTS * 4 {
            return Err(AudioError::Unsupported(format!(
                "lip grid of {} bytes for {frames} frames",
                grid.len()
            )));
        }
        let grid = grid
            .as_chunks::<4>()
            .0
            .iter()
            .map(|w| f32::from_le_bytes(*w))
            .map(|v| if v.is_finite() { v } else { 0.0 })
            .collect();
        Ok(Lip {
            first_frame,
            frames,
            grid,
        })
    }

    /// Seconds the animation covers.
    pub fn duration(&self) -> f32 {
        let end = i64::from(self.first_frame) + self.frames as i64;
        end.max(0) as f32 / FPS
    }

    fn row(&self, i: usize) -> &[f32] {
        let i = i.min(self.frames - 1);
        &self.grid[i * SLOTS..(i + 1) * SLOTS]
    }

    /// The face `t` seconds into the audio: the rows around it blended,
    /// the first and last held outside.
    pub fn sample(&self, t: f32) -> LipFrame {
        let x = (t * FPS - self.first_frame as f32).clamp(0.0, (self.frames - 1) as f32);
        let i = x.floor() as usize;
        let f = x - i as f32;
        let (a, b) = (self.row(i), self.row(i + 1));
        let v = |k: usize| a[k] + (b[k] - a[k]) * f;
        LipFrame {
            phonemes: std::array::from_fn(v),
            modifiers: std::array::from_fn(|k| v(16 + k)),
            head: std::array::from_fn(|k| v(30 + k)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A lip file of `rows` (33 values each), zero-run compressed.
    fn file(first: i32, rows: &[[f32; SLOTS]]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend((rows.len() as u32).to_le_bytes());
        body.extend(first.to_le_bytes());
        body.extend(16u32.to_le_bytes());
        for r in rows {
            for v in r {
                body.extend(v.to_le_bytes());
            }
        }
        compress(&body, 13)
    }

    /// A lip file of the expanded `body`, zero-run compressed.
    fn compress(body: &[u8], curves: u32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend(1u32.to_le_bytes());
        out.extend((body.len() as u32 + 16).to_le_bytes());
        out.extend(curves.to_le_bytes());
        let mut i = 0;
        while i < body.len() {
            if body[i] == 0 {
                let mut n = 0;
                while i + n < body.len() && body[i + n] == 0 && n < 0xffff {
                    n += 1;
                }
                out.push(0);
                out.extend((n as u16).to_le_bytes());
                i += n;
            } else {
                out.push(body[i]);
                i += 1;
            }
        }
        out
    }

    fn row(set: &[(usize, f32)]) -> [f32; SLOTS] {
        let mut r = [0.0; SLOTS];
        for &(k, v) in set {
            r[k] = v;
        }
        r
    }

    #[test]
    fn zero_runs_expand_and_may_end_inside_a_float() {
        // The format notes' example: `03 f0 00 01 00 3f` is `03 f0 00 3f`.
        assert_eq!(
            expand(&[3, 0xf0, 0, 1, 0, 0x3f], 4).unwrap(),
            vec![3, 0xf0, 0, 0x3f]
        );
        assert_eq!(expand(&[0, 4, 0], 4).unwrap(), vec![0; 4]);
        assert!(expand(&[0, 5, 0], 4).is_err(), "run past the size");
        assert!(expand(&[0, 1], 4).is_err(), "run cut off");
        assert!(expand(&[1, 2], 4).is_err(), "body too short");
        assert!(expand(&[1, 2, 3], 2).is_err(), "body too long");
    }

    #[test]
    fn a_grid_parses_and_samples_between_rows() {
        let b = file(
            -2,
            &[
                row(&[(0, 0.0)]),
                row(&[(0, 1.0), (16, 1.0), (31, 0.5)]),
                row(&[(5, 0.8)]),
            ],
        );
        let lip = Lip::parse(&b).unwrap();
        assert_eq!(lip.first_frame, -2);
        // Three rows from frame -2: the animation ends at frame 1.
        assert!((lip.duration() - 1.0 / 30.0).abs() < 1e-6);
        // Audio time 0 is frame 0, which is row 2 of the file.
        let f = lip.sample(0.0);
        assert_eq!(f.phonemes[5], 0.8);
        // Row 0 starts at -2 frames: before it the first row is held.
        assert_eq!(lip.sample(-1.0).phonemes[0], 0.0);
        // Halfway between rows 0 and 1: audio time -1.5 frames.
        let f = lip.sample(-1.5 / FPS);
        assert!((f.phonemes[0] - 0.5).abs() < 1e-5);
        assert!((f.modifiers[0] - 0.5).abs() < 1e-5);
        assert!((f.head[1] - 0.25).abs() < 1e-5);
        let f = lip.sample(-1.0 / FPS);
        assert_eq!(f.phonemes[0], 1.0);
        // Past the end the last row holds.
        assert_eq!(lip.sample(5.0).phonemes[5], 0.8);
    }

    #[test]
    fn morphs_name_the_slots_above_zero() {
        let lip = Lip::parse(&file(0, &[row(&[(2, 0.5), (17, 0.25), (11, 0.0)])])).unwrap();
        assert_eq!(
            lip.sample(0.0).morphs(),
            vec![("BMP", 0.5), ("BlinkRight", 0.25)]
        );
    }

    #[test]
    fn bad_files_are_errors() {
        assert!(Lip::parse(&[]).is_err());
        let mut b = file(0, &[row(&[(0, 1.0)])]);
        b[0] = 2;
        assert!(Lip::parse(&b).is_err(), "version");
        // A creature grid (8 slots).
        let mut body = Vec::new();
        body.extend(1u32.to_le_bytes());
        body.extend(0i32.to_le_bytes());
        body.extend(8u32.to_le_bytes());
        body.extend([1u8; 32]);
        let c = compress(&body, 9);
        assert!(matches!(Lip::parse(&c), Err(AudioError::Unsupported(_))));
        // Huge claimed size: no allocation.
        let mut h = file(0, &[row(&[])]);
        h[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Lip::parse(&h).is_err());
    }

    #[test]
    fn a_header_of_eight_to_eleven_bytes_is_an_error_not_a_panic() {
        let full = file(0, &[row(&[(0, 1.0)])]);
        for len in 0..=12 {
            assert!(Lip::parse(&full[..len]).is_err(), "{len} bytes");
        }
        // The size word is valid but the body is missing.
        let mut h = Vec::new();
        h.extend(1u32.to_le_bytes());
        h.extend(100u32.to_le_bytes());
        for extra in 0..=3 {
            let mut b = h.clone();
            b.extend(vec![0u8; extra]);
            assert!(Lip::parse(&b).is_err(), "{} bytes", 8 + extra);
        }
    }

    #[test]
    fn a_hostile_first_frame_does_not_overflow_the_duration() {
        let mut body = Vec::new();
        body.extend(1u32.to_le_bytes());
        body.extend(i32::MAX.to_le_bytes());
        body.extend(16u32.to_le_bytes());
        body.extend([0x3fu8; SLOTS * 4]);
        let lip = Lip::parse(&compress(&body, 13)).unwrap();
        assert!(lip.duration() > 0.0);
        let _ = lip.sample(0.0);
    }
}

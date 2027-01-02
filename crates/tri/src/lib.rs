//! FaceGen TRI files (`FRTRI003`), the morph files of Skyrim head parts.
//!
//! Layout (the public FaceGen TRI format notes; all little-endian):
//!
//! * header, 64 bytes: magic `FRTRI003`, then `i32` counts: vertices `V`,
//!   triangles `T`, quads `Q`, labelled vertices, labelled surface points,
//!   texture coordinates `X`, extension flags `E`, difference morphs,
//!   stat morphs, stat morph vertices `K`; 16 reserved bytes.
//! * `V + K` vertex positions (`f32 x3`; the `K` after the base belong to
//!   the stat morphs), `T x3` and `Q x4` `i32` indices;
//! * labelled vertices (`i32` index, string) and surface points (`i32`
//!   triangle, `f32 x3`, string); strings are an `i32` length in
//!   characters counting the trailing NUL, then the characters: 8-bit, or
//!   16-bit for the labels when `E` bit 1 is set;
//! * texture coordinates (`f32 x2`), only when `E` bit 0 is set: with
//!   `X` = 0 one per vertex (`V`), else `X` of them followed by per-facet
//!   indices into them (`T x3`, `Q x4` `i32`);
//! * difference morphs: name, `f32` scale, `V` deltas of `i16 x3` (a delta
//!   is the stored value times the scale);
//! * stat morphs: name, `i32` count, that many `i32` vertex indices (their
//!   positions are the next ones of the `K`).
//!
//! Skyrim's head part morph files carry only difference morphs over the
//! part's vertices, in the order of the part NIF's vertices.

use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum TriError {
    #[error("bad magic (not a FRTRI003 file)")]
    BadMagic,
    #[error("file too short: need {needed} bytes at {at}")]
    Truncated { at: usize, needed: usize },
    #[error("bad {what} count {value}")]
    BadCount { what: &'static str, value: i64 },
    #[error("morph file has {tri} vertices, the shape {shape}")]
    VertexCount { tri: usize, shape: usize },
}

pub type Result<T> = std::result::Result<T, TriError>;

const MAGIC: &[u8; 8] = b"FRTRI003";
const HEADER: usize = 64;

/// A difference morph: a delta per base vertex.
#[derive(Debug, Clone, PartialEq)]
pub struct DiffMorph {
    pub name: String,
    pub scale: f32,
    deltas: Vec<[i16; 3]>,
}

impl DiffMorph {
    /// A morph of `deltas` (one per base vertex) scaled by `scale`.
    pub fn new(name: impl Into<String>, scale: f32, deltas: Vec<[i16; 3]>) -> DiffMorph {
        DiffMorph {
            name: name.into(),
            scale,
            deltas,
        }
    }

    /// The delta of vertex `i` (zero past the end).
    pub fn delta(&self, i: usize) -> [f32; 3] {
        self.deltas
            .get(i)
            .map_or([0.0; 3], |d| d.map(|c| f32::from(c) * self.scale))
    }

    /// Adds the morph at `weight` to `positions` (one per base vertex).
    fn add(&self, weight: f32, positions: &mut [[f32; 3]]) {
        let s = self.scale * weight;
        for (p, d) in positions.iter_mut().zip(&self.deltas) {
            for (c, &dc) in p.iter_mut().zip(d) {
                *c += f32::from(dc) * s;
            }
        }
    }
}

/// A parsed morph file.
#[derive(Debug, Clone, PartialEq)]
pub struct Tri {
    base: Vec<[f32; 3]>,
    morphs: Vec<DiffMorph>,
}

/// Bounds-checked little-endian reads.
struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self
            .at
            .checked_add(n)
            .filter(|&e| e <= self.b.len())
            .ok_or(TriError::Truncated {
                at: self.at,
                needed: n,
            })?;
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }

    fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(
            self.take(4)?.try_into().unwrap_or([0; 4]),
        ))
    }

    fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_le_bytes(
            self.take(4)?.try_into().unwrap_or([0; 4]),
        ))
    }

    /// Skips `count` items of `size` bytes.
    fn skip(&mut self, count: usize, size: usize) -> Result<()> {
        let n = count.checked_mul(size).ok_or(TriError::BadCount {
            what: "item",
            value: count as i64,
        })?;
        self.take(n).map(|_| ())
    }

    /// Skips a string of `char_size`-byte characters.
    fn skip_string(&mut self, char_size: usize) -> Result<()> {
        let n = count(self.i32()?, "string length")?;
        self.skip(n, char_size)
    }

    fn string(&mut self) -> Result<String> {
        let n = count(self.i32()?, "string length")?;
        let s = self.take(n)?;
        let s = s.split(|&c| c == 0).next().unwrap_or_default();
        Ok(String::from_utf8_lossy(s).into_owned())
    }
}

fn count(v: i32, what: &'static str) -> Result<usize> {
    usize::try_from(v).map_err(|_| TriError::BadCount {
        what,
        value: i64::from(v),
    })
}

impl Tri {
    /// A morph file over `base`; morphs shorter than the base move only
    /// their first vertices.
    pub fn new(base: Vec<[f32; 3]>, morphs: Vec<DiffMorph>) -> Tri {
        Tri { base, morphs }
    }

    /// Parses a `FRTRI003` file. Counts are checked against the file size
    /// before anything is allocated.
    pub fn parse(bytes: &[u8]) -> Result<Tri> {
        if bytes.len() < MAGIC.len() || &bytes[..8] != MAGIC {
            return Err(TriError::BadMagic);
        }
        let mut r = Reader { b: bytes, at: 8 };
        let mut c = [0usize; 10];
        let names = [
            "vertex",
            "triangle",
            "quad",
            "labelled vertex",
            "labelled surface point",
            "texture coordinate",
            "extension",
            "difference morph",
            "stat morph",
            "stat morph vertex",
        ];
        for (slot, what) in c.iter_mut().zip(names) {
            *slot = count(r.i32()?, what)?;
        }
        let [v, t, q, lv, ls, x, ext, diffs, stats, k] = c;
        r.at = HEADER;
        if bytes.len() < HEADER {
            return Err(TriError::Truncated {
                at: 0,
                needed: HEADER,
            });
        }
        let positions = r.take(v.checked_mul(12).ok_or(TriError::BadCount {
            what: "vertex",
            value: v as i64,
        })?)?;
        let base: Vec<[f32; 3]> = positions
            .as_chunks::<12>()
            .0
            .iter()
            .map(|p| {
                std::array::from_fn(|i| {
                    f32::from_le_bytes([p[i * 4], p[i * 4 + 1], p[i * 4 + 2], p[i * 4 + 3]])
                })
            })
            .collect();
        r.skip(k, 12)?;
        r.skip(t, 12)?;
        r.skip(q, 16)?;
        let label_char = if ext & 2 != 0 { 2 } else { 1 };
        for _ in 0..lv {
            r.i32()?;
            r.skip_string(label_char)?;
        }
        for _ in 0..ls {
            r.skip(1, 16)?;
            r.skip_string(label_char)?;
        }
        if ext & 1 != 0 {
            if x == 0 {
                r.skip(v, 8)?;
            } else {
                r.skip(x, 8)?;
                r.skip(t, 12)?;
                r.skip(q, 16)?;
            }
        }
        let mut morphs = Vec::new();
        for _ in 0..diffs {
            let name = r.string()?;
            let scale = r.f32()?;
            let raw = r.take(v * 6)?;
            let deltas = raw
                .as_chunks::<6>()
                .0
                .iter()
                .map(|d| std::array::from_fn(|i| i16::from_le_bytes([d[i * 2], d[i * 2 + 1]])))
                .collect();
            morphs.push(DiffMorph {
                name,
                scale,
                deltas,
            });
        }
        for _ in 0..stats {
            r.string()?;
            let n = count(r.i32()?, "stat morph vertex")?;
            r.skip(n, 4)?;
        }
        Ok(Tri { base, morphs })
    }

    pub fn vertex_count(&self) -> usize {
        self.base.len()
    }

    /// The base vertex positions.
    pub fn base(&self) -> &[[f32; 3]] {
        &self.base
    }

    /// The difference morphs, in file order.
    pub fn morphs(&self) -> &[DiffMorph] {
        &self.morphs
    }

    /// The first morph named `name` (ASCII case-insensitive).
    pub fn morph(&self, name: &str) -> Option<&DiffMorph> {
        self.morphs
            .iter()
            .find(|m| m.name.eq_ignore_ascii_case(name))
    }

    /// Adds each named morph at its weight to `positions`, which must hold
    /// one position per base vertex; names the file lacks are skipped.
    /// Returns how many morphs were applied.
    pub fn apply<S: AsRef<str>>(
        &self,
        weights: &[(S, f32)],
        positions: &mut [[f32; 3]],
    ) -> Result<usize> {
        if positions.len() != self.base.len() {
            return Err(TriError::VertexCount {
                tri: self.base.len(),
                shape: positions.len(),
            });
        }
        let mut used = 0;
        for (name, w) in weights {
            if let Some(m) = self.morph(name.as_ref()) {
                m.add(*w, positions);
                used += 1;
            }
        }
        Ok(used)
    }
}

#[cfg(test)]
mod tests;

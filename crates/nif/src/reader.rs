//! Bounds-checked little-endian reader over a byte slice.

use crate::error::{NifError, Result};
use crate::math::{Matrix33, Transform, Vec3};

/// Reference to another block: `None` encodes the on-disk `-1`.
pub type Ref = Option<u32>;

pub(crate) struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    /// Absolute offset of `data[0]` in the file, for diagnostics.
    base: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(data: &'a [u8], base: usize) -> Self {
        Reader { data, pos: 0, base }
    }

    pub(crate) fn pos(&self) -> usize {
        self.pos
    }

    pub(crate) fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn truncated(&self, what: &'static str) -> NifError {
        NifError::Truncated {
            what,
            offset: self.base + self.pos,
        }
    }

    pub(crate) fn bytes(&mut self, n: usize, what: &'static str) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| self.truncated(what))?;
        let s = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| self.truncated(what))?;
        self.pos = end;
        Ok(s)
    }

    fn array<const N: usize>(&mut self, what: &'static str) -> Result<[u8; N]> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.bytes(N, what)?);
        Ok(out)
    }

    pub(crate) fn u8(&mut self, what: &'static str) -> Result<u8> {
        Ok(self.array::<1>(what)?[0])
    }
    pub(crate) fn bool(&mut self, what: &'static str) -> Result<bool> {
        Ok(self.u8(what)? != 0)
    }
    pub(crate) fn u16(&mut self, what: &'static str) -> Result<u16> {
        Ok(u16::from_le_bytes(self.array(what)?))
    }
    pub(crate) fn u32(&mut self, what: &'static str) -> Result<u32> {
        Ok(u32::from_le_bytes(self.array(what)?))
    }
    pub(crate) fn i32(&mut self, what: &'static str) -> Result<i32> {
        Ok(i32::from_le_bytes(self.array(what)?))
    }
    pub(crate) fn u64(&mut self, what: &'static str) -> Result<u64> {
        Ok(u64::from_le_bytes(self.array(what)?))
    }
    pub(crate) fn f32(&mut self, what: &'static str) -> Result<f32> {
        Ok(f32::from_le_bytes(self.array(what)?))
    }

    pub(crate) fn vec3(&mut self, what: &'static str) -> Result<Vec3> {
        Ok([self.f32(what)?, self.f32(what)?, self.f32(what)?])
    }
    pub(crate) fn vec2(&mut self, what: &'static str) -> Result<[f32; 2]> {
        Ok([self.f32(what)?, self.f32(what)?])
    }
    pub(crate) fn vec4(&mut self, what: &'static str) -> Result<[f32; 4]> {
        Ok([
            self.f32(what)?,
            self.f32(what)?,
            self.f32(what)?,
            self.f32(what)?,
        ])
    }
    pub(crate) fn matrix33(&mut self, what: &'static str) -> Result<Matrix33> {
        Ok([self.vec3(what)?, self.vec3(what)?, self.vec3(what)?])
    }

    /// NiTransform as stored in skin data: rotation, translation, scale.
    pub(crate) fn transform_rts(&mut self, what: &'static str) -> Result<Transform> {
        let rotation = self.matrix33(what)?;
        let translation = self.vec3(what)?;
        let scale = self.f32(what)?;
        Ok(Transform {
            translation,
            rotation,
            scale,
        })
    }

    /// Block reference; any negative value means "no block".
    pub(crate) fn block_ref(&mut self, what: &'static str) -> Result<Ref> {
        let v = self.i32(what)?;
        Ok(u32::try_from(v).ok())
    }

    /// A `u32` element count followed by that many block refs.
    pub(crate) fn ref_list(&mut self, what: &'static str) -> Result<Vec<Ref>> {
        let n = self.u32(what)?;
        let n = self.count(n, 4, what)?;
        (0..n).map(|_| self.block_ref(what)).collect()
    }

    /// Validates an element count against the bytes left, so a corrupt
    /// count can never trigger a huge allocation.
    pub(crate) fn count(&self, n: u32, elem_size: usize, what: &'static str) -> Result<usize> {
        let n = n as usize;
        match n.checked_mul(elem_size) {
            Some(total) if total <= self.remaining() => Ok(n),
            _ => Err(self.truncated(what)),
        }
    }

    /// `u32` length-prefixed string (nif.xml `SizedString`).
    pub(crate) fn sized_string(&mut self, what: &'static str) -> Result<String> {
        let n = self.u32(what)? as usize;
        let b = self.bytes(n, what)?;
        Ok(latin1(b))
    }

    /// `u8` length-prefixed string, usually null-terminated (nif.xml `ExportString`).
    pub(crate) fn export_string(&mut self, what: &'static str) -> Result<String> {
        let n = self.u8(what)? as usize;
        let b = self.bytes(n, what)?;
        let b = b.split(|&c| c == 0).next().unwrap_or(&[]);
        Ok(latin1(b))
    }
}

/// Decodes single-byte text. NIF strings are Windows-1252 in practice;
/// mapping bytes 1:1 to code points keeps ASCII exact and never fails.
pub(crate) fn latin1(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

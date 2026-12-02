//! Bounds-checked little-endian readers.

use crate::error::{EspError, Result};

/// Returns `data[offset..offset + len]` or an `UnexpectedEof` error.
/// `base` is the absolute offset of `data` within the file, for diagnostics.
pub(crate) fn slice(data: &[u8], offset: usize, len: usize, base: usize) -> Result<&[u8]> {
    offset
        .checked_add(len)
        .and_then(|end| data.get(offset..end))
        .ok_or(EspError::UnexpectedEof {
            offset: base + offset,
            needed: len,
            available: data.len().saturating_sub(offset),
        })
}

pub(crate) fn array<const N: usize>(data: &[u8], offset: usize, base: usize) -> Result<[u8; N]> {
    let s = slice(data, offset, N, base)?;
    let mut out = [0u8; N];
    out.copy_from_slice(s);
    Ok(out)
}

pub(crate) fn le_u16(b: &[u8], off: usize) -> u16 {
    match b.get(off..off + 2) {
        Some(&[a, c]) => u16::from_le_bytes([a, c]),
        _ => 0,
    }
}

pub(crate) fn le_u32(b: &[u8], off: usize) -> u32 {
    match b.get(off..off + 4) {
        Some(&[a, c, d, e]) => u32::from_le_bytes([a, c, d, e]),
        _ => 0,
    }
}

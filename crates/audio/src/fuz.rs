//! FUZ voice files (UESP, "Skyrim Mod:File Formats/FUZ"): `FUZE`, a `u32`
//! version (1), a `u32` lip data size, the lip data, then the audio (an
//! xWMA file in the vanilla archives) up to the end.

use crate::error::{AudioError, Result};
use crate::riff::u32_at;

/// The two parts of a FUZ file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fuz<'a> {
    pub version: u32,
    pub lip: &'a [u8],
    pub audio: &'a [u8],
}

impl<'a> Fuz<'a> {
    pub fn parse(b: &'a [u8]) -> Result<Fuz<'a>> {
        if b.len() < 12 || &b[..4] != b"FUZE" {
            return Err(AudioError::Format("not a FUZ file"));
        }
        let lip_len = u32_at(b, 8) as usize;
        let audio_at = 12usize
            .checked_add(lip_len)
            .filter(|&e| e <= b.len())
            .ok_or(AudioError::Format("FUZ lip size past the end"))?;
        Ok(Fuz {
            version: u32_at(b, 4),
            lip: &b[12..audio_at],
            audio: &b[audio_at..],
        })
    }

    /// Byte offset of the audio within the file.
    pub fn audio_offset(&self) -> usize {
        12 + self.lip.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_lip_and_audio() {
        let mut b = b"FUZE".to_vec();
        b.extend(1u32.to_le_bytes());
        b.extend(3u32.to_le_bytes());
        b.extend([7, 8, 9]);
        b.extend(b"RIFF");
        let f = Fuz::parse(&b).unwrap();
        assert_eq!(
            (f.version, f.lip, f.audio),
            (1, &[7u8, 8, 9][..], &b"RIFF"[..])
        );
        assert_eq!(f.audio_offset(), 15);
    }

    #[test]
    fn bad_sizes_are_errors() {
        let mut b = b"FUZE".to_vec();
        b.extend(1u32.to_le_bytes());
        b.extend(u32::MAX.to_le_bytes());
        assert!(Fuz::parse(&b).is_err());
        assert!(Fuz::parse(b"FUZE").is_err());
        assert!(Fuz::parse(b"RIFF00000000").is_err());
    }
}

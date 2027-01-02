//! RIFF container walking (Microsoft's "Resource Interchange File Format",
//! as documented with `WAVEFORMATEX` in the Windows SDK): a 12-byte header
//! (`RIFF`, size, form type) followed by `(id, u32 size, data)` chunks padded
//! to even sizes.

use crate::error::{AudioError, Result};

/// One chunk of a RIFF file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chunk<'a> {
    pub id: [u8; 4],
    pub data: &'a [u8],
}

/// The form type (`WAVE`, `XWMA`) and the top-level chunks of `bytes`.
pub fn chunks(bytes: &[u8]) -> Result<([u8; 4], Vec<Chunk<'_>>)> {
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" {
        return Err(AudioError::Format("not a RIFF file"));
    }
    let form = [bytes[8], bytes[9], bytes[10], bytes[11]];
    let mut out = Vec::new();
    let mut at = 12usize;
    while at + 8 <= bytes.len() {
        let id = [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]];
        let len = u32_at(bytes, at + 4) as usize;
        let start = at + 8;
        // Some writers put a too-large size on the last chunk: clamp it.
        let end = start.saturating_add(len).min(bytes.len());
        out.push(Chunk {
            id,
            data: &bytes[start..end],
        });
        at = start.saturating_add(len).saturating_add(len & 1);
    }
    Ok((form, out))
}

pub(crate) fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

pub(crate) fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// `WAVEFORMATEX`: the `fmt ` chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaveFormat {
    pub tag: u16,
    pub channels: u16,
    pub sample_rate: u32,
    pub bytes_per_second: u32,
    pub block_align: u16,
    pub bits_per_sample: u16,
    /// Bytes after `cbSize` (codec-specific).
    pub extra: Vec<u8>,
}

impl WaveFormat {
    pub fn parse(d: &[u8]) -> Result<WaveFormat> {
        if d.len() < 16 {
            return Err(AudioError::Format("fmt chunk shorter than 16 bytes"));
        }
        let extra = if d.len() >= 18 {
            let cb = u16_at(d, 16) as usize;
            d[18..(18 + cb).min(d.len())].to_vec()
        } else {
            Vec::new()
        };
        let f = WaveFormat {
            tag: u16_at(d, 0),
            channels: u16_at(d, 2),
            sample_rate: u32_at(d, 4),
            bytes_per_second: u32_at(d, 8),
            block_align: u16_at(d, 12),
            bits_per_sample: u16_at(d, 14),
            extra,
        };
        if f.channels == 0 || f.sample_rate == 0 {
            return Err(AudioError::Format("zero channels or sample rate"));
        }
        Ok(f)
    }
}

#[cfg(test)]
pub(crate) fn riff(form: &[u8; 4], chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut body = form.to_vec();
    for (id, d) in chunks {
        body.extend_from_slice(*id);
        body.extend((d.len() as u32).to_le_bytes());
        body.extend_from_slice(d);
        if d.len() % 2 == 1 {
            body.push(0);
        }
    }
    let mut v = b"RIFF".to_vec();
    v.extend((body.len() as u32).to_le_bytes());
    v.extend(body);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walks_padded_chunks() {
        let b = riff(b"WAVE", &[(b"abc ", &[1, 2, 3]), (b"data", &[9, 9])]);
        let (form, c) = chunks(&b).unwrap();
        assert_eq!(&form, b"WAVE");
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].data, &[1, 2, 3]);
        assert_eq!(&c[1].id, b"data");
        assert_eq!(c[1].data, &[9, 9]);
    }

    #[test]
    fn oversized_last_chunk_is_clamped_and_garbage_rejected() {
        let mut b = riff(b"WAVE", &[(b"data", &[1, 2, 3, 4])]);
        let n = b.len();
        b[n - 8..n - 4].copy_from_slice(&1000u32.to_le_bytes());
        let (_, c) = chunks(&b).unwrap();
        assert_eq!(c[0].data, &[1, 2, 3, 4]);
        assert!(chunks(b"RIFX").is_err());
        assert!(chunks(&[0u8; 3]).is_err());
    }

    #[test]
    fn short_fmt_is_an_error() {
        assert!(WaveFormat::parse(&[0; 15]).is_err());
        let mut d = vec![0u8; 16];
        assert!(WaveFormat::parse(&d).is_err(), "zero channels");
        d[2] = 1;
        d[4] = 0x44;
        d[5] = 0xac;
        let f = WaveFormat::parse(&d).unwrap();
        assert_eq!((f.channels, f.sample_rate), (1, 44100));
    }
}

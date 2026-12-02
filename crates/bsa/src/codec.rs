//! Compression codecs: zlib for v104, LZ4 frame for v105.

use std::io::Read;

use crate::archive::Version;
use crate::error::{Error, Result};

/// Never pre-allocate more than this from an untrusted size field.
const MAX_PREALLOC: usize = 64 << 20;

/// Decompress `input`, which must expand to exactly `expected` bytes.
pub(crate) fn decompress(version: Version, input: &[u8], expected: u32) -> Result<Vec<u8>> {
    let expected_len = expected as usize;
    let mut out = Vec::with_capacity(expected_len.min(MAX_PREALLOC));
    // Read at most one byte more than expected so oversize output is detected
    // without unbounded allocation.
    let limit = u64::from(expected) + 1;
    let res = match version {
        Version::V104 => flate2::read::ZlibDecoder::new(input)
            .take(limit)
            .read_to_end(&mut out),
        Version::V105 => lz4_flex::frame::FrameDecoder::new(input)
            .take(limit)
            .read_to_end(&mut out),
    };
    res.map_err(|e| Error::Decompress(e.to_string()))?;
    if out.len() != expected_len {
        return Err(Error::SizeMismatch {
            expected: u64::from(expected),
            actual: out.len() as u64,
        });
    }
    Ok(out)
}

/// Compress `input` with the codec used by `version`.
#[cfg(any(test, feature = "writer"))]
pub(crate) fn compress(version: Version, input: &[u8]) -> Result<Vec<u8>> {
    use std::io::Write;
    match version {
        Version::V104 => {
            let mut enc =
                flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            enc.write_all(input)?;
            Ok(enc.finish()?)
        }
        Version::V105 => {
            let mut enc = lz4_flex::frame::FrameEncoder::new(Vec::new());
            enc.write_all(input)?;
            enc.finish()
                .map_err(|e| Error::Io(std::io::Error::other(e)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_both_codecs() {
        let data: Vec<u8> = (0..10_000u32).map(|i| (i % 251) as u8).collect();
        for v in [Version::V104, Version::V105] {
            let c = compress(v, &data).expect("compress");
            assert_eq!(
                decompress(v, &c, data.len() as u32).expect("decompress"),
                data
            );
        }
    }

    #[test]
    fn wrong_expected_size_is_error() {
        let data = vec![7u8; 1000];
        for v in [Version::V104, Version::V105] {
            let c = compress(v, &data).expect("compress");
            assert!(matches!(
                decompress(v, &c, 999),
                Err(Error::SizeMismatch { .. })
            ));
            assert!(matches!(
                decompress(v, &c, 1001),
                Err(Error::SizeMismatch { .. })
            ));
        }
    }

    #[test]
    fn garbage_is_error_not_panic() {
        for v in [Version::V104, Version::V105] {
            assert!(decompress(v, b"definitely not compressed", 100).is_err());
            assert!(decompress(v, b"", 100).is_err());
        }
    }
}

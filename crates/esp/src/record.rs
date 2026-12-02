//! Records: a header plus lazily decoded data.

use std::borrow::Cow;
use std::io::Read;

use flate2::read::ZlibDecoder;

use crate::bytes::array;
use crate::error::{EspError, Result};
use crate::header::{HEADER_SIZE, RecordHeader, Signature};
use crate::subrecord::Subrecords;

/// Record flag: data is zlib-compressed.
pub const FLAG_COMPRESSED: u32 = 0x0004_0000;

/// Upper bound on up-front allocation for decompression, so a corrupt
/// declared size cannot trigger a huge allocation.
const MAX_PREALLOC: usize = 16 << 20;

/// A record borrowing its (possibly compressed) data from the plugin buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Record<'a> {
    pub header: RecordHeader,
    data: &'a [u8],
    /// Absolute file offset of the record header.
    offset: usize,
}

impl<'a> Record<'a> {
    /// Builds a record view from a header and its raw data.
    pub fn new(header: RecordHeader, data: &'a [u8], offset: usize) -> Self {
        Record {
            header,
            data,
            offset,
        }
    }

    /// Parses a single record (header + data) from the start of `data`.
    pub fn parse(data: &'a [u8]) -> Result<Self> {
        Self::read(data, 0, 0).map(|(r, _)| r)
    }

    /// Reads a record at `data[off..]` (where `base` is the absolute offset of
    /// `data`), returning it and the offset just past its data.
    pub(crate) fn read(data: &'a [u8], off: usize, base: usize) -> Result<(Self, usize)> {
        let header = RecordHeader::read(data, off, base)?;
        if header.signature == Signature::GRUP {
            return Err(EspError::ExpectedRecord(base + off));
        }
        let start = off + HEADER_SIZE;
        let end = start
            .checked_add(header.data_size as usize)
            .filter(|&e| e <= data.len())
            .ok_or(EspError::BadRecordSize {
                offset: base + off,
                size: header.data_size,
            })?;
        Ok((Record::new(header, &data[start..end], base + off), end))
    }

    pub fn signature(&self) -> Signature {
        self.header.signature
    }

    pub fn form_id(&self) -> u32 {
        self.header.form_id
    }

    pub fn flags(&self) -> u32 {
        self.header.flags
    }

    /// Absolute offset of the record header in the file.
    pub fn offset(&self) -> usize {
        self.offset
    }

    pub fn is_compressed(&self) -> bool {
        self.header.flags & FLAG_COMPRESSED != 0
    }

    /// Raw record data as stored on disk (compressed payload if compressed).
    pub fn raw_data(&self) -> &'a [u8] {
        self.data
    }

    /// Declared decompressed size, if the record is compressed.
    pub fn decompressed_size(&self) -> Result<Option<u32>> {
        if !self.is_compressed() {
            return Ok(None);
        }
        let b: [u8; 4] = array(self.data, 0, self.offset + HEADER_SIZE)?;
        Ok(Some(u32::from_le_bytes(b)))
    }

    /// Record data, inflating it if the record is compressed.
    /// Uncompressed records are returned borrowed with no copy.
    pub fn data(&self) -> Result<Cow<'a, [u8]>> {
        let Some(expected) = self.decompressed_size()? else {
            return Ok(Cow::Borrowed(self.data));
        };
        let expected = expected as usize;
        let mut out = Vec::with_capacity(expected.min(MAX_PREALLOC));
        ZlibDecoder::new(&self.data[4..])
            .take(expected as u64 + 1)
            .read_to_end(&mut out)
            .map_err(EspError::Decompress)?;
        if out.len() != expected {
            return Err(EspError::DecompressedSizeMismatch {
                expected,
                actual: out.len(),
            });
        }
        Ok(Cow::Owned(out))
    }

    /// Subrecords of an uncompressed record (zero-copy).
    /// Returns [`EspError::Compressed`] for compressed records; use
    /// [`data`](Self::data) and [`Subrecords::new`] for those.
    pub fn subrecords(&self) -> Result<Subrecords<'a>> {
        if self.is_compressed() {
            return Err(EspError::Compressed);
        }
        Ok(Subrecords::with_base(self.data, self.offset + HEADER_SIZE))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;

    fn body() -> Vec<u8> {
        let mut b = sub(b"EDID", b"IronSword\0");
        b.extend(sub(b"DATA", &[0x55; 200]));
        b
    }

    #[test]
    fn parses_uncompressed_record() {
        let bytes = record(b"WEAP", 0, 0x12EB7, &body());
        let r = Record::parse(&bytes).unwrap();
        assert_eq!(r.signature(), b"WEAP");
        assert_eq!(r.form_id(), 0x12EB7);
        assert!(!r.is_compressed());
        assert_eq!(r.raw_data(), &body()[..]);
        assert!(matches!(r.data().unwrap(), Cow::Borrowed(_)));
        assert_eq!(r.decompressed_size().unwrap(), None);
        let subs: Vec<_> = r.subrecords().unwrap().collect::<Result<_>>().unwrap();
        assert_eq!(subs.len(), 2);
        assert_eq!(subs[0].as_zstring(), "IronSword");
    }

    #[test]
    fn record_data_overrun_is_error() {
        let mut bytes = record(b"WEAP", 0, 1, &body());
        bytes.pop();
        assert!(matches!(
            Record::parse(&bytes),
            Err(EspError::BadRecordSize { .. })
        ));
    }

    #[test]
    fn parse_rejects_grup() {
        let g = group(*b"WEAP", 0, &[]);
        assert!(Record::parse(&g).is_err());
    }

    #[test]
    fn decompresses_compressed_record() {
        let bytes = compressed_record(b"NPC_", 0, 7, &body());
        let r = Record::parse(&bytes).unwrap();
        assert!(r.is_compressed());
        assert_eq!(r.decompressed_size().unwrap(), Some(body().len() as u32));
        assert!(matches!(r.subrecords(), Err(EspError::Compressed)));
        let d = r.data().unwrap();
        assert!(matches!(d, Cow::Owned(_)));
        assert_eq!(&d[..], &body()[..]);
        assert_eq!(Subrecords::new(&d).count(), 2);
    }

    #[test]
    fn wrong_declared_size_is_error() {
        let mut bytes = compressed_record(b"NPC_", 0, 7, &body());
        let wrong = (body().len() as u32 + 5).to_le_bytes();
        bytes[24..28].copy_from_slice(&wrong);
        let r = Record::parse(&bytes).unwrap();
        assert!(matches!(
            r.data(),
            Err(EspError::DecompressedSizeMismatch { .. })
        ));
        let smaller = (body().len() as u32 - 5).to_le_bytes();
        bytes[24..28].copy_from_slice(&smaller);
        let r = Record::parse(&bytes).unwrap();
        assert!(matches!(
            r.data(),
            Err(EspError::DecompressedSizeMismatch { .. })
        ));
    }

    #[test]
    fn huge_declared_size_does_not_allocate_or_panic() {
        let mut bytes = compressed_record(b"NPC_", 0, 7, &body());
        bytes[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
        let r = Record::parse(&bytes).unwrap();
        assert!(r.data().is_err());
    }

    #[test]
    fn corrupt_zlib_is_error() {
        let mut bytes = compressed_record(b"NPC_", 0, 7, &body());
        for b in &mut bytes[28..] {
            *b ^= 0xA5;
        }
        let r = Record::parse(&bytes).unwrap();
        assert!(r.data().is_err());
    }

    #[test]
    fn truncated_compressed_records_never_panic() {
        let full = compressed_record(b"NPC_", 0, 7, &body());
        for n in 24..full.len() {
            // Shrink the declared data size so the record header stays consistent.
            let mut b = full[..n].to_vec();
            b[4..8].copy_from_slice(&((n - 24) as u32).to_le_bytes());
            let r = Record::parse(&b).unwrap();
            assert!(r.data().is_err(), "len {n}");
        }
    }
}

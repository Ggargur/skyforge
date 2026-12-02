//! Subrecords (fields) inside record data.

use crate::bytes::{array, le_u16, le_u32};
use crate::error::{EspError, Result};
use crate::header::Signature;

/// A single subrecord borrowing its data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subrecord<'a> {
    pub signature: Signature,
    pub data: &'a [u8],
}

/// Iterator over the subrecords of (uncompressed) record data.
///
/// Handles the `XXXX` rule: an `XXXX` subrecord carries a u32 that is the
/// real size of the following subrecord, whose own u16 size field is 0.
/// After the first error the iterator is fused.
#[derive(Debug, Clone)]
pub struct Subrecords<'a> {
    data: &'a [u8],
    pos: usize,
    base: usize,
    failed: bool,
}

impl<'a> Subrecords<'a> {
    /// Iterates over `data`, which must be raw (decompressed) record data.
    pub fn new(data: &'a [u8]) -> Self {
        Self::with_base(data, 0)
    }

    /// Like [`new`](Self::new), reporting error offsets relative to `base`.
    pub fn with_base(data: &'a [u8], base: usize) -> Self {
        Subrecords {
            data,
            pos: 0,
            base,
            failed: false,
        }
    }
}

impl<'a> Subrecords<'a> {
    /// Reads a 6-byte subrecord header at the current position.
    fn read_header(&mut self) -> Result<(Signature, u16)> {
        let h: [u8; 6] = array(self.data, self.pos, self.base)?;
        self.pos += 6;
        Ok((Signature([h[0], h[1], h[2], h[3]]), le_u16(&h, 4)))
    }

    fn take(&mut self, header_off: usize, size: usize) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(size)
            .filter(|&e| e <= self.data.len())
            .ok_or(EspError::BadSubrecordSize {
                offset: self.base + header_off,
                size: size as u32,
            })?;
        let d = &self.data[self.pos..end];
        self.pos = end;
        Ok(d)
    }

    fn read_one(&mut self) -> Result<Subrecord<'a>> {
        let mut off = self.pos;
        let (mut signature, size) = self.read_header()?;
        let mut size = size as usize;
        if signature == Signature::XXXX {
            if size != 4 {
                return Err(EspError::BadSubrecordSize {
                    offset: self.base + off,
                    size: size as u32,
                });
            }
            let big = self.take(off, 4)?;
            size = le_u32(big, 0) as usize;
            off = self.pos;
            let (sig, _ignored) = self.read_header()?;
            signature = sig;
        }
        let data = self.take(off, size)?;
        Ok(Subrecord { signature, data })
    }
}

impl<'a> Iterator for Subrecords<'a> {
    type Item = Result<Subrecord<'a>>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.failed || self.pos >= self.data.len() {
            return None;
        }
        let r = self.read_one();
        if r.is_err() {
            self.failed = true;
        }
        Some(r)
    }
}

impl<'a> Subrecord<'a> {
    /// Interprets the data as a NUL-terminated (or unterminated) string,
    /// decoding bytes as Windows-1252/Latin-1 compatible characters.
    pub fn as_zstring(&self) -> String {
        decode_zstring(self.data)
    }
}

/// Decodes a Windows-1252 byte string up to the first NUL.
pub fn decode_zstring(data: &[u8]) -> String {
    let end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
    data[..end].iter().map(|&b| cp1252(b)).collect()
}

fn cp1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '\u{20ac}', '\u{81}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}',
        '\u{2021}', '\u{2c6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8d}', '\u{17d}',
        '\u{8f}', '\u{90}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}',
        '\u{2014}', '\u{2dc}', '\u{2122}', '\u{161}', '\u{203a}', '\u{153}', '\u{9d}', '\u{17e}',
        '\u{178}',
    ];
    match b {
        0x80..=0x9f => HIGH[(b - 0x80) as usize],
        _ => b as char,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::EspError;
    use crate::testutil::*;

    fn collect(data: &[u8]) -> Result<Vec<(Signature, Vec<u8>)>> {
        Subrecords::new(data)
            .map(|r| r.map(|s| (s.signature, s.data.to_vec())))
            .collect()
    }

    #[test]
    fn empty_data_yields_nothing() {
        assert!(collect(&[]).unwrap().is_empty());
    }

    #[test]
    fn parses_sequence_of_subrecords() {
        let mut d = sub(b"EDID", b"Foo\0");
        d.extend(sub(b"DATA", &[1, 2, 3, 4]));
        d.extend(sub(b"NONE", &[]));
        let v = collect(&d).unwrap();
        assert_eq!(v.len(), 3);
        assert_eq!(v[0], (Signature(*b"EDID"), b"Foo\0".to_vec()));
        assert_eq!(v[1], (Signature(*b"DATA"), vec![1, 2, 3, 4]));
        assert_eq!(v[2], (Signature(*b"NONE"), vec![]));
    }

    #[test]
    fn xxxx_extends_next_subrecord_size() {
        let big = vec![0xAB; 70_000];
        let mut d = sub(b"EDID", b"x\0");
        d.extend(big_sub(b"OFST", &big));
        d.extend(sub(b"DATA", &[9]));
        let v = collect(&d).unwrap();
        assert_eq!(v.len(), 3, "XXXX itself is not yielded");
        assert_eq!(v[1].0, Signature(*b"OFST"));
        assert_eq!(v[1].1.len(), 70_000);
        assert_eq!(v[2], (Signature(*b"DATA"), vec![9]));
    }

    #[test]
    fn xxxx_with_wrong_size_is_error() {
        let d = sub(b"XXXX", &[1, 2]);
        assert!(collect(&d).is_err());
    }

    #[test]
    fn xxxx_at_end_is_error() {
        let d = sub(b"XXXX", &10u32.to_le_bytes());
        assert!(collect(&d).is_err());
    }

    #[test]
    fn overrunning_size_is_error() {
        let mut d = sub(b"DATA", &[1, 2, 3, 4]);
        d.truncate(d.len() - 1);
        assert!(matches!(
            collect(&d),
            Err(EspError::BadSubrecordSize { size: 4, .. })
        ));
    }

    #[test]
    fn truncated_inputs_never_panic() {
        let mut d = sub(b"EDID", b"abc\0");
        d.extend(big_sub(b"OFST", &[7; 300]));
        d.extend(sub(b"DATA", &[1]));
        assert!(collect(&d).is_ok());
        for n in 0..d.len() {
            let r = collect(&d[..n]);
            // Truncation at a subrecord boundary is a valid shorter list.
            let boundaries = [0, 10, 10 + 10 + 6 + 300];
            if !boundaries.contains(&n) {
                assert!(r.is_err(), "len {n} should fail");
            }
        }
    }

    #[test]
    fn iterator_fuses_after_error() {
        let d = *b"AB";
        let mut it = Subrecords::new(&d);
        assert!(it.next().unwrap().is_err());
        assert!(it.next().is_none());
    }

    #[test]
    fn zstring_decoding() {
        let s = Subrecord {
            signature: Signature(*b"CNAM"),
            data: b"mcarofano\0",
        };
        assert_eq!(s.as_zstring(), "mcarofano");
        let s = Subrecord {
            signature: Signature(*b"CNAM"),
            data: b"abc",
        };
        assert_eq!(s.as_zstring(), "abc");
        let s = Subrecord {
            signature: Signature(*b"CNAM"),
            data: &[0x45, 0xE9, 0],
        };
        assert_eq!(s.as_zstring(), "E\u{e9}");
        assert_eq!(decode_zstring(&[0x93, b'q', 0x94]), "\u{201c}q\u{201d}");
    }
}

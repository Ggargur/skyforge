//! SWF container edits: decompress a movie and add tags to its first frame.
//!
//! Only the public SWF file format is used (SWF File Format Specification
//! v19): an 8-byte header (signature, version, file length), then the
//! frame rectangle, frame rate and frame count, then tags. Scaleform's
//! `GFX`/`CFX` signatures are the `FWS`/`CWS` ones with other letters.

use std::io::Read;

use crate::UiError;

/// Tag codes used here (SWF spec, "Tag codes").
pub const TAG_END: u16 = 0;
pub const TAG_SHOW_FRAME: u16 = 1;
pub const TAG_DO_ACTION: u16 = 12;
pub const TAG_IMPORT_ASSETS: u16 = 57;
pub const TAG_IMPORT_ASSETS2: u16 = 71;

/// A decompressed movie.
#[derive(Debug, Clone, PartialEq)]
pub struct SwfFile {
    /// `b"FWS"` or `b"GFX"`: the uncompressed signature to write back.
    pub signature: [u8; 3],
    pub version: u8,
    /// Everything after the 8-byte header: rectangle, rate, count, tags.
    pub body: Vec<u8>,
}

/// One tag's place in [`SwfFile::body`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TagSpan {
    pub code: u16,
    /// Offset of the tag header.
    pub start: usize,
    /// Offset of the tag data (after the short or long header).
    pub data: usize,
    /// One past the tag's last byte.
    pub end: usize,
}

impl SwfFile {
    /// Reads an `FWS`/`GFX` (stored) or `CWS`/`CFX` (zlib) movie.
    pub fn parse(bytes: &[u8]) -> Result<SwfFile, UiError> {
        if bytes.len() < 8 {
            return Err(UiError::Swf("shorter than the SWF header".into()));
        }
        let (signature, compressed) = match &bytes[..3] {
            b"FWS" => (*b"FWS", false),
            b"GFX" => (*b"GFX", false),
            b"CWS" => (*b"FWS", true),
            b"CFX" => (*b"GFX", true),
            s => {
                return Err(UiError::Swf(format!(
                    "unsupported signature {:?}",
                    String::from_utf8_lossy(s)
                )));
            }
        };
        let version = bytes[3];
        let total = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
        let body = if compressed {
            let mut out = Vec::with_capacity(total.saturating_sub(8));
            flate2::read::ZlibDecoder::new(&bytes[8..])
                .read_to_end(&mut out)
                .map_err(|e| UiError::Swf(format!("zlib: {e}")))?;
            out
        } else {
            bytes[8..].to_vec()
        };
        Ok(SwfFile {
            signature,
            version,
            body,
        })
    }

    /// Offset of the first tag: past the rectangle (5-bit field size, four
    /// fields, byte aligned), the frame rate and the frame count.
    pub fn tags_start(&self) -> Result<usize, UiError> {
        let first = *self
            .body
            .first()
            .ok_or_else(|| UiError::Swf("empty body".into()))?;
        let nbits = usize::from(first >> 3);
        let start = (5 + 4 * nbits).div_ceil(8) + 4;
        if start > self.body.len() {
            return Err(UiError::Swf("truncated header".into()));
        }
        Ok(start)
    }

    /// The main timeline's tags, up to and including `End`.
    pub fn tags(&self) -> Result<Vec<TagSpan>, UiError> {
        let mut pos = self.tags_start()?;
        let b = &self.body;
        let mut out = Vec::new();
        while pos + 2 <= b.len() {
            let head = u16::from_le_bytes([b[pos], b[pos + 1]]);
            let code = head >> 6;
            let mut len = usize::from(head & 0x3f);
            let mut data = pos + 2;
            if len == 0x3f {
                let l = b
                    .get(pos + 2..pos + 6)
                    .ok_or_else(|| UiError::Swf("truncated long tag header".into()))?;
                len = u32::from_le_bytes([l[0], l[1], l[2], l[3]]) as usize;
                data = pos + 6;
            }
            let end = data
                .checked_add(len)
                .filter(|&e| e <= b.len())
                .ok_or_else(|| UiError::Swf(format!("tag {code} overruns the file")))?;
            out.push(TagSpan {
                code,
                start: pos,
                data,
                end,
            });
            pos = end;
            if code == TAG_END {
                break;
            }
        }
        Ok(out)
    }

    /// `ImportAssets`/`ImportAssets2` of the main timeline: each source
    /// URL with the names imported from it.
    pub fn imports(&self) -> Result<Vec<(String, Vec<String>)>, UiError> {
        let mut out = Vec::new();
        for t in self.tags()? {
            if t.code != TAG_IMPORT_ASSETS && t.code != TAG_IMPORT_ASSETS2 {
                continue;
            }
            let d = &self.body[t.data..t.end];
            let mut pos = 0;
            let cstr = |pos: &mut usize| -> Option<String> {
                let len = d.get(*pos..)?.iter().position(|&b| b == 0)?;
                let s = String::from_utf8_lossy(&d[*pos..*pos + len]).into_owned();
                *pos += len + 1;
                Some(s)
            };
            let Some(url) = cstr(&mut pos) else { continue };
            if t.code == TAG_IMPORT_ASSETS2 {
                pos += 2; // reserved
            }
            let Some(c) = d.get(pos..pos + 2) else {
                continue;
            };
            let count = u16::from_le_bytes([c[0], c[1]]);
            pos += 2;
            let mut names = Vec::new();
            for _ in 0..count {
                pos += 2; // character id
                match cstr(&mut pos) {
                    Some(n) => names.push(n),
                    None => break,
                }
            }
            out.push((url, names));
        }
        Ok(out)
    }

    /// Inserts `tag` (a complete tag, header included) just before the
    /// first `ShowFrame`, so it runs with frame 1's other actions.
    pub fn insert_in_first_frame(&mut self, tag: &[u8]) -> Result<(), UiError> {
        let tags = self.tags()?;
        let at = tags
            .iter()
            .find(|t| t.code == TAG_SHOW_FRAME || t.code == TAG_END)
            .map(|t| t.start)
            .ok_or_else(|| UiError::Swf("no frame".into()))?;
        self.body.splice(at..at, tag.iter().copied());
        Ok(())
    }

    /// The movie as an uncompressed file.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.body.len() + 8);
        out.extend_from_slice(&self.signature);
        out.push(self.version);
        out.extend_from_slice(&((self.body.len() + 8) as u32).to_le_bytes());
        out.extend_from_slice(&self.body);
        out
    }
}

/// A tag with the long header (always valid; short only fits < 63 bytes).
pub fn tag(code: u16, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 6);
    out.extend_from_slice(&((code << 6) | 0x3f).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    out
}

/// A minimal movie: `width`×`height` pixels, the given tags (each complete),
/// then `ShowFrame` and `End`. Used for the font library and in tests.
pub fn build_movie(version: u8, width: u32, height: u32, tags: &[Vec<u8>]) -> Vec<u8> {
    let mut body = rect_twips(width * 20, height * 20);
    body.extend_from_slice(&[0, 30]); // 30 fps (8.8 fixed)
    body.extend_from_slice(&1u16.to_le_bytes());
    for t in tags {
        body.extend_from_slice(t);
    }
    body.extend_from_slice(&tag(TAG_SHOW_FRAME, &[]));
    body.extend_from_slice(&[0, 0]);
    SwfFile {
        signature: *b"FWS",
        version,
        body,
    }
    .to_bytes()
}

/// RECT (0, w, 0, h) in twips with 16-bit fields.
fn rect_twips(w: u32, h: u32) -> Vec<u8> {
    let nbits = 16u32;
    let mut bits: Vec<bool> = Vec::new();
    let mut put = |v: u32, n: u32| {
        for i in (0..n).rev() {
            bits.push(v >> i & 1 == 1);
        }
    };
    put(nbits, 5);
    for v in [0, w, 0, h] {
        put(v, nbits);
    }
    bits.chunks(8)
        .map(|c| {
            c.iter()
                .enumerate()
                .fold(0u8, |acc, (i, &b)| acc | (u8::from(b) << (7 - i)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zlib(data: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        e.write_all(data).unwrap();
        e.finish().unwrap()
    }

    #[test]
    fn built_movie_round_trips_and_lists_its_tags() {
        let bytes = build_movie(10, 1280, 720, &[tag(9, &[1, 2, 3])]);
        let swf = SwfFile::parse(&bytes).unwrap();
        assert_eq!(swf.version, 10);
        assert_eq!(swf.to_bytes(), bytes);
        let codes: Vec<u16> = swf.tags().unwrap().iter().map(|t| t.code).collect();
        assert_eq!(codes, vec![9, TAG_SHOW_FRAME, TAG_END]);
        let t = swf.tags().unwrap()[0];
        assert_eq!(&swf.body[t.data..t.end], &[1, 2, 3]);
    }

    #[test]
    fn compressed_scaleform_movies_decompress_and_keep_their_letters() {
        let plain = build_movie(15, 64, 64, &[]);
        let mut cfx = b"CFX".to_vec();
        cfx.extend_from_slice(&plain[3..8]);
        cfx.extend_from_slice(&zlib(&plain[8..]));
        let swf = SwfFile::parse(&cfx).unwrap();
        assert_eq!(&swf.signature, b"GFX");
        assert_eq!(swf.version, 15);
        assert_eq!(&swf.to_bytes()[3..], &plain[3..]);
    }

    #[test]
    fn inserted_tag_lands_before_the_first_show_frame() {
        let bytes = build_movie(10, 8, 8, &[tag(9, &[0, 0, 0])]);
        let mut swf = SwfFile::parse(&bytes).unwrap();
        swf.insert_in_first_frame(&tag(TAG_DO_ACTION, &[0]))
            .unwrap();
        let codes: Vec<u16> = swf.tags().unwrap().iter().map(|t| t.code).collect();
        assert_eq!(codes, vec![9, TAG_DO_ACTION, TAG_SHOW_FRAME, TAG_END]);
        // The header's length follows the new body.
        let out = swf.to_bytes();
        assert_eq!(
            u32::from_le_bytes(out[4..8].try_into().unwrap()) as usize,
            out.len()
        );
    }

    #[test]
    fn lists_imports_of_both_versions() {
        let mut v1 = b"lib.swf\0".to_vec();
        v1.extend_from_slice(&1u16.to_le_bytes());
        v1.extend_from_slice(&5u16.to_le_bytes());
        v1.extend_from_slice(b"$A\0");
        let mut v2 = b"gfxfontlib.swf\0".to_vec();
        v2.extend_from_slice(&[1, 0]);
        v2.extend_from_slice(&2u16.to_le_bytes());
        v2.extend_from_slice(&6u16.to_le_bytes());
        v2.extend_from_slice(b"$B\0");
        v2.extend_from_slice(&7u16.to_le_bytes());
        v2.extend_from_slice(b"$C\0");
        let bytes = build_movie(
            10,
            8,
            8,
            &[tag(TAG_IMPORT_ASSETS, &v1), tag(TAG_IMPORT_ASSETS2, &v2)],
        );
        assert_eq!(
            SwfFile::parse(&bytes).unwrap().imports().unwrap(),
            vec![
                ("lib.swf".to_string(), vec!["$A".to_string()]),
                (
                    "gfxfontlib.swf".to_string(),
                    vec!["$B".to_string(), "$C".to_string()]
                ),
            ]
        );
    }

    #[test]
    fn rejects_garbage_and_overrunning_tags() {
        assert!(SwfFile::parse(b"NOPE1234").is_err());
        let mut bytes = build_movie(10, 8, 8, &[tag(9, &[0; 4])]);
        let swf = SwfFile::parse(&bytes).unwrap();
        let first = swf.tags().unwrap()[0];
        // Claim a huge length for the first tag.
        bytes[8 + first.start + 2..8 + first.start + 6].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(SwfFile::parse(&bytes).unwrap().tags().is_err());
    }
}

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
pub const TAG_DO_INIT_ACTION: u16 = 59;
/// Tags that must stay at the very start of a movie.
const TAG_FILE_ATTRIBUTES: u16 = 69;
const TAG_METADATA: u16 = 77;
pub const TAG_IMPORT_ASSETS: u16 = 57;
pub const TAG_IMPORT_ASSETS2: u16 = 71;
pub const TAG_DEFINE_EDIT_TEXT: u16 = 37;

/// `DefineEditText` flags (SWF spec, as the bytes read little-endian).
mod edit_text {
    pub const HAS_FONT: u16 = 1 << 0;
    pub const HAS_MAX_LENGTH: u16 = 1 << 1;
    pub const HAS_TEXT_COLOR: u16 = 1 << 2;
    pub const READ_ONLY: u16 = 1 << 3;
    pub const HAS_TEXT: u16 = 1 << 7;
    pub const NO_SELECT: u16 = 1 << 12;
    pub const HTML: u16 = 1 << 9;
    pub const HAS_LAYOUT: u16 = 1 << 13;
    pub const HAS_FONT_CLASS: u16 = 1 << 15;
}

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

/// One `ImportAssets`/`ImportAssets2` tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    pub tag: TagSpan,
    pub url: String,
    /// The importing movie's character id and the exported name.
    pub assets: Vec<(u16, String)>,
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

    /// The stage's size in pixels, from the header's frame rectangle.
    pub fn stage_size(&self) -> Result<(i32, i32), UiError> {
        self.tags_start()?;
        let b = &self.body;
        let nbits = u32::from(b[0] >> 3);
        // Bit `i` of the rectangle, counted from the first byte's top bit.
        let bit = |i: u32| (b[(i / 8) as usize] >> (7 - i % 8)) & 1;
        let field = |n: u32| -> i64 {
            let start = 5 + n * nbits;
            let raw = (0..nbits).fold(0i64, |v, i| (v << 1) | i64::from(bit(start + i)));
            // Signed: sign-extend from `nbits`.
            if nbits > 0 && raw >> (nbits - 1) & 1 == 1 {
                raw - (1 << nbits)
            } else {
                raw
            }
        };
        let px = |twips: i64| i32::try_from(twips / 20).unwrap_or(i32::MAX);
        Ok((px(field(1) - field(0)), px(field(3) - field(2))))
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
        Ok(self
            .import_tags()?
            .into_iter()
            .map(|i| (i.url, i.assets.into_iter().map(|(_, n)| n).collect()))
            .collect())
    }

    /// The main timeline's import tags with what each imports.
    pub fn import_tags(&self) -> Result<Vec<Import>, UiError> {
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
            let mut assets = Vec::new();
            for _ in 0..count {
                let Some(&[a, b]) = d.get(pos..pos + 2) else {
                    break;
                };
                pos += 2;
                match cstr(&mut pos) {
                    Some(n) => assets.push((u16::from_le_bytes([a, b]), n)),
                    None => break,
                }
            }
            out.push(Import {
                tag: t,
                url,
                assets,
            });
        }
        Ok(out)
    }

    /// Replaces the tag at `span` (from [`SwfFile::tags`] of this body)
    /// with `tags` (complete tags, any number).
    pub fn replace_tag(&mut self, span: TagSpan, tags: &[u8]) {
        self.body.splice(span.start..span.end, tags.iter().copied());
    }

    /// Inserts `tag` (a complete tag, header included) as the first tag
    /// of frame 1, after only the file attributes and metadata, so the
    /// player reads it before any of the movie's own tags.
    pub fn insert_at_start(&mut self, tag: &[u8]) -> Result<(), UiError> {
        let tags = self.tags()?;
        let at = tags
            .iter()
            .find(|t| t.code != TAG_FILE_ATTRIBUTES && t.code != TAG_METADATA)
            .map(|t| t.start)
            .ok_or_else(|| UiError::Swf("no frame".into()))?;
        self.body.splice(at..at, tag.iter().copied());
        Ok(())
    }

    /// Moves the main timeline's `ImportAssets`/`ImportAssets2` tags to
    /// just before `End`; returns whether any moved.
    ///
    /// For a movie that is itself imported (the inventory menus import
    /// their lists from `Inventory components/*.swf`): Ruffle stops
    /// preloading a movie at its first import until that import loads,
    /// and does not resume preloading an imported movie, so a component
    /// that imports its fonts first would never reach the `ExportAssets`
    /// that hand its parts to the menu. Scaleform loads it all at once.
    pub fn imports_last(&mut self) -> Result<bool, UiError> {
        let tags = self.tags()?;
        let Some(end) = tags.iter().find(|t| t.code == TAG_END).map(|t| t.start) else {
            return Ok(false);
        };
        let imports: Vec<TagSpan> = tags
            .iter()
            .filter(|t| t.code == TAG_IMPORT_ASSETS || t.code == TAG_IMPORT_ASSETS2)
            .copied()
            .collect();
        if imports.is_empty() {
            return Ok(false);
        }
        let mut moved = Vec::new();
        let mut body = Vec::with_capacity(self.body.len());
        let mut pos = 0;
        for t in &imports {
            body.extend_from_slice(&self.body[pos..t.start]);
            moved.extend_from_slice(&self.body[t.start..t.end]);
            pos = t.end;
        }
        body.extend_from_slice(&self.body[pos..end]);
        body.extend_from_slice(&moved);
        body.extend_from_slice(&self.body[end..]);
        self.body = body;
        Ok(true)
    }

    /// Translates the `$` strings of the movie's text fields
    /// (`DefineEditText` initial text) with `t`; returns how many
    /// changed. Text fields are definitions, which only the main timeline
    /// holds. A field whose text is not UTF-8 is left alone.
    pub fn translate_texts(&mut self, t: &crate::Translations) -> Result<usize, UiError> {
        let tags = self.tags()?;
        let mut changed = Vec::new();
        for span in tags.iter().filter(|s| s.code == TAG_DEFINE_EDIT_TEXT) {
            if let Some(data) = translate_edit_text(&self.body[span.data..span.end], t) {
                changed.push((*span, tag(TAG_DEFINE_EDIT_TEXT, &data)));
            }
        }
        // From the last, so the earlier spans stay valid.
        for (span, new) in changed.iter().rev() {
            self.replace_tag(*span, new);
        }
        Ok(changed.len())
    }

    /// Sets `NoSelect` on every text field that cannot be typed in
    /// (`ReadOnly`); returns how many changed. Ruffle lets the mouse mark
    /// the text of any field without the flag, and a number of the game's
    /// read-only ones lack it (a perk's name among them).
    pub fn unselectable_texts(&mut self) -> Result<usize, UiError> {
        use edit_text::*;
        let mut changed = 0;
        for span in self.tags()? {
            if span.code != TAG_DEFINE_EDIT_TEXT {
                continue;
            }
            let data = &self.body[span.data..span.end];
            let Some((at, flags)) = edit_text_flags(data) else {
                continue;
            };
            if flags & READ_ONLY != 0 && flags & NO_SELECT == 0 {
                let at = span.data + at;
                self.body[at..at + 2].copy_from_slice(&(flags | NO_SELECT).to_le_bytes());
                changed += 1;
            }
        }
        Ok(changed)
    }

    /// Of each text field, in file order: whether it is read only, and
    /// whether its text cannot be selected.
    pub fn text_fields(&self) -> Result<Vec<(bool, bool)>, UiError> {
        use edit_text::*;
        Ok(self
            .tags()?
            .iter()
            .filter(|s| s.code == TAG_DEFINE_EDIT_TEXT)
            .filter_map(|s| edit_text_flags(&self.body[s.data..s.end]))
            .map(|(_, f)| (f & READ_ONLY != 0, f & NO_SELECT != 0))
            .collect())
    }

    /// The initial texts of the movie's text fields, in file order.
    pub fn edit_texts(&self) -> Result<Vec<String>, UiError> {
        Ok(self
            .tags()?
            .iter()
            .filter(|s| s.code == TAG_DEFINE_EDIT_TEXT)
            .filter_map(|s| {
                let d = &self.body[s.data..s.end];
                let (start, end, _) = edit_text_range(d)?;
                Some(String::from_utf8_lossy(&d[start..end]).into_owned())
            })
            .collect())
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

/// Where a `DefineEditText` tag's data holds its flags, and the flags.
fn edit_text_flags(d: &[u8]) -> Option<(usize, u16)> {
    let mut pos = 2; // character id
    // RECT: 5-bit field size, four fields, byte aligned.
    let nbits = usize::from(*d.get(pos)? >> 3);
    pos += (5 + 4 * nbits).div_ceil(8);
    let flags = u16::from_le_bytes(d.get(pos..pos + 2)?.try_into().ok()?);
    Some((pos, flags))
}

/// Where a `DefineEditText` tag's data holds its initial text (start,
/// end), and whether it is HTML; None without one, or when it does not
/// parse.
fn edit_text_range(d: &[u8]) -> Option<(usize, usize, bool)> {
    use edit_text::*;
    let (mut pos, flags) = edit_text_flags(d)?;
    pos += 2;
    if flags & HAS_TEXT == 0 {
        return None;
    }
    let cstr_end = |from: usize| -> Option<usize> {
        Some(from + d.get(from..)?.iter().position(|&b| b == 0)? + 1)
    };
    if flags & HAS_FONT != 0 {
        pos += 2;
    }
    if flags & HAS_FONT_CLASS != 0 {
        pos = cstr_end(pos)?;
    }
    if flags & (HAS_FONT | HAS_FONT_CLASS) != 0 {
        pos += 2; // height
    }
    if flags & HAS_TEXT_COLOR != 0 {
        pos += 4;
    }
    if flags & HAS_MAX_LENGTH != 0 {
        pos += 2;
    }
    if flags & HAS_LAYOUT != 0 {
        pos += 9;
    }
    let start = cstr_end(pos)?; // past the variable name
    let end = d.get(start..)?.iter().position(|&b| b == 0)? + start;
    Some((start, end, flags & HTML != 0))
}

/// A `DefineEditText` tag's data with its initial text translated; None
/// when it has no `$` text the tables have, or does not parse.
fn translate_edit_text(d: &[u8], t: &crate::Translations) -> Option<Vec<u8>> {
    let (start, end, html) = edit_text_range(d)?;
    let text = std::str::from_utf8(&d[start..end]).ok()?;
    let new = t.translate_static(text, html)?;
    let mut out = Vec::with_capacity(d.len() + new.len());
    out.extend_from_slice(&d[..start]);
    out.extend_from_slice(new.replace('\0', "").as_bytes());
    out.extend_from_slice(&d[end..]);
    Some(out)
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
    fn inserted_tag_lands_first_after_the_file_attributes() {
        let attrs = tag(TAG_FILE_ATTRIBUTES, &[0, 0, 0, 0]);
        let bytes = build_movie(10, 8, 8, &[attrs, tag(9, &[0, 0, 0])]);
        let mut swf = SwfFile::parse(&bytes).unwrap();
        swf.insert_at_start(&tag(TAG_DO_INIT_ACTION, &[0, 0, 0]))
            .unwrap();
        let codes: Vec<u16> = swf.tags().unwrap().iter().map(|t| t.code).collect();
        assert_eq!(
            codes,
            vec![
                TAG_FILE_ATTRIBUTES,
                TAG_DO_INIT_ACTION,
                9,
                TAG_SHOW_FRAME,
                TAG_END
            ]
        );
        // With no attributes it is the very first tag.
        let mut swf = SwfFile::parse(&build_movie(10, 8, 8, &[tag(9, &[0, 0, 0])])).unwrap();
        swf.insert_at_start(&tag(TAG_DO_INIT_ACTION, &[0, 0, 0]))
            .unwrap();
        assert_eq!(swf.tags().unwrap()[0].code, TAG_DO_INIT_ACTION);
        // The header's length follows the new body.
        let out = swf.to_bytes();
        assert_eq!(
            u32::from_le_bytes(out[4..8].try_into().unwrap()) as usize,
            out.len()
        );
    }

    #[test]
    fn imports_move_to_the_end_in_their_order() {
        let a = tag(TAG_IMPORT_ASSETS2, b"a.swf\0\x01\0\0\0");
        let b = tag(TAG_IMPORT_ASSETS, b"b.swf\0\0\0");
        let bytes = build_movie(10, 8, 8, &[a, tag(9, &[1]), b, tag(56, &[0, 0])]);
        let mut swf = SwfFile::parse(&bytes).unwrap();
        let before = swf.imports().unwrap();
        assert!(swf.imports_last().unwrap());
        let codes: Vec<u16> = swf.tags().unwrap().iter().map(|t| t.code).collect();
        assert_eq!(
            codes,
            vec![
                9,
                56,
                TAG_SHOW_FRAME,
                TAG_IMPORT_ASSETS2,
                TAG_IMPORT_ASSETS,
                TAG_END
            ]
        );
        assert_eq!(swf.imports().unwrap(), before);
        assert_eq!(swf.body.len(), SwfFile::parse(&bytes).unwrap().body.len());
        // Nothing to move.
        let mut plain = SwfFile::parse(&build_movie(10, 8, 8, &[tag(9, &[1])])).unwrap();
        assert!(!plain.imports_last().unwrap());
    }

    #[test]
    fn reads_the_stage_size_from_the_header() {
        let swf = SwfFile::parse(&build_movie(10, 1280, 720, &[])).unwrap();
        assert_eq!(swf.stage_size().unwrap(), (1280, 720));
        // 7-bit fields: x -20..20 twips (2 px), y 0..40 (2 px).
        let bits = ["00111", "1101100", "0010100", "0000000", "0101000"].concat();
        let mut body: Vec<u8> = bits
            .as_bytes()
            .chunks(8)
            .map(|c| {
                let byte = c.iter().fold(0u8, |v, &b| (v << 1) | (b - b'0'));
                byte << (8 - c.len())
            })
            .collect();
        body.extend_from_slice(&[0, 30, 1, 0]);
        let swf = SwfFile {
            signature: *b"FWS",
            version: 10,
            body,
        };
        assert_eq!(swf.stage_size().unwrap(), (2, 2));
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

    /// `DefineEditText` data: id 7, an empty RECT, a font and a layout,
    /// variable `v`, and `text` (HTML when `html`).
    fn edit_text_tag(text: &str, html: bool) -> Vec<u8> {
        use edit_text::*;
        let mut d = 7u16.to_le_bytes().to_vec();
        d.push(0); // RECT with 0-bit fields
        let mut flags = HAS_TEXT | HAS_FONT | HAS_LAYOUT | HAS_TEXT_COLOR;
        if html {
            flags |= HTML;
        }
        d.extend_from_slice(&flags.to_le_bytes());
        d.extend_from_slice(&3u16.to_le_bytes()); // font
        d.extend_from_slice(&240u16.to_le_bytes()); // height
        d.extend_from_slice(&[255, 255, 255, 255]); // colour
        d.extend_from_slice(&[0; 9]); // layout
        d.extend_from_slice(b"v\0");
        d.extend_from_slice(text.as_bytes());
        d.push(0);
        d
    }

    #[test]
    fn text_fields_get_their_dollar_text_translated() {
        let mut t = crate::Translations::default();
        t.insert("$Gold", "Septims");
        let bytes = build_movie(
            10,
            8,
            8,
            &[
                tag(TAG_DEFINE_EDIT_TEXT, &edit_text_tag("$Gold", false)),
                tag(TAG_DEFINE_EDIT_TEXT, &edit_text_tag("Plain", false)),
                tag(
                    TAG_DEFINE_EDIT_TEXT,
                    &edit_text_tag("<p><font face=\"$Font\">$Gold</font></p>", true),
                ),
            ],
        );
        let mut swf = SwfFile::parse(&bytes).unwrap();
        assert_eq!(swf.translate_texts(&t).unwrap(), 2);
        let texts: Vec<Vec<u8>> = swf
            .tags()
            .unwrap()
            .iter()
            .filter(|s| s.code == TAG_DEFINE_EDIT_TEXT)
            .map(|s| swf.body[s.data..s.end].to_vec())
            .collect();
        assert_eq!(texts[0], edit_text_tag("Septims", false));
        assert_eq!(texts[1], edit_text_tag("Plain", false));
        assert_eq!(
            texts[2],
            edit_text_tag("<p><font face=\"$Font\">Septims</font></p>", true)
        );
        // Truncated tags are left alone.
        assert_eq!(
            translate_edit_text(&edit_text_tag("$Gold", false)[..8], &t),
            None
        );
    }

    /// A loaded movie's read-only field answers `selectable` false, one
    /// typed in still true.
    #[test]
    fn a_loaded_movies_read_only_fields_are_unselectable() {
        use edit_text::*;
        let field = |id: u16, read_only: bool, name: &str| {
            let mut d = edit_text_tag("x", false);
            d[..2].copy_from_slice(&id.to_le_bytes());
            if read_only {
                d[3] |= READ_ONLY as u8;
            }
            // PlaceObject2: a character and its name.
            let mut p = vec![0x22, id as u8, 0];
            p.extend_from_slice(&id.to_le_bytes());
            p.extend_from_slice(name.as_bytes());
            p.push(0);
            [tag(TAG_DEFINE_EDIT_TEXT, &d), tag(26, &p)].concat()
        };
        let bytes = build_movie(
            10,
            64,
            64,
            &[field(1, true, "shown"), field(2, false, "typed")],
        );
        let null = ruffle_render::backend::null::NullRenderer::new(
            ruffle_render::backend::ViewportDimensions {
                width: 64,
                height: 64,
                scale_factor: 1.0,
            },
        );
        let vfs = sky_vfs::Vfs::builder().build().unwrap();
        let mut m = crate::Menu::with_budget(
            crate::UiAssets::from_vfs(std::sync::Arc::new(vfs)),
            "interface/t.swf",
            &bytes,
            Box::new(null),
            (64, 64),
            crate::ScriptBudget::MOD,
        )
        .unwrap();
        m.advance(std::time::Duration::from_millis(100));
        assert_eq!(m.get("_root.shown.selectable"), crate::Value::Bool(false));
        assert_eq!(m.get("_root.typed.selectable"), crate::Value::Bool(true));
    }

    #[test]
    fn read_only_text_fields_cannot_be_selected() {
        use edit_text::*;
        // The flags follow the id and the empty RECT.
        let field = |flags: u16| {
            let mut d = edit_text_tag("x", false);
            let was = u16::from_le_bytes([d[3], d[4]]);
            d[3..5].copy_from_slice(&(was | flags).to_le_bytes());
            tag(TAG_DEFINE_EDIT_TEXT, &d)
        };
        let short = tag(TAG_DEFINE_EDIT_TEXT, &[7, 0]);
        let tags = [
            field(READ_ONLY),
            field(0),
            field(READ_ONLY | NO_SELECT),
            short,
        ];
        let mut swf = SwfFile::parse(&build_movie(10, 8, 8, &tags)).unwrap();
        assert_eq!(swf.unselectable_texts().unwrap(), 1);
        assert_eq!(
            swf.text_fields().unwrap(),
            [(true, true), (false, false), (true, true)]
        );
        assert_eq!(swf.unselectable_texts().unwrap(), 0);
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

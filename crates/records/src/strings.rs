//! Localized string tables (.STRINGS, .DLSTRINGS, .ILSTRINGS).

use std::borrow::Cow;
use std::collections::HashMap;

use sky_esp::decode_zstring;

use crate::error::StringsError;

/// Which strings file a localized field indexes (ids are per file).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringTable {
    /// `.STRINGS`: names (FULL).
    Strings,
    /// `.DLSTRINGS`: long text (DESC, book text).
    DlStrings,
    /// `.ILSTRINGS`: dialogue/info text.
    IlStrings,
}

/// A string field: inline text (non-localized plugin) or a table id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LString<'a> {
    Inline(Cow<'a, str>),
    Id { id: u32, table: StringTable },
}

impl LString<'_> {
    /// The text, looking ids up in the field's own table of `tables`.
    pub fn resolve<'s>(&'s self, tables: &'s StringTables) -> Option<&'s str> {
        match self {
            LString::Inline(s) => Some(s),
            LString::Id { id, table } => tables.get(*table, *id),
        }
    }
}

/// Encoding of the string data block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringsKind {
    /// `.STRINGS`: NUL-terminated.
    ZString,
    /// `.DLSTRINGS` / `.ILSTRINGS`: u32 length prefix.
    LengthPrefixed,
}

/// One parsed strings file.
#[derive(Debug, Clone, Default)]
pub struct StringsFile {
    map: HashMap<u32, String>,
}

fn decode_text(b: &[u8]) -> String {
    match std::str::from_utf8(b) {
        Ok(s) => s.to_owned(),
        Err(_) => decode_zstring(b),
    }
}

fn rd(data: &[u8], at: usize) -> Option<u32> {
    let b = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

impl StringsFile {
    pub fn parse(data: &[u8], kind: StringsKind) -> Result<Self, StringsError> {
        let (count, size) = match (rd(data, 0), rd(data, 4)) {
            (Some(c), Some(s)) => (c, s),
            _ => return Err(StringsError::TooShort(data.len())),
        };
        let dir_end = (count as usize)
            .checked_mul(8)
            .and_then(|n| n.checked_add(8))
            .filter(|&e| e <= data.len())
            .ok_or(StringsError::DirectoryOverrun {
                count,
                len: data.len(),
            })?;
        let block = &data[dir_end..];
        if block.len() != size as usize {
            return Err(StringsError::DataSizeMismatch {
                declared: size,
                actual: block.len(),
            });
        }
        let mut map = HashMap::with_capacity(count as usize);
        for i in 0..count as usize {
            let (Some(id), Some(offset)) = (rd(data, 8 + i * 8), rd(data, 12 + i * 8)) else {
                return Err(StringsError::TooShort(data.len()));
            };
            let off = offset as usize;
            if off >= block.len() {
                return Err(StringsError::BadOffset { id, offset });
            }
            let text = match kind {
                StringsKind::ZString => {
                    let rest = &block[off..];
                    let end = rest
                        .iter()
                        .position(|&b| b == 0)
                        .ok_or(StringsError::Unterminated { id })?;
                    decode_text(&rest[..end])
                }
                StringsKind::LengthPrefixed => {
                    let len = rd(block, off).ok_or(StringsError::BadOffset { id, offset })?;
                    let start = off + 4;
                    let end = start
                        .checked_add(len as usize)
                        .filter(|&e| e <= block.len())
                        .ok_or(StringsError::BadLength { id, len })?;
                    let body = &block[start..end];
                    let body = body.strip_suffix(&[0]).unwrap_or(body);
                    decode_text(body)
                }
            };
            map.insert(id, text);
        }
        Ok(StringsFile { map })
    }

    pub fn get(&self, id: u32) -> Option<&str> {
        self.map.get(&id).map(String::as_str)
    }
    pub fn len(&self) -> usize {
        self.map.len()
    }
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

/// The three string tables of one plugin and language.
#[derive(Debug, Clone, Default)]
pub struct StringTables {
    pub strings: StringsFile,
    pub dlstrings: StringsFile,
    pub ilstrings: StringsFile,
}

impl StringTables {
    /// Builds tables from raw file contents; absent files are empty.
    pub fn from_bytes(
        strings: Option<&[u8]>,
        dlstrings: Option<&[u8]>,
        ilstrings: Option<&[u8]>,
    ) -> Result<Self, StringsError> {
        let p = |d: Option<&[u8]>, k| match d {
            Some(d) => StringsFile::parse(d, k),
            None => Ok(StringsFile::default()),
        };
        Ok(StringTables {
            strings: p(strings, StringsKind::ZString)?,
            dlstrings: p(dlstrings, StringsKind::LengthPrefixed)?,
            ilstrings: p(ilstrings, StringsKind::LengthPrefixed)?,
        })
    }

    /// Looks `id` up in one specific table.
    pub fn get(&self, table: StringTable, id: u32) -> Option<&str> {
        match table {
            StringTable::Strings => &self.strings,
            StringTable::DlStrings => &self.dlstrings,
            StringTable::IlStrings => &self.ilstrings,
        }
        .get(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(entries: &[(u32, &[u8])], prefixed: bool) -> Vec<u8> {
        let mut block = Vec::new();
        let mut dir = Vec::new();
        for (id, s) in entries {
            dir.push((*id, block.len() as u32));
            if prefixed {
                block.extend((s.len() as u32 + 1).to_le_bytes());
            }
            block.extend(*s);
            block.push(0);
        }
        let mut v = (entries.len() as u32).to_le_bytes().to_vec();
        v.extend((block.len() as u32).to_le_bytes());
        for (id, off) in dir {
            v.extend(id.to_le_bytes());
            v.extend(off.to_le_bytes());
        }
        v.extend(block);
        v
    }

    #[test]
    fn parses_strings_and_lookup() {
        let f = StringsFile::parse(
            &build(&[(1, b"Iron"), (7, b"Steel")], false),
            StringsKind::ZString,
        )
        .unwrap();
        assert_eq!(f.get(7), Some("Steel"));
        assert_eq!(f.get(2), None);
        assert_eq!(f.len(), 2);
    }

    #[test]
    fn parses_length_prefixed() {
        let f = StringsFile::parse(
            &build(&[(5, b"Long text"), (6, b"")], true),
            StringsKind::LengthPrefixed,
        )
        .unwrap();
        assert_eq!(f.get(5), Some("Long text"));
        assert_eq!(f.get(6), Some(""));
    }

    #[test]
    fn utf8_and_latin1() {
        let f = StringsFile::parse(
            &build(&[(1, "Ünï".as_bytes()), (2, &[0xE9])], false),
            StringsKind::ZString,
        )
        .unwrap();
        assert_eq!(f.get(1), Some("Ünï"));
        assert_eq!(f.get(2), Some("é"));
    }

    #[test]
    fn tables_resolve_lstrings() {
        let s = build(&[(1, b"A")], false);
        let d = build(&[(2, b"B")], true);
        let t = StringTables::from_bytes(Some(&s), Some(&d), None).unwrap();
        let id = |id, table| LString::Id { id, table };
        assert_eq!(id(1, StringTable::Strings).resolve(&t), Some("A"));
        assert_eq!(id(2, StringTable::DlStrings).resolve(&t), Some("B"));
        // Ids are per file: no cross-table lookups.
        assert_eq!(id(1, StringTable::DlStrings).resolve(&t), None);
        assert_eq!(id(2, StringTable::Strings).resolve(&t), None);
        assert_eq!(LString::Inline("x".into()).resolve(&t), Some("x"));
    }

    #[test]
    fn corrupt_files_error_without_panic() {
        let good = build(&[(1, b"Iron"), (2, b"Steel")], true);
        for n in 0..good.len() {
            let _ = StringsFile::parse(&good[..n], StringsKind::LengthPrefixed);
            let _ = StringsFile::parse(&good[..n], StringsKind::ZString);
        }
        assert!(StringsFile::parse(&good[..good.len() - 1], StringsKind::LengthPrefixed).is_err());
        let mut bad = good.clone();
        bad[12..16].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes());
        assert!(StringsFile::parse(&bad, StringsKind::ZString).is_err());
        let mut huge = good;
        huge[0..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(StringsFile::parse(&huge, StringsKind::ZString).is_err());
    }
}

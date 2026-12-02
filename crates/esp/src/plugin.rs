//! Plugin files: the TES4 header and access to top-level groups.

use std::fs::File;
use std::path::Path;

use memmap2::Mmap;

use crate::bytes::le_u32;
use crate::error::{EspError, Result};
use crate::group::{Entries, Entry, Group, Records};
use crate::header::{GroupType, HEADER_SIZE, Signature};
use crate::record::Record;
use crate::subrecord::Subrecords;

/// TES4 flag: master file (ESM).
pub const FLAG_MASTER: u32 = 0x0000_0001;
/// TES4 flag: strings are in external string tables.
pub const FLAG_LOCALIZED: u32 = 0x0000_0080;
/// TES4 flag: light plugin (ESL).
pub const FLAG_LIGHT: u32 = 0x0000_0200;

/// Parsed contents of the TES4 header record.
#[derive(Debug, Clone, PartialEq)]
pub struct PluginHeader {
    /// HEDR version (1.7 for Skyrim.esm, 1.71 for newer SSE plugins).
    pub version: f32,
    /// HEDR record count.
    pub num_records: u32,
    /// HEDR next available object id.
    pub next_object_id: u32,
    /// CNAM.
    pub author: Option<String>,
    /// SNAM.
    pub description: Option<String>,
    /// MAST entries in order.
    pub masters: Vec<String>,
    /// TES4 record flags.
    pub flags: u32,
    /// TES4 record header form version.
    pub form_version: u16,
}

impl PluginHeader {
    /// Parses the header from the TES4 record.
    pub fn from_record(record: &Record<'_>) -> Result<Self> {
        if record.signature() != Signature::TES4 {
            return Err(EspError::NotAPlugin(record.signature().to_string()));
        }
        let data = record.data()?;
        let mut hedr = None;
        let mut author = None;
        let mut description = None;
        let mut masters = Vec::new();
        for sub in Subrecords::with_base(&data, record.offset() + HEADER_SIZE) {
            let sub = sub?;
            match &sub.signature.0 {
                b"HEDR" => {
                    let b: [u8; 12] = sub
                        .data
                        .try_into()
                        .map_err(|_| EspError::BadSubrecord("HEDR"))?;
                    hedr = Some(b);
                }
                b"CNAM" => author = Some(sub.as_zstring()),
                b"SNAM" => description = Some(sub.as_zstring()),
                b"MAST" => masters.push(sub.as_zstring()),
                _ => {}
            }
        }
        let hedr = hedr.ok_or(EspError::BadSubrecord("HEDR"))?;
        Ok(PluginHeader {
            version: f32::from_le_bytes([hedr[0], hedr[1], hedr[2], hedr[3]]),
            num_records: le_u32(&hedr, 4),
            next_object_id: le_u32(&hedr, 8),
            author,
            description,
            masters,
            flags: record.flags(),
            form_version: record.header.version,
        })
    }

    pub fn is_master(&self) -> bool {
        self.flags & FLAG_MASTER != 0
    }

    /// True if the light flag is set. A `.esl` extension also makes a
    /// plugin light; that is the caller's responsibility.
    pub fn is_light(&self) -> bool {
        self.flags & FLAG_LIGHT != 0
    }

    pub fn is_localized(&self) -> bool {
        self.flags & FLAG_LOCALIZED != 0
    }
}

enum Backing<'a> {
    Borrowed(&'a [u8]),
    Mapped(Mmap),
}

/// A plugin file (ESM/ESP/ESL) backed by a memory map or a borrowed buffer.
/// Records and groups are parsed lazily and borrow from the backing bytes.
pub struct Plugin<'a> {
    backing: Backing<'a>,
    header: PluginHeader,
    /// Offset just past the TES4 record, where the top-level groups begin.
    body_start: usize,
}

impl std::fmt::Debug for Plugin<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Plugin")
            .field("len", &self.bytes().len())
            .field("header", &self.header)
            .finish()
    }
}

impl Plugin<'static> {
    /// Memory-maps and opens the plugin at `path`.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let file = File::open(path)?;
        // SAFETY: the map is read-only. As with any mmap, the file must not be
        // truncated by another process while mapped; plugins are treated as
        // immutable game data.
        let map = unsafe { Mmap::map(&file)? };
        let (header, body_start) = Self::parse_header(&map)?;
        Ok(Plugin {
            backing: Backing::Mapped(map),
            header,
            body_start,
        })
    }
}

impl<'a> Plugin<'a> {
    /// Opens a plugin from an in-memory buffer.
    pub fn from_bytes(data: &'a [u8]) -> Result<Self> {
        let (header, body_start) = Self::parse_header(data)?;
        Ok(Plugin {
            backing: Backing::Borrowed(data),
            header,
            body_start,
        })
    }

    fn parse_header(data: &[u8]) -> Result<(PluginHeader, usize)> {
        if data.get(0..4) == Some(&b"GRUP"[..]) {
            return Err(EspError::NotAPlugin("GRUP".into()));
        }
        let (rec, end) = Record::read(data, 0, 0)?;
        Ok((PluginHeader::from_record(&rec)?, end))
    }

    pub fn header(&self) -> &PluginHeader {
        &self.header
    }

    /// The whole file contents.
    pub fn bytes(&self) -> &[u8] {
        match &self.backing {
            Backing::Borrowed(b) => b,
            Backing::Mapped(m) => m,
        }
    }

    /// The raw TES4 record.
    pub fn header_record(&self) -> Result<Record<'_>> {
        Record::read(self.bytes(), 0, 0).map(|(r, _)| r)
    }

    /// Top-level entries after the TES4 record (normally all groups).
    pub fn entries(&self) -> Entries<'_> {
        let body = self.bytes().get(self.body_start..).unwrap_or_default();
        Entries::new(body, self.body_start)
    }

    /// Top-level groups. A stray top-level record yields [`EspError::ExpectedGroup`].
    pub fn groups(&self) -> impl Iterator<Item = Result<Group<'_>>> + '_ {
        self.entries().map(|e| match e? {
            Entry::Group(g) => Ok(g),
            Entry::Record(r) => Err(EspError::ExpectedGroup(r.offset())),
        })
    }

    /// Finds the top-level group holding records of type `sig`.
    pub fn top_group(&self, sig: Signature) -> Result<Option<Group<'_>>> {
        for g in self.groups() {
            let g = g?;
            if g.header.group_type == GroupType::Top && g.header.label == sig.0 {
                return Ok(Some(g));
            }
        }
        Ok(None)
    }

    /// Every record in the plugin (excluding TES4), depth-first in file order.
    pub fn records(&self) -> Records<'_> {
        Records::new(self.entries())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;

    fn sample() -> Vec<u8> {
        let mut f = tes4(
            FLAG_MASTER | FLAG_LOCALIZED,
            3,
            &["Skyrim.esm", "Update.esm"],
            Some("me"),
        );
        let mut weaps = record(b"WEAP", 0, 0x0100_0800, &sub(b"EDID", b"A\0"));
        weaps.extend(compressed_record(
            b"WEAP",
            0,
            0x0100_0801,
            &sub(b"EDID", b"B\0"),
        ));
        f.extend(group(*b"WEAP", 0, &weaps));
        f.extend(group(*b"GLOB", 0, &[]));
        let cell = record(b"CELL", 0, 0x0100_0802, &[]);
        f.extend(group(*b"CELL", 0, &group(1i32.to_le_bytes(), 2, &cell)));
        f
    }

    #[test]
    fn parses_plugin_header() {
        let d = sample();
        let p = Plugin::from_bytes(&d).unwrap();
        let h = p.header();
        assert!((h.version - 1.71).abs() < 1e-6);
        assert_eq!(h.num_records, 3);
        assert_eq!(h.next_object_id, 0x800);
        assert_eq!(h.author.as_deref(), Some("me"));
        assert_eq!(h.description, None);
        assert_eq!(h.masters, ["Skyrim.esm", "Update.esm"]);
        assert_eq!(h.form_version, 44);
        assert!(h.is_master());
        assert!(h.is_localized());
        assert!(!h.is_light());
    }

    #[test]
    fn flag_helpers() {
        let d = tes4(FLAG_LIGHT, 0, &[], None);
        let p = Plugin::from_bytes(&d).unwrap();
        assert!(p.header().is_light());
        assert!(!p.header().is_master());
        assert!(!p.header().is_localized());
        assert!(p.header().masters.is_empty());
        assert_eq!(p.groups().count(), 0);
    }

    #[test]
    fn description_is_parsed() {
        let mut body = sub(b"HEDR", &[0; 12]);
        body.extend(sub(b"SNAM", &zstr("desc")));
        let d = record(b"TES4", 0, 0, &body);
        let p = Plugin::from_bytes(&d).unwrap();
        assert_eq!(p.header().description.as_deref(), Some("desc"));
    }

    #[test]
    fn missing_hedr_is_error() {
        let d = record(b"TES4", 0, 0, &sub(b"CNAM", &zstr("x")));
        assert!(matches!(
            Plugin::from_bytes(&d),
            Err(EspError::BadSubrecord("HEDR"))
        ));
        let d = record(b"TES4", 0, 0, &sub(b"HEDR", &[0; 8]));
        assert!(matches!(
            Plugin::from_bytes(&d),
            Err(EspError::BadSubrecord("HEDR"))
        ));
    }

    #[test]
    fn non_tes4_is_error() {
        let d = record(b"TES3", 0, 0, &sub(b"HEDR", &[0; 12]));
        assert!(matches!(
            Plugin::from_bytes(&d),
            Err(EspError::NotAPlugin(_))
        ));
        let d = group(*b"WEAP", 0, &[]);
        assert!(Plugin::from_bytes(&d).is_err());
        assert!(Plugin::from_bytes(&[]).is_err());
    }

    #[test]
    fn iterates_top_groups_and_records() {
        let d = sample();
        let p = Plugin::from_bytes(&d).unwrap();
        let groups: Vec<_> = p.groups().collect::<Result<_>>().unwrap();
        let labels: Vec<_> = groups.iter().map(|g| Signature(g.header.label)).collect();
        assert_eq!(
            labels,
            [
                Signature(*b"WEAP"),
                Signature(*b"GLOB"),
                Signature(*b"CELL")
            ]
        );
        assert!(groups.iter().all(|g| g.header.group_type == GroupType::Top));
        let recs: Vec<_> = p.records().collect::<Result<_>>().unwrap();
        assert_eq!(recs.len(), 3);
        assert_eq!(recs[2].signature(), b"CELL");
        assert!(recs[1].is_compressed());
        assert_eq!(p.header_record().unwrap().signature(), b"TES4");
    }

    #[test]
    fn finds_top_group() {
        let d = sample();
        let p = Plugin::from_bytes(&d).unwrap();
        let g = p.top_group(Signature(*b"GLOB")).unwrap().unwrap();
        assert_eq!(g.entries().count(), 0);
        assert!(p.top_group(Signature(*b"NPC_")).unwrap().is_none());
    }

    #[test]
    fn stray_top_level_record_is_error() {
        let mut d = tes4(0, 0, &[], None);
        d.extend(record(b"WEAP", 0, 1, &[]));
        let p = Plugin::from_bytes(&d).unwrap();
        assert!(matches!(
            p.groups().next(),
            Some(Err(EspError::ExpectedGroup(_)))
        ));
    }

    #[test]
    fn truncated_plugin_never_panics() {
        let d = sample();
        let tes4_len = tes4(
            FLAG_MASTER | FLAG_LOCALIZED,
            3,
            &["Skyrim.esm", "Update.esm"],
            Some("me"),
        )
        .len();
        for n in 0..d.len() {
            match Plugin::from_bytes(&d[..n]) {
                Err(_) => assert!(n < tes4_len, "len {n}"),
                Ok(p) => {
                    let walk: Result<Vec<_>> = p.records().collect();
                    let groups: Result<Vec<_>> = p.groups().collect();
                    let at_group_boundary = groups.is_ok();
                    assert_eq!(walk.is_ok(), at_group_boundary, "len {n}");
                }
            }
        }
    }

    #[test]
    fn opens_from_file_via_mmap() {
        let d = sample();
        let path = std::env::temp_dir().join(format!("sky-esp-test-{}.esm", std::process::id()));
        std::fs::write(&path, &d).unwrap();
        let p = Plugin::open(&path).unwrap();
        assert_eq!(p.header().masters.len(), 2);
        assert_eq!(p.records().count(), 3);
        assert_eq!(p.bytes(), &d[..]);
        drop(p);
        std::fs::remove_file(&path).unwrap();
        assert!(matches!(Plugin::open(&path), Err(EspError::Io(_))));
    }
}

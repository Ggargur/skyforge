//! BSA archive reader.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fs::File;
use std::path::Path;

use crate::codec;
use crate::cursor::Cursor;
use crate::error::{Error, Result};
use crate::hash;
use crate::path::{normalize, split_path};

pub(crate) const MAGIC: &[u8; 4] = b"BSA\0";

/// Archive format version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Version {
    /// Oblivion-era layout used by Skyrim LE (zlib compression).
    V104,
    /// Skyrim Special Edition (LZ4 frame compression, 64-bit folder offsets).
    V105,
}

/// Archive-wide flags stored in the header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ArchiveFlags(pub u32);

impl ArchiveFlags {
    pub const INCLUDE_DIRECTORY_NAMES: u32 = 0x1;
    pub const INCLUDE_FILE_NAMES: u32 = 0x2;
    pub const COMPRESSED: u32 = 0x4;
    pub const RETAIN_DIRECTORY_NAMES: u32 = 0x8;
    pub const RETAIN_FILE_NAMES: u32 = 0x10;
    pub const RETAIN_FILE_NAME_OFFSETS: u32 = 0x20;
    pub const XBOX360: u32 = 0x40;
    pub const RETAIN_STRINGS_DURING_STARTUP: u32 = 0x80;
    pub const EMBED_FILE_NAMES: u32 = 0x100;
    pub const XMEM_CODEC: u32 = 0x200;

    pub fn contains(self, bit: u32) -> bool {
        self.0 & bit == bit
    }
    pub fn include_directory_names(self) -> bool {
        self.contains(Self::INCLUDE_DIRECTORY_NAMES)
    }
    pub fn include_file_names(self) -> bool {
        self.contains(Self::INCLUDE_FILE_NAMES)
    }
    pub fn compressed(self) -> bool {
        self.contains(Self::COMPRESSED)
    }
    pub fn embed_file_names(self) -> bool {
        self.contains(Self::EMBED_FILE_NAMES)
    }
}

/// Content-type hint flags stored in the header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FileFlags(pub u16);

impl FileFlags {
    pub const MESHES: u16 = 0x1;
    pub const TEXTURES: u16 = 0x2;
    pub const MENUS: u16 = 0x4;
    pub const SOUNDS: u16 = 0x8;
    pub const VOICES: u16 = 0x10;
    pub const SHADERS: u16 = 0x20;
    pub const TREES: u16 = 0x40;
    pub const FONTS: u16 = 0x80;
    pub const MISCELLANEOUS: u16 = 0x100;
}

/// Parsed 36-byte archive header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub version: Version,
    pub folder_records_offset: u32,
    pub archive_flags: ArchiveFlags,
    pub folder_count: u32,
    pub file_count: u32,
    pub total_folder_name_length: u32,
    pub total_file_name_length: u32,
    pub file_flags: FileFlags,
}

pub const HEADER_SIZE: usize = 36;

impl Header {
    /// Parse the fixed-size header at the start of `data`.
    pub fn parse(data: &[u8]) -> Result<Header> {
        let mut c = Cursor::new(data, 0);
        if c.bytes(4, "header magic")? != MAGIC {
            return Err(Error::BadMagic);
        }
        let version = match c.u32("header version")? {
            104 => Version::V104,
            105 => Version::V105,
            v => return Err(Error::UnsupportedVersion(v)),
        };
        let h = Header {
            version,
            folder_records_offset: c.u32("header")?,
            archive_flags: ArchiveFlags(c.u32("header")?),
            folder_count: c.u32("header")?,
            file_count: c.u32("header")?,
            total_folder_name_length: c.u32("header")?,
            total_file_name_length: c.u32("header")?,
            file_flags: FileFlags(c.u16("header")?),
        };
        c.u16("header padding")?;
        Ok(h)
    }
}

/// One file stored in an archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    path: String,
    folder_hash: u64,
    name_hash: u64,
    offset: u32,
    size: u32,
    compressed: bool,
}

impl FileEntry {
    /// Normalized path: lowercase, `/` separators, e.g. `meshes/foo/bar.nif`.
    pub fn path(&self) -> &str {
        &self.path
    }
    /// Hash of the folder part, as stored in the archive.
    pub fn folder_hash(&self) -> u64 {
        self.folder_hash
    }
    /// Hash of the file name, as stored in the archive.
    pub fn name_hash(&self) -> u64 {
        self.name_hash
    }
    /// Absolute offset of the file's data blob.
    pub fn offset(&self) -> u32 {
        self.offset
    }
    /// Stored size of the data blob (embedded name and size prefix included).
    pub fn stored_size(&self) -> u32 {
        self.size
    }
    /// Whether the data is compressed (archive default XOR per-file toggle).
    pub fn is_compressed(&self) -> bool {
        self.compressed
    }
}

/// Backing storage for an archive's bytes.
enum Backing {
    Mmap(memmap2::Mmap),
    Owned(Vec<u8>),
}

impl Backing {
    fn bytes(&self) -> &[u8] {
        match self {
            Backing::Mmap(m) => m,
            Backing::Owned(v) => v,
        }
    }
}

/// An opened BSA archive.
pub struct Archive {
    backing: Backing,
    header: Header,
    entries: Vec<FileEntry>,
    /// (folder hash, file hash) computed from the *names* when known, so
    /// lookups do not depend on the stored hashes being correct.
    index: HashMap<(u64, u64), usize>,
    names_known: bool,
}

/// Size-field bit that inverts the archive's default compression.
pub(crate) const COMPRESSION_TOGGLE: u32 = 0x4000_0000;
/// Remaining high bit of the size field; never part of the size.
const SIZE_MASK: u32 = 0x3FFF_FFFF;

struct FolderRecord {
    hash: u64,
    count: u32,
    offset: u64,
}

impl Archive {
    /// Memory-map and parse the archive at `path`.
    pub fn open(path: impl AsRef<Path>) -> Result<Archive> {
        let file = File::open(path)?;
        // SAFETY: the map is read-only. Mutation of the underlying file by
        // another process while mapped is outside our control, as for any
        // mmap-based reader; every access is bounds-checked against the
        // mapping length so a shrunken file cannot be read past its end
        // through this type (it would SIGBUS, as with any mmap).
        let map = unsafe { memmap2::Mmap::map(&file)? };
        Self::parse(Backing::Mmap(map))
    }

    /// Parse an archive held in memory.
    pub fn from_bytes(data: Vec<u8>) -> Result<Archive> {
        Self::parse(Backing::Owned(data))
    }

    fn parse(backing: Backing) -> Result<Archive> {
        let data = backing.bytes();
        let header = Header::parse(data)?;
        let flags = header.archive_flags;
        let folder_record_size: usize = match header.version {
            Version::V104 => 16,
            Version::V105 => 24,
        };
        let folder_count = header.folder_count as usize;
        let file_count = header.file_count as usize;
        // Reject counts that cannot fit before allocating for them.
        if folder_count.saturating_mul(folder_record_size) > data.len()
            || file_count.saturating_mul(16) > data.len()
        {
            return Err(Error::Truncated("record tables"));
        }

        let mut c = Cursor::new(data, header.folder_records_offset as usize);
        let mut folders = Vec::with_capacity(folder_count);
        for _ in 0..folder_count {
            let hash = c.u64("folder record")?;
            let count = c.u32("folder record")?;
            let offset = match header.version {
                Version::V104 => u64::from(c.u32("folder record")?),
                Version::V105 => {
                    c.u32("folder record padding")?;
                    c.u64("folder record")?
                }
            };
            folders.push(FolderRecord {
                hash,
                count,
                offset,
            });
        }
        let sum: u64 = folders.iter().map(|f| u64::from(f.count)).sum();
        if sum != u64::from(header.file_count) {
            return Err(Error::Corrupt(format!(
                "folder records list {sum} files, header says {}",
                header.file_count
            )));
        }

        // File record blocks. Each folder's stored offset is its block's
        // position plus total_file_name_length (format quirk).
        let mut entries = Vec::with_capacity(file_count);
        let mut folder_names: Vec<Option<String>> = Vec::with_capacity(folder_count);
        for folder in &folders {
            let pos = folder
                .offset
                .checked_sub(u64::from(header.total_file_name_length))
                .and_then(|p| usize::try_from(p).ok())
                .ok_or_else(|| Error::Corrupt("folder offset out of range".into()))?;
            let mut c = Cursor::new(data, pos);
            let name = if flags.include_directory_names() {
                let len = c.u8("folder name")? as usize;
                Some(decode_name(trim_nul(c.bytes(len, "folder name")?)))
            } else {
                None
            };
            for _ in 0..folder.count {
                let name_hash = c.u64("file record")?;
                let raw_size = c.u32("file record")?;
                let offset = c.u32("file record")?;
                let compressed = flags.compressed() != (raw_size & COMPRESSION_TOGGLE != 0);
                entries.push(FileEntry {
                    path: String::new(),
                    folder_hash: folder.hash,
                    name_hash,
                    offset,
                    size: raw_size & SIZE_MASK,
                    compressed,
                });
            }
            folder_names.push(name);
        }

        // File name block follows all record blocks.
        let mut file_names: Option<Vec<String>> = None;
        if flags.include_file_names() {
            let dir_bytes = if flags.include_directory_names() {
                header.total_folder_name_length as usize + folder_count
            } else {
                0
            };
            let start = (header.folder_records_offset as usize)
                .checked_add(folder_count * folder_record_size)
                .and_then(|p| p.checked_add(dir_bytes))
                .and_then(|p| p.checked_add(file_count * 16))
                .ok_or(Error::Truncated("file name block"))?;
            let block = data
                .get(start..)
                .and_then(|d| d.get(..header.total_file_name_length as usize))
                .ok_or(Error::Truncated("file name block"))?;
            let mut names = Vec::with_capacity(file_count);
            let mut rest = block;
            for _ in 0..file_count {
                let end = rest
                    .iter()
                    .position(|&b| b == 0)
                    .ok_or(Error::Truncated("file name block"))?;
                names.push(decode_name(&rest[..end]));
                rest = &rest[end + 1..];
            }
            file_names = Some(names);
        }

        let names_known = flags.include_directory_names() && flags.include_file_names();
        let mut index = HashMap::with_capacity(file_count);
        let mut i = 0usize;
        for (folder, fname) in folders.iter().zip(&folder_names) {
            for _ in 0..folder.count {
                let entry = &mut entries[i];
                let file_name = file_names.as_ref().and_then(|n| n.get(i));
                let key = match (fname, file_name) {
                    (Some(dir), Some(file)) => {
                        let dir = if dir == "." { "" } else { dir.as_str() };
                        entry.path = normalize(&if dir.is_empty() {
                            file.clone()
                        } else {
                            format!("{dir}/{file}")
                        });
                        let (d, f) = split_path(&entry.path);
                        (hash_folder_lossy(d), hash_file_lossy(f))
                    }
                    _ => {
                        // No name tables: fall back to the name embedded in
                        // the data blob, else a synthetic hash-based path.
                        entry.path = match embedded_name(data, flags, entry.offset) {
                            Some(n) => normalize(&n),
                            None => format!("{:016x}/{:016x}", folder.hash, entry.name_hash),
                        };
                        (folder.hash, entry.name_hash)
                    }
                };
                index.entry(key).or_insert(i);
                i += 1;
            }
        }

        Ok(Archive {
            header,
            entries,
            index,
            names_known,
            backing,
        })
    }

    /// The parsed header.
    pub fn header(&self) -> &Header {
        &self.header
    }

    /// All files, in archive record order.
    pub fn files(&self) -> std::slice::Iter<'_, FileEntry> {
        self.entries.iter()
    }

    /// Number of files.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when the archive holds no files.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Case-insensitive lookup; `/` and `\` are interchangeable.
    pub fn get(&self, path: &str) -> Option<&FileEntry> {
        let wanted = normalize(path);
        let (dir, file) = split_path(&wanted);
        if file.is_empty() {
            return None;
        }
        let &i = self
            .index
            .get(&(hash_folder_lossy(dir), hash_file_lossy(file)))?;
        let entry = self.entries.get(i)?;
        (!self.names_known || entry.path == wanted).then_some(entry)
    }

    /// Read a file's contents: borrowed from the archive when stored raw,
    /// owned when it had to be decompressed.
    pub fn read(&self, entry: &FileEntry) -> Result<Cow<'_, [u8]>> {
        let data = self.backing.bytes();
        let mut c = Cursor::new(data, entry.offset as usize);
        let mut remaining = entry.size as usize;
        if self.header.archive_flags.embed_file_names() {
            let len = c.u8("embedded file name")? as usize;
            c.bytes(len, "embedded file name")?;
            remaining = remaining
                .checked_sub(len + 1)
                .ok_or_else(|| Error::Corrupt(format!("{}: size smaller than name", entry.path)))?;
        }
        if entry.compressed {
            let original = c.u32("decompressed size")?;
            remaining = remaining.checked_sub(4).ok_or_else(|| {
                Error::Corrupt(format!("{}: size smaller than size prefix", entry.path))
            })?;
            let input = c.bytes(remaining, "file data")?;
            Ok(Cow::Owned(codec::decompress(
                self.header.version,
                input,
                original,
            )?))
        } else {
            Ok(Cow::Borrowed(c.bytes(remaining, "file data")?))
        }
    }
}

/// The bstring path prefixed to a file's data when flag 0x100 is set.
fn embedded_name(data: &[u8], flags: ArchiveFlags, offset: u32) -> Option<String> {
    if !flags.embed_file_names() {
        return None;
    }
    let mut c = Cursor::new(data, offset as usize);
    let len = c.u8("embedded file name").ok()? as usize;
    Some(decode_name(c.bytes(len, "embedded file name").ok()?))
}

fn trim_nul(b: &[u8]) -> &[u8] {
    match b.iter().position(|&c| c == 0) {
        Some(i) => &b[..i],
        None => b,
    }
}

/// Names are single-byte (Windows code page); decode bytes as Latin-1 so
/// every byte round-trips to exactly one `char`.
fn decode_name(b: &[u8]) -> String {
    b.iter().map(|&c| char::from(c)).collect()
}

/// Re-encode a Latin-1-decoded name to bytes for hashing. Characters beyond
/// U+00FF cannot occur in archive names; they map to `?` so they never match.
fn encode_name(s: &str) -> Cow<'_, [u8]> {
    if s.is_ascii() {
        Cow::Borrowed(s.as_bytes())
    } else {
        Cow::Owned(s.chars().map(|c| u8::try_from(c).unwrap_or(b'?')).collect())
    }
}

fn hash_folder_lossy(s: &str) -> u64 {
    hash::hash_folder_bytes(&encode_name(s))
}

fn hash_file_lossy(s: &str) -> u64 {
    hash::hash_file_bytes(&encode_name(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header_bytes(version: u32, flags: u32) -> Vec<u8> {
        let mut v = b"BSA\0".to_vec();
        for x in [version, 36, flags, 2, 5, 20, 40] {
            v.extend_from_slice(&x.to_le_bytes());
        }
        v.extend_from_slice(&0x0003u16.to_le_bytes());
        v.extend_from_slice(&0u16.to_le_bytes());
        v
    }

    #[test]
    fn parses_v105_header() {
        let h = Header::parse(&header_bytes(105, 0x107)).expect("valid header");
        assert_eq!(h.version, Version::V105);
        assert_eq!(h.folder_records_offset, 36);
        assert!(h.archive_flags.include_directory_names());
        assert!(h.archive_flags.include_file_names());
        assert!(h.archive_flags.compressed());
        assert!(h.archive_flags.embed_file_names());
        assert_eq!(h.folder_count, 2);
        assert_eq!(h.file_count, 5);
        assert_eq!(h.total_folder_name_length, 20);
        assert_eq!(h.total_file_name_length, 40);
        assert_eq!(
            h.file_flags,
            FileFlags(FileFlags::MESHES | FileFlags::TEXTURES)
        );
    }

    #[test]
    fn parses_v104_header() {
        let h = Header::parse(&header_bytes(104, 0x3)).expect("valid header");
        assert_eq!(h.version, Version::V104);
        assert!(!h.archive_flags.compressed());
    }

    #[test]
    fn rejects_bad_magic() {
        let mut b = header_bytes(105, 0);
        b[0] = b'X';
        assert!(matches!(Header::parse(&b), Err(Error::BadMagic)));
    }

    #[test]
    fn rejects_unknown_version() {
        assert!(matches!(
            Header::parse(&header_bytes(103, 0)),
            Err(Error::UnsupportedVersion(103))
        ));
    }

    #[test]
    fn rejects_truncated_header() {
        let b = header_bytes(105, 0);
        for len in 0..HEADER_SIZE {
            assert!(Header::parse(&b[..len]).is_err(), "len {len}");
        }
    }

    // ---- directory / read tests -------------------------------------

    use crate::writer::ArchiveWriter;

    fn sample(version: Version, compressed: bool, embed: bool) -> Vec<u8> {
        let mut w = ArchiveWriter::new(version)
            .compressed_by_default(compressed)
            .embed_file_names(embed);
        w.add(
            "Meshes\\Actors\\Character\\skeleton.nif",
            b"Gamebryo File Format, Version 20".to_vec(),
        )
        .expect("add");
        w.add("meshes/actors/character/body.nif", vec![1u8; 5000])
            .expect("add");
        w.add(
            "textures/sky/stars.dds",
            (0..3000u32).map(|i| i as u8).collect::<Vec<_>>(),
        )
        .expect("add");
        w.add_with_compression("textures/sky/raw.dds", b"stored raw".to_vec(), !compressed)
            .expect("add");
        w.add("readme.txt", b"root file".to_vec()).expect("add");
        w.write_to_vec().expect("write")
    }

    #[test]
    fn roundtrip_all_layouts() {
        for version in [Version::V104, Version::V105] {
            for compressed in [false, true] {
                for embed in [false, true] {
                    let a = Archive::from_bytes(sample(version, compressed, embed))
                        .unwrap_or_else(|e| panic!("{version:?} {compressed} {embed}: {e}"));
                    assert_eq!(a.header().version, version);
                    assert_eq!(a.header().archive_flags.compressed(), compressed);
                    assert_eq!(a.header().archive_flags.embed_file_names(), embed);
                    let mut paths: Vec<&str> = a.files().map(FileEntry::path).collect();
                    paths.sort();
                    assert_eq!(
                        paths,
                        [
                            "meshes/actors/character/body.nif",
                            "meshes/actors/character/skeleton.nif",
                            "readme.txt",
                            "textures/sky/raw.dds",
                            "textures/sky/stars.dds",
                        ]
                    );
                    let e = a
                        .get("MESHES\\actors/Character\\SKELETON.nif")
                        .expect("lookup");
                    assert_eq!(e.is_compressed(), compressed);
                    let d = a.read(e).expect("read");
                    assert!(d.starts_with(b"Gamebryo File Format"));
                    assert_eq!(matches!(d, Cow::Borrowed(_)), !compressed);

                    let raw = a.get("textures/sky/raw.dds").expect("lookup");
                    assert_eq!(raw.is_compressed(), !compressed);
                    assert_eq!(&*a.read(raw).expect("read"), b"stored raw");

                    let stars = a
                        .read(a.get("textures/sky/stars.dds").expect("lookup"))
                        .expect("read");
                    assert_eq!(stars.len(), 3000);
                    assert_eq!(stars[257], 1);
                    assert_eq!(
                        &*a.read(a.get("/readme.txt").expect("root")).expect("read"),
                        b"root file"
                    );
                    assert!(a.get("meshes/actors/character/nope.nif").is_none());
                    assert!(a.get("").is_none());
                }
            }
        }
    }

    #[test]
    fn stored_hashes_match_names() {
        let a = Archive::from_bytes(sample(Version::V105, true, false)).expect("open");
        assert_eq!(a.files().len(), 5);
        for e in a.files() {
            let (folder, name) = crate::path::split_path(e.path());
            assert_eq!(e.folder_hash(), crate::hash_folder(folder), "{}", e.path());
            assert_eq!(e.name_hash(), crate::hash_file(name), "{}", e.path());
        }
    }

    /// A v104 archive assembled by hand from the documented layout, so the
    /// reader is not only checked against our own writer.
    #[test]
    fn reads_hand_built_v104() {
        let folder = b"a\\b";
        let name = b"c.txt";
        let payload = b"hello";
        let total_folder_name_len = folder.len() as u32 + 1;
        let total_file_name_len = name.len() as u32 + 1;
        let records_start = 36 + 16;
        let names_start = records_start + 1 + folder.len() + 1 + 16;
        let data_start = names_start + name.len() + 1;

        let mut v = b"BSA\0".to_vec();
        for x in [
            104u32,
            36,
            0x3,
            1,
            1,
            total_folder_name_len,
            total_file_name_len,
        ] {
            v.extend_from_slice(&x.to_le_bytes());
        }
        v.extend_from_slice(&[0, 0, 0, 0]);
        // folder record
        v.extend_from_slice(&crate::hash_folder("a\\b").to_le_bytes());
        v.extend_from_slice(&1u32.to_le_bytes());
        v.extend_from_slice(&(records_start as u32 + total_file_name_len).to_le_bytes());
        // file record block
        v.push(folder.len() as u8 + 1);
        v.extend_from_slice(folder);
        v.push(0);
        v.extend_from_slice(&crate::hash_file("c.txt").to_le_bytes());
        v.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        v.extend_from_slice(&(data_start as u32).to_le_bytes());
        // file name block
        v.extend_from_slice(name);
        v.push(0);
        assert_eq!(v.len(), data_start);
        v.extend_from_slice(payload);

        let a = Archive::from_bytes(v).expect("open");
        let e = a.get("A/B/C.TXT").expect("lookup");
        assert_eq!(e.path(), "a/b/c.txt");
        assert_eq!(&*a.read(e).expect("read"), b"hello");
    }

    // ---- robustness ---------------------------------------------------

    /// Deterministic xorshift so the test needs no extra dependency.
    fn rng(seed: &mut u64) -> u64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *seed
    }

    fn exercise(bytes: Vec<u8>) {
        if let Ok(a) = Archive::from_bytes(bytes) {
            let paths: Vec<String> = a.files().map(|e| e.path().to_owned()).collect();
            for p in &paths {
                let _ = a.get(p);
            }
            for e in a.files() {
                let _ = a.read(e);
            }
        }
    }

    #[test]
    fn every_truncation_is_handled() {
        for version in [Version::V104, Version::V105] {
            for embed in [false, true] {
                let full = sample(version, true, embed);
                for len in 0..full.len() {
                    let cut = full[..len].to_vec();
                    exercise(cut.clone());
                    // Truncating before the data region must fail to open;
                    // truncating inside the data must fail on some read.
                    if let Ok(a) = Archive::from_bytes(cut) {
                        assert!(a.files().any(|e| a.read(e).is_err()), "len {len}");
                    }
                }
            }
        }
    }

    #[test]
    fn random_corruption_never_panics() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        for version in [Version::V104, Version::V105] {
            for compressed in [false, true] {
                let base = sample(version, compressed, true);
                for _ in 0..3000 {
                    let mut b = base.clone();
                    for _ in 0..(1 + rng(&mut seed) % 4) {
                        let i = (rng(&mut seed) as usize) % b.len();
                        b[i] = rng(&mut seed) as u8;
                    }
                    exercise(b);
                }
            }
        }
    }

    #[test]
    fn huge_counts_are_rejected_without_allocating() {
        let mut b = sample(Version::V105, false, false);
        b[16..20].copy_from_slice(&u32::MAX.to_le_bytes()); // folder count
        assert!(Archive::from_bytes(b).is_err());
        let mut b = sample(Version::V105, false, false);
        b[20..24].copy_from_slice(&u32::MAX.to_le_bytes()); // file count
        assert!(Archive::from_bytes(b).is_err());
    }

    #[test]
    fn open_missing_file_is_io_error() {
        assert!(matches!(
            Archive::open("/nonexistent/definitely/missing.bsa"),
            Err(Error::Io(_))
        ));
    }

    #[test]
    fn open_maps_file_from_disk() {
        let dir = std::env::temp_dir().join(format!("sky-bsa-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("t.bsa");
        std::fs::write(&path, sample(Version::V105, true, false)).expect("write");
        let a = Archive::open(&path).expect("open");
        assert_eq!(a.len(), 5);
        let d = a
            .read(a.get("textures/sky/raw.dds").expect("get"))
            .expect("read");
        assert_eq!(&*d, b"stored raw");
        drop(a);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nameless_archive_supports_hash_lookup() {
        let mut w = ArchiveWriter::new(Version::V105).include_names(false, false);
        w.add("meshes/a.nif", b"AAA".to_vec()).expect("add");
        w.add("textures/b.dds", b"BB".to_vec()).expect("add");
        let a = Archive::from_bytes(w.write_to_vec().expect("write")).expect("open");
        assert_eq!(
            &*a.read(a.get("Meshes\\A.NIF").expect("get")).expect("read"),
            b"AAA"
        );
        assert_eq!(
            &*a.read(a.get("textures/b.dds").expect("get")).expect("read"),
            b"BB"
        );
        assert!(a.get("textures/c.dds").is_none());
    }

    #[test]
    fn nameless_archive_recovers_embedded_names() {
        let mut w = ArchiveWriter::new(Version::V104)
            .include_names(false, false)
            .embed_file_names(true)
            .compressed_by_default(true);
        w.add("meshes/a.nif", b"AAA".to_vec()).expect("add");
        let a = Archive::from_bytes(w.write_to_vec().expect("write")).expect("open");
        let paths: Vec<&str> = a.files().map(FileEntry::path).collect();
        assert_eq!(paths, ["meshes/a.nif"]);
        assert_eq!(
            &*a.read(a.get("meshes/a.nif").expect("get")).expect("read"),
            b"AAA"
        );
    }
}

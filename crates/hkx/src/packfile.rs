//! The binary packfile container: header, sections and fixups.
//!
//! # Layout (`hk_2010.2.0-r1`, file version 8)
//!
//! A 64-byte header (two magic words `0x57E0E057` `0x10C0C010`, user tag,
//! file version, the four layout bytes *pointer size*, *little endian*,
//! *reuse padding*, *empty base class optimisation*, the section count, the
//! section and offset of the root object and of its class name, the
//! 16-byte version string, flags and padding) is followed by one 48-byte
//! header per section: a 20-byte tag, the absolute start of the section's
//! data, and six offsets relative to that start, in order: local fixups,
//! global fixups, virtual fixups, exports, imports, end. Object data runs
//! from the start to the local fixups.
//!
//! Pointers are stored as zero and patched at load time:
//!
//! * a **local fixup** `(src, dst)` (two `u32`) points `src` at `dst` in
//!   the same section (array buffers, strings);
//! * a **global fixup** `(src, section, dst)` points `src` at another
//!   object, possibly in another section;
//! * a **virtual fixup** `(src, classnames section, name offset)` says an
//!   object of that class starts at `src` (its vtable slot).
//!
//! Every table is padded with `0xFFFFFFFF` entries, which are skipped.
//! `__classnames__` holds `(u32 signature, 0x09, name, NUL)` records; a
//! name offset points at the name itself.
//!
//! This reader never patches anything: it keeps the fixups as maps and
//! resolves a pointer field by looking its offset up.

use std::collections::HashMap;

use crate::error::{HkxError, Result};

pub const MAGIC: [u32; 2] = [0x57E0_E057, 0x10C0_C010];
pub const HEADER_LEN: usize = 64;
pub const SECTION_HEADER_LEN: usize = 48;
/// The only file version read: Havok 2010.2 (Skyrim).
pub const FILE_VERSION: i32 = 8;
const MAX_SECTIONS: usize = 16;
/// Upper bound on the object data (vanilla files are under 2 MB); keeps
/// every offset plus a member offset far from overflowing `u32`.
pub const MAX_DATA: usize = 1 << 30;
/// Upper bound on a NUL-terminated string read from the data.
const MAX_STRING: usize = 4096;

/// An object located through a virtual fixup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Object {
    /// Offset in the data section.
    pub offset: u32,
    pub class: String,
}

/// A parsed packfile: borrowed object data plus the resolved fixups.
#[derive(Debug, Clone)]
pub struct Packfile<'a> {
    /// The `contentsVersion` string, e.g. `hk_2010.2.0-r1`.
    pub version: String,
    data: &'a [u8],
    local: HashMap<u32, u32>,
    global: HashMap<u32, u32>,
    objects: Vec<Object>,
    /// Object offset → index in `objects`.
    by_offset: HashMap<u32, usize>,
    /// Offset of the root object (normally an `hkRootLevelContainer`).
    pub contents: u32,
    /// Every pointer member and number asked for, which the layout test
    /// compares with the members it checks.
    #[cfg(test)]
    pub(crate) asked: std::cell::RefCell<std::collections::BTreeSet<u32>>,
}

struct Section {
    tag: String,
    start: usize,
    /// Offsets relative to `start`: local, global, virtual, exports,
    /// imports, end.
    offsets: [usize; 7],
}

fn u32_at(b: &[u8], at: usize, what: &'static str) -> Result<u32> {
    b.get(at..at.saturating_add(4))
        .and_then(|s| s.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or(HkxError::Truncated { what, offset: at })
}

fn i32_at(b: &[u8], at: usize, what: &'static str) -> Result<i32> {
    u32_at(b, at, what).map(|v| v as i32)
}

fn cstr(b: &[u8], at: usize) -> Option<String> {
    let rest = b.get(at..)?;
    let end = rest.iter().take(MAX_STRING).position(|&c| c == 0)?;
    Some(String::from_utf8_lossy(&rest[..end]).into_owned())
}

/// `base + offset` for a member or element offset; an error instead of
/// an overflow.
pub fn field(base: u32, offset: u32) -> Result<u32> {
    base.checked_add(offset).ok_or(HkxError::Truncated {
        what: "member offset",
        offset: base as usize,
    })
}

impl<'a> Packfile<'a> {
    /// Reads the header, the section table and the fixups of `bytes`.
    pub fn parse(bytes: &'a [u8]) -> Result<Packfile<'a>> {
        let m0 = u32_at(bytes, 0, "magic")?;
        let m1 = u32_at(bytes, 4, "magic")?;
        if [m0, m1] != MAGIC {
            return Err(HkxError::BadMagic(m0));
        }
        if bytes.len() < HEADER_LEN {
            return Err(HkxError::Truncated {
                what: "header",
                offset: bytes.len(),
            });
        }
        let version_num = i32_at(bytes, 12, "file version")?;
        let layout = &bytes[16..20];
        let num_sections = i32_at(bytes, 20, "section count")?;
        let contents_section = i32_at(bytes, 24, "contents section")?;
        let contents = u32_at(bytes, 28, "contents offset")?;
        let names_section = i32_at(bytes, 32, "class name section")?;
        let version = cstr(&bytes[40..56], 0).unwrap_or_default();
        if version_num != FILE_VERSION {
            return Err(HkxError::Unsupported(format!(
                "file version {version_num} ({version})"
            )));
        }
        if layout != [8, 1, 0, 1] {
            return Err(HkxError::Unsupported(format!(
                "layout rules {layout:?} (SSE files are [8, 1, 0, 1]: 8-byte pointers, \
                 little endian, no padding reuse, empty base class optimisation)"
            )));
        }
        let n = usize::try_from(num_sections)
            .ok()
            .filter(|&n| n <= MAX_SECTIONS)
            .ok_or_else(|| HkxError::Malformed(format!("{num_sections} sections")))?;
        let mut sections = Vec::with_capacity(n);
        for i in 0..n {
            let at = HEADER_LEN + i * SECTION_HEADER_LEN;
            let head = bytes
                .get(at..at + SECTION_HEADER_LEN)
                .ok_or(HkxError::Truncated {
                    what: "section header",
                    offset: at,
                })?;
            let tag = cstr(&head[..20], 0).unwrap_or_default();
            let start = u32_at(head, 20, "section start")? as usize;
            let mut offsets = [0usize; 7];
            for (k, o) in offsets.iter_mut().enumerate().skip(1) {
                *o = u32_at(head, 20 + 4 * k, "section offset")? as usize;
            }
            // offsets[0] is the data itself (relative 0).
            if offsets.windows(2).any(|w| w[0] > w[1])
                || start.saturating_add(offsets[6]) > bytes.len()
            {
                return Err(HkxError::Malformed(format!(
                    "section {tag:?}: offsets {offsets:?} from {start:#x} exceed {} bytes",
                    bytes.len()
                )));
            }
            sections.push(Section {
                tag,
                start,
                offsets,
            });
        }
        let pick = |idx: i32, what: &str| {
            usize::try_from(idx)
                .ok()
                .and_then(|i| sections.get(i))
                .ok_or_else(|| HkxError::Malformed(format!("{what} section {idx}")))
        };
        let data_sec = pick(contents_section, "contents")?;
        let names_sec = pick(names_section, "class name")?;
        if data_sec.tag != "__data__" {
            return Err(HkxError::Malformed(format!(
                "contents in section {:?}",
                data_sec.tag
            )));
        }
        let data_index = contents_section as u32;
        let sec =
            |s: &Section, k: usize| &bytes[s.start + s.offsets[k]..s.start + s.offsets[k + 1]];
        let data = sec(data_sec, 0);
        if data.len() > MAX_DATA {
            return Err(HkxError::Unsupported(format!(
                "{} bytes of object data",
                data.len()
            )));
        }
        let names = &bytes[names_sec.start..names_sec.start + names_sec.offsets[1]];
        // A pointer field (8 bytes) must lie in the data, and so must its
        // target: every offset this reader adds to stays below `MAX_DATA`
        // plus a small member offset, far from `u32::MAX`.
        let check = |src: u32, dst: u32, what: &str| {
            let fits = (src as usize)
                .checked_add(8)
                .is_some_and(|end| end <= data.len())
                && (dst as usize) < data.len();
            if fits {
                Ok(())
            } else {
                Err(HkxError::Malformed(format!(
                    "{what} fixup {src:#x} -> {dst:#x} outside {} bytes of data",
                    data.len()
                )))
            }
        };

        let mut local = HashMap::new();
        for e in sec(data_sec, 1).as_chunks::<8>().0 {
            let src = u32_at(e, 0, "local fixup")?;
            let dst = u32_at(e, 4, "local fixup")?;
            if src != u32::MAX {
                check(src, dst, "local")?;
                local.insert(src, dst);
            }
        }
        let mut global = HashMap::new();
        for e in sec(data_sec, 2).as_chunks::<12>().0 {
            let src = u32_at(e, 0, "global fixup")?;
            let section = u32_at(e, 4, "global fixup")?;
            let dst = u32_at(e, 8, "global fixup")?;
            // Pointers into other sections (type data) are not followed.
            if src != u32::MAX && section == data_index {
                check(src, dst, "global")?;
                global.insert(src, dst);
            }
        }
        let mut objects = Vec::new();
        for e in sec(data_sec, 3).as_chunks::<12>().0 {
            let src = u32_at(e, 0, "virtual fixup")?;
            if src == u32::MAX {
                continue;
            }
            check(src, src, "virtual")?;
            let name_at = u32_at(e, 8, "virtual fixup")? as usize;
            let class = cstr(names, name_at)
                .ok_or_else(|| HkxError::Malformed(format!("class name offset {name_at:#x}")))?;
            objects.push(Object { offset: src, class });
        }
        let by_offset = objects
            .iter()
            .enumerate()
            .map(|(i, o)| (o.offset, i))
            .collect();
        Ok(Packfile {
            version,
            data,
            local,
            global,
            objects,
            by_offset,
            contents,
            #[cfg(test)]
            asked: Default::default(),
        })
    }

    /// Objects in file order.
    pub fn objects(&self) -> &[Object] {
        &self.objects
    }

    /// The first object of class `class`.
    pub fn find(&self, class: &str) -> Option<u32> {
        self.objects
            .iter()
            .find(|o| o.class == class)
            .map(|o| o.offset)
    }

    /// The class of the object at `offset`.
    pub fn class_at(&self, offset: u32) -> Option<&str> {
        self.by_offset
            .get(&offset)
            .and_then(|&i| self.objects.get(i))
            .map(|o| o.class.as_str())
    }

    /// Size of the object data.
    pub fn data_len(&self) -> usize {
        self.data.len()
    }

    /// `len` bytes at `at`.
    pub fn bytes(&self, at: u32, len: usize, what: &'static str) -> Result<&'a [u8]> {
        let at = at as usize;
        self.data
            .get(at..at.saturating_add(len))
            .ok_or(HkxError::Truncated { what, offset: at })
    }

    fn note(&self, _at: u32) {
        #[cfg(test)]
        self.asked.borrow_mut().insert(_at);
    }

    pub fn u8(&self, at: u32, what: &'static str) -> Result<u8> {
        self.note(at);
        Ok(self.bytes(at, 1, what)?[0])
    }

    pub fn i16(&self, at: u32, what: &'static str) -> Result<i16> {
        self.note(at);
        let b = self.bytes(at, 2, what)?;
        Ok(i16::from_le_bytes([b[0], b[1]]))
    }

    pub fn u32(&self, at: u32, what: &'static str) -> Result<u32> {
        self.note(at);
        u32_at(self.data, at as usize, what)
    }

    pub fn i32(&self, at: u32, what: &'static str) -> Result<i32> {
        self.note(at);
        i32_at(self.data, at as usize, what)
    }

    pub fn f32(&self, at: u32, what: &'static str) -> Result<f32> {
        self.u32(at, what).map(f32::from_bits)
    }

    /// Where the pointer field at `at` points; `None` for a null pointer.
    pub fn ptr(&self, at: u32) -> Option<u32> {
        self.note(at);
        self.local
            .get(&at)
            .or_else(|| self.global.get(&at))
            .copied()
    }

    /// The `hkArray` (pointer, size, capacity and flags; 16 bytes) at `at`
    /// with elements of `elem` bytes: the buffer offset and the count. The
    /// whole buffer must lie in the data.
    pub fn array(&self, at: u32, elem: usize, what: &'static str) -> Result<(u32, u32)> {
        self.note(at);
        let count = self.i32(field(at, 8)?, what)?;
        let count = u32::try_from(count).map_err(|_| HkxError::BadArray {
            what,
            offset: at,
            count: count as u32,
        })?;
        if count == 0 {
            return Ok((0, 0));
        }
        let start = self
            .ptr(at)
            .ok_or(HkxError::BadPointer { what, offset: at })?;
        let fits = (count as usize)
            .checked_mul(elem)
            .and_then(|n| n.checked_add(start as usize))
            .is_some_and(|end| end <= self.data.len());
        if !fits {
            return Err(HkxError::BadArray {
                what,
                offset: at,
                count,
            });
        }
        Ok((start, count))
    }

    /// The `hkStringPtr` at `at` (`None` when null).
    pub fn string(&self, at: u32) -> Option<String> {
        cstr(self.data, self.ptr(at)? as usize)
    }
}

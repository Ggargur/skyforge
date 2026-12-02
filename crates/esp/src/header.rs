//! Fixed 24-byte record and group headers.

use std::fmt;

use crate::bytes::{array, le_u16, le_u32};
use crate::error::{EspError, Result};

/// Size of both record and group headers in TES5.
pub const HEADER_SIZE: usize = 24;

/// A four-character record/subrecord signature, e.g. `NPC_`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Signature(pub [u8; 4]);

impl Signature {
    pub const GRUP: Signature = Signature(*b"GRUP");
    pub const TES4: Signature = Signature(*b"TES4");
    pub const XXXX: Signature = Signature(*b"XXXX");

    pub const fn new(b: &[u8; 4]) -> Self {
        Signature(*b)
    }
}

impl fmt::Debug for Signature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self}")
    }
}

impl fmt::Display for Signature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for &b in &self.0 {
            if b.is_ascii_graphic() || b == b' ' {
                write!(f, "{}", b as char)?;
            } else {
                write!(f, "\\x{b:02x}")?;
            }
        }
        Ok(())
    }
}

impl PartialEq<&[u8; 4]> for Signature {
    fn eq(&self, other: &&[u8; 4]) -> bool {
        &self.0 == *other
    }
}

/// Header of a (non-group) record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordHeader {
    pub signature: Signature,
    /// Size of the record data following the header (compressed size if compressed).
    pub data_size: u32,
    pub flags: u32,
    pub form_id: u32,
    pub timestamp: u16,
    pub vc_info: u16,
    /// Internal form version (44 for SSE).
    pub version: u16,
    pub unknown: u16,
}

impl RecordHeader {
    /// Parses a record header from the first 24 bytes of `data`.
    pub fn parse(data: &[u8]) -> Result<Self> {
        Self::read(data, 0, 0)
    }

    /// Reads a header at `data[off..]`; `base` is the absolute file offset of `data`.
    pub(crate) fn read(data: &[u8], off: usize, base: usize) -> Result<Self> {
        let b: [u8; HEADER_SIZE] = array(data, off, base)?;
        Ok(RecordHeader {
            signature: Signature([b[0], b[1], b[2], b[3]]),
            data_size: le_u32(&b, 4),
            flags: le_u32(&b, 8),
            form_id: le_u32(&b, 12),
            timestamp: le_u16(&b, 16),
            vc_info: le_u16(&b, 18),
            version: le_u16(&b, 20),
            unknown: le_u16(&b, 22),
        })
    }
}

/// The type of a GRUP, determining how its label is interpreted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GroupType {
    Top = 0,
    WorldChildren = 1,
    InteriorCellBlock = 2,
    InteriorCellSubBlock = 3,
    ExteriorCellBlock = 4,
    ExteriorCellSubBlock = 5,
    CellChildren = 6,
    TopicChildren = 7,
    CellPersistentChildren = 8,
    CellTemporaryChildren = 9,
    CellVisibleDistantChildren = 10,
}

impl TryFrom<i32> for GroupType {
    type Error = EspError;
    fn try_from(v: i32) -> Result<Self> {
        use GroupType::*;
        Ok(match v {
            0 => Top,
            1 => WorldChildren,
            2 => InteriorCellBlock,
            3 => InteriorCellSubBlock,
            4 => ExteriorCellBlock,
            5 => ExteriorCellSubBlock,
            6 => CellChildren,
            7 => TopicChildren,
            8 => CellPersistentChildren,
            9 => CellTemporaryChildren,
            10 => CellVisibleDistantChildren,
            other => return Err(EspError::BadGroupType(other)),
        })
    }
}

/// Interpreted group label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupLabel {
    /// Top-level group: the record type contained.
    RecordType(Signature),
    /// Parent FormID (world, cell or topic).
    Parent(u32),
    /// Interior cell block or sub-block number.
    Block(i32),
    /// Exterior cell (sub-)block grid coordinates.
    Grid { x: i16, y: i16 },
}

/// Header of a GRUP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupHeader {
    /// Total size including the 24-byte header.
    pub group_size: u32,
    pub label: [u8; 4],
    pub group_type: GroupType,
    pub stamp: u16,
    pub unknown1: u16,
    pub version: u16,
    pub unknown2: u16,
}

impl GroupHeader {
    /// Parses a group header from the first 24 bytes of `data`.
    pub fn parse(data: &[u8]) -> Result<Self> {
        Self::read(data, 0, 0)
    }

    /// Reads a group header at `data[off..]`; `base` is the absolute file offset of `data`.
    pub(crate) fn read(data: &[u8], off: usize, base: usize) -> Result<Self> {
        let b: [u8; HEADER_SIZE] = array(data, off, base)?;
        if b[0..4] != *b"GRUP" {
            return Err(EspError::ExpectedGroup(base + off));
        }
        let group_size = le_u32(&b, 4);
        if (group_size as usize) < HEADER_SIZE {
            return Err(EspError::BadGroupSize {
                offset: base + off,
                size: group_size,
            });
        }
        Ok(GroupHeader {
            group_size,
            label: [b[8], b[9], b[10], b[11]],
            group_type: GroupType::try_from(le_u32(&b, 12) as i32)?,
            stamp: le_u16(&b, 16),
            unknown1: le_u16(&b, 18),
            version: le_u16(&b, 20),
            unknown2: le_u16(&b, 22),
        })
    }

    /// Label interpreted according to the group type.
    pub fn label(&self) -> GroupLabel {
        let l = self.label;
        match self.group_type {
            GroupType::Top => GroupLabel::RecordType(Signature(l)),
            GroupType::InteriorCellBlock | GroupType::InteriorCellSubBlock => {
                GroupLabel::Block(i32::from_le_bytes(l))
            }
            GroupType::ExteriorCellBlock | GroupType::ExteriorCellSubBlock => GroupLabel::Grid {
                y: i16::from_le_bytes([l[0], l[1]]),
                x: i16::from_le_bytes([l[2], l[3]]),
            },
            _ => GroupLabel::Parent(u32::from_le_bytes(l)),
        }
    }

    /// Size of the group's contents (excluding the header).
    pub fn content_size(&self) -> usize {
        (self.group_size as usize).saturating_sub(HEADER_SIZE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;

    #[test]
    fn parses_record_header() {
        let r = record(b"NPC_", 0x0004_0000, 0x0001_2345, &[1, 2, 3]);
        let h = RecordHeader::parse(&r).unwrap();
        assert_eq!(h.signature, b"NPC_");
        assert_eq!(h.data_size, 3);
        assert_eq!(h.flags, 0x0004_0000);
        assert_eq!(h.form_id, 0x0001_2345);
        assert_eq!(h.timestamp, 0x1234);
        assert_eq!(h.vc_info, 0x5678);
        assert_eq!(h.version, 44);
        assert_eq!(h.unknown, 0);
    }

    #[test]
    fn truncated_record_header_is_error() {
        let r = record(b"NPC_", 0, 1, &[]);
        for n in 0..HEADER_SIZE {
            assert!(matches!(
                RecordHeader::parse(&r[..n]),
                Err(EspError::UnexpectedEof { needed: 24, .. })
            ));
        }
    }

    #[test]
    fn parses_group_header() {
        let g = group(*b"WEAP", 0, &[0; 10]);
        let h = GroupHeader::parse(&g).unwrap();
        assert_eq!(h.group_size, 34);
        assert_eq!(h.content_size(), 10);
        assert_eq!(h.group_type, GroupType::Top);
        assert_eq!(h.stamp, 0x0102);
        assert_eq!(h.label(), GroupLabel::RecordType(Signature(*b"WEAP")));
    }

    #[test]
    fn group_header_rejects_non_grup_and_bad_type() {
        let mut g = group(*b"WEAP", 0, &[]);
        g[0] = b'X';
        assert!(GroupHeader::parse(&g).is_err());
        let g = group(*b"WEAP", 11, &[]);
        assert!(matches!(
            GroupHeader::parse(&g),
            Err(EspError::BadGroupType(11))
        ));
        let g = group(*b"WEAP", -1, &[]);
        assert!(matches!(
            GroupHeader::parse(&g),
            Err(EspError::BadGroupType(-1))
        ));
    }

    #[test]
    fn group_header_rejects_size_below_header() {
        let mut g = group(*b"WEAP", 0, &[]);
        g[4..8].copy_from_slice(&23u32.to_le_bytes());
        assert!(matches!(
            GroupHeader::parse(&g),
            Err(EspError::BadGroupSize { size: 23, .. })
        ));
    }

    #[test]
    fn all_group_types_round_trip() {
        for t in 0..=10 {
            let gt = GroupType::try_from(t).unwrap();
            assert_eq!(gt as i32, t);
        }
    }

    #[test]
    fn group_labels_by_type() {
        let lbl = |t: i32, l: [u8; 4]| GroupHeader::parse(&group(l, t, &[])).unwrap().label();
        let fid = 0x0000_003Cu32.to_le_bytes();
        assert_eq!(lbl(1, fid), GroupLabel::Parent(0x3C));
        for t in [6, 7, 8, 9, 10] {
            assert_eq!(lbl(t, fid), GroupLabel::Parent(0x3C));
        }
        assert_eq!(lbl(2, 7i32.to_le_bytes()), GroupLabel::Block(7));
        assert_eq!(lbl(3, 9i32.to_le_bytes()), GroupLabel::Block(9));
        // Exterior grid: low i16 = Y, high i16 = X.
        let mut grid = [0u8; 4];
        grid[0..2].copy_from_slice(&(-2i16).to_le_bytes());
        grid[2..4].copy_from_slice(&5i16.to_le_bytes());
        assert_eq!(lbl(4, grid), GroupLabel::Grid { x: 5, y: -2 });
        assert_eq!(lbl(5, grid), GroupLabel::Grid { x: 5, y: -2 });
    }

    #[test]
    fn signature_display_escapes_non_printable() {
        assert_eq!(Signature(*b"NPC_").to_string(), "NPC_");
        assert_eq!(Signature([b'A', 0, b'B', 0xff]).to_string(), "A\\x00B\\xff");
    }
}

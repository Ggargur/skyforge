//! Groups and zero-copy iteration over records and nested groups.

use crate::error::{EspError, Result};
use crate::header::{GroupHeader, HEADER_SIZE, Signature};
use crate::record::Record;

/// A GRUP borrowing its contents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Group<'a> {
    pub header: GroupHeader,
    contents: &'a [u8],
    /// Absolute offset of the group header.
    offset: usize,
}

/// One item inside a group (or at the top level of a plugin).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry<'a> {
    Record(Record<'a>),
    Group(Group<'a>),
}

impl<'a> Group<'a> {
    /// Parses a single group from the start of `data`.
    pub fn parse(data: &'a [u8]) -> Result<Self> {
        Self::read(data, 0, 0).map(|(g, _)| g)
    }

    /// Reads a group at `data[off..]` (`base` = absolute offset of `data`),
    /// returning it and the offset just past it.
    pub(crate) fn read(data: &'a [u8], off: usize, base: usize) -> Result<(Self, usize)> {
        let header = GroupHeader::read(data, off, base)?;
        let end = off
            .checked_add(header.group_size as usize)
            .filter(|&e| e <= data.len())
            .ok_or(EspError::BadGroupSize {
                offset: base + off,
                size: header.group_size,
            })?;
        let contents = &data[off + HEADER_SIZE..end];
        Ok((
            Group {
                header,
                contents,
                offset: base + off,
            },
            end,
        ))
    }

    /// Absolute offset of the group header.
    pub fn offset(&self) -> usize {
        self.offset
    }

    /// Raw bytes of the group's contents (excluding the header).
    pub fn contents(&self) -> &'a [u8] {
        self.contents
    }

    /// Iterates over the direct children (records and sub-groups).
    pub fn entries(&self) -> Entries<'a> {
        Entries::new(self.contents, self.offset + HEADER_SIZE)
    }

    /// Iterates over every record in this group and all nested groups,
    /// depth-first, in file order.
    pub fn records(&self) -> Records<'a> {
        Records::new(self.entries())
    }
}

/// Iterator over the entries of a byte range. Fused after the first error.
#[derive(Debug, Clone)]
pub struct Entries<'a> {
    data: &'a [u8],
    pos: usize,
    base: usize,
    failed: bool,
}

impl<'a> Entries<'a> {
    /// Iterates over the entries in `data`, whose absolute offset is `base`.
    pub fn new(data: &'a [u8], base: usize) -> Self {
        Entries {
            data,
            pos: 0,
            base,
            failed: false,
        }
    }
}

impl<'a> Iterator for Entries<'a> {
    type Item = Result<Entry<'a>>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.failed || self.pos >= self.data.len() {
            return None;
        }
        let is_group = self.data.get(self.pos..self.pos + 4) == Some(&b"GRUP"[..]);
        let r = if is_group {
            Group::read(self.data, self.pos, self.base).map(|(g, end)| (Entry::Group(g), end))
        } else {
            Record::read(self.data, self.pos, self.base).map(|(r, end)| (Entry::Record(r), end))
        };
        match r {
            Ok((entry, end)) => {
                self.pos = end;
                Some(Ok(entry))
            }
            Err(e) => {
                self.failed = true;
                Some(Err(e))
            }
        }
    }
}

/// Depth-first iterator over all records under a set of entries.
/// Uses a small stack of entry iterators (one per nesting level); nothing is
/// allocated per record.
#[derive(Debug, Clone)]
pub struct Records<'a> {
    stack: Vec<Entries<'a>>,
}

impl<'a> Records<'a> {
    pub fn new(root: Entries<'a>) -> Self {
        Records { stack: vec![root] }
    }
}

impl<'a> Iterator for Records<'a> {
    type Item = Result<Record<'a>>;
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let top = self.stack.last_mut()?;
            match top.next() {
                None => {
                    self.stack.pop();
                }
                Some(Ok(Entry::Group(g))) => self.stack.push(g.entries()),
                Some(Ok(Entry::Record(r))) => return Some(Ok(r)),
                Some(Err(e)) => {
                    self.stack.clear();
                    return Some(Err(e));
                }
            }
        }
    }
}

/// Signature of an entry (`GRUP` for groups).
impl Entry<'_> {
    pub fn signature(&self) -> Signature {
        match self {
            Entry::Record(r) => r.signature(),
            Entry::Group(_) => Signature::GRUP,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::header::{GroupLabel, GroupType};
    use crate::testutil::*;

    fn weap(id: u32) -> Vec<u8> {
        record(b"WEAP", 0, id, &sub(b"EDID", b"w\0"))
    }

    /// CELL top group with block -> sub-block -> cell + cell children.
    fn cell_tree() -> Vec<u8> {
        let refr = record(b"REFR", 0, 0x100, &sub(b"NAME", &1u32.to_le_bytes()));
        let temp = group(0x50u32.to_le_bytes(), 9, &refr);
        let pers = group(0x50u32.to_le_bytes(), 8, &record(b"ACHR", 0, 0x101, &[]));
        let mut children_contents = pers;
        children_contents.extend(temp);
        let children = group(0x50u32.to_le_bytes(), 6, &children_contents);
        let mut sub_contents = record(b"CELL", 0, 0x50, &sub(b"EDID", b"c\0"));
        sub_contents.extend(children);
        let subblock = group(3i32.to_le_bytes(), 3, &sub_contents);
        let block = group(0i32.to_le_bytes(), 2, &subblock);
        group(*b"CELL", 0, &block)
    }

    #[test]
    fn parses_group_and_direct_entries() {
        let mut c = weap(1);
        c.extend(weap(2));
        let g = group(*b"WEAP", 0, &c);
        let grp = Group::parse(&g).unwrap();
        assert_eq!(
            grp.header.label(),
            GroupLabel::RecordType(Signature(*b"WEAP"))
        );
        let e: Vec<_> = grp.entries().collect::<Result<_>>().unwrap();
        assert_eq!(e.len(), 2);
        match e[1] {
            Entry::Record(r) => {
                assert_eq!(r.form_id(), 2);
                assert_eq!(r.offset(), 24 + c.len() / 2);
            }
            Entry::Group(_) => panic!("expected record"),
        }
    }

    #[test]
    fn empty_group() {
        let g = group(*b"WEAP", 0, &[]);
        let grp = Group::parse(&g).unwrap();
        assert_eq!(grp.entries().count(), 0);
        assert_eq!(grp.records().count(), 0);
    }

    #[test]
    fn nested_groups_are_entries() {
        let t = cell_tree();
        let top = Group::parse(&t).unwrap();
        let e: Vec<_> = top.entries().collect::<Result<_>>().unwrap();
        assert_eq!(e.len(), 1);
        let Entry::Group(block) = e[0] else { panic!() };
        assert_eq!(block.header.group_type, GroupType::InteriorCellBlock);
        assert_eq!(block.offset(), 24);
    }

    #[test]
    fn records_walks_recursively_in_file_order() {
        let t = cell_tree();
        let top = Group::parse(&t).unwrap();
        let sigs: Vec<String> = top
            .records()
            .map(|r| r.map(|r| r.signature().to_string()))
            .collect::<Result<_>>()
            .unwrap();
        assert_eq!(sigs, ["CELL", "ACHR", "REFR"]);
    }

    #[test]
    fn group_size_overrunning_parent_is_error() {
        let inner = group(*b"WEAP", 0, &weap(1));
        let mut outer = group(*b"WEAP", 0, &inner);
        // Inflate the inner group's size by one byte.
        let sz = u32::from_le_bytes(outer[28..32].try_into().unwrap()) + 1;
        outer[28..32].copy_from_slice(&sz.to_le_bytes());
        let g = Group::parse(&outer).unwrap();
        assert!(matches!(
            g.entries().next().unwrap(),
            Err(EspError::BadGroupSize { offset: 24, .. })
        ));
        assert!(g.records().any(|r| r.is_err()));
    }

    #[test]
    fn truncated_trees_never_panic() {
        let t = cell_tree();
        for n in 0..t.len() {
            let data = &t[..n];
            // Whole-group parse must fail since its size exceeds the data.
            assert!(Group::parse(data).is_err(), "len {n}");
            // Walking the raw truncated bytes as entries must not panic and must error.
            let res: Result<Vec<_>> = Records::new(Entries::new(data, 0)).collect();
            if n > 0 {
                assert!(res.is_err(), "len {n}");
            }
        }
    }

    #[test]
    fn corrupted_sizes_never_panic() {
        let t = cell_tree();
        for i in 0..t.len() {
            for v in [0u8, 1, 0x17, 0x18, 0x7f, 0xff] {
                let mut d = t.clone();
                d[i] = v;
                let _ = Records::new(Entries::new(&d, 0)).count();
                if let Ok(g) = Group::parse(&d) {
                    for r in g.records().flatten() {
                        let _ = r.data();
                        if let Ok(s) = r.subrecords() {
                            let _ = s.count();
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn records_iterator_fuses_after_error() {
        let mut d = weap(1);
        d.truncate(30);
        let mut it = Records::new(Entries::new(&d, 0));
        assert!(it.next().unwrap().is_err());
        assert!(it.next().is_none());
    }
}

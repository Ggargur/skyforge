//! Idle animations (`IDLE`) and furniture (`FURN`).
//!
//! Layouts from xEdit's TES5 definitions and UESP ("Skyrim Mod:Mod File
//! Format/IDLE", "/FURN").
//!
//! `IDLE` records form a tree: `ANAM` holds the parent and the previous
//! sibling, so a parent's children are ordered by following the previous
//! links. Each node has conditions; a node with an animation event
//! (`ENAM`) names the behavior-graph event that plays it, and `DNAM` the
//! behavior graph the subtree belongs to (empty: the parent's).
//!
//! `FURN` lists its markers twice: the model's `BSFurnitureMarkerNode`
//! (offset, heading, animation type, entry points) and the record. The
//! record's `MNAM` says which marker slots the furniture uses (bit `i`
//! for marker `i`), each `ENAM` marker entry `i` can disable entry points
//! (`NAM0`) or name a marker keyword (`FNMK`), and `FNPR` repeats each
//! marker's animation type and entry points.

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::condition::{Condition, condition_field};
use crate::error::Result;
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};

/// An idle animation: a node of the idle tree. See the module docs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Idle<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub conditions: Vec<Condition<'a>>,
    /// `DNAM`: the behavior graph (`Actors\Character\Behaviors\0_Master.hkx`);
    /// empty when the node inherits its parent's.
    pub behavior: Cow<'a, str>,
    /// `ENAM`: the behavior-graph event that plays the idle; empty for a
    /// grouping node.
    pub event: Cow<'a, str>,
    /// `ANAM`: the parent node (null for a root).
    pub parent: FormRef,
    /// `ANAM`: the sibling before this one (null for the first child).
    pub previous: FormRef,
    /// `DATA`, raw: looping minimum and maximum, flags, animation group
    /// section, replay delay.
    pub data: Option<[u8; 6]>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Idle<'a> {
    const SIGNATURE: [u8; 4] = *b"IDLE";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Idle, b"IDLE", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"DNAM" => v.behavior = text(d),
                b"ENAM" => v.event = text(d),
                b"ANAM" => {
                    check_size(d, &[8])?;
                    (v.parent, v.previous) = parse(d, |c| Ok((c.form()?, c.form()?)))?;
                }
                b"DATA" => {
                    check_size(d, &[6])?;
                    v.data = d.try_into().ok();
                }
                _ => return condition_field(&mut v.conditions, sig, d),
            }
            Ok(true)
        })
    }
}

/// `IsFurnitureEntryType` parameter of each entry point: the entry bits
/// shifted up 16 (front `0x10000`, behind `0x20000`, right `0x40000`,
/// left `0x80000`, up `0x100000`).
pub const ENTRY_TYPE_SHIFT: u32 = 16;

/// A furniture marker entry of a `FURN` (`ENAM` and what follows it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MarkerEntry {
    /// `ENAM`: the marker index.
    pub index: i32,
    /// `NAM0`: entry points the furniture disables (entry bits: 1 front,
    /// 2 behind, 4 right, 8 left, 16 up).
    pub disabled: u16,
    /// `FNMK`: the marker's keyword.
    pub keyword: Option<FormRef>,
}

/// Furniture. See the module docs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Furn<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `OBND`: the model's bounds.
    pub bounds: Option<Bounds>,
    pub keywords: Keywords,
    /// `MNAM`: bit `i` set when marker `i` is used; the high bits are
    /// flags.
    pub flags: u32,
    pub markers: Vec<MarkerEntry>,
    /// `FNPR` of each marker: animation type (1 sit, 2 sleep, 4 lean) and
    /// entry points.
    pub entry_points: Vec<(u16, u16)>,
    /// `WBDT`: workbench type and the skill it uses (-1 none).
    pub workbench: Option<(u8, i8)>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl Furn<'_> {
    /// Whether marker `index` is used (`MNAM` bit; markers past 24 are
    /// not flagged and count as used).
    pub fn uses_marker(&self, index: usize) -> bool {
        index >= 24 || self.flags & (1 << index) != 0
    }

    /// The entry points marker `index` disables.
    pub fn disabled_entries(&self, index: usize) -> u16 {
        self.markers
            .iter()
            .filter(|m| usize::try_from(m.index).ok() == Some(index))
            .fold(0, |a, m| a | m.disabled)
    }
}

impl<'a> RecordView<'a> for Furn<'a> {
    const SIGNATURE: [u8; 4] = *b"FURN";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Furn, b"FURN", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"KSIZ" | b"KWDA" => return v.keywords.handle(sig, d),
                b"MNAM" => v.flags = parse(d, |c| c.u32())?,
                b"ENAM" => v.markers.push(MarkerEntry {
                    index: parse(d, |c| c.i32())?,
                    ..MarkerEntry::default()
                }),
                b"NAM0" => {
                    check_size(d, &[4])?;
                    let Some(m) = v.markers.last_mut() else {
                        return Ok(false);
                    };
                    m.disabled = parse(d, |c| {
                        c.skip(2)?;
                        c.u16()
                    })?;
                }
                b"FNMK" => {
                    let Some(m) = v.markers.last_mut() else {
                        return Ok(false);
                    };
                    m.keyword = Some(parse(d, |c| c.form())?);
                }
                b"FNPR" => {
                    check_size(d, &[4])?;
                    v.entry_points.push(parse(d, |c| Ok((c.u16()?, c.u16()?)))?);
                }
                b"WBDT" => {
                    check_size(d, &[2])?;
                    v.workbench = Some(parse(d, |c| Ok((c.u8()?, c.u8()? as i8)))?);
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

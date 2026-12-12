//! `AVIF`: an actor value's record. The skills carry how they learn
//! (`AVSK`) and their perk tree (UESP "Skyrim Mod:Mod File Format/AVIF",
//! the xEdit definitions).
//!
//! # Perk tree
//!
//! A node starts at its `PNAM` (the perk; null for the root, node 0) and
//! takes the fields after it: `FNAM` (flags), `XNAM` and `YNAM` (its
//! cell on the tree's grid), `HNAM` and `VNAM` (its offset in the cell),
//! `SNAM` (the skill), a `CNAM` per node it leads to (by index) and
//! `INAM` (its own index). A `CNAM` before the first node is the skill's
//! category.

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::error::{ErrorKind, Result};
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};
use crate::strings::{LString, StringTable};

/// `AVSK`: how a skill learns (UESP "Skyrim:Leveling"). A use worth
/// `base` experience gives `use_mult × base + use_offset`; the skill
/// goes up from level `L` after `improve_mult × L^fSkillUseCurve +
/// improve_offset`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SkillData {
    pub use_mult: f32,
    pub use_offset: f32,
    pub improve_mult: f32,
    pub improve_offset: f32,
}

/// One node of a skill's perk tree.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PerkNode {
    /// `PNAM`: null for the root.
    pub perk: FormRef,
    /// `FNAM`.
    pub flags: u32,
    /// `XNAM`, `YNAM`: the grid cell.
    pub grid: (u32, u32),
    /// `HNAM`, `VNAM`: the offset within the cell.
    pub offset: (f32, f32),
    /// `SNAM`: the skill's `AVIF`.
    pub skill: Option<FormRef>,
    /// `CNAM`: the indices of the nodes it leads to.
    pub children: Vec<u32>,
    /// `INAM`: its index.
    pub index: u32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Avif<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub full: Option<LString<'a>>,
    pub description: Option<LString<'a>>,
    /// `ANAM`: the abbreviation.
    pub abbreviation: Option<Cow<'a, str>>,
    /// `CNAM` before the tree: the category.
    pub category: Option<u32>,
    pub skill: Option<SkillData>,
    pub nodes: Vec<PerkNode>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

fn node<'n>(nodes: &'n mut [PerkNode], sig: &'static str) -> Result<&'n mut PerkNode, ErrorKind> {
    nodes.last_mut().ok_or(ErrorKind::Invalid(sig))
}

impl<'a> RecordView<'a> for Avif<'a> {
    const SIGNATURE: [u8; 4] = *b"AVIF";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Avif, b"AVIF", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"DESC" => v.description = Some(decode_lstring(d, loc, StringTable::DlStrings)?),
                b"ANAM" => v.abbreviation = Some(text(d)),
                b"AVSK" => {
                    check_size(d, &[16])?;
                    v.skill = Some(parse(d, |c| {
                        Ok(SkillData {
                            use_mult: c.f32()?,
                            use_offset: c.f32()?,
                            improve_mult: c.f32()?,
                            improve_offset: c.f32()?,
                        })
                    })?);
                }
                b"PNAM" => v.nodes.push(PerkNode {
                    perk: parse(d, |c| c.form())?,
                    ..PerkNode::default()
                }),
                b"CNAM" => {
                    let n = parse(d, |c| c.u32())?;
                    match v.nodes.last_mut() {
                        Some(node) => node.children.push(n),
                        None => v.category = Some(n),
                    }
                }
                b"FNAM" => node(&mut v.nodes, "FNAM before PNAM")?.flags = parse(d, |c| c.u32())?,
                b"XNAM" => node(&mut v.nodes, "XNAM before PNAM")?.grid.0 = parse(d, |c| c.u32())?,
                b"YNAM" => node(&mut v.nodes, "YNAM before PNAM")?.grid.1 = parse(d, |c| c.u32())?,
                b"HNAM" => {
                    node(&mut v.nodes, "HNAM before PNAM")?.offset.0 = parse(d, |c| c.f32())?
                }
                b"VNAM" => {
                    node(&mut v.nodes, "VNAM before PNAM")?.offset.1 = parse(d, |c| c.f32())?
                }
                b"SNAM" => {
                    node(&mut v.nodes, "SNAM before PNAM")?.skill = Some(parse(d, |c| c.form())?)
                }
                b"INAM" => node(&mut v.nodes, "INAM before PNAM")?.index = parse(d, |c| c.u32())?,
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

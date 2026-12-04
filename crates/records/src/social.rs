//! Typed views for factions (`FACT`) and relationships (`RELA`).

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::error::Result;
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};

/// `FACT` `XNAM` combat reaction: neutral (UESP, xEdit).
pub const REACTION_NEUTRAL: u32 = 0;
/// `XNAM` combat reaction: enemy.
pub const REACTION_ENEMY: u32 = 1;
/// `XNAM` combat reaction: ally.
pub const REACTION_ALLY: u32 = 2;
/// `XNAM` combat reaction: friend.
pub const REACTION_FRIEND: u32 = 3;

/// One `XNAM` (12 bytes): how this faction regards `faction`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactionRelation {
    pub faction: FormRef,
    pub modifier: i32,
    /// [`REACTION_NEUTRAL`] and friends; other values are kept as read.
    pub reaction: u32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Fact<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `DATA` flags (4 bytes in SSE).
    pub flags: Option<u32>,
    pub relations: Vec<FactionRelation>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Fact<'a> {
    const SIGNATURE: [u8; 4] = *b"FACT";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Fact, b"FACT", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"DATA" => v.flags = Some(parse(d, |c| c.u32())?),
                b"XNAM" => v.relations.push(parse(d, |c| {
                    Ok(FactionRelation {
                        faction: c.form()?,
                        modifier: c.i32()?,
                        reaction: c.u32()?,
                    })
                })?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// `RELA` `DATA` (16 bytes, UESP and xEdit): parent and child NPCs, the
/// relationship rank (0 lover, 1 ally, 2 confidant, 3 friend, 4
/// acquaintance, 5 rival, 6 foe, 7 enemy, 8 archnemesis), flags and the
/// association type. Byte 9 is unknown and stays in the raw subrecord.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Rela<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub parent: Option<FormRef>,
    pub child: Option<FormRef>,
    pub rank: Option<u8>,
    /// Bytes 10 and 11 as one little-endian value. In vanilla the only
    /// non-zero value is `0x8000`: byte 11 is `0x80`, so the "secret" flag
    /// (xEdit) is the high bit of this `u16`.
    pub flags: Option<u16>,
    pub association: Option<FormRef>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Rela<'a> {
    const SIGNATURE: [u8; 4] = *b"RELA";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Rela, b"RELA", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"DATA" => {
                    check_size(d, &[16])?;
                    parse(d, |c| {
                        v.parent = Some(c.form()?);
                        v.child = Some(c.form()?);
                        v.rank = Some(c.u8()?);
                        c.skip(1)?;
                        v.flags = Some(c.u16()?);
                        v.association = Some(c.form()?);
                        Ok(())
                    })?;
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

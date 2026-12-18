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

/// `FACT` `DATA` flags (UESP "Skyrim Mod:Mod File Format/FACT").
pub const FACT_HIDDEN_FROM_PC: u32 = 0x1;
pub const FACT_SPECIAL_COMBAT: u32 = 0x2;
/// The faction keeps a bounty on the player.
pub const FACT_TRACK_CRIME: u32 = 0x40;
pub const FACT_IGNORE_MURDER: u32 = 0x80;
pub const FACT_IGNORE_ASSAULT: u32 = 0x100;
pub const FACT_IGNORE_STEALING: u32 = 0x200;
pub const FACT_IGNORE_TRESPASS: u32 = 0x400;
/// Crimes against its members are not reported.
pub const FACT_DO_NOT_REPORT: u32 = 0x800;
/// The crime gold values are the game settings', not `CRVA`'s.
pub const FACT_CRIME_GOLD_DEFAULTS: u32 = 0x1000;
pub const FACT_IGNORE_PICKPOCKET: u32 = 0x2000;
pub const FACT_VENDOR: u32 = 0x4000;
pub const FACT_CAN_BE_OWNER: u32 = 0x8000;
pub const FACT_IGNORE_WEREWOLF: u32 = 0x1_0000;

/// `FACT` `CRVA`: what its guards do and what each crime costs. 12
/// bytes in old records, 16 with the steal multiplier, 20 with the
/// escape and werewolf values (UESP).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CrimeValues {
    pub arrest: bool,
    pub attack_on_sight: bool,
    pub murder: u16,
    pub assault: u16,
    pub trespass: u16,
    pub pickpocket: u16,
    /// Share of a stolen item's value.
    pub steal_multiplier: Option<f32>,
    pub escape: Option<u16>,
    pub werewolf: Option<u16>,
}

/// `FACT` `VENV` (12 bytes): when and where the faction's members
/// trade, and what they buy. Layout from the xEdit definitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VendorValues {
    pub start_hour: u16,
    pub end_hour: u16,
    pub radius: u16,
    /// Byte 8, xEdit's "Only Buys Stolen Items". Vanilla sets it on the
    /// Thieves Guild fences only, who buy what is not stolen too (UESP
    /// "Skyrim:Fence"): read as "buys stolen items".
    pub buys_stolen: bool,
    /// Byte 9: the `VEND` list names what it does *not* trade in.
    pub not_in_list: bool,
}

/// `FACT` `PLVD` (12 bytes): where the faction's vendors trade, in the
/// package location layout of the xEdit definitions: a type, its
/// value (a form or a number by type) and a radius.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VendorLocation {
    /// 0 near a reference, 1 in a cell, 2 near the package start, 3 near
    /// the editor location, 12 near self; others as the package
    /// locations.
    pub kind: u32,
    pub value: FormRef,
    pub radius: u32,
}

/// [`VendorLocation::kind`]: near a reference.
pub const VENDOR_NEAR_REFERENCE: u32 = 0;
/// [`VendorLocation::kind`]: in a cell.
pub const VENDOR_IN_CELL: u32 = 1;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Fact<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `DATA` flags (4 bytes in SSE).
    pub flags: Option<u32>,
    pub relations: Vec<FactionRelation>,
    /// `CRVA`.
    pub crime: Option<CrimeValues>,
    /// `JAIL`: the marker the player is put at when released from jail
    /// (outside it, in vanilla).
    pub jail_marker: Option<FormRef>,
    /// `WAIT`: where followers wait.
    pub wait_marker: Option<FormRef>,
    /// `STOL`: the container stolen goods go to.
    pub stolen_goods: Option<FormRef>,
    /// `PLCN`: the container the player's things go to in jail.
    pub player_inventory: Option<FormRef>,
    /// `CRGR`: a list of factions that share the crime faction.
    pub crime_group: Option<FormRef>,
    /// `JOUT`: what a prisoner wears.
    pub jail_outfit: Option<FormRef>,
    /// `VEND`: the form list of keywords its vendors buy and sell.
    pub vendor_list: Option<FormRef>,
    /// `VENC`: the merchant chest (a placed container).
    pub vendor_chest: Option<FormRef>,
    /// `VENV`.
    pub vendor: Option<VendorValues>,
    /// `PLVD`: where the vendors trade.
    pub vendor_location: Option<VendorLocation>,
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
                b"CRVA" => {
                    check_size(d, &[12, 16, 20])?;
                    v.crime = Some(parse(d, |c| {
                        let mut cv = CrimeValues {
                            arrest: c.u8()? != 0,
                            attack_on_sight: c.u8()? != 0,
                            murder: c.u16()?,
                            assault: c.u16()?,
                            trespass: c.u16()?,
                            pickpocket: c.u16()?,
                            ..CrimeValues::default()
                        };
                        c.skip(2)?;
                        if c.remaining() >= 4 {
                            cv.steal_multiplier = Some(c.f32()?);
                        }
                        if c.remaining() >= 4 {
                            cv.escape = Some(c.u16()?);
                            cv.werewolf = Some(c.u16()?);
                        }
                        Ok(cv)
                    })?);
                }
                b"JAIL" => v.jail_marker = Some(parse(d, |c| c.form())?),
                b"WAIT" => v.wait_marker = Some(parse(d, |c| c.form())?),
                b"STOL" => v.stolen_goods = Some(parse(d, |c| c.form())?),
                b"PLCN" => v.player_inventory = Some(parse(d, |c| c.form())?),
                b"CRGR" => v.crime_group = Some(parse(d, |c| c.form())?),
                b"JOUT" => v.jail_outfit = Some(parse(d, |c| c.form())?),
                b"VEND" => v.vendor_list = Some(parse(d, |c| c.form())?),
                b"VENC" => v.vendor_chest = Some(parse(d, |c| c.form())?),
                b"PLVD" => {
                    check_size(d, &[12])?;
                    v.vendor_location = Some(parse(d, |c| {
                        Ok(VendorLocation {
                            kind: c.u32()?,
                            value: c.form()?,
                            radius: c.u32()?,
                        })
                    })?);
                }
                b"VENV" => {
                    check_size(d, &[12])?;
                    v.vendor = Some(parse(d, |c| {
                        let start_hour = c.u16()?;
                        let end_hour = c.u16()?;
                        let radius = c.u16()?;
                        c.skip(2)?;
                        let v = VendorValues {
                            start_hour,
                            end_hour,
                            radius,
                            buys_stolen: c.u8()? != 0,
                            not_in_list: c.u8()? != 0,
                        };
                        c.skip(2)?;
                        Ok(v)
                    })?);
                }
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

//! Typed views for actors and races.

use sky_esp::{Record, decode_zstring};

use crate::error::Result;
use crate::field::*;
use crate::items::RecordView;
use crate::strings::LString;

/// NPC_ `ACBS` configuration block.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ActorBase {
    pub flags: u32,
    pub magicka_offset: i16,
    pub stamina_offset: i16,
    pub level: u16,
    pub calc_min_level: u16,
    pub calc_max_level: u16,
    pub speed_multiplier: u16,
    pub disposition_base: i16,
    pub template_flags: u16,
    pub health_offset: i16,
    pub bleedout_override: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactionMembership {
    pub faction: FormRef,
    pub rank: i8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InventoryItem {
    pub item: FormRef,
    pub count: i32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Npc {
    pub form_id: u32,
    pub edid: String,
    pub bounds: Option<Bounds>,
    pub full: Option<LString>,
    pub base: Option<ActorBase>,
    pub race: Option<FormRef>,
    pub class: Option<FormRef>,
    pub factions: Vec<FactionMembership>,
    pub inventory: Vec<InventoryItem>,
    /// COCT, if present.
    pub inventory_count: Option<u32>,
    pub keywords: Vec<FormRef>,
    pub unknown: Vec<Unknown>,
}

impl RecordView for Npc {
    const SIGNATURE: [u8; 4] = *b"NPC_";
    fn decode(rec: &Record<'_>, loc: bool) -> Result<Self> {
        let mut v = Npc {
            form_id: rec.form_id(),
            ..Default::default()
        };
        v.unknown = walk(rec, b"NPC_", |sig, d| {
            match sig {
                b"EDID" => v.edid = decode_zstring(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"FULL" => v.full = Some(decode_lstring(d, loc)?),
                b"RNAM" => v.race = Some(Cursor::new(d).form()?),
                b"CNAM" => v.class = Some(Cursor::new(d).form()?),
                b"COCT" => v.inventory_count = Some(Cursor::new(d).u32()?),
                b"KSIZ" => {
                    Cursor::new(d).u32()?;
                }
                b"KWDA" => v.keywords = decode_form_array(d)?,
                b"ACBS" => {
                    let mut c = Cursor::new(d);
                    v.base = Some(ActorBase {
                        flags: c.u32()?,
                        magicka_offset: c.i16()?,
                        stamina_offset: c.i16()?,
                        level: c.u16()?,
                        calc_min_level: c.u16()?,
                        calc_max_level: c.u16()?,
                        speed_multiplier: c.u16()?,
                        disposition_base: c.i16()?,
                        template_flags: c.u16()?,
                        health_offset: c.i16()?,
                        bleedout_override: c.u16()?,
                    });
                }
                b"SNAM" => {
                    let mut c = Cursor::new(d);
                    v.factions.push(FactionMembership {
                        faction: c.form()?,
                        rank: c.i8()?,
                    });
                }
                b"CNTO" => {
                    let mut c = Cursor::new(d);
                    v.inventory.push(InventoryItem {
                        item: c.form()?,
                        count: c.i32()?,
                    });
                }
                _ => return Ok(false),
            }
            Ok(true)
        })?;
        Ok(v)
    }
}

/// Core of RACE `DATA`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RaceData {
    /// Seven (skill actor-value id, bonus) pairs.
    pub skill_boosts: [(u8, i8); 7],
    pub male_height: f32,
    pub female_height: f32,
    pub male_weight: f32,
    pub female_weight: f32,
    pub flags: u32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Race {
    pub form_id: u32,
    pub edid: String,
    pub full: Option<LString>,
    pub description: Option<LString>,
    pub keywords: Vec<FormRef>,
    pub data: Option<RaceData>,
    pub unknown: Vec<Unknown>,
}

impl RecordView for Race {
    const SIGNATURE: [u8; 4] = *b"RACE";
    fn decode(rec: &Record<'_>, loc: bool) -> Result<Self> {
        let mut v = Race {
            form_id: rec.form_id(),
            ..Default::default()
        };
        v.unknown = walk(rec, b"RACE", |sig, d| {
            match sig {
                b"EDID" => v.edid = decode_zstring(d),
                b"FULL" => v.full = Some(decode_lstring(d, loc)?),
                b"DESC" => v.description = Some(decode_lstring(d, loc)?),
                b"KSIZ" => {
                    Cursor::new(d).u32()?;
                }
                b"KWDA" => v.keywords = decode_form_array(d)?,
                b"DATA" => {
                    let mut c = Cursor::new(d);
                    let mut skill_boosts = [(0u8, 0i8); 7];
                    for s in &mut skill_boosts {
                        *s = (c.u8()?, c.i8()?);
                    }
                    c.skip(2)?;
                    v.data = Some(RaceData {
                        skill_boosts,
                        male_height: c.f32()?,
                        female_height: c.f32()?,
                        male_weight: c.f32()?,
                        female_weight: c.f32()?,
                        flags: c.u32()?,
                    });
                }
                _ => return Ok(false),
            }
            Ok(true)
        })?;
        Ok(v)
    }
}

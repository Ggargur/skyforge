//! Typed views for actors and races.
//!
//! Field meanings follow UESP's "Skyrim Mod:Mod File Format/NPC_" and
//! "/RACE" pages and xEdit's record definitions.

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::error::Result;
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};
use crate::strings::{LString, StringTable};

/// NPC_ `ACBS` configuration block (24 bytes).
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

/// `ACBS` flag bit 0: the NPC is female.
pub const ACBS_FEMALE: u32 = 0x0000_0001;

/// `ACBS` template flags: which parts of an NPC come from its template
/// (`TPLT`) instead of the NPC itself (UESP, xEdit "Template Flags").
pub mod template_flags {
    /// Race, gender, height, weight, skin, head parts, face, voice.
    pub const TRAITS: u16 = 0x0001;
    pub const STATS: u16 = 0x0002;
    pub const FACTIONS: u16 = 0x0004;
    pub const SPELL_LIST: u16 = 0x0008;
    pub const AI_DATA: u16 = 0x0010;
    pub const AI_PACKAGES: u16 = 0x0020;
    pub const BASE_DATA: u16 = 0x0080;
    /// Inventory and the default and sleep outfits.
    pub const INVENTORY: u16 = 0x0100;
    pub const SCRIPT: u16 = 0x0200;
    pub const DEF_PACK_LIST: u16 = 0x0400;
    pub const ATTACK_DATA: u16 = 0x0800;
    pub const KEYWORDS: u16 = 0x1000;
}

/// NPC_ `SNAM` (8 bytes: faction, rank, 3 padding bytes kept in raw).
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
pub struct Npc<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub bounds: Option<Bounds>,
    pub full: Option<LString<'a>>,
    pub base: Option<ActorBase>,
    pub race: Option<FormRef>,
    pub class: Option<FormRef>,
    pub factions: Vec<FactionMembership>,
    pub inventory: Vec<InventoryItem>,
    /// COCT, if present.
    pub inventory_count: Option<u32>,
    pub keywords: Keywords,
    /// `TPLT`: template, an `NPC_` or a leveled list (`LVLN`).
    pub template: Option<FormRef>,
    /// `WNAM`: worn armor (skin), overriding the race's.
    pub skin: Option<FormRef>,
    /// `DOFT`: default outfit (`OTFT`).
    pub default_outfit: Option<FormRef>,
    /// `SOFT`: sleep outfit (`OTFT`).
    pub sleep_outfit: Option<FormRef>,
    /// `PNAM`: head parts (`HDPT`), in file order.
    pub head_parts: Vec<FormRef>,
    /// `HCLF`: hair colour (`CLFM`).
    pub hair_color: Option<FormRef>,
    /// `NAM6`: height multiplier.
    pub height: Option<f32>,
    /// `NAM7`: weight, 0..=100 (the body morph between the `_0` and `_1`
    /// meshes).
    pub weight: Option<f32>,
    /// `QNAM`: texture lighting (skin tone), RGB 0..=1.
    pub texture_lighting: Option<[f32; 3]>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl Npc<'_> {
    /// `ACBS` template flags (0 without `ACBS`).
    pub fn template_flags(&self) -> u16 {
        self.base.map_or(0, |b| b.template_flags)
    }

    /// `ACBS` female flag.
    pub fn is_female(&self) -> bool {
        self.base.is_some_and(|b| b.flags & ACBS_FEMALE != 0)
    }
}

impl<'a> RecordView<'a> for Npc<'a> {
    const SIGNATURE: [u8; 4] = *b"NPC_";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Npc, b"NPC_", body, v, |sig, d| {
            if v.keywords.handle(sig, d)? {
                return Ok(true);
            }
            match sig {
                b"EDID" => v.edid = text(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"RNAM" => v.race = Some(parse(d, |c| c.form())?),
                b"CNAM" => v.class = Some(parse(d, |c| c.form())?),
                b"COCT" => v.inventory_count = Some(parse(d, |c| c.u32())?),
                b"TPLT" => v.template = Some(parse(d, |c| c.form())?),
                b"WNAM" => v.skin = Some(parse(d, |c| c.form())?),
                b"DOFT" => v.default_outfit = Some(parse(d, |c| c.form())?),
                b"SOFT" => v.sleep_outfit = Some(parse(d, |c| c.form())?),
                b"PNAM" => v.head_parts.push(parse(d, |c| c.form())?),
                b"HCLF" => v.hair_color = Some(parse(d, |c| c.form())?),
                b"NAM6" => v.height = Some(parse(d, |c| c.f32())?),
                b"NAM7" => v.weight = Some(parse(d, |c| c.f32())?),
                b"QNAM" => v.texture_lighting = Some(parse(d, |c| c.f32x3())?),
                b"ACBS" => {
                    v.base = Some(parse(d, |c| {
                        Ok(ActorBase {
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
                        })
                    })?)
                }
                b"SNAM" => v.factions.push(parse(d, |c| {
                    let m = FactionMembership {
                        faction: c.form()?,
                        rank: c.i8()?,
                    };
                    c.skip(3)?;
                    Ok(m)
                })?),
                b"CNTO" => v.inventory.push(parse(d, |c| {
                    Ok(InventoryItem {
                        item: c.form()?,
                        count: c.i32()?,
                    })
                })?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// RACE `DATA`: the leading documented fields. The remaining bytes
/// (biped slots, regen rates, mount data, ...) are in the raw subrecord.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RaceData {
    /// Seven (skill actor-value id, bonus) pairs.
    pub skill_boosts: [(u8, i8); 7],
    pub male_height: f32,
    pub female_height: f32,
    pub male_weight: f32,
    pub female_weight: f32,
    pub flags: u32,
    pub starting_health: f32,
    pub starting_magicka: f32,
    pub starting_stamina: f32,
    pub carry_weight: f32,
    pub mass: f32,
    pub acceleration: f32,
    pub deceleration: f32,
    pub size: u32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Race<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub full: Option<LString<'a>>,
    pub description: Option<LString<'a>>,
    pub keywords: Keywords,
    pub data: Option<RaceData>,
    /// `WNAM`: the skin (an `ARMO` whose addons are the naked body).
    pub skin: Option<FormRef>,
    /// `RNAM`: armor race, the race armor addons are made for.
    pub armor_race: Option<FormRef>,
    /// Skeleton models (`ANAM` after the `MNAM` and `FNAM` markers), male
    /// then female, as stored.
    pub skeletons: [Option<Cow<'a, str>>; 2],
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl Race<'_> {
    /// Skeleton model for the sex, falling back to the male one.
    pub fn skeleton(&self, female: bool) -> Option<&str> {
        let [m, f] = &self.skeletons;
        if female {
            f.as_deref().or(m.as_deref())
        } else {
            m.as_deref()
        }
    }

    /// Height multiplier of the sex (`DATA`), 1.0 without `DATA`.
    pub fn height(&self, female: bool) -> f32 {
        self.data.map_or(1.0, |d| {
            if female {
                d.female_height
            } else {
                d.male_height
            }
        })
    }
}

/// Known RACE DATA sizes (SSE).
const RACE_DATA_SIZES: &[usize] = &[128, 164];

impl<'a> RecordView<'a> for Race<'a> {
    const SIGNATURE: [u8; 4] = *b"RACE";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        // The empty `MNAM`/`FNAM` markers say which sex the following
        // fields describe; the first `ANAM` after each is the skeleton.
        let mut sex: Option<usize> = None;
        decode_with!(Race, b"RACE", body, v, |sig, d| {
            if v.keywords.handle(sig, d)? {
                return Ok(true);
            }
            match sig {
                b"MNAM" | b"FNAM" if d.is_empty() => {
                    sex = Some(usize::from(sig == b"FNAM"));
                    return Ok(false);
                }
                b"ANAM" => match sex.and_then(|i| v.skeletons.get_mut(i)) {
                    Some(slot @ None) => *slot = Some(text(d)),
                    _ => return Ok(false),
                },
                b"WNAM" => v.skin = Some(parse(d, |c| c.form())?),
                b"RNAM" => v.armor_race = Some(parse(d, |c| c.form())?),
                b"EDID" => v.edid = text(d),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"DESC" => v.description = Some(decode_lstring(d, loc, StringTable::DlStrings)?),
                b"DATA" => {
                    check_size(d, RACE_DATA_SIZES)?;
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
                        starting_health: c.f32()?,
                        starting_magicka: c.f32()?,
                        starting_stamina: c.f32()?,
                        carry_weight: c.f32()?,
                        mass: c.f32()?,
                        acceleration: c.f32()?,
                        deceleration: c.f32()?,
                        size: c.u32()?,
                    });
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

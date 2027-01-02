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
    /// `PKID`: AI packages (`PACK`), in priority order.
    pub packages: Vec<FormRef>,
    /// `DPLT`: default package list (`FLST`), under the `PKID` packages.
    pub default_packages: Option<FormRef>,
    /// `HCLF`: hair colour (`CLFM`).
    pub hair_color: Option<FormRef>,
    /// `NAM6`: height multiplier.
    pub height: Option<f32>,
    /// `NAM7`: weight, 0..=100 (the body morph between the `_0` and `_1`
    /// meshes).
    pub weight: Option<f32>,
    /// `QNAM`: texture lighting (skin tone), RGB 0..=1.
    pub texture_lighting: Option<[f32; 3]>,
    /// `NAM9`: the 19 face morph values (see [`FACE_MORPH_NAMES`]).
    pub face_morphs: Option<[f32; FACE_MORPH_COUNT]>,
    /// `NAMA`: face presets, four `u32` (nose, unknown, eyes, mouth;
    /// `0xFFFFFFFF` for none).
    pub face_presets: Option<[u32; 4]>,
    /// `FTST`: the face texture set (`TXST`) chosen for the head.
    pub face_texture: Option<FormRef>,
    /// `FMRI` / `FMRS` pairs: a face part index and its values (xEdit "Face
    /// Morphs"; no vanilla NPC has them, so their meaning is unchecked).
    pub face_parts: Vec<(u32, Vec<f32>)>,
    /// `DNAM`: skills and the attribute values the CK computed.
    pub stats: Option<NpcStats>,
    /// `AIDT`: aggression, confidence and the other AI attributes.
    pub ai_data: Option<AiData>,
    /// `ZNAM`: combat style (`CSTY`).
    pub combat_style: Option<FormRef>,
    /// `VTCK`: voice type (`VTYP`).
    pub voice: Option<FormRef>,
    /// `PRKR`: the perks it has, with their rank.
    pub perks: Vec<(FormRef, u8)>,
    /// `CRIF`: the faction that takes its crimes, and crimes against it.
    pub crime_faction: Option<FormRef>,
    /// Its tint layers, in file order.
    pub tints: Vec<NpcTint>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

/// Skills in the order `NPC_` `DNAM` and `CLAS` `DATA` list them (xEdit):
/// One-handed, Two-handed, Archery (`Marksman`), Block, Smithing, Heavy
/// Armor, Light Armor, Pickpocket, Lockpicking, Sneak, Alchemy, Speech,
/// Alteration, Conjuration, Destruction, Illusion, Restoration,
/// Enchanting. Their actor value indices run from 6 in the same order.
pub const SKILL_COUNT: usize = 18;

/// NPC_ `DNAM` (52 bytes, xEdit "Player Skills").
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct NpcStats {
    pub skill_values: [u8; SKILL_COUNT],
    pub skill_offsets: [u8; SKILL_COUNT],
    pub health: u16,
    pub magicka: u16,
    pub stamina: u16,
    pub far_away_distance: f32,
    pub geared_up_weapons: u8,
}

/// NPC_ `AIDT` (20 bytes, xEdit "AI Data"). Aggression: 0 unaggressive,
/// 1 aggressive, 2 very aggressive, 3 frenzied. Confidence: 0 cowardly,
/// 1 cautious, 2 average, 3 brave, 4 foolhardy. Assistance: 0 helps
/// nobody, 1 helps allies, 2 helps friends and allies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AiData {
    pub aggression: u8,
    pub confidence: u8,
    pub energy: u8,
    pub morality: u8,
    pub mood: u8,
    pub assistance: u8,
    pub aggro_radius_behavior: bool,
    pub warn: u32,
    pub warn_attack: u32,
    pub attack: u32,
}

/// `CLAS` `DATA` (36 bytes, xEdit).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ClassData {
    /// Skill the class trains (an index into the skill list, -1 none).
    pub teaches: i8,
    pub max_training_level: u8,
    /// Per skill, in [`SKILL_COUNT`] order.
    pub skill_weights: [u8; SKILL_COUNT],
    pub bleedout_default: f32,
    pub voice_points: u32,
    /// Health, magicka and stamina weights.
    pub attribute_weights: [u8; 3],
    pub flags: u8,
}

/// A class (`CLAS`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Clas<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub full: Option<LString<'a>>,
    pub data: Option<ClassData>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Clas<'a> {
    const SIGNATURE: [u8; 4] = *b"CLAS";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Clas, b"CLAS", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"DATA" => {
                    check_size(d, &[36])?;
                    let mut c = Cursor::new(d);
                    c.skip(4)?;
                    let teaches = c.i8()?;
                    let max_training_level = c.u8()?;
                    let mut skill_weights = [0u8; SKILL_COUNT];
                    for w in &mut skill_weights {
                        *w = c.u8()?;
                    }
                    let bleedout_default = c.f32()?;
                    let voice_points = c.u32()?;
                    let attribute_weights = [c.u8()?, c.u8()?, c.u8()?];
                    let flags = c.u8()?;
                    c.done()?;
                    v.data = Some(ClassData {
                        teaches,
                        max_training_level,
                        skill_weights,
                        bleedout_default,
                        voice_points,
                        attribute_weights,
                        flags,
                    });
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// Number of face morph values in `NPC_` `NAM9`.
pub const FACE_MORPH_COUNT: usize = 19;

/// What each `NAM9` value moves (UESP "Skyrim Mod:Mod File Format/NPC_",
/// xEdit "Face morphs"); the last one is unnamed.
pub const FACE_MORPH_NAMES: [&str; FACE_MORPH_COUNT] = [
    "Nose Long/Short",
    "Nose Up/Down",
    "Jaw Up/Down",
    "Jaw Narrow/Wide",
    "Jaw Forward/Back",
    "Cheeks Up/Down",
    "Cheeks Forward/Back",
    "Eyes Up/Down",
    "Eyes In/Out",
    "Brows Up/Down",
    "Brows In/Out",
    "Brows Forward/Back",
    "Lips Up/Down",
    "Lips In/Out",
    "Chin Narrow/Wide",
    "Chin Up/Down",
    "Chin Underbite/Overbite",
    "Eyes Forward/Back",
    "Unknown",
];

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
                b"PKID" => v.packages.push(parse(d, |c| c.form())?),
                b"DPLT" => v.default_packages = Some(parse(d, |c| c.form())?),
                b"HCLF" => v.hair_color = Some(parse(d, |c| c.form())?),
                b"NAM6" => v.height = Some(parse(d, |c| c.f32())?),
                b"NAM7" => v.weight = Some(parse(d, |c| c.f32())?),
                b"QNAM" => v.texture_lighting = Some(parse(d, |c| c.f32x3())?),
                b"NAM9" => {
                    v.face_morphs = Some(parse(d, |c| {
                        let mut m = [0f32; FACE_MORPH_COUNT];
                        for x in &mut m {
                            *x = c.f32()?;
                        }
                        Ok(m)
                    })?)
                }
                b"NAMA" => {
                    v.face_presets =
                        Some(parse(d, |c| Ok([c.u32()?, c.u32()?, c.u32()?, c.u32()?]))?)
                }
                b"FTST" => v.face_texture = Some(parse(d, |c| c.form())?),
                b"TINI" => v.tints.push(NpcTint {
                    index: parse(d, |c| c.u16())?,
                    preset: -1,
                    ..NpcTint::default()
                }),
                b"TINC" | b"TINV" | b"TIAS" => {
                    let Some(t) = v.tints.last_mut() else {
                        return Ok(false);
                    };
                    match sig {
                        b"TINC" => {
                            t.color = parse(d, |c| Ok([c.u8()?, c.u8()?, c.u8()?, c.u8()?]))?
                        }
                        b"TINV" => t.value = parse(d, |c| c.u32())?,
                        _ => t.preset = parse(d, |c| c.i16())?,
                    }
                }
                b"FMRI" => v.face_parts.push((parse(d, |c| c.u32())?, Vec::new())),
                b"FMRS" => {
                    if d.len() % 4 != 0 {
                        return Err(crate::error::ErrorKind::NotMultiple {
                            unit: 4,
                            actual: d.len(),
                        });
                    }
                    let values = d
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|c| f32::from_le_bytes(*c))
                        .collect();
                    match v.face_parts.last_mut() {
                        Some((_, slot)) if slot.is_empty() => *slot = values,
                        _ => return Ok(false),
                    }
                }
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
                b"DNAM" => {
                    check_size(d, &[52])?;
                    let mut c = Cursor::new(d);
                    let mut skill_values = [0u8; SKILL_COUNT];
                    for s in &mut skill_values {
                        *s = c.u8()?;
                    }
                    let mut skill_offsets = [0u8; SKILL_COUNT];
                    for s in &mut skill_offsets {
                        *s = c.u8()?;
                    }
                    let (health, magicka, stamina) = (c.u16()?, c.u16()?, c.u16()?);
                    c.skip(2)?;
                    let far_away_distance = c.f32()?;
                    let geared_up_weapons = c.u8()?;
                    c.skip(3)?;
                    c.done()?;
                    v.stats = Some(NpcStats {
                        skill_values,
                        skill_offsets,
                        health,
                        magicka,
                        stamina,
                        far_away_distance,
                        geared_up_weapons,
                    });
                }
                b"AIDT" => {
                    v.ai_data = Some(parse(d, |c| {
                        let a = AiData {
                            aggression: c.u8()?,
                            confidence: c.u8()?,
                            energy: c.u8()?,
                            morality: c.u8()?,
                            mood: c.u8()?,
                            assistance: c.u8()?,
                            aggro_radius_behavior: c.u8()? != 0,
                            warn: {
                                c.skip(1)?;
                                c.u32()?
                            },
                            warn_attack: c.u32()?,
                            attack: c.u32()?,
                        };
                        Ok(a)
                    })?)
                }
                b"ZNAM" => v.combat_style = Some(parse(d, |c| c.form())?),
                b"VTCK" => v.voice = Some(parse(d, |c| c.form())?),
                b"PRKR" => v.perks.push(parse(d, |c| {
                    let perk = c.form()?;
                    let rank = c.u8()?;
                    // Three unused bytes.
                    let rest = c.remaining();
                    c.skip(rest)?;
                    Ok((perk, rank))
                })?),
                b"CRIF" => v.crime_faction = Some(parse(d, |c| c.form())?),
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

/// RACE `DATA` flag "Can't Open Doors": "Actors of this race can't go
/// through doors" (CK wiki "Race"; xEdit).
pub const RACE_CANT_OPEN_DOORS: u32 = 0x0010_0000;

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
    /// Fraction of health below which the actor limps.
    pub injured_health_pct: f32,
    /// Percent of the maximum regenerated per second (`HealRate`,
    /// `MagickaRate`, `StaminaRate`).
    pub health_regen: f32,
    pub magicka_regen: f32,
    pub stamina_regen: f32,
    pub unarmed_damage: f32,
    pub unarmed_reach: f32,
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
    /// `NAM8`: morph race, the race whose head morphs this one uses
    /// (vampire races name their living race).
    pub morph_race: Option<FormRef>,
    /// Skeleton models (`ANAM` after the `MNAM` and `FNAM` markers), male
    /// then female, as stored.
    pub skeletons: [Option<Cow<'a, str>>; 2],
    /// Behavior projects (`MODL` after the `NAM3` marker and the
    /// `MNAM` / `FNAM` markers that follow it), male then female, as
    /// stored (e.g. `Actors\Character\DefaultMale.hkx`).
    pub behaviors: [Option<Cow<'a, str>>; 2],
    /// Head data (after `NAM0`), male then female.
    pub head_data: [RaceHeadData; 2],
    /// `HCLF`: default hair colour (`CLFM`), male then female.
    pub hair_colors: [Option<FormRef>; 2],
    /// `ATKD` + `ATKE`: the race's attacks, in order.
    pub attacks: Vec<AttackData>,
    /// `DNAM`: the armors a beheaded actor of the race wears (the neck's
    /// blood cap and the severed head's, `ARMO`), male then female.
    pub decapitate_armors: [Option<FormRef>; 2],
    /// `GNAM`: the race's body part data (`BPTD`).
    pub body_part_data: Option<FormRef>,
    /// `NAM4`: the material its body is (`MATT`, `MaterialSkin` for the
    /// humans): what a blow on it picks in the weapon's impact data set.
    pub impact_material: Option<FormRef>,
    /// `NAM5`: the impact data set (`IPDS`) of its unarmed blows.
    pub unarmed_impacts: Option<FormRef>,
    /// `NAM7`: the effect (`ARTO`) of a beheading's blood.
    pub decapitation_effect: Option<FormRef>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

/// One of a race's attacks: `ATKD` and the graph event of the `ATKE`
/// after it (UESP "RACE").
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AttackData {
    /// The behavior-graph event that starts it (`attackStart`,
    /// `attackPowerStartDualWield`, ...).
    pub event: String,
    pub damage_mult: f32,
    pub chance: f32,
    pub spell: Option<FormRef>,
    /// [`attack_flags`].
    pub flags: u32,
    pub attack_angle: f32,
    pub strike_angle: f32,
    pub stagger: f32,
    /// Its attack type (a `KYWD`; `IsAttackType` tests it).
    pub attack_type: Option<FormRef>,
    pub knockdown: f32,
    pub recovery_time: f32,
    pub stamina_mult: f32,
}

/// [`AttackData::flags`].
pub mod attack_flags {
    pub const IGNORE_WEAPON: u32 = 1;
    pub const BASH: u32 = 2;
    pub const POWER: u32 = 4;
    pub const LEFT: u32 = 8;
    pub const ROTATING: u32 = 16;
}

impl AttackData {
    fn read(c: &mut Cursor<'_>) -> std::result::Result<AttackData, crate::ErrorKind> {
        let nonzero = |f: FormRef| (f.0 != 0).then_some(f);
        Ok(AttackData {
            event: String::new(),
            damage_mult: c.f32()?,
            chance: c.f32()?,
            spell: nonzero(c.form()?),
            flags: c.u32()?,
            attack_angle: c.f32()?,
            strike_angle: c.f32()?,
            stagger: c.f32()?,
            attack_type: nonzero(c.form()?),
            knockdown: c.f32()?,
            recovery_time: c.f32()?,
            stamina_mult: c.f32()?,
        })
    }
}

/// A tint layer of a race's head (`TINI`, `TINT`, `TINP`, `TIND`, then
/// its presets; xEdit "Tint Assets").
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RaceTint {
    pub index: u16,
    /// `TINT`: the mask texture, as stored (under `textures/`).
    pub file: String,
    /// `TINP`: what it paints (xEdit "Mask Type": 6 the skin tone, 7 war
    /// paint, 14 dirt); 0 without one.
    pub mask: u16,
    /// `TIND`: the default preset's colour (`CLFM`).
    pub default: Option<FormRef>,
    pub presets: Vec<TintPreset>,
}

/// A colour offered for a [`RaceTint`]: `TINC`, `TINV`, `TIRS`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TintPreset {
    pub color: FormRef,
    /// How strongly it covers, 0..=1.
    pub value: f32,
    pub index: u16,
}

/// A tint layer of an `NPC_`: `TINI`, `TINC`, `TINV`, `TIAS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NpcTint {
    pub index: u16,
    pub color: [u8; 4],
    /// How strongly it covers, in percent.
    pub value: u32,
    /// The race preset it came from, -1 none.
    pub preset: i16,
}

/// A race's head data for one sex.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RaceHeadData {
    /// `HEAD`: the default head parts (`HDPT`), in file order (xEdit lists
    /// them under `INDX` 0..: hair, face, mouth, eyes, eyebrows).
    pub parts: Vec<FormRef>,
    /// `DFTM` / `DFTF`: default face texture set (`TXST`).
    pub default_face_texture: Option<FormRef>,
    /// `AHCM` / `AHCF`: the hair colours (`CLFM`) offered in character
    /// creation.
    pub hair_colors: Vec<FormRef>,
    /// `FTSM` / `FTSF`: the face texture sets (`TXST`) offered as the
    /// complexion.
    pub face_textures: Vec<FormRef>,
    /// `RPRM` / `RPRF`: the preset heads (`NPC_`) offered in character
    /// creation.
    pub presets: Vec<FormRef>,
    /// The tint layers, in file order: the order they are painted in.
    pub tints: Vec<RaceTint>,
    /// `MPAI` / `MPAV`: by index (nose, brow, eyes, lip) the first 64
    /// flags of the types offered, bit `n` for type `n`.
    pub face_types: [u64; 4],
}

impl Race<'_> {
    /// The default head parts of the sex.
    pub fn head_parts(&self, female: bool) -> &[FormRef] {
        &self.head_data[usize::from(female)].parts
    }

    /// The default face texture set of the sex.
    pub fn default_face_texture(&self, female: bool) -> Option<FormRef> {
        self.head_data[usize::from(female)].default_face_texture
    }

    /// The default hair colour of the sex.
    pub fn hair_color(&self, female: bool) -> Option<FormRef> {
        self.hair_colors[usize::from(female)]
    }

    /// Skeleton model for the sex, falling back to the male one.
    pub fn skeleton(&self, female: bool) -> Option<&str> {
        let [m, f] = &self.skeletons;
        if female {
            f.as_deref().or(m.as_deref())
        } else {
            m.as_deref()
        }
    }

    /// Behavior project for the sex, falling back to the male one.
    pub fn behavior(&self, female: bool) -> Option<&str> {
        let [m, f] = &self.behaviors;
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
        // Set by the head data marker `NAM0`: `HEAD` entries after it
        // belong to the sex the last `MNAM`/`FNAM` named.
        let mut in_head = false;
        // Set by `MPAI`: what the next `MPAV` lists.
        let mut morph_index: Option<usize> = None;
        // Set by the behavior graph marker `NAM3` (cleared by the next
        // section marker): `MODL` after a sex marker is that sex's
        // behavior project.
        let mut in_behavior = false;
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
                b"NAM0" if d.is_empty() => {
                    in_head = true;
                    in_behavior = false;
                    return Ok(false);
                }
                b"NAM3" if d.is_empty() => {
                    in_behavior = true;
                    sex = None;
                    return Ok(false);
                }
                b"NAM4" | b"NAM1" => {
                    in_behavior = false;
                    if sig == b"NAM4" && d.len() == 4 {
                        v.impact_material = Some(parse(d, |c| c.form())?).filter(|f| f.0 != 0);
                        return Ok(true);
                    }
                    return Ok(false);
                }
                b"NAM5" if d.len() == 4 => {
                    v.unarmed_impacts = Some(parse(d, |c| c.form())?).filter(|f| f.0 != 0)
                }
                b"NAM7" if d.len() == 4 => {
                    v.decapitation_effect = Some(parse(d, |c| c.form())?).filter(|f| f.0 != 0)
                }
                b"MODL" if in_behavior => match sex.and_then(|i| v.behaviors.get_mut(i)) {
                    Some(slot @ None) => *slot = Some(text(d)),
                    _ => return Ok(false),
                },
                b"HEAD" => {
                    let part = parse(d, |c| c.form())?;
                    match sex.filter(|_| in_head).and_then(|i| v.head_data.get_mut(i)) {
                        Some(h) => h.parts.push(part),
                        None => return Ok(false),
                    }
                }
                b"AHCM" | b"AHCF" => {
                    let color = parse(d, |c| c.form())?;
                    v.head_data[usize::from(sig == b"AHCF")]
                        .hair_colors
                        .push(color);
                }
                b"FTSM" | b"FTSF" => {
                    let set = parse(d, |c| c.form())?;
                    v.head_data[usize::from(sig == b"FTSF")]
                        .face_textures
                        .push(set);
                }
                b"RPRM" | b"RPRF" => {
                    let npc = parse(d, |c| c.form())?;
                    v.head_data[usize::from(sig == b"RPRF")].presets.push(npc);
                }
                b"TINI" => match sex.filter(|_| in_head).and_then(|i| v.head_data.get_mut(i)) {
                    Some(h) => h.tints.push(RaceTint {
                        index: parse(d, |c| c.u16())?,
                        ..RaceTint::default()
                    }),
                    None => return Ok(false),
                },
                b"TINT" | b"TINP" | b"TIND" | b"TINC" | b"TINV" | b"TIRS" => {
                    let layer = sex
                        .filter(|_| in_head)
                        .and_then(|i| v.head_data.get_mut(i))
                        .and_then(|h| h.tints.last_mut());
                    let Some(layer) = layer else {
                        return Ok(false);
                    };
                    match sig {
                        b"TINT" => layer.file = text(d).into_owned(),
                        b"TINP" => layer.mask = parse(d, |c| c.u16())?,
                        b"TIND" => layer.default = Some(parse(d, |c| c.form())?),
                        b"TINC" => layer.presets.push(TintPreset {
                            color: parse(d, |c| c.form())?,
                            ..TintPreset::default()
                        }),
                        _ => match layer.presets.last_mut() {
                            Some(p) if sig == b"TINV" => p.value = parse(d, |c| c.f32())?,
                            Some(p) => p.index = parse(d, |c| c.u16())?,
                            None => return Ok(false),
                        },
                    }
                }
                b"MPAI" if d.len() == 4 => morph_index = Some(parse(d, |c| c.u32())? as usize),
                b"MPAV" => {
                    let flags = morph_index.take().zip(d.first_chunk::<8>());
                    let data = sex.filter(|_| in_head).and_then(|i| v.head_data.get_mut(i));
                    let slot = data.zip(flags).and_then(|(h, (i, f))| {
                        Some((h.face_types.get_mut(i)?, u64::from_le_bytes(*f)))
                    });
                    match slot {
                        Some((types, flags)) => *types = flags,
                        None => return Ok(false),
                    }
                }
                b"DFTM" => v.head_data[0].default_face_texture = Some(parse(d, |c| c.form())?),
                b"DFTF" => v.head_data[1].default_face_texture = Some(parse(d, |c| c.form())?),
                b"HCLF" => {
                    v.hair_colors = parse(d, |c| Ok([Some(c.form()?), Some(c.form()?)]))?;
                }
                b"ATKD" => v.attacks.push(parse(d, AttackData::read)?),
                b"ATKE" => match v.attacks.last_mut() {
                    Some(a) if a.event.is_empty() => a.event = text(d).into_owned(),
                    _ => return Ok(false),
                },
                b"DNAM" if d.len() == 8 => {
                    let nonzero = |f: FormRef| (f.0 != 0).then_some(f);
                    v.decapitate_armors =
                        parse(d, |c| Ok([nonzero(c.form()?), nonzero(c.form()?)]))?;
                }
                b"GNAM" if d.len() == 4 => {
                    v.body_part_data = Some(parse(d, |c| c.form())?).filter(|f| f.0 != 0)
                }
                b"WNAM" => v.skin = Some(parse(d, |c| c.form())?),
                b"RNAM" => v.armor_race = Some(parse(d, |c| c.form())?),
                b"NAM8" => v.morph_race = Some(parse(d, |c| c.form())?),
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
                        injured_health_pct: {
                            c.skip(8)?;
                            c.f32()?
                        },
                        health_regen: {
                            c.skip(4)?;
                            c.f32()?
                        },
                        magicka_regen: c.f32()?,
                        stamina_regen: c.f32()?,
                        unarmed_damage: c.f32()?,
                        unarmed_reach: c.f32()?,
                    });
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// `HDPT` part type (`PNAM`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HeadPartType {
    /// Type 0: the mouth, and anything that is not one of the others.
    #[default]
    Misc,
    Face,
    Eyes,
    Hair,
    FacialHair,
    Scar,
    Eyebrows,
    Other(u32),
}

impl HeadPartType {
    pub fn from_raw(v: u32) -> HeadPartType {
        match v {
            0 => HeadPartType::Misc,
            1 => HeadPartType::Face,
            2 => HeadPartType::Eyes,
            3 => HeadPartType::Hair,
            4 => HeadPartType::FacialHair,
            5 => HeadPartType::Scar,
            6 => HeadPartType::Eyebrows,
            o => HeadPartType::Other(o),
        }
    }
}

/// What an `HDPT` `NAM1` tri file is (`NAM0` before it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriKind {
    /// Race morphs (one per race look).
    Race,
    /// The base morph file: the shape's vertices and face morph targets.
    Tri,
    /// Character creation morphs.
    Chargen,
    Other(u32),
}

impl TriKind {
    pub fn from_raw(v: u32) -> TriKind {
        match v {
            0 => TriKind::Race,
            1 => TriKind::Tri,
            2 => TriKind::Chargen,
            o => TriKind::Other(o),
        }
    }
}

/// `HDPT` `DATA` flags (xEdit "Flags").
pub mod head_part_flags {
    pub const PLAYABLE: u8 = 0x01;
    pub const MALE: u8 = 0x02;
    pub const FEMALE: u8 = 0x04;
    /// Only drawn as an extra of another part (`HNAM`).
    pub const EXTRA: u8 = 0x08;
    pub const SOLID_TINT: u8 = 0x10;
    pub const USES_BODY_COLOR: u8 = 0x20;
}

/// `HDPT`: a head part (face, eyes, hair, beard, scar, eyebrows, mouth).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Hdpt<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub full: Option<LString<'a>>,
    /// `MODL`: the part's NIF, as stored.
    pub model: Option<Cow<'a, str>>,
    /// `DATA`: [`head_part_flags`].
    pub flags: Option<u8>,
    /// `PNAM`.
    pub part_type: Option<HeadPartType>,
    /// `HNAM`: extra parts drawn with this one.
    pub extra_parts: Vec<FormRef>,
    /// `NAM0`/`NAM1`: morph (`.tri`) files by kind, as stored.
    pub tri_files: Vec<(TriKind, Cow<'a, str>)>,
    /// `TNAM`: the texture set (`TXST`) the part is drawn with.
    pub texture_set: Option<FormRef>,
    /// `CNAM`: the colour (`CLFM`) the part uses.
    pub color: Option<FormRef>,
    /// `RNAM`: the races that may use the part (`FLST`).
    pub valid_races: Option<FormRef>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl Hdpt<'_> {
    fn flag(&self, bit: u8) -> bool {
        self.flags.is_some_and(|f| f & bit != 0)
    }
    pub fn is_male(&self) -> bool {
        self.flag(head_part_flags::MALE)
    }
    pub fn is_female(&self) -> bool {
        self.flag(head_part_flags::FEMALE)
    }
    pub fn is_extra(&self) -> bool {
        self.flag(head_part_flags::EXTRA)
    }
    /// The first tri file of `kind`.
    pub fn tri_file(&self, kind: TriKind) -> Option<&str> {
        self.tri_files
            .iter()
            .find(|(k, _)| *k == kind)
            .map(|(_, p)| p.as_ref())
    }
}

impl<'a> RecordView<'a> for Hdpt<'a> {
    const SIGNATURE: [u8; 4] = *b"HDPT";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        // Some files list their tri files without `NAM0` kinds: the
        // position then names the kind (race, base, chargen).
        let mut pending: Option<TriKind> = None;
        decode_with!(Hdpt, b"HDPT", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"MODL" => v.model = Some(text(d)),
                b"DATA" => {
                    check_size(d, &[1])?;
                    v.flags = Some(d[0]);
                }
                b"PNAM" => {
                    v.part_type = Some(HeadPartType::from_raw(parse(d, |c| c.u32())?));
                }
                b"HNAM" => v.extra_parts.push(parse(d, |c| c.form())?),
                b"NAM0" => pending = Some(TriKind::from_raw(parse(d, |c| c.u32())?)),
                b"NAM1" => {
                    let kind = pending
                        .take()
                        .unwrap_or_else(|| TriKind::from_raw(v.tri_files.len() as u32));
                    v.tri_files.push((kind, text(d)));
                }
                b"TNAM" => v.texture_set = Some(parse(d, |c| c.form())?),
                b"CNAM" => v.color = Some(parse(d, |c| c.form())?),
                b"RNAM" => v.valid_races = Some(parse(d, |c| c.form())?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// `CLFM`: a colour form (hair colours).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Clfm<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub full: Option<LString<'a>>,
    /// `CNAM`: red, green, blue and an unused fourth byte.
    pub color: Option<[u8; 4]>,
    /// `FNAM`: flags (1 playable, 2 remapping index).
    pub flags: Option<u32>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl Clfm<'_> {
    /// The colour as RGB, 0..=1.
    pub fn rgb(&self) -> Option<[f32; 3]> {
        let [r, g, b, _] = self.color?;
        Some([r, g, b].map(|x| f32::from(x) / 255.0))
    }
}

impl<'a> RecordView<'a> for Clfm<'a> {
    const SIGNATURE: [u8; 4] = *b"CLFM";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Clfm, b"CLFM", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"CNAM" => v.color = Some(parse(d, |c| Ok([c.u8()?, c.u8()?, c.u8()?, c.u8()?]))?),
                b"FNAM" => v.flags = Some(parse(d, |c| c.u32())?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

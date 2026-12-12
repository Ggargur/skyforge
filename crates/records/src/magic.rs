//! Typed views of the records magic needs: `MGEF` (a magic effect),
//! `SPEL` (a spell, power, ability, disease or poison), `ENCH` (an
//! enchantment), `SCRL` (a scroll) and `CSTY` (a combat style, for how
//! much an NPC likes magic).
//!
//! Layouts follow the xEdit definitions (`wbDefinitionsTES5`) and UESP
//! ("Skyrim Mod:Mod File Format/MGEF", "/SPEL", "/ENCH", "/SCRL").
//!
//! A spell, enchantment, scroll, potion or ingredient lists its effects
//! the same way: an `EFID` (the `MGEF`), an `EFIT` (magnitude, area,
//! duration) and the `CTDA` conditions that follow them
//! ([`effect_items`]).

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::condition::{Condition, condition_field};
use crate::error::{ErrorKind, Result};
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};
use crate::strings::{LString, StringTable};

/// `MGEF` flag: the effect is an attack (the target fights back).
pub const MGEF_HOSTILE: u32 = 0x0000_0001;
/// `MGEF` flag: what the effect changed comes back when it ends.
pub const MGEF_RECOVER: u32 = 0x0000_0002;
/// `MGEF` flag: it lowers its actor value instead of raising it.
pub const MGEF_DETRIMENTAL: u32 = 0x0000_0004;
pub const MGEF_NO_HIT_EVENT: u32 = 0x0000_0010;
pub const MGEF_DISPEL_WITH_KEYWORDS: u32 = 0x0000_0100;
pub const MGEF_NO_DURATION: u32 = 0x0000_0200;
pub const MGEF_NO_MAGNITUDE: u32 = 0x0000_0400;
pub const MGEF_NO_AREA: u32 = 0x0000_0800;
pub const MGEF_FX_PERSIST: u32 = 0x0000_1000;
pub const MGEF_HIDE_IN_UI: u32 = 0x0000_8000;
pub const MGEF_NO_RECAST: u32 = 0x0002_0000;
pub const MGEF_POWER_AFFECTS_MAGNITUDE: u32 = 0x0020_0000;
pub const MGEF_POWER_AFFECTS_DURATION: u32 = 0x0040_0000;
pub const MGEF_PAINLESS: u32 = 0x0400_0000;
pub const MGEF_NO_DEATH_DISPEL: u32 = 0x1000_0000;

/// `MGEF` archetypes (xEdit's `wbArchtypeEnum`), the ones the engine
/// knows by name here.
pub mod archetype {
    pub const VALUE_MODIFIER: u32 = 0;
    pub const SCRIPT: u32 = 1;
    pub const DISPEL: u32 = 2;
    pub const CURE_DISEASE: u32 = 3;
    pub const ABSORB: u32 = 4;
    pub const DUAL_VALUE_MODIFIER: u32 = 5;
    pub const CALM: u32 = 6;
    /// Fear.
    pub const DEMORALIZE: u32 = 7;
    pub const FRENZY: u32 = 8;
    pub const DISARM: u32 = 9;
    pub const COMMAND_SUMMONED: u32 = 10;
    pub const INVISIBILITY: u32 = 11;
    pub const LIGHT: u32 = 12;
    pub const LOCK: u32 = 15;
    pub const OPEN: u32 = 16;
    pub const BOUND_WEAPON: u32 = 17;
    pub const SUMMON_CREATURE: u32 = 18;
    pub const DETECT_LIFE: u32 = 19;
    pub const TELEKINESIS: u32 = 20;
    pub const PARALYSIS: u32 = 21;
    pub const REANIMATE: u32 = 22;
    pub const SOUL_TRAP: u32 = 23;
    pub const TURN_UNDEAD: u32 = 24;
    pub const CURE_PARALYSIS: u32 = 27;
    pub const CURE_POISON: u32 = 29;
    pub const ACCUMULATE_MAGNITUDE: u32 = 32;
    pub const STAGGER: u32 = 33;
    pub const PEAK_VALUE_MODIFIER: u32 = 34;
    pub const CLOAK: u32 = 35;
    pub const SLOW_TIME: u32 = 37;
    pub const RALLY: u32 = 38;
    pub const ENHANCE_WEAPON: u32 = 39;
    pub const SPAWN_HAZARD: u32 = 40;
    pub const ETHEREALIZE: u32 = 41;
    pub const BANISH: u32 = 42;
}

/// How a spell is cast (`MGEF` and `SPIT`/`ENIT` casting type).
pub mod casting {
    pub const CONSTANT_EFFECT: u32 = 0;
    pub const FIRE_AND_FORGET: u32 = 1;
    pub const CONCENTRATION: u32 = 2;
    pub const SCROLL: u32 = 3;
}

/// Where a spell goes (`MGEF` and `SPIT`/`ENIT` delivery).
pub mod delivery {
    pub const SELF: u32 = 0;
    /// Touch.
    pub const CONTACT: u32 = 1;
    pub const AIMED: u32 = 2;
    pub const TARGET_ACTOR: u32 = 3;
    pub const TARGET_LOCATION: u32 = 4;
}

/// `SPIT` spell types.
pub mod spell_type {
    pub const SPELL: u32 = 0;
    pub const DISEASE: u32 = 1;
    pub const POWER: u32 = 2;
    pub const LESSER_POWER: u32 = 3;
    pub const ABILITY: u32 = 4;
    pub const POISON: u32 = 5;
    pub const ADDICTION: u32 = 10;
    pub const VOICE: u32 = 11;
}

/// `SPIT` flag: the stored cost is used as it is (no auto-calculation).
pub const SPELL_MANUAL_COST: u32 = 0x0000_0001;
pub const SPELL_PC_START: u32 = 0x0002_0000;
pub const SPELL_AREA_IGNORES_LOS: u32 = 0x0008_0000;
/// `SPIT` flag: resistances do not lower it.
pub const SPELL_IGNORE_RESISTANCE: u32 = 0x0010_0000;
pub const SPELL_NO_ABSORB_REFLECT: u32 = 0x0020_0000;
pub const SPELL_NO_DUAL_CAST: u32 = 0x0080_0000;

/// `ENIT` flag (`ENCH`): the stored cost is used as it is.
pub const ENCH_MANUAL_COST: u32 = 0x0000_0001;
/// `ENIT` enchantment type of a weapon or apparel enchantment.
pub const ENCH_TYPE_ENCHANTMENT: u32 = 6;
/// `ENIT` enchantment type of a staff.
pub const ENCH_TYPE_STAFF: u32 = 12;

/// `ENIT` flag (`ALCH`): the stored value is used as it is.
pub const ALCH_MANUAL_COST: u32 = 0x0000_0001;
pub const ALCH_FOOD: u32 = 0x0000_0002;
pub const ALCH_MEDICINE: u32 = 0x0001_0000;
pub const ALCH_POISON: u32 = 0x0002_0000;

/// `MGEF` `DATA`: 152 bytes. Fields this crate does not name (padding and
/// two unknown words) stay in the raw payload.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MagicEffectData {
    pub flags: u32,
    pub base_cost: f32,
    /// What the archetype works with: the `NPC_` a summon brings, the
    /// `LIGH` of a light, the `SPEL` a cloak casts, a bound `WEAP`...
    pub associated: FormRef,
    /// The school's skill, an actor value index (-1 none).
    pub skill: i32,
    /// The actor value that resists it (-1 none).
    pub resist: i32,
    pub counter_effect_count: u16,
    pub casting_light: FormRef,
    pub taper_weight: f32,
    pub hit_shader: FormRef,
    pub enchant_shader: FormRef,
    pub minimum_skill: u32,
    pub spellmaking_area: u32,
    pub spellmaking_charge_time: f32,
    pub taper_curve: f32,
    pub taper_duration: f32,
    /// Share of the magnitude the second actor value takes (dual value
    /// modifiers).
    pub second_weight: f32,
    pub archetype: u32,
    /// The actor value it changes (-1 none).
    pub actor_value: i32,
    pub projectile: FormRef,
    pub explosion: FormRef,
    pub casting: u32,
    pub delivery: u32,
    pub second_actor_value: i32,
    pub casting_art: FormRef,
    pub hit_art: FormRef,
    pub impact_data: FormRef,
    pub skill_usage_mult: f32,
    pub dual_casting_art: FormRef,
    pub dual_casting_scale: f32,
    pub enchant_art: FormRef,
    pub equip_ability: FormRef,
    pub image_space_modifier: FormRef,
    pub perk: FormRef,
    pub casting_sound_level: u32,
    pub ai_score: f32,
    pub ai_delay: f32,
}

impl MagicEffectData {
    fn decode(d: &[u8]) -> std::result::Result<MagicEffectData, ErrorKind> {
        check_size(d, &[152])?;
        let mut c = Cursor::new(d);
        let (flags, base_cost, associated) = (c.u32()?, c.f32()?, c.form()?);
        let (skill, resist, counter_effect_count) = (c.i32()?, c.i32()?, c.u16()?);
        c.skip(2)?;
        let (casting_light, taper_weight) = (c.form()?, c.f32()?);
        let (hit_shader, enchant_shader) = (c.form()?, c.form()?);
        let (minimum_skill, spellmaking_area, spellmaking_charge_time) =
            (c.u32()?, c.u32()?, c.f32()?);
        let (taper_curve, taper_duration, second_weight) = (c.f32()?, c.f32()?, c.f32()?);
        let (archetype, actor_value) = (c.u32()?, c.i32()?);
        let (projectile, explosion) = (c.form()?, c.form()?);
        let (casting, delivery, second_actor_value) = (c.u32()?, c.u32()?, c.i32()?);
        let (casting_art, hit_art, impact_data) = (c.form()?, c.form()?, c.form()?);
        let (skill_usage_mult, dual_casting_art, dual_casting_scale) =
            (c.f32()?, c.form()?, c.f32()?);
        let enchant_art = c.form()?;
        c.skip(8)?;
        let (equip_ability, image_space_modifier, perk) = (c.form()?, c.form()?, c.form()?);
        let (casting_sound_level, ai_score, ai_delay) = (c.u32()?, c.f32()?, c.f32()?);
        c.done()?;
        Ok(MagicEffectData {
            flags,
            base_cost,
            associated,
            skill,
            resist,
            counter_effect_count,
            casting_light,
            taper_weight,
            hit_shader,
            enchant_shader,
            minimum_skill,
            spellmaking_area,
            spellmaking_charge_time,
            taper_curve,
            taper_duration,
            second_weight,
            archetype,
            actor_value,
            projectile,
            explosion,
            casting,
            delivery,
            second_actor_value,
            casting_art,
            hit_art,
            impact_data,
            skill_usage_mult,
            dual_casting_art,
            dual_casting_scale,
            enchant_art,
            equip_ability,
            image_space_modifier,
            perk,
            casting_sound_level,
            ai_score,
            ai_delay,
        })
    }
}

/// A magic effect. Its script data (`VMAD`) is read with
/// [`crate::vmad::vmad_of`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Mgef<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub full: Option<LString<'a>>,
    pub keywords: Keywords,
    pub data: Option<MagicEffectData>,
    /// `DNAM`: the description, with `<mag>`, `<dur>` and `<area>` to
    /// fill in. Localized plugins keep it in `STRINGS` (checked against
    /// Skyrim.esm), not `DLSTRINGS` as `DESC`.
    pub description: Option<LString<'a>>,
    /// The conditions its target has to meet.
    pub conditions: Vec<Condition<'a>>,
    /// `SNDD`: its sounds, by [`sound_type`], each an `SNDR`.
    pub sounds: Vec<(u32, FormRef)>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

/// What an `MGEF` sound (`SNDD`) is played for.
pub mod sound_type {
    pub const SHEATHE_DRAW: u32 = 0;
    pub const CHARGE: u32 = 1;
    pub const READY: u32 = 2;
    pub const RELEASE: u32 = 3;
    /// A concentration spell's loop while it is cast.
    pub const CAST_LOOP: u32 = 4;
    pub const ON_HIT: u32 = 5;
}

impl<'a> RecordView<'a> for Mgef<'a> {
    const SIGNATURE: [u8; 4] = *b"MGEF";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Mgef, b"MGEF", body, v, |sig, d| {
            if v.keywords.handle(sig, d)? {
                return Ok(true);
            }
            match sig {
                b"EDID" => v.edid = text(d),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"DATA" => v.data = Some(MagicEffectData::decode(d)?),
                b"DNAM" => v.description = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"SNDD" => {
                    if d.len() % 8 != 0 {
                        return Err(ErrorKind::BadSize {
                            allowed: &[8, 16, 24, 32, 40, 48],
                            actual: d.len(),
                        });
                    }
                    let mut c = Cursor::new(d);
                    while c.remaining() > 0 {
                        v.sounds.push((c.u32()?, c.form()?));
                    }
                }
                _ => return condition_field(&mut v.conditions, sig, d),
            }
            Ok(true)
        })
    }
}

/// One effect of a spell, enchantment, scroll, potion or ingredient.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EffectItem<'a> {
    /// The `MGEF`.
    pub effect: FormRef,
    pub magnitude: f32,
    /// Feet.
    pub area: u32,
    /// Seconds.
    pub duration: u32,
    /// What must hold for it to be applied.
    pub conditions: Vec<Condition<'a>>,
}

/// Handles the subrecords of an effect list (`EFID`, `EFIT` and the
/// conditions after them); false for anything else. A condition before
/// the first `EFID` is not an effect's and is left to the caller.
pub fn effect_field<'a>(
    list: &mut Vec<EffectItem<'a>>,
    sig: &[u8; 4],
    d: &'a [u8],
) -> std::result::Result<bool, ErrorKind> {
    match sig {
        b"EFID" => list.push(EffectItem {
            effect: parse(d, |c| c.form())?,
            ..EffectItem::default()
        }),
        b"EFIT" => {
            let (magnitude, area, duration) = parse(d, |c| Ok((c.f32()?, c.u32()?, c.u32()?)))?;
            let e = list
                .last_mut()
                .ok_or(ErrorKind::Invalid("EFIT without preceding EFID"))?;
            e.magnitude = magnitude;
            e.area = area;
            e.duration = duration;
        }
        b"CTDA" | b"CIS1" | b"CIS2" => {
            let Some(e) = list.last_mut() else {
                return Ok(false);
            };
            return condition_field(&mut e.conditions, sig, d);
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// The effect list of any record that has one (`SPEL`, `ENCH`, `SCRL`,
/// `ALCH`, `INGR`), from its raw subrecords.
pub fn effect_items<'a>(
    subrecords: &[Subrecord<'a>],
) -> std::result::Result<Vec<EffectItem<'a>>, ErrorKind> {
    let mut list = Vec::new();
    for s in subrecords {
        effect_field(&mut list, &s.signature.0, s.data)?;
    }
    Ok(list)
}

/// `SPIT`: 36 bytes.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SpellData {
    /// The cost as stored (what the editor worked out, or set by hand
    /// with [`SPELL_MANUAL_COST`]).
    pub cost: u32,
    pub flags: u32,
    /// See [`spell_type`].
    pub spell_type: u32,
    /// Seconds to charge before it is cast.
    pub charge_time: f32,
    /// See [`casting`].
    pub casting: u32,
    /// See [`delivery`].
    pub delivery: u32,
    pub cast_duration: f32,
    /// Units.
    pub range: f32,
    pub half_cost_perk: FormRef,
}

fn decode_spit(d: &[u8]) -> std::result::Result<SpellData, ErrorKind> {
    check_size(d, &[36])?;
    parse(d, |c| {
        Ok(SpellData {
            cost: c.u32()?,
            flags: c.u32()?,
            spell_type: c.u32()?,
            charge_time: c.f32()?,
            casting: c.u32()?,
            delivery: c.u32()?,
            cast_duration: c.f32()?,
            range: c.f32()?,
            half_cost_perk: c.form()?,
        })
    })
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Spel<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub bounds: Option<Bounds>,
    pub full: Option<LString<'a>>,
    pub keywords: Keywords,
    /// `ETYP`: the hand it takes (an `EQUP`).
    pub equip_type: Option<FormRef>,
    pub description: Option<LString<'a>>,
    pub data: Option<SpellData>,
    pub effects: Vec<EffectItem<'a>>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Spel<'a> {
    const SIGNATURE: [u8; 4] = *b"SPEL";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Spel, b"SPEL", body, v, |sig, d| {
            if v.keywords.handle(sig, d)? || effect_field(&mut v.effects, sig, d)? {
                return Ok(true);
            }
            match sig {
                b"EDID" => v.edid = text(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"ETYP" => v.equip_type = Some(parse(d, |c| c.form())?),
                b"DESC" => v.description = Some(decode_lstring(d, loc, StringTable::DlStrings)?),
                b"SPIT" => v.data = Some(decode_spit(d)?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// `SCRL` `DATA`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ScrollItemData {
    pub value: u32,
    pub weight: f32,
}

/// A scroll: an item that casts once.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Scrl<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub bounds: Option<Bounds>,
    pub full: Option<LString<'a>>,
    pub keywords: Keywords,
    pub equip_type: Option<FormRef>,
    pub description: Option<LString<'a>>,
    pub model: Option<Cow<'a, str>>,
    pub item: Option<ScrollItemData>,
    pub data: Option<SpellData>,
    pub effects: Vec<EffectItem<'a>>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Scrl<'a> {
    const SIGNATURE: [u8; 4] = *b"SCRL";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Scrl, b"SCRL", body, v, |sig, d| {
            if v.keywords.handle(sig, d)? || effect_field(&mut v.effects, sig, d)? {
                return Ok(true);
            }
            match sig {
                b"EDID" => v.edid = text(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"ETYP" => v.equip_type = Some(parse(d, |c| c.form())?),
                b"DESC" => v.description = Some(decode_lstring(d, loc, StringTable::DlStrings)?),
                b"MODL" => v.model = Some(text(d)),
                b"DATA" => {
                    v.item = Some(parse(d, |c| {
                        Ok(ScrollItemData {
                            value: c.u32()?,
                            weight: c.f32()?,
                        })
                    })?)
                }
                b"SPIT" => v.data = Some(decode_spit(d)?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// `ENIT` of an `ENCH`: 36 bytes; 32 in older files, without the worn
/// restrictions.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EnchantmentData {
    /// The cost as stored: the charge one use takes.
    pub cost: i32,
    pub flags: u32,
    /// See [`casting`].
    pub casting: u32,
    /// The charge an item made with it holds.
    pub amount: i32,
    /// See [`delivery`].
    pub delivery: u32,
    /// [`ENCH_TYPE_ENCHANTMENT`] or [`ENCH_TYPE_STAFF`].
    pub enchant_type: u32,
    pub charge_time: f32,
    pub base_enchantment: FormRef,
    /// Only in the 36-byte form.
    pub worn_restrictions: Option<FormRef>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ench<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub bounds: Option<Bounds>,
    pub full: Option<LString<'a>>,
    pub data: Option<EnchantmentData>,
    pub effects: Vec<EffectItem<'a>>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Ench<'a> {
    const SIGNATURE: [u8; 4] = *b"ENCH";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Ench, b"ENCH", body, v, |sig, d| {
            if effect_field(&mut v.effects, sig, d)? {
                return Ok(true);
            }
            match sig {
                b"EDID" => v.edid = text(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"ENIT" => {
                    check_size(d, &[32, 36])?;
                    let mut c = Cursor::new(d);
                    let (cost, flags, casting, amount) = (c.i32()?, c.u32()?, c.u32()?, c.i32()?);
                    let (delivery, enchant_type, charge_time) = (c.u32()?, c.u32()?, c.f32()?);
                    let base_enchantment = c.form()?;
                    let worn_restrictions = if c.remaining() >= 4 {
                        Some(c.form()?)
                    } else {
                        None
                    };
                    v.data = Some(EnchantmentData {
                        cost,
                        flags,
                        casting,
                        amount,
                        delivery,
                        enchant_type,
                        charge_time,
                        base_enchantment,
                        worn_restrictions,
                    });
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// `CSTY` `CSGD`: how a fighter weighs what it could do. Older files end
/// early; what they lack reads as the editor's default.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CombatStyleGeneral {
    pub offensive_mult: f32,
    pub defensive_mult: f32,
    pub group_offensive_mult: f32,
    /// How much it likes each kind of equipment.
    pub melee: f32,
    pub magic: f32,
    pub ranged: f32,
    pub shout: f32,
    pub unarmed: f32,
    pub staff: f32,
    pub avoid_threat_chance: f32,
}

impl Default for CombatStyleGeneral {
    fn default() -> Self {
        CombatStyleGeneral {
            offensive_mult: 0.5,
            defensive_mult: 0.5,
            group_offensive_mult: 1.0,
            melee: 1.0,
            magic: 1.0,
            ranged: 1.0,
            shout: 1.0,
            unarmed: 1.0,
            staff: 1.0,
            avoid_threat_chance: 0.2,
        }
    }
}

/// `CSTY` `CSME`: how a melee fighter weighs its moves against what its
/// foe does (the CK's "Melee" tab). Older files end early.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CombatStyleMelee {
    /// Attacking a staggered foe.
    pub attack_staggered: f32,
    /// A power attack on a staggered foe.
    pub power_attack_staggered: f32,
    /// A power attack on a blocking foe.
    pub power_attack_blocking: f32,
    /// Bashing at all.
    pub bash: f32,
    /// Bashing a foe that recoils.
    pub bash_recoil: f32,
    /// Bashing a foe that attacks.
    pub bash_attack: f32,
    /// Bashing a foe that power attacks.
    pub bash_power_attack: f32,
    /// A special (race) attack.
    pub special_attack: f32,
}

impl Default for CombatStyleMelee {
    fn default() -> Self {
        CombatStyleMelee {
            attack_staggered: 1.0,
            power_attack_staggered: 1.0,
            power_attack_blocking: 1.0,
            bash: 1.0,
            bash_recoil: 1.0,
            bash_attack: 1.0,
            bash_power_attack: 1.0,
            special_attack: 1.0,
        }
    }
}

/// `CSTY` `CSCR`: how it moves about a foe close by (the CK's "Close
/// Range" tab).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CombatStyleClose {
    /// Circling the foe.
    pub circle: f32,
    /// Falling back from it.
    pub fallback: f32,
    /// How far out it flanks.
    pub flank_distance: f32,
    /// How long it stalks.
    pub stalk_time: f32,
}

impl Default for CombatStyleClose {
    fn default() -> Self {
        CombatStyleClose {
            circle: 0.2,
            fallback: 0.2,
            flank_distance: 0.2,
            stalk_time: 0.2,
        }
    }
}

/// `CSTY` `CSLR`: the "Long Range" tab.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CombatStyleLong {
    /// Strafing while it shoots.
    pub strafe: f32,
}

impl Default for CombatStyleLong {
    fn default() -> Self {
        CombatStyleLong { strafe: 0.2 }
    }
}

/// `CSTY` `CSFL`: the "Flight" tab (dragons).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CombatStyleFlight {
    pub hover_chance: f32,
    pub dive_bomb_chance: f32,
    pub ground_attack_chance: f32,
    pub hover_time: f32,
    pub ground_attack_time: f32,
    pub perch_attack_chance: f32,
    pub perch_attack_time: f32,
    pub flying_attack_chance: f32,
}

impl Default for CombatStyleFlight {
    fn default() -> Self {
        CombatStyleFlight {
            hover_chance: 0.5,
            dive_bomb_chance: 1.0,
            ground_attack_chance: 0.5,
            hover_time: 0.5,
            ground_attack_time: 0.5,
            perch_attack_chance: 0.5,
            perch_attack_time: 0.5,
            flying_attack_chance: 0.75,
        }
    }
}

/// `CSTY` `DATA` flags.
pub mod style_flags {
    pub const DUELING: u32 = 0x1;
    pub const FLANKING: u32 = 0x2;
    pub const ALLOW_DUAL_WIELDING: u32 = 0x4;
}

/// A whole combat style: what a record has, the defaults (those of
/// `DefaultCombatstyle` where the parts end early) for what it lacks.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CombatStyle {
    pub general: CombatStyleGeneral,
    pub melee: CombatStyleMelee,
    pub close: CombatStyleClose,
    pub long: CombatStyleLong,
    pub flight: CombatStyleFlight,
    /// [`style_flags`].
    pub flags: u32,
}

impl CombatStyle {
    pub fn dueling(&self) -> bool {
        self.flags & style_flags::DUELING != 0
    }
    pub fn flanking(&self) -> bool {
        self.flags & style_flags::FLANKING != 0
    }
    pub fn allows_dual_wielding(&self) -> bool {
        self.flags & style_flags::ALLOW_DUAL_WIELDING != 0
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Csty<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub general: Option<CombatStyleGeneral>,
    pub melee: Option<CombatStyleMelee>,
    pub close: Option<CombatStyleClose>,
    pub long: Option<CombatStyleLong>,
    pub flight: Option<CombatStyleFlight>,
    pub flags: Option<u32>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl Csty<'_> {
    /// The style, with the defaults for the parts it lacks.
    pub fn style(&self) -> CombatStyle {
        CombatStyle {
            general: self.general.unwrap_or_default(),
            melee: self.melee.unwrap_or_default(),
            close: self.close.unwrap_or_default(),
            long: self.long.unwrap_or_default(),
            flight: self.flight.unwrap_or_default(),
            flags: self.flags.unwrap_or(0),
        }
    }
}

/// Reads as many floats of `d` into `slots` as it holds.
fn fill(d: &[u8], slots: &mut [&mut f32]) {
    let mut c = Cursor::new(d);
    for slot in slots {
        match c.f32() {
            Ok(x) => **slot = x,
            Err(_) => break,
        }
    }
}

impl<'a> RecordView<'a> for Csty<'a> {
    const SIGNATURE: [u8; 4] = *b"CSTY";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Csty, b"CSTY", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"CSGD" => {
                    let mut g = CombatStyleGeneral::default();
                    fill(
                        d,
                        &mut [
                            &mut g.offensive_mult,
                            &mut g.defensive_mult,
                            &mut g.group_offensive_mult,
                            &mut g.melee,
                            &mut g.magic,
                            &mut g.ranged,
                            &mut g.shout,
                            &mut g.unarmed,
                            &mut g.staff,
                            &mut g.avoid_threat_chance,
                        ],
                    );
                    v.general = Some(g);
                }
                b"CSME" => {
                    let mut m = CombatStyleMelee::default();
                    fill(
                        d,
                        &mut [
                            &mut m.attack_staggered,
                            &mut m.power_attack_staggered,
                            &mut m.power_attack_blocking,
                            &mut m.bash,
                            &mut m.bash_recoil,
                            &mut m.bash_attack,
                            &mut m.bash_power_attack,
                            &mut m.special_attack,
                        ],
                    );
                    v.melee = Some(m);
                }
                b"CSCR" => {
                    let mut c = CombatStyleClose::default();
                    fill(
                        d,
                        &mut [
                            &mut c.circle,
                            &mut c.fallback,
                            &mut c.flank_distance,
                            &mut c.stalk_time,
                        ],
                    );
                    v.close = Some(c);
                }
                b"CSLR" => {
                    let mut l = CombatStyleLong::default();
                    fill(d, &mut [&mut l.strafe]);
                    v.long = Some(l);
                }
                b"CSFL" => {
                    let mut f = CombatStyleFlight::default();
                    fill(
                        d,
                        &mut [
                            &mut f.hover_chance,
                            &mut f.dive_bomb_chance,
                            &mut f.ground_attack_chance,
                            &mut f.hover_time,
                            &mut f.ground_attack_time,
                            &mut f.perch_attack_chance,
                            &mut f.perch_attack_time,
                            &mut f.flying_attack_chance,
                        ],
                    );
                    v.flight = Some(f);
                }
                b"DATA" => v.flags = Some(Cursor::new(d).u32()?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

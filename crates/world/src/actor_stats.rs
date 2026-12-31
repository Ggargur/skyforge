//! What an NPC fights with: its base actor values (health, magicka,
//! stamina, skills, regeneration) and the weapon it equips, from its
//! `NPC_` (through the template chain), `RACE` and `CLAS`.
//!
//! # Rules (UESP "Skyrim:Classes", "Skyrim:Health", "Skyrim:Stamina")
//!
//! * **Templates.** Level, attributes, skills and class come from the NPC
//!   the "Use Stats" template flag names; aggression and confidence from
//!   "Use AI Data"; factions from "Use Factions"; the weapon from "Use
//!   Inventory" (like the worn armor, [`crate::actors`]).
//! * **Auto-calculated NPCs** (`ACBS` flag 0x10):
//!   * attributes: the race's starting value plus the `ACBS` offset, plus
//!     `10 × (level − 1)` points shared by the class's attribute weights
//!     ([`attribute_points`], UESP's procedure), plus `5 × (level − 1)`
//!     health;
//!   * skills: 15, plus the race's skill boost, plus `round((level − 1) ×
//!     8 × weight / sum of weights)`, at most 100 ([`skill_points`]).
//! * **Other NPCs**: the `DNAM` skills, and the `DNAM` attribute plus the
//!   `ACBS` offset. TODO(unverified): whether `DNAM` already holds the
//!   race's starting value (it is taken to).
//! * **Regeneration**: the race's `DATA` rates (`HealRate` 0.7,
//!   `StaminaRate` 5 and `MagickaRate` 3 for the playable races).
//! * **Weapon** (TODO(unverified): the original's choice is not
//!   documented): of the melee weapons in the outfit and the inventory
//!   (leveled items rolled as the inventory is, [`resolve_items`]), the one
//!   with the highest base damage, then value, then the lowest id. Bows,
//!   crossbows and staffs are left for archery and magic.
//! * **DNAM skill offsets** are added to auto-calculated skills.
//!   TODO(unverified).

use sky_loadorder::GlobalFormId;
use sky_records::actors::template_flags;
use sky_records::actors::{ActorBase, AiData, SKILL_COUNT};

use crate::actors::{
    ActorRecords, AmmoInfo, AppearanceError, EquippedAmmo, EquippedWeapon, Form, NpcInfo,
    WeaponInfo, spells_of, template_source,
};
use crate::items::resolve_items;

/// A skill's value at level 1 before racial boosts (UESP "Skyrim:Classes").
pub const SKILL_BASE: f32 = 15.0;
/// Skills never go past this.
pub const SKILL_MAX: f32 = 100.0;
/// Health an NPC gains per level besides its attribute points.
pub const HEALTH_PER_LEVEL: u32 = 5;
/// Attribute points per level shared by the class weights.
pub const ATTRIBUTE_POINTS_PER_LEVEL: u32 = 10;
/// Skill points per level shared by the class weights.
pub const SKILL_POINTS_PER_LEVEL: u32 = 8;
/// `ACBS` flag: the stats are auto-calculated from the class.
pub const ACBS_AUTO_CALC: u32 = 0x10;
/// `ACBS` flag: the level is a multiplier (times 1000) of the player's.
pub const ACBS_PC_LEVEL_MULT: u32 = 0x80;
/// The first skill's actor value index (One-handed).
pub const FIRST_SKILL_AV: u32 = 6;

/// Weapon animation types an NPC fights with in melee (see
/// [`WeaponInfo::animation_type`]).
pub fn is_melee(animation_type: u8) -> bool {
    animation_type <= 6
}

/// An NPC's base actor values.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BaseStats {
    pub level: u16,
    pub health: f32,
    pub magicka: f32,
    pub stamina: f32,
    /// The race's starting carry weight (`RACE` `DATA`).
    pub carry_weight: f32,
    /// `ACBS` speed multiplier of the stats NPC, percent (the base
    /// `SpeedMult`; 0: none).
    pub speed_mult: f32,
    /// In the `DNAM` / [`SKILL_COUNT`] order.
    pub skills: [f32; SKILL_COUNT],
    /// Percent of the maximum regenerated per second.
    pub health_rate: f32,
    pub magicka_rate: f32,
    pub stamina_rate: f32,
    pub unarmed_damage: f32,
    pub unarmed_reach: f32,
    /// The class's `Bleedout Default` (0: none).
    pub bleedout_default: f32,
    /// What the class trains: the skill (an index in [`SKILL_COUNT`]
    /// order) and the highest level it takes the player to. None for a
    /// class that trains nothing (a maximum of 0).
    pub trains: Option<(u8, u8)>,
    pub ai: AiData,
    pub race: Option<GlobalFormId>,
    pub class: Option<GlobalFormId>,
    /// Faction and rank.
    pub factions: Vec<(GlobalFormId, i8)>,
    /// `ACBS` flags of the stats NPC.
    pub flags: u32,
    /// `ACBS` bleedout override of the stats NPC (used when its flag is
    /// set).
    pub bleedout_override: u16,
    /// The spells, powers and abilities it has: its own (`SPLO` of the
    /// NPC the "Use Spell List" template flag names), then its race's.
    pub spells: Vec<GlobalFormId>,
    /// Its perks (`PRKR` of the same NPC: the Creation Kit lists perks
    /// on the spell list's tab).
    pub perks: Vec<GlobalFormId>,
    /// Its crime faction (`CRIF` of the NPC the "Use Factions" flag
    /// names).
    pub crime_faction: Option<GlobalFormId>,
}

/// An `ACBS` level: the level field, or with [`ACBS_PC_LEVEL_MULT`] the
/// multiplier (thousandths) times `player_level`, at least the minimum,
/// at most the maximum when there is one, and at least 1.
pub fn level_of(acbs: &ActorBase, player_level: u16) -> u16 {
    if acbs.flags & ACBS_PC_LEVEL_MULT == 0 {
        return acbs.level.max(1);
    }
    let scaled = u32::from(player_level) * u32::from(acbs.level) / 1000;
    let scaled = scaled.min(u32::from(u16::MAX)) as u16;
    let mut level = scaled.max(acbs.calc_min_level);
    if acbs.calc_max_level > 0 {
        level = level.min(acbs.calc_max_level);
    }
    level.max(1)
}

/// Health, magicka and stamina points from `10 × (level − 1)` shared by
/// `weights` (UESP "Skyrim:Classes"): the attribute of the highest weight
/// first (ties: health, then magicka, then stamina) takes its share of
/// the total rounded down, the next its share of what is left among the
/// two remaining, the last the rest. No weights: no points.
pub fn attribute_points(level: u16, weights: [u8; 3]) -> [u32; 3] {
    let mut total = ATTRIBUTE_POINTS_PER_LEVEL * u32::from(level.saturating_sub(1));
    let mut order = [0usize, 1, 2];
    order.sort_by_key(|&i| std::cmp::Reverse(weights[i]));
    let mut out = [0u32; 3];
    if weights.iter().all(|&w| w == 0) {
        return out;
    }
    for (k, &i) in order.iter().enumerate() {
        let rest: u32 = order[k..].iter().map(|&j| u32::from(weights[j])).sum();
        let share = if k == 2 || rest == 0 {
            total
        } else {
            total * u32::from(weights[i]) / rest
        };
        out[i] = share;
        total -= share;
    }
    out
}

/// Skill points of a level from the class's skill weights: `round((level
/// − 1) × 8 × weight / sum)` each (UESP "Skyrim:Classes").
pub fn skill_points(level: u16, weights: &[u8; SKILL_COUNT]) -> [f32; SKILL_COUNT] {
    let total = (SKILL_POINTS_PER_LEVEL * u32::from(level.saturating_sub(1))) as f32;
    let sum: u32 = weights.iter().map(|&w| u32::from(w)).sum();
    let mut out = [0.0; SKILL_COUNT];
    if sum == 0 {
        return out;
    }
    for (o, &w) in out.iter_mut().zip(weights) {
        *o = (total * f32::from(w) / sum as f32).round();
    }
    out
}

/// The factions of `base` alone, through its "Use Factions" template
/// chain: what [`base_stats`] gives, without the rest of the work.
pub fn base_factions(
    db: &impl ActorRecords,
    base: GlobalFormId,
    seed: u64,
) -> Result<Vec<(GlobalFormId, i8)>, AppearanceError> {
    Ok(template_source(db, base, template_flags::FACTIONS, seed)?
        .1
        .factions)
}

/// The base actor values of the actor with base `base` placed as `seed`
/// (leveled lists picked like its appearance), at `player_level`.
pub fn base_stats(
    db: &impl ActorRecords,
    base: GlobalFormId,
    seed: u64,
    player_level: u16,
) -> Result<BaseStats, AppearanceError> {
    base_stats_with(db, base, seed, player_level, &|_| Vec::new())
}

/// [`base_stats`] with the entries scripts added to leveled spell lists
/// (`extra`: `(level, spell)` of a list).
pub fn base_stats_with(
    db: &impl ActorRecords,
    base: GlobalFormId,
    seed: u64,
    player_level: u16,
    extra: &dyn Fn(GlobalFormId) -> Vec<(u16, GlobalFormId)>,
) -> Result<BaseStats, AppearanceError> {
    let (_, stats_npc) = template_source(db, base, template_flags::STATS, seed)?;
    let (_, traits) = template_source(db, base, template_flags::TRAITS, seed)?;
    let (_, ai_npc) = template_source(db, base, template_flags::AI_DATA, seed)?;
    let (_, faction_npc) = template_source(db, base, template_flags::FACTIONS, seed)?;
    let (_, spell_npc) = template_source(db, base, template_flags::SPELL_LIST, seed)?;
    let perks = spell_npc.perks.iter().map(|&(p, _)| p).collect();
    let acbs = stats_npc.acbs.unwrap_or_default();
    // Leveled spells are picked at the level the actor has where it
    // stands, asked for only when a list is leveled.
    let at = std::cell::OnceCell::new();
    let actor_level = || *at.get_or_init(|| level_of(&acbs, db.pick_level(seed)));
    let mut spells = Vec::new();
    for &s in &spell_npc.spells {
        spells_of(db, s, seed, &actor_level, extra, &mut spells);
    }
    if let Some(Form::Race(r)) = traits.race.and_then(|r| db.form(r)) {
        let mut raced = Vec::new();
        for &s in &r.spells {
            spells_of(db, s, seed, &actor_level, extra, &mut raced);
        }
        for s in raced {
            if !spells.contains(&s) {
                spells.push(s);
            }
        }
    }
    let race_data = traits.race.and_then(|r| match db.form(r) {
        Some(Form::Race(r)) => r.data,
        _ => None,
    });
    let class = stats_npc.class.and_then(|c| match db.form(c) {
        Some(Form::Class(c)) => Some(c),
        _ => None,
    });
    let level = level_of(&acbs, player_level);
    let rd = race_data.unwrap_or_default();
    let dnam = stats_npc.stats.unwrap_or_default();
    let mut skills = [0.0f32; SKILL_COUNT];
    let (health, magicka, stamina);
    if acbs.flags & ACBS_AUTO_CALC != 0 {
        let attr = class.map_or([0; 3], |c| attribute_points(level, c.attribute_weights));
        let points = class.map_or([0.0; SKILL_COUNT], |c| {
            skill_points(level, &c.skill_weights)
        });
        for (i, s) in skills.iter_mut().enumerate() {
            let boost = rd
                .skill_boosts
                .iter()
                .find(|(av, _)| u32::from(*av) == FIRST_SKILL_AV + i as u32)
                .map_or(0.0, |b| f32::from(b.1));
            *s = (SKILL_BASE + boost + points[i] + f32::from(dnam.skill_offsets[i])).min(SKILL_MAX);
        }
        let per_level = (HEALTH_PER_LEVEL * u32::from(level.saturating_sub(1))) as f32;
        health = rd.starting_health + f32::from(acbs.health_offset) + attr[0] as f32 + per_level;
        magicka = rd.starting_magicka + f32::from(acbs.magicka_offset) + attr[1] as f32;
        stamina = rd.starting_stamina + f32::from(acbs.stamina_offset) + attr[2] as f32;
    } else {
        for (s, &v) in skills.iter_mut().zip(&dnam.skill_values) {
            *s = f32::from(v);
        }
        health = f32::from(dnam.health) + f32::from(acbs.health_offset);
        magicka = f32::from(dnam.magicka) + f32::from(acbs.magicka_offset);
        stamina = f32::from(dnam.stamina) + f32::from(acbs.stamina_offset);
    }
    Ok(BaseStats {
        level,
        health: health.max(1.0),
        magicka: magicka.max(0.0),
        stamina: stamina.max(0.0),
        carry_weight: rd.carry_weight,
        speed_mult: f32::from(acbs.speed_multiplier),
        skills,
        health_rate: rd.health_regen,
        magicka_rate: rd.magicka_regen,
        stamina_rate: rd.stamina_regen,
        unarmed_damage: rd.unarmed_damage,
        unarmed_reach: rd.unarmed_reach,
        bleedout_default: class.map_or(0.0, |c| c.bleedout_default),
        trains: class
            .filter(|c| c.max_training_level > 0 && (0..SKILL_COUNT as i8).contains(&c.teaches))
            .map(|c| (c.teaches as u8, c.max_training_level)),
        ai: ai_npc.ai.unwrap_or_default(),
        race: traits.race,
        class: stats_npc.class,
        crime_faction: faction_npc.crime_faction,
        factions: faction_npc.factions,
        flags: acbs.flags,
        bleedout_override: acbs.bleedout_override,
        spells,
        perks,
    })
}

/// What an NPC whose inventory comes from `stock` carries: its outfit's
/// items, then its inventory's, leveled items rolled by `seed` as its
/// inventory is ([`resolve_items`]), counts and all: an arrow list asked
/// for 20 times is not empty because one roll of it is. A form carried
/// more than once comes twice.
fn carried(db: &impl ActorRecords, stock: &NpcInfo, seed: u64) -> Vec<(GlobalFormId, Form)> {
    let mut entries = Vec::new();
    if let Some(Form::Outfit(list)) = stock.outfit.and_then(|o| db.form(o)) {
        entries.extend(list.into_iter().map(|i| (i, 1)));
    }
    entries.extend(stock.inventory.iter().copied());
    let level = db.pick_level(seed);
    resolve_items(&|id| db.leveled_items(id), &entries, level, seed)
        .into_iter()
        .filter_map(|(id, n)| Some((id, n, db.form(id)?)))
        .filter(|(_, _, f)| matches!(f, Form::Armor(_) | Form::Weapon(_) | Form::Ammo(_)))
        .flat_map(|(id, n, f)| std::iter::repeat_n((id, f), n.min(2) as usize))
        .collect()
}

/// The bow or crossbow an NPC whose inventory comes from `stock` shoots,
/// with its ammunition: the ranged weapon of the highest damage (then
/// value) it carries ammunition for (arrows for a bow, bolts for a
/// crossbow), and the matching ammunition of the highest damage. None
/// without both.
pub fn pick_ranged(
    db: &impl ActorRecords,
    stock: &NpcInfo,
    seed: u64,
) -> Option<(EquippedWeapon, EquippedAmmo)> {
    let items = carried(db, stock, seed);
    let ammo: Vec<(GlobalFormId, &AmmoInfo)> = items
        .iter()
        .filter_map(|(id, f)| match f {
            Form::Ammo(a) => Some((*id, a)),
            _ => None,
        })
        .collect();
    let mut best: Option<(GlobalFormId, &WeaponInfo, GlobalFormId, &AmmoInfo)> = None;
    for (id, f) in &items {
        let Form::Weapon(w) = f else {
            continue;
        };
        let Some(&(ammo_id, a)) = ammo
            .iter()
            .filter(|(_, a)| w.shoots(a))
            .max_by(|x, y| x.1.damage.total_cmp(&y.1.damage).then(y.0.cmp(&x.0)))
        else {
            continue;
        };
        if best.is_none_or(|(_, b, _, _)| (w.damage, w.value) > (b.damage, b.value)) {
            best = Some((*id, w, ammo_id, a));
        }
    }
    let (form, info, ammo_form, ammo) = best?;
    let projectile = match ammo.projectile.and_then(|p| db.form(p)) {
        Some(Form::Projectile(p)) => Some(p),
        _ => None,
    };
    Some((
        EquippedWeapon {
            form,
            info: info.clone(),
        },
        EquippedAmmo {
            form: ammo_form,
            info: ammo.clone(),
            projectile,
        },
    ))
}

/// The melee weapon an NPC whose inventory comes from `stock` equips
/// (see the module docs).
pub fn pick_weapon(db: &impl ActorRecords, stock: &NpcInfo, seed: u64) -> Option<EquippedWeapon> {
    let items = carried(db, stock, seed);
    let mut best: Option<(GlobalFormId, WeaponInfo)> = None;
    for (id, f) in items {
        let Form::Weapon(w) = f else {
            continue;
        };
        if !is_melee(w.animation_type) || w.animation_type == 0 {
            continue;
        }
        let better = best
            .as_ref()
            .is_none_or(|(_, b)| (w.damage, w.value) > (b.damage, b.value));
        if better {
            best = Some((id, w));
        }
    }
    best.map(|(form, info)| EquippedWeapon { form, info })
}

/// Whether a weapon of `animation_type` is held in one hand and can go in
/// the left: a sword, dagger, war axe or mace.
pub fn is_one_handed(animation_type: u8) -> bool {
    (1..=4).contains(&animation_type)
}

/// The weapon an NPC whose inventory comes from `stock` holds in its left
/// hand beside `right`, when its combat style allows dual wielding: the
/// best other one-handed weapon it carries, or a second one of `right`.
/// None beside a weapon held in both hands.
pub fn pick_left_weapon(
    db: &impl ActorRecords,
    stock: &NpcInfo,
    seed: u64,
    right: &EquippedWeapon,
) -> Option<EquippedWeapon> {
    if !is_one_handed(right.info.animation_type) {
        return None;
    }
    let items = carried(db, stock, seed);
    let copies = items.iter().filter(|(id, _)| *id == right.form).count() as u32;
    let counted: u32 = stock
        .inventory
        .iter()
        .filter(|(id, _)| *id == right.form)
        .map(|(_, n)| (*n).max(0) as u32)
        .sum();
    let mut best: Option<(GlobalFormId, WeaponInfo)> =
        (copies.max(counted) >= 2).then(|| (right.form, right.info.clone()));
    for (id, f) in items {
        let Form::Weapon(w) = f else {
            continue;
        };
        if id == right.form || !is_one_handed(w.animation_type) {
            continue;
        }
        let better = best
            .as_ref()
            .is_none_or(|(_, b)| (w.damage, w.value) > (b.damage, b.value));
        if better {
            best = Some((id, w));
        }
    }
    best.map(|(form, info)| EquippedWeapon { form, info })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attribute_points_follow_uesps_beggar() {
        // Level 8, weights 1/1/1: health 23, magicka 23, stamina 24.
        assert_eq!(attribute_points(8, [1, 1, 1]), [23, 23, 24]);
        // The highest weight goes first; stamina takes the rest.
        assert_eq!(attribute_points(11, [1, 0, 2]), [34, 0, 66]);
        assert_eq!(attribute_points(1, [3, 2, 1]), [0, 0, 0]);
        assert_eq!(attribute_points(9, [0, 0, 0]), [0, 0, 0]);
        // Ties: health before magicka before stamina.
        assert_eq!(attribute_points(4, [2, 1, 2]), [12, 6, 12]);
    }

    #[test]
    fn skill_points_round_each_share() {
        let mut w = [0u8; SKILL_COUNT];
        w[0] = 3;
        w[3] = 1;
        w[5] = 2;
        // Level 10: 72 points; 36, 12, 24.
        let p = skill_points(10, &w);
        assert_eq!((p[0], p[3], p[5]), (36.0, 12.0, 24.0));
        assert_eq!(p.iter().sum::<f32>(), 72.0);
        assert_eq!(skill_points(10, &[0; SKILL_COUNT]), [0.0; SKILL_COUNT]);
    }

    #[test]
    fn levels_scale_with_the_player_between_bounds() {
        let fixed = ActorBase {
            level: 6,
            ..ActorBase::default()
        };
        assert_eq!(level_of(&fixed, 30), 6);
        let scaled = ActorBase {
            flags: ACBS_PC_LEVEL_MULT,
            level: 1500,
            calc_min_level: 3,
            calc_max_level: 20,
            ..ActorBase::default()
        };
        assert_eq!(level_of(&scaled, 1), 3);
        assert_eq!(level_of(&scaled, 10), 15);
        assert_eq!(level_of(&scaled, 40), 20);
    }
}
#[cfg(test)]
#[path = "actor_stats_gear_tests.rs"]
mod gear_tests;

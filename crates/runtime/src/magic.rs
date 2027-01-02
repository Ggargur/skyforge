//! Magic: what spells, enchantments, scrolls and potions are, what they
//! cost, and the effects they leave on actors.
//!
//! # Records
//!
//! A [`MagicItem`] is a `SPEL`, `ENCH`, `SCRL` or `ALCH` reduced to how
//! it is cast and its effects; an [`EffectDef`] is an `MGEF`. Both are
//! decoded once and kept ([`Runtime::magic_item`](crate::Runtime::magic_item), [`Runtime::magic_effect`](crate::Runtime::magic_effect));
//! [`Runtime::warm_magic`](crate::Runtime::warm_magic) reads every one of them ahead of time, off the
//! frame, so the first cast decodes nothing.
//!
//! # Cost (UESP "Skyrim:Magic", the game settings)
//!
//! An auto-calculated spell costs the sum over its effects of `floor(base
//! cost × (magnitude × duration / 10)^1.1)`, a magnitude or duration of 0
//! counting as 1 ([`MagicItem::base_cost`]); another costs what its
//! record says. The player pays `base × (1 − (skill ×
//! fMagicCasterPCSkillCostBase)^fMagicPCSkillCostScale)`, which with the
//! vanilla settings is `1 − (skill / 400)^0.65`; the skill is the school
//! of the costliest effect. A concentration spell costs that per second.
//! An area adds nothing (`fMagicAreaBaseCostMult` is 0 in the masters):
//! Fireball comes to 133, which is what `Dawnguard.esm` stores for it
//! (`Skyrim.esm`'s 86 is stale).
//! TODO(unverified): what an NPC pays (taken as `1 −
//! fMagicCasterSkillCostMult × (skill / 100)^fMagicSkillCostScale`).
//!
//! # Effects on actors
//!
//! [`Runtime::apply_magic`](crate::Runtime::apply_magic) puts an item's effects on a target. Each effect
//! is checked first: its own conditions and its `MGEF`'s (run on the
//! target, with the caster as the condition's target; a function the
//! evaluator does not know passes), the level cap of calm, fear, frenzy
//! and turn undead (a target above the magnitude is not affected), and
//! resistance.
//!
//! **Resistance** (UESP "Skyrim:Magic Resistance"): a hostile or
//! detrimental effect is multiplied by `1 − resistance / 100` of the
//! actor value its `MGEF` names (fire, frost, shock, poison, magic...)
//! and, unless that is poison, disease or magic resistance itself, again
//! by `1 − MagicResist / 100`. The player's resistances count for at most
//! `fPlayerMaxResistance` (85); a negative one (a weakness) raises the
//! effect. An effect without a magnitude is shortened instead.
//! TODO(unverified): which effects magic resistance covers besides the
//! elemental ones, and the shortening.
//!
//! **Diseases** (a `SPEL` of type Disease, on a race's attack, among
//! others): caught once; the target's `DiseaseResist` is the chance of not
//! catching it, and the effects' `GetRandomPercent` conditions are the
//! record's chance, not asked again once caught. The player is told
//! (`sContractedDisease`). Cure Disease and Cure Poison end every disease
//! or poison.
//!
//! What an effect then does follows its archetype:
//!
//! - **Value Modifier**, **Dual Value Modifier**, **Absorb**: with the
//!   "recover" flag the actor value changes by the magnitude while the
//!   effect lasts (fortify, resist, weakness: the temporary modifier);
//!   without it the magnitude is dealt or restored once (no duration) or
//!   every second of the duration (damage and restore health, magicka and
//!   stamina). A dual one does the same to its second value at its
//!   weight. An absorb gives the caster what it took.
//! - **Peak Value Modifier**: like a recovering modifier, but of several
//!   of one keyword (the `MGEF`'s associated form) on one value only the
//!   largest counts; the others add up (CK wiki "Magic Effect").
//! - **Paralysis**, **Calm**, **Demoralize** (fear), **Frenzy**,
//!   **Light**, **Cloak**, **Summon Creature**: the game reads them from
//!   [`Runtime::magic_flags`](crate::Runtime::magic_flags), [`Runtime::cloaks`](crate::Runtime::cloaks) and the events.
//! - **Accumulate Magnitude** (a ward, on `WardPower`): builds from 0 to
//!   its magnitude over [`ACCUMULATE_TIME`] while it is held, and not
//!   again until it ends. A hostile spell, scroll, staff or shout that
//!   reaches the warded actor loses as much health damage as the ward has
//!   left, and the ward that much; taken below 0 the ward breaks, the
//!   rest gets through and the ward's effects end
//!   ([`MagicEvent::WardBroken`]). Weapon enchantments and poisons go
//!   around it (UESP "Skyrim:Ward": a novice ward stops about five
//!   seconds of Flames, and breaks at 0).
//!   A ward takes only what comes from the front, "around 90 degrees"
//!   (UESP "Skyrim:Ward"). TODO(unverified): that the 90 is the whole
//!   arc and not the half on each side; the direction is where the caster
//!   stands, not the path of a projectile or the middle of a blast.
//! - **Reanimate**: on a corpse only, see `reanimate.rs`.
//! - **Banish**, **Command Summoned**: events for the game, which knows
//!   the summons; the level cap applies.
//! - **Stagger**: [`MagicEvent::Stagger`] with its magnitude and caster.
//! - **Script** and every other archetype: nothing here but the
//!   scripts.
//!
//! A concentration spell is applied again every frame it reaches its
//! target, with the seconds that frame covers: its damage or healing is
//! dealt at once for those seconds, and its effects stay on the target
//! for as long as it keeps coming ([`CONCENTRATION_LINGER`]).
//!
//! The same effect of the same item from the same caster replaces the one
//! there. An actor that dies loses its effects (unless the effect says
//! otherwise). Abilities (the constant effects of an actor's and its
//! race's spell list, such as a Nord's frost resistance) are applied the
//! first time magic touches the actor.
//! An actor brought back to life gets its abilities again.
//!
//! Conditions are checked again every [`CONDITION_RECHECK`] seconds: an
//! effect whose conditions no longer hold ends, and an ability's effect
//! whose conditions hold again comes back.
//! TODO(unverified): the interval (the masters have no setting for it;
//! about a second from observation), and that the original suspends an
//! effect whose conditions fail where this ends it; a constant value
//! modifier without "recover" is held like one with it.
//!
//! # Scripts
//!
//! An effect whose `MGEF` has scripts gets an `ActiveMagicEffect` object
//! ([`crate::Target::Effect`]): the scripts are attached, their
//! properties filled and `OnEffectStart(target, caster)` sent when it
//! starts, `OnEffectFinish` when it ends; the object is dropped a while
//! after. The target's own scripts get `OnMagicEffectApply` and, for a
//! hostile item, `OnHit` with the item as the source.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use sky_conditions::Cond;
use sky_loadorder::GlobalFormId;
use sky_records::magic::{
    ALCH_POISON, ENCH_MANUAL_COST, MGEF_DETRIMENTAL, MGEF_HOSTILE, MGEF_NO_DEATH_DISPEL,
    MGEF_NO_DURATION, MGEF_NO_HIT_EVENT, MGEF_NO_MAGNITUDE, MGEF_RECOVER, SPELL_IGNORE_RESISTANCE,
    SPELL_MANUAL_COST, SPELL_NO_DUAL_CAST, archetype, casting, effect_items, spell_type,
};
use sky_records::{Alch, Ench, Mgef, RecordView, Scrl, Spel};

use crate::actor_values::{HEALTH, HitOutcome, MAGICKA};
pub use crate::bound::BoundWeapon;
use crate::reanimate::Raised;
use crate::scripts::ScriptAttach;
use crate::state::{Command, Message, State};

/// Seconds between checks of the conditions of the effects on actors.
/// TODO(unverified): see the module docs.
pub const CONDITION_RECHECK: f32 = 1.0;
/// Seconds a concentration spell's effect stays on a target after the
/// last frame the spell reached it.
pub const CONCENTRATION_LINGER: f32 = 0.25;
/// Effects one actor has at most; past it new ones are dropped.
pub const MAX_EFFECTS: usize = 256;
/// Actors with effects at most.
pub const MAX_AFFECTED: usize = 65_536;
/// Weapon charges remembered at most.
pub const MAX_CHARGES: usize = 65_536;
/// Summons one caster keeps at once, at most, whatever its perks say.
pub const MAX_SUMMONS_PER_CASTER: usize = 16;
/// Dual cast variants kept at most.
const MAX_DUAL_ITEMS: usize = 4096;
/// Actors held as dual casting at most.
pub const MAX_DUAL_CASTERS: usize = 1024;
/// Events and cast requests kept until the game takes them.
pub const MAX_MAGIC_EVENTS: usize = 256;
/// Seconds an ended effect's script object stays before it is dropped.
pub const EFFECT_OBJECT_GRACE: f64 = 30.0;
/// Units in a foot: areas and cloak sizes are in feet.
pub const FEET: f32 = 64.0 / 3.0;
/// Seconds an "accumulate magnitude" effect (a ward) takes to build up
/// to its full magnitude from nothing.
/// TODO(unverified): about a second from observation; the masters'
/// `fMagicWardPower*` settings are not documented.
pub const ACCUMULATE_TIME: f32 = 1.0;
/// Half the arc in front of the holder a ward covers (radians).
const WARD_HALF_ANGLE: f32 = std::f32::consts::FRAC_PI_4;
/// The actor value wards build up.
pub const WARD_POWER: &str = "wardpower";

/// Game settings magic follows (the vanilla values when the load order
/// has none).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MagicSettings {
    /// `fMagicCasterPCSkillCostBase`.
    pub pc_cost_base: f32,
    /// `fMagicPCSkillCostScale`.
    pub pc_cost_scale: f32,
    /// `fMagicCasterSkillCostMult`.
    pub npc_cost_mult: f32,
    /// `fMagicSkillCostScale`.
    pub npc_cost_scale: f32,
    /// `fPlayerMaxResistance`, in percent.
    pub max_resistance: f32,
    /// `fDamagedMagickaRegenDelay`: seconds magicka waits to come back
    /// after some was spent.
    pub magicka_regen_delay: f32,
    /// `fMagicDualCastingCostMult`: what a dual cast costs against one.
    pub dual_cost_mult: f32,
    /// `fMagicDualCastingEffectivenessBase`: what a dual cast multiplies
    /// the magnitude of its effects by.
    pub dual_effect_mult: f32,
    /// `fMagicDualCastingTimeMult`: what a dual cast multiplies the
    /// charge time by.
    pub dual_time_mult: f32,
}

impl Default for MagicSettings {
    fn default() -> Self {
        MagicSettings {
            pc_cost_base: 0.0025,
            pc_cost_scale: 0.65,
            npc_cost_mult: 0.5,
            npc_cost_scale: 0.5,
            max_resistance: 85.0,
            magicka_regen_delay: 0.5,
            dual_cost_mult: 2.8,
            dual_effect_mult: 2.2,
            dual_time_mult: 1.0,
        }
    }
}

impl MagicSettings {
    pub fn from_world(world: &sky_world::World<'_>) -> MagicSettings {
        let d = MagicSettings::default();
        let v = sky_world::settings::float_settings(
            world,
            &[
                "fMagicCasterPCSkillCostBase",
                "fMagicPCSkillCostScale",
                "fMagicCasterSkillCostMult",
                "fMagicSkillCostScale",
                "fPlayerMaxResistance",
                "fDamagedMagickaRegenDelay",
                "fMagicDualCastingCostMult",
                "fMagicDualCastingEffectivenessBase",
                "fMagicDualCastingTimeMult",
            ],
        );
        let or = |i: usize, x: f32| v[i].filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(x);
        MagicSettings {
            pc_cost_base: or(0, d.pc_cost_base),
            pc_cost_scale: or(1, d.pc_cost_scale),
            npc_cost_mult: or(2, d.npc_cost_mult),
            npc_cost_scale: or(3, d.npc_cost_scale),
            max_resistance: or(4, d.max_resistance).min(100.0),
            magicka_regen_delay: or(5, d.magicka_regen_delay).min(60.0),
            dual_cost_mult: or(6, d.dual_cost_mult).min(100.0),
            dual_effect_mult: or(7, d.dual_effect_mult).min(100.0),
            dual_time_mult: or(8, d.dual_time_mult).min(100.0),
        }
    }
}

/// An `MGEF`, reduced.
#[derive(Debug, Clone, PartialEq)]
pub struct EffectDef {
    pub id: GlobalFormId,
    pub edid: String,
    pub flags: u32,
    pub base_cost: f32,
    pub archetype: u32,
    /// The actor value it changes, by canonical name.
    pub actor_value: Option<&'static str>,
    pub second_actor_value: Option<&'static str>,
    pub second_weight: f32,
    /// The actor value that resists it.
    pub resist: Option<&'static str>,
    /// Its school's skill.
    pub skill: Option<&'static str>,
    /// The school level it asks for: 0, 25, 50, 75 or 100 (novice to
    /// master).
    pub minimum_skill: u32,
    /// `DATA` skill usage mult: the share of the spell's cost its
    /// school learns from.
    pub skill_usage_mult: f32,
    /// The archetype's form: a cloak's spell, a summon's creature, a
    /// light.
    pub associated: Option<GlobalFormId>,
    pub projectile: Option<GlobalFormId>,
    pub explosion: Option<GlobalFormId>,
    /// What it shows: the `ARTO` on the caster's hands while it is cast
    /// and the one on whom it reaches, the `EFSH` over them, and the
    /// `LIGH` of the hands.
    pub casting_art: Option<GlobalFormId>,
    pub hit_art: Option<GlobalFormId>,
    pub hit_shader: Option<GlobalFormId>,
    /// What it shows on an item it enchants: the `EFSH` over the item
    /// and the `ARTO` hung from it ("Enchant Shader" and "Enchant Art" of
    /// the effect).
    pub enchant_shader: Option<GlobalFormId>,
    pub enchant_art: Option<GlobalFormId>,
    /// The `IPDS` of where it lands.
    pub impact_data: Option<GlobalFormId>,
    /// `DATA` perk: the actor has it while the effect is on it (the
    /// standing stones' perks; xEdit "Perk to Apply").
    pub perk: Option<GlobalFormId>,
    /// What a dual cast shows in its place ([`DualCast`]).
    pub dual: Option<DualCast>,
    /// The scale its projectile and explosion are drawn at (1 but in a
    /// dual cast's, [`DualCast::scale`]).
    pub projectile_scale: f32,
    pub explosion_scale: f32,
    /// The scale its hit art is drawn at (1, or a dual cast's).
    pub hit_art_scale: f32,
    pub casting_light: Option<GlobalFormId>,
    /// `SNDD`: its sounds by [`sky_records::magic::sound_type`].
    pub sounds: Vec<(u32, GlobalFormId)>,
    pub casting: u32,
    pub delivery: u32,
    pub keywords: Vec<GlobalFormId>,
    /// What its target has to meet.
    pub conditions: Vec<Cond>,
    /// Its `ActiveMagicEffect` scripts.
    pub scripts: Vec<ScriptAttach>,
}

/// What a magic effect's dual cast data (`DUAL`) replaces when the
/// spell is cast with both hands, with the effect's dual casting scale.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DualCast {
    pub projectile: Option<GlobalFormId>,
    pub explosion: Option<GlobalFormId>,
    pub hit_shader: Option<GlobalFormId>,
    pub hit_art: Option<GlobalFormId>,
    pub impact_data: Option<GlobalFormId>,
    /// The `MGEF`'s dual casting scale.
    pub scale: f32,
    /// What takes the scale ([`sky_records::shout::dual_inherit`]).
    pub inherit: u32,
}

/// The scale a dual cast draws what `flag` names at: the effect's dual
/// casting scale when the dual cast data says it inherits it
/// ([`sky_records::shout::dual_inherit`]) and the scale is a usable
/// number, else 1.
fn inherited_scale(inherit: u32, flag: u32, scale: f32) -> f32 {
    if inherit & flag != 0 && scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

impl EffectDef {
    /// This effect as a dual cast shows it: the dual cast data's
    /// projectile, explosion, hit shader, hit art and impact data where it
    /// has them, drawn at the dual casting scale where it says so. The
    /// effect itself without dual cast data.
    fn dual_cast(&self) -> EffectDef {
        let mut e = self.clone();
        let Some(d) = self.dual else {
            return e;
        };
        e.projectile = d.projectile.or(e.projectile);
        e.explosion = d.explosion.or(e.explosion);
        e.hit_shader = d.hit_shader.or(e.hit_shader);
        e.hit_art = d.hit_art.or(e.hit_art);
        e.impact_data = d.impact_data.or(e.impact_data);
        let scaled = |flag: u32| inherited_scale(d.inherit, flag, d.scale);
        e.projectile_scale = scaled(sky_records::shout::dual_inherit::PROJECTILE);
        e.explosion_scale = scaled(sky_records::shout::dual_inherit::EXPLOSION);
        e.hit_art_scale = scaled(sky_records::shout::dual_inherit::HIT_ART);
        e
    }

    pub fn hostile(&self) -> bool {
        self.flags & MGEF_HOSTILE != 0
    }

    pub fn detrimental(&self) -> bool {
        self.flags & MGEF_DETRIMENTAL != 0
    }

    /// One of the archetypes that change an actor value.
    fn modifies(&self) -> bool {
        matches!(
            self.archetype,
            archetype::VALUE_MODIFIER
                | archetype::DUAL_VALUE_MODIFIER
                | archetype::ABSORB
                | archetype::PEAK_VALUE_MODIFIER
        )
    }

    /// It changes its value while it lasts and gives it back after.
    pub(crate) fn recovers(&self) -> bool {
        matches!(
            self.archetype,
            archetype::PEAK_VALUE_MODIFIER | archetype::ACCUMULATE_MAGNITUDE
        ) || (self.modifies() && self.flags & MGEF_RECOVER != 0)
    }

    /// A ward: it builds up `WardPower`.
    pub fn ward(&self) -> bool {
        self.archetype == archetype::ACCUMULATE_MAGNITUDE && self.actor_value == Some(WARD_POWER)
    }

    /// The level cap of mind spells: a target above the magnitude is not
    /// affected.
    fn level_capped(&self) -> bool {
        matches!(
            self.archetype,
            archetype::CALM
                | archetype::DEMORALIZE
                | archetype::FRENZY
                | archetype::TURN_UNDEAD
                | archetype::RALLY
                | archetype::REANIMATE
                | archetype::BANISH
                | archetype::COMMAND_SUMMONED
                | archetype::DISARM
        )
    }
}

/// One effect of a [`MagicItem`].
#[derive(Debug, Clone, PartialEq)]
pub struct ItemEffect {
    pub def: Arc<EffectDef>,
    pub magnitude: f32,
    /// Feet.
    pub area: u32,
    /// Seconds.
    pub duration: u32,
    pub conditions: Vec<Cond>,
}

impl ItemEffect {
    /// An effect with an area never affects the one who casts it, even
    /// on himself: it is centred on him and reaches the others (CK wiki
    /// "Spell", <https://ck.uesp.net/wiki/Spell>, and "Effect Item").
    /// What makes something in the world, a summon (the werewolf's howl
    /// has an area) or a hazard (Blizzard's, whose script places it),
    /// is still made: TODO(unverified), no source says who it is put on.
    pub fn spares_the_caster(&self) -> bool {
        self.area > 0
            && !matches!(
                self.def.archetype,
                archetype::SUMMON_CREATURE | archetype::SPAWN_HAZARD
            )
    }

    /// Its part of an auto-calculated cost; a concentration spell's
    /// effects count without their duration.
    pub fn cost(&self, concentration: bool) -> f32 {
        let or_one = |x: f32| if x > 0.0 { x } else { 1.0 };
        let duration = if concentration || self.def.flags & MGEF_NO_DURATION != 0 {
            0.0
        } else {
            self.duration as f32 / 10.0
        };
        let magnitude = if self.def.flags & MGEF_NO_MAGNITUDE != 0 {
            0.0
        } else {
            self.magnitude
        };
        (self.def.base_cost * (or_one(magnitude) * or_one(duration)).powf(1.1)).floor()
    }
}

/// What kind of record a [`MagicItem`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MagicKind {
    Spell,
    Enchantment,
    Scroll,
    Potion,
    Poison,
}

/// The hands (or voice slot) an `EQUP` gives a spell.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SpellSlot {
    #[default]
    Either,
    Left,
    Right,
    /// Both hands at once.
    Both,
    Voice,
}

impl SpellSlot {
    /// By the vanilla `EQUP` editor ids; anything else is either hand.
    pub fn named(edid: &str) -> SpellSlot {
        [
            ("LeftHand", SpellSlot::Left),
            ("RightHand", SpellSlot::Right),
            ("BothHands", SpellSlot::Both),
            ("Voice", SpellSlot::Voice),
        ]
        .into_iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(edid))
        .map_or(SpellSlot::Either, |(_, s)| s)
    }
}

/// A `SPEL`, `ENCH`, `SCRL` or `ALCH`, reduced.
#[derive(Debug, Clone, PartialEq)]
pub struct MagicItem {
    pub id: GlobalFormId,
    pub edid: String,
    pub kind: MagicKind,
    /// `SPIT` type ([`spell_type`]); a spell's for the others.
    pub spell_type: u32,
    pub flags: u32,
    /// The cost its record stores.
    pub stored_cost: f32,
    /// The stored cost is the cost (else it is worked out).
    pub manual_cost: bool,
    /// See [`casting`].
    pub casting: u32,
    /// See [`sky_records::magic::delivery`].
    pub delivery: u32,
    /// Seconds to charge before it goes.
    pub charge_time: f32,
    /// Units (0: none given).
    pub range: f32,
    /// The charge an item with this enchantment holds (`ENIT`).
    pub charge: f32,
    /// A staff's enchantment.
    pub staff: bool,
    /// `SPIT`: the perk that halves its cost (Novice Destruction...).
    pub casting_perk: Option<GlobalFormId>,
    /// Where it goes when equipped (`ETYP`).
    pub slot: SpellSlot,
    pub effects: Vec<ItemEffect>,
    /// This is the spell as a dual cast (`State::dual_cast_item`): it
    /// costs [`MagicSettings::dual_cost_mult`] times as much.
    pub dual_cast: bool,
}

/// What a potion made at play weighs (UESP "Skyrim:Alchemy").
pub const CREATED_ITEM_WEIGHT: f32 = 0.5;

impl MagicItem {
    pub(crate) fn is_disease(&self) -> bool {
        self.kind == MagicKind::Spell && self.spell_type == spell_type::DISEASE
    }

    pub(crate) fn is_ability(&self) -> bool {
        self.kind == MagicKind::Spell && self.spell_type == spell_type::ABILITY
    }

    /// An item of `kind` with no effects, fired and forgotten on self.
    pub(crate) fn blank(id: GlobalFormId, kind: MagicKind) -> MagicItem {
        MagicItem {
            id,
            edid: String::new(),
            kind,
            spell_type: spell_type::SPELL,
            flags: 0,
            stored_cost: 0.0,
            manual_cost: false,
            casting: casting::FIRE_AND_FORGET,
            delivery: sky_records::magic::delivery::SELF,
            charge_time: 0.0,
            range: 0.0,
            charge: 0.0,
            staff: false,
            casting_perk: None,
            slot: SpellSlot::Either,
            effects: Vec::new(),
            dual_cast: false,
        }
    }

    /// What it costs before the caster's skill: per cast, or per second
    /// for a concentration spell.
    pub fn base_cost(&self) -> f32 {
        if self.manual_cost {
            self.stored_cost
        } else {
            let c = self.concentration();
            self.effects.iter().map(|e| e.cost(c)).sum()
        }
    }

    /// The costliest effect: it decides the school.
    pub fn main_effect(&self) -> Option<&ItemEffect> {
        let c = self.concentration();
        self.effects.iter().max_by(|a, b| {
            a.cost(c)
                .total_cmp(&b.cost(c))
                .then(std::cmp::Ordering::Greater)
        })
    }

    /// The skill of its school.
    pub fn skill(&self) -> Option<&'static str> {
        self.main_effect().and_then(|e| e.def.skill)
    }

    pub fn makes_invisible(&self) -> bool {
        let unseen = |e: &ItemEffect| e.def.archetype == archetype::INVISIBILITY;
        self.effects.iter().any(unseen)
    }

    pub fn hostile(&self) -> bool {
        self.effects.iter().any(|e| e.def.hostile())
    }

    pub fn concentration(&self) -> bool {
        self.casting == casting::CONCENTRATION
    }

    /// The projectile it is sent as: the first its effects name.
    pub fn projectile(&self) -> Option<GlobalFormId> {
        self.effects.iter().find_map(|e| e.def.projectile)
    }

    /// A spell, a scroll or a staff's: what somebody casts.
    pub fn cast_by_hand(&self) -> bool {
        matches!(self.kind, MagicKind::Spell | MagicKind::Scroll) || self.staff
    }

    /// The largest area of its effects, in feet.
    pub fn area(&self) -> u32 {
        self.effects.iter().map(|e| e.area).max().unwrap_or(0)
    }

    /// The sound of `kind` ([`sky_records::magic::sound_type`]) of its
    /// first effect that has one.
    pub fn sound(&self, kind: u32) -> Option<GlobalFormId> {
        self.effects
            .iter()
            .find_map(|e| e.def.sounds.iter().find(|s| s.0 == kind).map(|s| s.1))
    }

    /// What its first effect with one shows on the caster's hands.
    pub fn casting_art(&self) -> Option<GlobalFormId> {
        self.effects.iter().find_map(|e| e.def.casting_art)
    }

    /// What an item with this enchantment shows: the shader and the art
    /// of its first effects that have one ("Enchant Shader" and "Enchant
    /// Art"). TODO(unverified): which effect gives it when an
    /// enchantment has several.
    pub fn enchant_look(&self) -> (Option<GlobalFormId>, Option<GlobalFormId>) {
        (
            self.effects.iter().find_map(|e| e.def.enchant_shader),
            self.effects.iter().find_map(|e| e.def.enchant_art),
        )
    }

    /// The light its first effect with one gives the caster's hands.
    pub fn casting_light(&self) -> Option<GlobalFormId> {
        self.effects.iter().find_map(|e| e.def.casting_light)
    }

    /// A ward spell: one of its effects builds `WardPower`.
    pub fn ward(&self) -> bool {
        self.effects.iter().any(|e| e.def.ward())
    }

    /// A ward stands against it: a spell (shouts and dragon breath
    /// included), a scroll or a staff's enchantment.
    pub fn warded(&self) -> bool {
        match self.kind {
            MagicKind::Spell => matches!(
                self.spell_type,
                spell_type::SPELL
                    | spell_type::VOICE
                    | spell_type::POWER
                    | spell_type::LESSER_POWER
            ),
            MagicKind::Scroll => true,
            MagicKind::Enchantment => self.staff,
            MagicKind::Potion | MagicKind::Poison => false,
        }
    }

    pub fn ignores_resistance(&self) -> bool {
        self.kind == MagicKind::Spell && self.flags & SPELL_IGNORE_RESISTANCE != 0
    }
}

/// An effect on an actor.
#[derive(Debug, Clone, PartialEq)]
pub struct ActiveEffect {
    /// Its number, never used twice in a game: the script object's.
    pub id: u32,
    /// The `MGEF`.
    pub effect: GlobalFormId,
    /// The item it came from.
    pub source: GlobalFormId,
    /// Its place in the item's effect list.
    pub index: u16,
    pub caster: Option<GlobalFormId>,
    /// After resistance.
    pub magnitude: f32,
    /// Seconds it lasts; None until dispelled (an ability).
    pub duration: Option<f32>,
    pub elapsed: f32,
    /// Kept up by a concentration spell (its damage is dealt as the spell
    /// is applied, not as time passes).
    pub concentration: bool,
}

/// The slowest the world's clock is let run (a modded magnitude near 0
/// would stop the game).
const MIN_TIME_RATE: f32 = 0.05;

/// What the game needs to know of the effects on an actor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MagicFlags {
    pub paralyzed: bool,
    /// Become Ethereal's effect is on it.
    pub ethereal: bool,
    pub calmed: bool,
    /// Demoralized: it flees.
    pub afraid: bool,
    pub frenzied: bool,
    /// A light spell is on it.
    pub light: bool,
    pub invisible: bool,
}

/// Something the game has to do for an effect.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MagicEvent {
    /// A stagger effect of `magnitude` reached `target` (Unrelenting
    /// Force's words: 0.75, 1.25, 1.5); from `caster`, who it is pushed
    /// away from.
    Stagger {
        target: GlobalFormId,
        caster: Option<GlobalFormId>,
        magnitude: f32,
    },
    /// A summon effect started: `creature` (an `NPC_`) for `seconds`;
    /// the caster keeps `limit` summons at most
    /// (`State::summon_limit`).
    Summon {
        caster: GlobalFormId,
        creature: GlobalFormId,
        seconds: f32,
        limit: usize,
    },
    /// A Spawn Hazard effect reached `target`: the hazard (`HAZD`) stands
    /// there, `caster`'s own.
    Hazard {
        target: GlobalFormId,
        caster: Option<GlobalFormId>,
        hazard: GlobalFormId,
    },
    /// A reanimation raised `corpse`; the caster keeps `limit` summoned
    /// or raised at once.
    Raised {
        caster: GlobalFormId,
        corpse: GlobalFormId,
        limit: usize,
    },
    /// A disarm effect reached `target`: its drawn weapon falls.
    Disarm { target: GlobalFormId },
    /// A banishing reached `target`: a summoned one goes.
    Banish { target: GlobalFormId },
    /// A command effect reached `target`: a summoned one is `caster`'s.
    Command {
        target: GlobalFormId,
        caster: GlobalFormId,
        limit: usize,
    },
    /// `target`'s ward took more than it had left and broke.
    WardBroken { target: GlobalFormId },
    /// `target`'s ward took `absorbed` of a spell's damage.
    WardHit { target: GlobalFormId, absorbed: f32 },
    /// A script pushed `target` away from `source` with `force`
    /// (`PushActorAway`; Unrelenting Force's last word pushes with 15).
    Push {
        source: GlobalFormId,
        target: GlobalFormId,
        force: f32,
    },
    /// `KnockAreaEffect`: a knock of `magnitude` (0..=1) to the actors
    /// within `radius` of `source`.
    Knock {
        source: GlobalFormId,
        magnitude: f32,
        radius: f32,
    },
}

/// A cast a script asked for (`Spell.Cast`, `RemoteCast`) that needs the
/// game: anything not cast on oneself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CastRequest {
    pub item: GlobalFormId,
    /// Where it leaves from.
    pub source: GlobalFormId,
    /// Who is blamed for it.
    pub caster: Option<GlobalFormId>,
    pub target: Option<GlobalFormId>,
}

/// An application of an item to a target ([`Runtime::apply_magic`](crate::Runtime::apply_magic)).
#[derive(Debug, Clone, Copy)]
pub struct Cast<'a> {
    pub item: &'a MagicItem,
    pub target: GlobalFormId,
    pub caster: Option<GlobalFormId>,
    /// A concentration spell: the seconds this application covers.
    pub seconds: Option<f32>,
    /// Reached only by the item's area: effects without one stay out.
    pub splash: bool,
}

/// What an application did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Applied {
    /// Effects put on the target.
    pub effects: usize,
    /// Effects its conditions, level or resistance kept off.
    pub kept_off: usize,
    /// A hostile effect was applied.
    pub hostile: bool,
    /// Health damage at once, before and after resistance (and
    /// difficulty).
    pub raw: f32,
    pub damage: f32,
    pub outcome: Option<HitOutcome>,
}

impl Default for Applied {
    fn default() -> Self {
        Applied {
            effects: 0,
            kept_off: 0,
            hostile: false,
            raw: 0.0,
            damage: 0.0,
            outcome: None,
        }
    }
}

/// What a script object of an effect stands for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EffectObject {
    pub target: GlobalFormId,
    pub caster: Option<GlobalFormId>,
    pub effect: GlobalFormId,
    pub source: GlobalFormId,
    pub magnitude: f32,
    pub duration: f32,
    /// When it ended (the real clock); None while it lasts.
    pub ended: Option<f64>,
}

/// Everything magic keeps.
#[derive(Default)]
pub(crate) struct MagicData {
    effects: HashMap<GlobalFormId, Option<Arc<EffectDef>>>,
    items: HashMap<GlobalFormId, Option<Arc<MagicItem>>>,
    /// Spells as dual casts (`State::dual_cast_item`), by spell.
    duals: HashMap<GlobalFormId, Option<Arc<MagicItem>>>,
    /// The projectiles spells fly as (`PROJ`).
    projectiles: HashMap<GlobalFormId, Option<Arc<sky_world::actors::ProjectileInfo>>>,
    /// Effects by target.
    pub(crate) active: HashMap<GlobalFormId, Vec<ActiveEffect>>,
    pub(crate) next_id: u32,
    /// The raised, by actor: an index of the Reanimate effects in
    /// `active` ([`crate::reanimate`]).
    pub(crate) raised: BTreeMap<GlobalFormId, Raised>,
    /// The invisibility effects: the actor by effect id, an index of
    /// `active`.
    pub(crate) unseen: BTreeMap<u32, GlobalFormId>,
    /// Actors whose abilities were applied.
    pub(crate) abilities: HashSet<GlobalFormId>,
    /// The spells in an actor's hands: left, right.
    pub(crate) hands: HashMap<GlobalFormId, [Option<GlobalFormId>; 2]>,
    /// Charge used up, by holder and weapon.
    /// The poison on a holder's weapon.
    pub(crate) poisons: BTreeMap<GlobalFormId, GlobalFormId>,
    /// Script objects of effects, by effect id.
    pub(crate) objects: HashMap<u32, EffectObject>,
    /// Effects whose scripts are to be attached, and those that ended.
    pub(crate) to_start: Vec<u32>,
    pub(crate) to_finish: Vec<u32>,
    /// Ended effects whose objects wait to be dropped, oldest first.
    pub(crate) ended: VecDeque<(u32, f64)>,
    /// Seconds until an actor's magicka comes back again.
    regen_wait: HashMap<GlobalFormId, f32>,
    /// What each accumulating effect (a ward) has built up so far, by
    /// effect id: it builds once, to its magnitude, and what it takes
    /// is not built again.
    built: HashMap<u32, f32>,
    /// The effects that came from a dual cast, by effect id
    /// (`EffectWasDualCast`); an effect leaves it as it ends
    /// ([`State::effect_ended`]).
    pub(crate) dual_effects: HashSet<u32>,
    /// Actors casting with both hands now (`IsDualCasting`, set by the
    /// game with [`State::set_dual_casting`]).
    pub(crate) dual_casting: BTreeSet<GlobalFormId>,
    /// Whether the effect whose conditions are being checked came from a
    /// dual cast.
    effect_dual: bool,
    /// The weapons bound spells put in hands ([`crate::bound`]).
    pub(crate) bound: Vec<BoundWeapon>,
    /// Who casts with which hand, while the cast goes out
    /// ([`State::set_cast_hand`]).
    pub(crate) cast_hand: Option<(GlobalFormId, usize)>,
    /// Seconds until the conditions are checked again.
    recheck_in: f32,
    /// Kept between frames so that a tick allocates nothing.
    scratch: Vec<GlobalFormId>,
    pub(crate) settings: MagicSettings,
    events: Vec<MagicEvent>,
    requests: Vec<CastRequest>,
    /// What the difficulty does to health the player takes from and
    /// loses to magic.
    difficulty: (f32, f32),
    /// Every item and effect was read ([`Runtime::warm_magic`](crate::Runtime::warm_magic)).
    warm: bool,
}

impl MagicData {
    /// Drops what is kept for the actor `id` (deleted; its effects have
    /// ended).
    pub(crate) fn forget_actor(&mut self, id: GlobalFormId) {
        for e in self.active.remove(&id).unwrap_or_default() {
            self.dual_effects.remove(&e.id);
        }
        self.dual_casting.remove(&id);
        self.raised.remove(&id);
        self.unseen.retain(|_, a| *a != id);
        self.abilities.remove(&id);
        self.hands.remove(&id);
        self.poisons.remove(&id);
        self.regen_wait.remove(&id);
        self.bound.retain(|b| b.actor != id);
    }

    /// Drops what was read of `ids` (forms made at play, read again from
    /// what crafting keeps).
    pub(crate) fn forget_items(&mut self, ids: &[GlobalFormId]) {
        for id in ids {
            self.items.remove(id);
        }
    }

    pub(crate) fn new(settings: MagicSettings) -> MagicData {
        MagicData {
            settings,
            difficulty: (1.0, 1.0),
            ..MagicData::default()
        }
    }
}

/// What a save keeps of magic.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MagicSnapshot {
    /// The last effect id given.
    pub next_id: u32,
    /// Effects by target, targets sorted.
    pub effects: Vec<(GlobalFormId, Vec<ActiveEffect>)>,
    /// Actors whose abilities were applied, sorted.
    pub abilities: Vec<GlobalFormId>,
    /// Spells in hands (left, right) by actor, sorted.
    pub hands: Vec<(GlobalFormId, [Option<GlobalFormId>; 2])>,
    /// Charge used up: holder, weapon, amount. Read from a save from
    /// before the copies ([`crate::copies`]); a new one holds none.
    pub charges: Vec<(GlobalFormId, GlobalFormId, f32)>,
    /// Poisoned weapons: holder, poison.
    pub poisons: Vec<(GlobalFormId, GlobalFormId)>,
    /// The effects (by id) that came from a dual cast, sorted: what
    /// `EffectWasDualCast` tells of them.
    pub dual_effects: Vec<u32>,
    /// The bound weapons in hands, by their effects' ids.
    pub bound: Vec<BoundWeapon>,
}

impl MagicSnapshot {
    /// Leaves out what is kept for the actors `gone`.
    pub(crate) fn leave_out(&mut self, gone: &HashSet<GlobalFormId>) {
        self.effects.retain(|(a, _)| !gone.contains(a));
        self.abilities.retain(|a| !gone.contains(a));
        self.hands.retain(|(a, _)| !gone.contains(a));
        self.charges.retain(|(h, _, _)| !gone.contains(h));
        self.poisons.retain(|(h, _)| !gone.contains(h));
        let kept: HashSet<u32> = self
            .effects
            .iter()
            .flat_map(|(_, l)| l.iter().map(|e| e.id))
            .collect();
        self.dual_effects.retain(|id| kept.contains(id));
        self.bound.retain(|b| kept.contains(&b.effect));
    }
}

impl MagicData {
    /// Every field is named: one added later fails to compile until it
    /// is saved or marked as not needing it.
    pub(crate) fn snapshot(&self) -> MagicSnapshot {
        let MagicData {
            // Records, read again on demand.
            effects: _,
            items: _,
            duals: _,
            projectiles: _,
            active,
            next_id,
            abilities,
            hands,
            poisons,
            dual_effects,
            bound,
            // Made again from the effects.
            raised: _,
            unseen: _,
            objects: _,
            // Dealt with within the frame.
            to_start: _,
            to_finish: _,
            ended: _,
            // A fraction of a second.
            regen_wait: _,
            // A ward restored counts as built up.
            built: _,
            // Casting is not saved: nobody holds a cast across a load.
            dual_casting: _,
            effect_dual: _,
            cast_hand: _,
            recheck_in: _,
            scratch: _,
            // Read from the load order; set by the game.
            settings: _,
            difficulty: _,
            // Requests of the frame the save was made in are not replayed.
            events: _,
            requests: _,
            warm: _,
        } = self;
        let mut effects: Vec<_> = active.iter().map(|(&a, l)| (a, l.clone())).collect();
        effects.sort_unstable_by_key(|e| e.0);
        let mut abilities: Vec<_> = abilities.iter().copied().collect();
        abilities.sort_unstable();
        let mut hands: Vec<_> = hands.iter().map(|(&a, &h)| (a, h)).collect();
        hands.sort_unstable_by_key(|h| h.0);
        MagicSnapshot {
            next_id: *next_id,
            effects,
            abilities,
            hands,
            charges: Vec::new(),
            poisons: poisons.iter().map(|(&h, &p)| (h, p)).collect(),
            dual_effects: {
                let mut d: Vec<u32> = dual_effects.iter().copied().collect();
                d.sort_unstable();
                d
            },
            bound: bound.clone(),
        }
    }
}

impl State {
    /// Puts a save's magic back. A save is untrusted: effects of forms
    /// that are not magic effects, on things that are not actors, with
    /// numbers that are not finite or an id used twice are dropped, and
    /// the bounds hold.
    pub(crate) fn restore_magic(&mut self, snap: &MagicSnapshot) {
        let m = &mut self.magic;
        m.active.clear();
        m.abilities.clear();
        m.hands.clear();
        m.poisons.clear();
        m.objects.clear();
        m.raised.clear();
        m.unseen.clear();
        m.to_start.clear();
        m.to_finish.clear();
        m.ended.clear();
        m.regen_wait.clear();
        m.built.clear();
        m.dual_effects.clear();
        m.dual_casting.clear();
        m.bound.clear();
        m.cast_hand = None;
        m.effect_dual = false;
        m.events.clear();
        m.requests.clear();
        // Temporary modifiers come from the effects only.
        for v in self.actors.values.values_mut() {
            for s in v.values.values_mut() {
                s.temporary = 0.0;
            }
        }
        let mut seen = HashSet::new();
        let mut last = snap.next_id;
        for (target, list) in snap.effects.iter().take(MAX_AFFECTED) {
            if !self.is_living_kind(*target) || self.magic.active.contains_key(target) {
                continue;
            }
            let mut kept = Vec::new();
            for e in list.iter().take(MAX_EFFECTS) {
                let fine = e.magnitude.is_finite()
                    && e.elapsed.is_finite()
                    && e.elapsed >= 0.0
                    && e.duration.is_none_or(|d| d.is_finite() && d >= 0.0)
                    && e.id != 0;
                if !fine || seen.contains(&e.id) {
                    continue;
                }
                let Some(def) = self.magic_effect(e.effect) else {
                    continue;
                };
                seen.insert(e.id);
                last = last.max(e.id);
                if def.archetype == archetype::INVISIBILITY {
                    self.magic.unseen.insert(e.id, *target);
                }
                if def.archetype == archetype::REANIMATE
                    && *target != self.player
                    && let Some(caster) = e.caster.filter(|c| c != target)
                {
                    let effect = e.id;
                    let raised = Raised { effect, caster };
                    self.magic.raised.insert(*target, raised);
                }
                if !def.scripts.is_empty() {
                    self.magic.objects.insert(
                        e.id,
                        EffectObject {
                            target: *target,
                            caster: e.caster,
                            effect: e.effect,
                            source: e.source,
                            magnitude: e.magnitude,
                            duration: e.duration.unwrap_or(0.0),
                            ended: None,
                        },
                    );
                }
                kept.push(e.clone());
            }
            if !kept.is_empty() {
                self.magic.active.insert(*target, kept);
            }
        }
        self.magic.next_id = last;
        // What a save says came from a dual cast, of the effects kept.
        self.magic.dual_effects = snap
            .dual_effects
            .iter()
            .copied()
            .filter(|id| seen.contains(id))
            .collect();
        // A weapon of an effect that was kept; the inventory has it.
        self.magic.bound = snap
            .bound
            .iter()
            .copied()
            .filter(|b| seen.contains(&b.effect))
            .collect();
        self.magic.abilities = snap.abilities.iter().copied().take(MAX_AFFECTED).collect();
        for &(actor, hands) in snap.hands.iter().take(MAX_AFFECTED) {
            for (hand, spell) in hands.into_iter().enumerate() {
                if spell.is_some() {
                    self.put_spell(actor, hand, spell);
                }
            }
        }
        for &(holder, poison) in snap.poisons.iter().take(MAX_CHARGES) {
            self.poison_weapon(holder, poison);
        }
        let mut targets: Vec<GlobalFormId> = self.magic.active.keys().copied().collect();
        targets.sort_unstable();
        for t in targets {
            self.recompute_temporary(t);
        }
    }
}

/// The spells a script or a save can put in one actor's hands: an index
/// into the actor's two hands.
pub const HAND_LEFT: usize = 0;
pub const HAND_RIGHT: usize = 1;

fn name_of(index: i32) -> Option<&'static str> {
    crate::conditions::actor_value_name(index)
}

impl State {
    // -------------------------------------------------------- records

    /// The `MGEF` `id`, reduced; None for anything else.
    pub fn magic_effect(&mut self, id: GlobalFormId) -> Option<Arc<EffectDef>> {
        if let Some(e) = self.magic.effects.get(&id) {
            return e.clone();
        }
        let world = self.world.clone();
        let order = world.load_order();
        let loaded = world.with_record(id, |info, body| {
            if info.signature.0 != *b"MGEF" {
                return Ok(None);
            }
            let m = Mgef::decode(body, info.localized)?;
            let Some(d) = m.data else {
                return Ok(None);
            };
            let res = |f: sky_records::FormRef| {
                f.resolve(order, info.plugin)
                    .ok()
                    .filter(|g| *g != GlobalFormId::NULL)
            };
            Ok::<_, sky_records::DecodeError>(Some(EffectDef {
                id,
                edid: m.edid.to_string(),
                flags: d.flags,
                base_cost: if d.base_cost.is_finite() {
                    d.base_cost.max(0.0)
                } else {
                    0.0
                },
                archetype: d.archetype,
                actor_value: name_of(d.actor_value),
                second_actor_value: name_of(d.second_actor_value),
                second_weight: if d.second_weight.is_finite() {
                    d.second_weight
                } else {
                    0.0
                },
                resist: name_of(d.resist),
                skill: name_of(d.skill),
                minimum_skill: d.minimum_skill,
                skill_usage_mult: if d.skill_usage_mult.is_finite() {
                    d.skill_usage_mult.max(0.0)
                } else {
                    0.0
                },
                associated: res(d.associated),
                projectile: res(d.projectile),
                explosion: res(d.explosion),
                casting_art: res(d.casting_art),
                hit_art: res(d.hit_art),
                hit_shader: res(d.hit_shader),
                enchant_shader: res(d.enchant_shader),
                enchant_art: res(d.enchant_art),
                impact_data: res(d.impact_data),
                perk: res(d.perk),
                dual: res(d.dual_casting_art).and_then(|dual| {
                    // The `DUAL` is a record of its own.
                    let r = world.with_record(dual, |i, b| {
                        if i.signature.0 != *b"DUAL" {
                            return None;
                        }
                        let r = sky_records::Dual::decode(b, i.localized).ok()?;
                        let res = |f: sky_records::FormRef| {
                            f.resolve(order, i.plugin)
                                .ok()
                                .filter(|g| *g != GlobalFormId::NULL)
                        };
                        Some(DualCast {
                            projectile: res(r.projectile),
                            explosion: res(r.explosion),
                            hit_shader: res(r.effect_shader),
                            hit_art: res(r.hit_art),
                            impact_data: res(r.impact_data),
                            scale: if d.dual_casting_scale.is_finite() {
                                d.dual_casting_scale.max(0.0)
                            } else {
                                1.0
                            },
                            inherit: r.inherit_scale,
                        })
                    });
                    r.and_then(Result::ok).flatten()
                }),
                projectile_scale: 1.0,
                explosion_scale: 1.0,
                hit_art_scale: 1.0,
                casting_light: res(d.casting_light),
                sounds: m
                    .sounds
                    .iter()
                    .filter_map(|&(kind, f)| Some((kind, res(f)?)))
                    .collect(),
                casting: d.casting,
                delivery: d.delivery,
                keywords: m.keywords.forms.iter().filter_map(|&k| res(k)).collect(),
                conditions: m.conditions.iter().map(|c| Cond::resolve(c, res)).collect(),
                scripts: Vec::new(),
            }))
        });
        let def = match loaded {
            Some(Ok(Ok(Some(mut d)))) => {
                match crate::scripts::own_scripts(&world, id) {
                    Ok(s) => d.scripts = crate::scripts::attachable(s),
                    Err(e) => self.data_errors.push(format!("{id:?} scripts: {e}")),
                }
                Some(Arc::new(d))
            }
            Some(Ok(Err(e))) => {
                self.data_errors.push(format!("{id:?}: {e}"));
                None
            }
            Some(Err(e)) => {
                self.data_errors.push(format!("{id:?}: {e}"));
                None
            }
            _ => None,
        };
        self.magic.effects.insert(id, def.clone());
        def
    }

    /// The `SPEL`, `ENCH`, `SCRL` or `ALCH` `id`, reduced; None for
    /// anything else. An effect whose `MGEF` is missing is left out.
    pub fn magic_item(&mut self, id: GlobalFormId) -> Option<Arc<MagicItem>> {
        if let Some(i) = self.magic.items.get(&id) {
            return i.clone();
        }
        if id.plugin_index() == crate::conditions::CREATED_PLUGIN {
            let made = self.created_magic_item(id).map(Arc::new);
            if made.is_some() {
                self.magic.items.insert(id, made.clone());
            }
            return made;
        }
        /// An item before its effects' `MGEF`s are looked up.
        struct Raw {
            item: MagicItem,
            effects: Vec<(GlobalFormId, f32, u32, u32, Vec<Cond>)>,
        }
        let world = self.world.clone();
        let order = world.load_order();
        // The `EQUP` by its editor id, so a mod's copy counts too.
        let slot_of = |equip: Option<GlobalFormId>| {
            equip
                .and_then(|e| world.edid_of(e))
                .map_or(SpellSlot::Either, |e| SpellSlot::named(&e))
        };
        let loaded = world.with_record(id, |info, body| {
            let res = |f: sky_records::FormRef| {
                f.resolve(order, info.plugin)
                    .ok()
                    .filter(|g| *g != GlobalFormId::NULL)
            };
            let finite = |x: f32| if x.is_finite() { x.max(0.0) } else { 0.0 };
            let effects = |list: &[sky_records::EffectItem<'_>]| {
                list.iter()
                    .filter_map(|e| {
                        Some((
                            res(e.effect)?,
                            finite(e.magnitude),
                            e.area,
                            e.duration,
                            e.conditions.iter().map(|c| Cond::resolve(c, res)).collect(),
                        ))
                    })
                    .collect()
            };
            let blank = |edid: &str, kind| MagicItem {
                id,
                edid: edid.to_owned(),
                kind,
                spell_type: spell_type::SPELL,
                flags: 0,
                stored_cost: 0.0,
                manual_cost: false,
                casting: casting::FIRE_AND_FORGET,
                delivery: sky_records::magic::delivery::SELF,
                charge_time: 0.0,
                range: 0.0,
                charge: 0.0,
                staff: false,
                casting_perk: None,
                slot: SpellSlot::Either,
                effects: Vec::new(),
                dual_cast: false,
            };
            let spit = |item: &mut MagicItem, d: sky_records::magic::SpellData| {
                item.spell_type = d.spell_type;
                item.flags = d.flags;
                item.stored_cost = d.cost as f32;
                item.manual_cost = d.flags & SPELL_MANUAL_COST != 0;
                item.casting = d.casting;
                item.delivery = d.delivery;
                item.charge_time = finite(d.charge_time).min(60.0);
                item.range = finite(d.range);
                item.casting_perk = res(d.half_cost_perk);
            };
            Ok::<_, sky_records::DecodeError>(match &info.signature.0 {
                b"SPEL" => {
                    let s = Spel::decode(body, info.localized)?;
                    let mut item = blank(&s.edid, MagicKind::Spell);
                    if let Some(d) = s.data {
                        spit(&mut item, d);
                    }
                    item.slot = slot_of(s.equip_type.and_then(res));
                    Some(Raw {
                        item,
                        effects: effects(&s.effects),
                    })
                }
                b"SCRL" => {
                    let s = Scrl::decode(body, info.localized)?;
                    let mut item = blank(&s.edid, MagicKind::Scroll);
                    if let Some(d) = s.data {
                        spit(&mut item, d);
                    }
                    item.slot = slot_of(s.equip_type.and_then(res));
                    // A scroll costs no magicka.
                    item.manual_cost = true;
                    item.stored_cost = 0.0;
                    Some(Raw {
                        item,
                        effects: effects(&s.effects),
                    })
                }
                b"ENCH" => {
                    let e = Ench::decode(body, info.localized)?;
                    let mut item = blank(&e.edid, MagicKind::Enchantment);
                    if let Some(d) = e.data {
                        item.flags = d.flags;
                        item.stored_cost = d.cost.max(0) as f32;
                        item.manual_cost = d.flags & ENCH_MANUAL_COST != 0;
                        item.casting = d.casting;
                        item.delivery = d.delivery;
                        item.charge_time = finite(d.charge_time).min(60.0);
                        item.charge = d.amount.max(0) as f32;
                        item.staff = d.enchant_type == sky_records::magic::ENCH_TYPE_STAFF;
                    }
                    Some(Raw {
                        item,
                        effects: effects(&e.effects),
                    })
                }
                b"ALCH" => {
                    let a = Alch::decode(body, info.localized)?;
                    let flags = a.data.map_or(0, |d| d.flags);
                    let kind = if flags & ALCH_POISON != 0 {
                        MagicKind::Poison
                    } else {
                        MagicKind::Potion
                    };
                    let mut item = blank(&a.edid, kind);
                    item.flags = flags;
                    item.manual_cost = true;
                    let list =
                        effect_items(&a.subrecords).map_err(|kind| sky_records::DecodeError {
                            record: info.signature,
                            form_id: body.form_id,
                            subrecord: None,
                            kind,
                        })?;
                    Some(Raw {
                        item,
                        effects: effects(&list),
                    })
                }
                _ => None,
            })
        });
        let raw = match loaded {
            Some(Ok(Ok(r))) => r,
            Some(Ok(Err(e))) => {
                self.data_errors.push(format!("{id:?}: {e}"));
                None
            }
            Some(Err(e)) => {
                self.data_errors.push(format!("{id:?}: {e}"));
                None
            }
            None => None,
        };
        let item = raw.map(|Raw { mut item, effects }| {
            for (effect, magnitude, area, duration, conditions) in effects {
                if let Some(def) = self.magic_effect(effect) {
                    item.effects.push(ItemEffect {
                        def,
                        magnitude,
                        area,
                        duration,
                        conditions,
                    });
                }
            }
            Arc::new(item)
        });
        self.magic.items.insert(id, item.clone());
        item
    }

    /// Reads every spell, enchantment, scroll, potion and magic effect of
    /// the load order, so that no cast has to (call it off the frame;
    /// once is enough). Returns how many items it knows.
    pub fn warm_magic(&mut self) -> usize {
        if !self.magic.warm {
            self.magic.warm = true;
            let world = self.world.clone();
            for sig in [*b"MGEF", *b"SPEL", *b"ENCH", *b"SCRL", *b"ALCH"] {
                for id in world.ids_with_signature(sig) {
                    if sig == *b"MGEF" {
                        if let Some(p) = self.magic_effect(id).and_then(|e| e.projectile) {
                            self.spell_projectile(p);
                        }
                    } else {
                        self.magic_item(id);
                    }
                }
            }
        }
        self.magic.items.values().flatten().count()
    }

    /// How the projectile `id` (a `PROJ`) flies; None for anything else.
    pub fn spell_projectile(
        &mut self,
        id: GlobalFormId,
    ) -> Option<Arc<sky_world::actors::ProjectileInfo>> {
        use sky_world::actors::{ActorRecords, Form};
        if let Some(p) = self.magic.projectiles.get(&id) {
            return p.clone();
        }
        let p = match self.world.form(id) {
            Some(Form::Projectile(p)) => Some(Arc::new(p)),
            _ => None,
        };
        self.magic.projectiles.insert(id, p.clone());
        p
    }

    /// `actor`'s combat style (`CSTY`): how much
    /// it likes melee, magic, bows, and how it fights. None without one.
    pub fn combat_style(&mut self, actor: GlobalFormId) -> Option<sky_records::magic::CombatStyle> {
        let style = self.actor_facts(actor)?.combat_style?;
        self.combat_style_record(style)
    }

    /// The `CSTY` record `style`, if it is one.
    pub fn combat_style_record(
        &mut self,
        style: GlobalFormId,
    ) -> Option<sky_records::magic::CombatStyle> {
        use sky_world::actors::{ActorRecords, Form};
        match self.world.form(style) {
            Some(Form::CombatStyle(s)) => Some(s),
            _ => None,
        }
    }

    /// The first spell, scroll, enchantment or potion with this editor
    /// id (any case). Reads them all: for the start of a run.
    pub fn find_magic_item(&mut self, edid: &str) -> Option<Arc<MagicItem>> {
        self.warm_magic();
        let mut found: Vec<&Arc<MagicItem>> = self
            .magic
            .items
            .values()
            .flatten()
            .filter(|i| i.edid.eq_ignore_ascii_case(edid))
            .collect();
        found.sort_by_key(|i| i.id);
        found.first().map(|i| Arc::clone(i))
    }

    // ----------------------------------------------------------- cost

    /// What casting `item` costs `caster` in magicka: per cast, or per
    /// second for a concentration spell (see the module docs).
    pub fn spell_cost(&mut self, caster: GlobalFormId, item: &MagicItem) -> f32 {
        let base = item.base_cost();
        if !matches!(item.kind, MagicKind::Spell) || base <= 0.0 {
            return 0.0;
        }
        // Powers and abilities are free.
        if !matches!(item.spell_type, spell_type::SPELL) {
            return 0.0;
        }
        let skill = item
            .skill()
            .and_then(|s| self.av_get(caster, s))
            .unwrap_or(0.0)
            .max(0.0);
        let s = self.magic.settings;
        let share = if caster == self.player {
            1.0 - (skill * s.pc_cost_base).powf(s.pc_cost_scale)
        } else {
            1.0 - s.npc_cost_mult * (skill / 100.0).min(1.0).powf(s.npc_cost_scale)
        };
        // The caster's perks: the school's novice to master perks halve
        // it, and fortify enchantments scale it by an actor value.
        let cost = base * share.clamp(0.0, 1.0);
        let cost = self
            .perk_value(
                caster,
                sky_records::perk::entry_point::MOD_SPELL_COST,
                cost,
                [Some(item.id), None],
            )
            .max(0.0);
        // Both hands at once cost more than the sum of one's.
        if item.dual_cast {
            cost * s.dual_cost_mult
        } else {
            cost
        }
    }

    /// How many creatures `caster` keeps summoned with the spell `spell`:
    /// one, and what the "Mod Commanded Actor Limit" entry points of its
    /// perks make of that (Twin Souls adds one for conjuration spells;
    /// Durnehviir's perk sets 5). At least one, at most
    /// [`MAX_SUMMONS_PER_CASTER`].
    pub fn summon_limit(&mut self, caster: GlobalFormId, spell: GlobalFormId) -> usize {
        let n = self.perk_value(
            caster,
            sky_records::perk::entry_point::MOD_COMMANDED_ACTOR_LIMIT,
            1.0,
            [Some(spell), None],
        );
        if n.is_finite() {
            (n.round() as usize).clamp(1, MAX_SUMMONS_PER_CASTER)
        } else {
            1
        }
    }

    /// Whether `caster` may cast `item` with both hands at once: a spell
    /// of the player's kind (not a power, a scroll or a staff) that is not
    /// marked "no dual cast", and the caster has a perk that allows it
    /// ("Can Dual Cast Spell": each school's Dual Casting perk, for the
    /// spells of its school).
    pub fn can_dual_cast(&mut self, caster: GlobalFormId, item: &MagicItem) -> bool {
        item.kind == MagicKind::Spell
            && item.spell_type == spell_type::SPELL
            && !item.staff
            && item.flags & SPELL_NO_DUAL_CAST == 0
            && self.perk_value(
                caster,
                sky_records::perk::entry_point::CAN_DUAL_CAST_SPELL,
                0.0,
                [Some(item.id), None],
            ) > 0.0
    }

    /// `item` as a dual cast by `caster`: its effects' magnitudes (their
    /// durations for those that have no magnitude) times
    /// `fMagicDualCastingEffectivenessBase`, its charge time times
    /// `fMagicDualCastingTimeMult`, its cost times
    /// `fMagicDualCastingCostMult` ([`State::spell_cost`]), what the
    /// effects' dual cast data replaces, and the dual casting scale. None
    /// when `caster` cannot dual cast it ([`State::can_dual_cast`]).
    ///
    /// TODO(unverified): that the effectiveness scales the magnitude (and
    /// the duration of an effect without magnitude) and the time mult the
    /// charge time; the original's rule is not documented publicly, only
    /// the settings.
    pub fn dual_cast_item(
        &mut self,
        caster: GlobalFormId,
        item: &Arc<MagicItem>,
    ) -> Option<Arc<MagicItem>> {
        if item.dual_cast || !self.can_dual_cast(caster, item) {
            return None;
        }
        if let Some(d) = self.magic.duals.get(&item.id) {
            return d.clone();
        }
        let s = self.magic.settings;
        let mut d = (**item).clone();
        // The cost is the spell's own times the setting, not worked out
        // again from the stronger effects.
        d.stored_cost = item.base_cost();
        d.manual_cost = true;
        d.dual_cast = true;
        d.charge_time *= s.dual_time_mult;
        for e in &mut d.effects {
            let no_magnitude = e.def.flags & MGEF_NO_MAGNITUDE != 0 || !e.def.modifies();
            // A mind spell's magnitude is the level it reaches; a
            // reanimation lasts longer and reaches no higher (its `MGEF`s
            // are flagged "Power Affects Duration", Banish and Command
            // "Magnitude"; UESP "Skyrim:Magic Overview", dual-casting).
            let longer = !e.def.level_capped() || e.def.archetype == archetype::REANIMATE;
            if no_magnitude && longer {
                e.duration = (e.duration as f32 * s.dual_effect_mult).min(u32::MAX as f32) as u32;
            } else {
                e.magnitude *= s.dual_effect_mult;
            }
            e.def = Arc::new(e.def.dual_cast());
        }
        if self.magic.duals.len() >= MAX_DUAL_ITEMS {
            self.magic.duals.clear();
        }
        let d = Some(Arc::new(d));
        self.magic.duals.insert(item.id, d.clone());
        d
    }

    /// Takes `amount` magicka from `caster` when it has that much;
    /// magicka then waits `fDamagedMagickaRegenDelay` to come back.
    pub fn spend_magicka(&mut self, caster: GlobalFormId, amount: f32) -> bool {
        if amount <= 0.0 || self.is_god(caster) {
            return true;
        }
        if self.av_get(caster, MAGICKA).is_none_or(|m| m < amount) {
            return false;
        }
        if let Some(s) = self.actor_values(caster).and_then(|v| v.entry(MAGICKA)) {
            s.damage -= amount;
        }
        self.magicka_spent(caster);
        true
    }

    fn magicka_spent(&mut self, actor: GlobalFormId) {
        let wait = self.magic.settings.magicka_regen_delay;
        if wait > 0.0 && self.magic.regen_wait.len() < MAX_AFFECTED {
            self.magic.regen_wait.insert(actor, wait);
        }
    }

    /// Whether `actor`'s magicka waits before it comes back.
    pub(crate) fn magicka_waits(&self, actor: GlobalFormId) -> bool {
        self.magic.regen_wait.contains_key(&actor)
    }

    /// Puts `poison` (an `ALCH` poison) on `holder`'s weapon: its next
    /// hit carries it. False for anything that is not a poison.
    pub fn poison_weapon(&mut self, holder: GlobalFormId, poison: GlobalFormId) -> bool {
        let ok = self
            .magic_item(poison)
            .is_some_and(|i| i.kind == MagicKind::Poison);
        if ok
            && (self.magic.poisons.len() < MAX_CHARGES || self.magic.poisons.contains_key(&holder))
        {
            self.magic.poisons.insert(holder, poison);
        }
        ok
    }

    /// The poison on `holder`'s weapon, if any.
    pub fn poison_of(&self, holder: GlobalFormId) -> Option<GlobalFormId> {
        self.magic.poisons.get(&holder).copied()
    }

    /// Takes the poison off `holder`'s weapon (a hit used it).
    pub fn take_poison(&mut self, holder: GlobalFormId) -> Option<GlobalFormId> {
        self.magic.poisons.remove(&holder)
    }

    // ---------------------------------------------------------- hands

    /// The spell in `actor`'s hand ([`HAND_LEFT`], [`HAND_RIGHT`]).
    pub fn equipped_spell(&self, actor: GlobalFormId, hand: usize) -> Option<GlobalFormId> {
        self.magic
            .hands
            .get(&actor)
            .and_then(|h| h.get(hand).copied().flatten())
    }

    /// Puts `spell` (or nothing) in `actor`'s hand; false for a form that
    /// is not a spell or a hand that does not exist.
    pub fn equip_spell(
        &mut self,
        actor: GlobalFormId,
        hand: usize,
        spell: Option<GlobalFormId>,
    ) -> bool {
        let held = |st: &State| [HAND_LEFT, HAND_RIGHT].map(|h| st.equipped_spell(actor, h));
        let before = held(self);
        let done = self.put_spell(actor, hand, spell);
        let after = held(self);
        // What leaves a hand is told before what comes into one (CK wiki
        // "OnObjectEquipped - Actor").
        for (old, new) in before.into_iter().zip(after) {
            if let Some(old) = old.filter(|&o| Some(o) != new) {
                self.note_readied(actor, old, false);
            }
        }
        for (old, new) in before.into_iter().zip(after) {
            if let Some(new) = new.filter(|&n| Some(n) != old) {
                self.note_readied(actor, new, true);
            }
        }
        done
    }

    /// [`State::equip_spell`] with no script hearing of it: a save's hands.
    fn put_spell(&mut self, actor: GlobalFormId, hand: usize, spell: Option<GlobalFormId>) -> bool {
        if hand > HAND_RIGHT {
            return false;
        }
        if let Some(s) = spell
            && self
                .magic_item(s)
                .is_none_or(|i| !matches!(i.kind, MagicKind::Spell | MagicKind::Scroll))
        {
            return false;
        }
        let known = self.magic.hands.contains_key(&actor);
        if !known && (spell.is_none() || self.magic.hands.len() >= MAX_AFFECTED) {
            return spell.is_none();
        }
        let hands = self.magic.hands.entry(actor).or_default();
        hands[hand] = spell;
        if hands.iter().all(Option::is_none) {
            self.magic.hands.remove(&actor);
        }
        true
    }

    /// A script's `EquipSpell`: as [`State::equip_spell`], but a spell of
    /// both hands takes both, and one that was there leaves both.
    pub fn equip_spell_by_slot(
        &mut self,
        actor: GlobalFormId,
        hand: usize,
        spell: GlobalFormId,
    ) -> bool {
        if hand > HAND_RIGHT {
            return false;
        }
        let Some(item) = self
            .magic_item(spell)
            .filter(|i| matches!(i.kind, MagicKind::Spell | MagicKind::Scroll))
        else {
            return false;
        };
        if item.slot == SpellSlot::Both {
            return self.equip_spell(actor, HAND_LEFT, Some(spell))
                && self.equip_spell(actor, HAND_RIGHT, Some(spell));
        }
        self.clear_spell_slot(actor, hand);
        self.equip_spell(actor, hand, Some(spell))
    }

    /// Empties `hand`, and the other with it when its spell is one of
    /// both hands.
    pub fn clear_spell_slot(&mut self, actor: GlobalFormId, hand: usize) {
        let Some(spell) = self.equipped_spell(actor, hand) else {
            return;
        };
        if self
            .magic_item(spell)
            .is_some_and(|i| i.slot == SpellSlot::Both)
        {
            self.equip_spell(actor, HAND_LEFT, None);
            self.equip_spell(actor, HAND_RIGHT, None);
        } else {
            self.equip_spell(actor, hand, None);
        }
    }

    /// `RemoveSpell`: true when the actor had it. Its effects on the
    /// actor end, and it leaves the actor's hands.
    pub fn remove_spell(&mut self, actor: GlobalFormId, spell: GlobalFormId) -> bool {
        let had = self.has_spell(actor, spell) == Some(true)
            && self
                .actor_state(actor)
                .is_some_and(|a| a.spells.remove(&spell));
        if had {
            if actor == self.player {
                self.forget_favorite(spell);
            }
            self.dispel_where(actor, |e| e.source == spell && e.caster == Some(actor));
            if self.shouts.equipped.get(&actor) == Some(&spell) {
                self.set_voice(actor, None);
            }
            for hand in [HAND_LEFT, HAND_RIGHT] {
                if self.equipped_spell(actor, hand) == Some(spell) {
                    self.equip_spell(actor, hand, None);
                }
            }
        }
        had
    }

    /// The spells `actor` has (its base's, its race's, those added and
    /// its aliases').
    pub fn actor_spells(&mut self, actor: GlobalFormId) -> Vec<GlobalFormId> {
        let mut spells: Vec<GlobalFormId> = self
            .peek_state(actor)
            .map(|a| a.spells.iter().copied().collect())
            .unwrap_or_default();
        for spell in self.alias_spells(actor) {
            if !spells.contains(&spell) {
                spells.push(spell);
            }
        }
        spells
    }

    /// Applies the abilities `actor` has, once (see the module docs).
    pub fn ensure_abilities(&mut self, actor: GlobalFormId) {
        if self.magic.abilities.contains(&actor) || self.magic.abilities.len() >= MAX_AFFECTED {
            return;
        }
        if !self.is_living_kind(actor) {
            return;
        }
        self.magic.abilities.insert(actor);
        for spell in self.actor_spells(actor) {
            self.apply_ability(actor, spell);
        }
        // What its perks give: an actor has them from its record, where
        // nothing added them one by one.
        for spell in self.perk_abilities(actor) {
            if self.has_spell(actor, spell) == Some(false)
                && self.actor_state(actor).is_some_and(|a| {
                    a.spells.len() < crate::actors::MAX_ENTRIES && a.spells.insert(spell)
                })
            {
                self.apply_ability(actor, spell);
            }
        }
        // Nothing to apply decided nothing: asked again at the level it
        // is decided at, which may give it an ability.
        if self.is_undecided(actor) {
            self.magic.abilities.remove(&actor);
        }
    }

    /// Applies `spell` to `actor` when it is an ability.
    pub(crate) fn apply_ability(&mut self, actor: GlobalFormId, spell: GlobalFormId) {
        let Some(item) = self.magic_item(spell) else {
            return;
        };
        if item.is_ability() {
            self.apply_magic(Cast {
                item: &item,
                target: actor,
                caster: Some(actor),
                seconds: None,
                splash: false,
            });
        }
    }

    // -------------------------------------------------------- effects

    /// The effects on `actor`, oldest first.
    pub fn active_effects(&self, actor: GlobalFormId) -> &[ActiveEffect] {
        self.magic.active.get(&actor).map_or(&[], Vec::as_slice)
    }

    /// `HasMagicEffect`.
    pub fn has_magic_effect(&self, actor: GlobalFormId, effect: GlobalFormId) -> bool {
        self.active_effects(actor)
            .iter()
            .any(|e| e.effect == effect)
    }

    /// Whether an effect with `keyword` is on `actor`.
    pub fn has_magic_effect_keyword(&mut self, actor: GlobalFormId, keyword: GlobalFormId) -> bool {
        let effects: Vec<GlobalFormId> = self
            .active_effects(actor)
            .iter()
            .map(|e| e.effect)
            .collect();
        effects.into_iter().any(|e| {
            self.magic_effect(e)
                .is_some_and(|d| d.keywords.contains(&keyword))
        })
    }

    /// What the game reads of the effects on `actor`.
    pub fn magic_flags(&mut self, actor: GlobalFormId) -> MagicFlags {
        let mut f = MagicFlags::default();
        if !self.magic.active.contains_key(&actor) {
            return f;
        }
        // The definition of an effect on an actor was read when it was
        // put there (or restored).
        let defs = &self.magic.effects;
        for e in self.active_effects(actor) {
            let def = defs.get(&e.effect).and_then(|d| d.as_ref());
            match def.map(|d| d.archetype) {
                Some(archetype::PARALYSIS) => f.paralyzed = true,
                Some(archetype::ETHEREALIZE) => f.ethereal = true,
                Some(archetype::CALM) => f.calmed = true,
                Some(archetype::DEMORALIZE | archetype::TURN_UNDEAD) => f.afraid = true,
                Some(archetype::FRENZY) => f.frenzied = true,
                Some(archetype::LIGHT) => f.light = true,
                Some(archetype::INVISIBILITY) => f.invisible = true,
                _ => {}
            }
        }
        f
    }

    /// How fast the world's clock runs while a Slow Time effect (`MGEF`
    /// archetype 37) is on the player: its magnitude, the multiplier the
    /// CK wiki's "Magic Effect" names (Tiid's words: 0.3, 0.2, 0.1); 1
    /// without one.
    pub fn time_rate(&mut self) -> f32 {
        let player = self.player;
        let defs = &self.magic.effects;
        self.active_effects(player)
            .iter()
            .filter(|e| {
                let def = defs.get(&e.effect).and_then(|d| d.as_ref());
                def.is_some_and(|d| d.archetype == archetype::SLOW_TIME)
            })
            .map(|e| e.magnitude)
            .filter(|m| m.is_finite() && *m > 0.0)
            .fold(1.0, f32::min)
            .max(MIN_TIME_RATE)
    }

    /// The cloaks around actors: the actor, the spell the cloak casts on
    /// those near, and how near in units (the effect's magnitude in feet;
    /// TODO(unverified)).
    pub fn cloaks(&mut self) -> Vec<(GlobalFormId, GlobalFormId, f32)> {
        let all: Vec<(GlobalFormId, GlobalFormId, f32)> = self
            .magic
            .active
            .iter()
            .flat_map(|(&a, list)| list.iter().map(move |e| (a, e.effect, e.magnitude)))
            .collect();
        let mut out: Vec<_> = all
            .into_iter()
            .filter_map(|(actor, effect, magnitude)| {
                let d = self.magic_effect(effect)?;
                (d.archetype == archetype::CLOAK).then_some((
                    actor,
                    d.associated?,
                    magnitude * FEET,
                ))
            })
            .collect();
        out.sort_by_key(|c| (c.0, c.1));
        out
    }

    /// What resistance leaves of an effect of `def` from `item` on
    /// `target`: 1 unresisted, 0 none of it, above 1 with a weakness.
    pub fn resistance_factor(
        &mut self,
        target: GlobalFormId,
        def: &EffectDef,
        item: &MagicItem,
    ) -> f32 {
        if item.ignores_resistance() || !(def.hostile() || def.detrimental()) {
            return 1.0;
        }
        let Some(av) = def.resist else {
            return 1.0;
        };
        let cap = if target == self.player {
            self.magic.settings.max_resistance
        } else {
            100.0
        };
        let mut left = |name: &str| {
            let r = self.av_get(target, name).unwrap_or(0.0);
            1.0 - if r.is_finite() { r.min(cap) } else { 0.0 } / 100.0
        };
        let mut factor = left(av);
        if !matches!(av, "magicresist" | "poisonresist" | "diseaseresist")
            && item.kind != MagicKind::Poison
        {
            factor *= left("magicresist");
        }
        factor.max(0.0)
    }

    /// The level mind spells measure a target by.
    pub(crate) fn level_for_magic(&mut self, actor: GlobalFormId) -> i32 {
        self.actor_level(actor).unwrap_or(1)
    }

    /// An effect's magnitude and duration after the caster's perks on
    /// what its spells do ("Mod Spell Magnitude", "Mod Spell Duration")
    /// and the target's on what reaches it ("Mod Incoming Spell
    /// Magnitude", "Mod Incoming Spell Duration"). Abilities and what is
    /// not a spell are left alone. The incoming entry points have two
    /// tabs in the records: the target, then the spell.
    fn perked_effect(
        &mut self,
        c: &Cast<'_>,
        magnitude: f32,
        duration: f32,
        ability: bool,
    ) -> (f32, f32) {
        if ability || c.item.kind != MagicKind::Spell {
            return (magnitude, duration);
        }
        self.perked_figures(c.item.id, c.caster, Some(c.target), magnitude, duration)
    }

    /// The perks' part of [`State::perked_effect`], for the spell `spell`:
    /// the caster's, and the target's when there is one.
    fn perked_figures(
        &mut self,
        spell: GlobalFormId,
        caster: Option<GlobalFormId>,
        target: Option<GlobalFormId>,
        magnitude: f32,
        duration: f32,
    ) -> (f32, f32) {
        use sky_records::perk::entry_point as ep;
        let (mut m, mut d) = (magnitude, duration);
        let spell = Some(spell);
        if let Some(caster) = caster {
            let tabs = [spell, target];
            m = self.perk_value(caster, ep::MOD_SPELL_MAGNITUDE, m, tabs);
            d = self.perk_value(caster, ep::MOD_SPELL_DURATION, d, tabs);
        }
        // The target's perks: the spell is on tab 1 (Elemental
        // Protection's `HasKeyword MagicDamageFire`).
        if let Some(target) = target {
            let tabs = [spell, None];
            m = self.perk_value(target, ep::MOD_INCOMING_SPELL_MAGNITUDE, m, tabs);
            d = self.perk_value(target, ep::MOD_INCOMING_SPELL_DURATION, d, tabs);
        }
        (m.max(0.0), d.max(0.0))
    }

    /// The effects of the spell `item` as a card shows them: magnitude and
    /// duration after the perks, as a cast has them
    /// ([`State::perked_effect`]). A spell on self has its target, the
    /// caster; another's is not known yet, and only the caster's perks
    /// count. Resistances do not.
    pub fn shown_effects(&mut self, caster: GlobalFormId, item: &MagicItem) -> Vec<ItemEffect> {
        let mut effects = item.effects.clone();
        if item.kind != MagicKind::Spell || item.spell_type == spell_type::ABILITY {
            return effects;
        }
        let target = (item.delivery == sky_records::magic::delivery::SELF).then_some(caster);
        for e in &mut effects {
            let (m, d) = self.perked_figures(
                item.id,
                Some(caster),
                target,
                e.magnitude,
                e.duration as f32,
            );
            e.magnitude = m;
            // Whole seconds, as the records give them.
            e.duration = d.round() as u32;
        }
        effects
    }

    /// Whether `conds` hold for an effect on `target` by `caster`.
    pub(crate) fn conditions_pass(
        &mut self,
        target: GlobalFormId,
        caster: Option<GlobalFormId>,
        conds: &[Cond],
        dual: bool,
    ) -> bool {
        if conds.is_empty() {
            return true;
        }
        // `EffectWasDualCast` reads the effect these belong to.
        self.magic.effect_dual = dual;
        let who = sky_conditions::Subjects {
            subject: Some(target),
            target: caster,
        };
        let mut ev = std::mem::take(&mut self.evaluator);
        let ok = ev.evaluate(
            conds,
            who,
            &mut crate::conditions::StateQueries {
                st: self,
                quest: GlobalFormId::NULL,
                vm: None,
            },
        );
        self.evaluator = ev;
        self.magic.effect_dual = false;
        ok
    }

    /// Whether the effect whose conditions are being checked came from a
    /// dual cast (`EffectWasDualCast`).
    pub(crate) fn effect_was_dual_cast(&self) -> bool {
        self.magic.effect_dual
    }

    /// Whether `actor` is casting with both hands at once now
    /// (`IsDualCasting`).
    pub fn is_dual_casting(&self, actor: GlobalFormId) -> bool {
        self.magic.dual_casting.contains(&actor)
    }

    /// The game says `actor` casts with both hands at once (or no
    /// longer): while it does, `IsDualCasting` holds for it. A dead
    /// actor does not cast, and at most [`MAX_DUAL_CASTERS`] are kept.
    pub fn set_dual_casting(&mut self, actor: GlobalFormId, on: bool) {
        if !on {
            self.magic.dual_casting.remove(&actor);
        } else if self.magic.dual_casting.len() < MAX_DUAL_CASTERS
            && self.reference(actor).is_some_and(|r| !r.dead)
        {
            self.magic.dual_casting.insert(actor);
        }
    }

    /// Whether an effect on `actor` changes the actor value `name`.
    pub(crate) fn has_effect_on(&mut self, actor: GlobalFormId, name: &str) -> bool {
        let mut i = 0;
        while let Some(e) = self.magic.active.get(&actor).and_then(|l| l.get(i)) {
            let (source, index) = (e.source, usize::from(e.index));
            i += 1;
            let value = self
                .magic_item(source)
                .and_then(|m| m.effects.get(index).and_then(|e| e.def.actor_value));
            if value == Some(name) {
                return true;
            }
        }
        false
    }

    /// Checks the conditions of the effects on everyone again: those that
    /// no longer hold end their effect, and the abilities of the living
    /// are put back where they are missing (a condition that holds again,
    /// a resurrection).
    fn recheck_conditions(&mut self) {
        let mut actors = std::mem::take(&mut self.magic.scratch);
        actors.clear();
        actors.extend(self.magic.active.keys().copied());
        actors.extend(self.magic.abilities.iter().copied());
        actors.sort_unstable();
        actors.dedup();
        for &actor in &actors {
            if self.reference(actor).is_some_and(|r| r.dead) {
                continue;
            }
            let mut failed: Vec<u32> = Vec::new();
            let mut i = 0;
            while let Some(e) = self.magic.active.get(&actor).and_then(|l| l.get(i)) {
                i += 1;
                // A concentration spell is checked as it comes.
                if e.concentration {
                    continue;
                }
                let (id, source, index, caster) = (e.id, e.source, e.index, e.caster);
                let Some(item) = self.magic_item(source) else {
                    continue;
                };
                // A disease's conditions were the roll to catch it.
                if item.is_disease() {
                    continue;
                }
                let Some(ie) = item.effects.get(usize::from(index)) else {
                    continue;
                };
                let dual = self.magic.dual_effects.contains(&id);
                if !self.conditions_pass(actor, caster, &ie.conditions, dual)
                    || !self.conditions_pass(actor, caster, &ie.def.conditions, dual)
                {
                    failed.push(id);
                }
            }
            if !failed.is_empty() {
                self.dispel_where(actor, |e| failed.contains(&e.id));
            }
            if self.magic.abilities.contains(&actor) {
                for spell in self.actor_spells(actor) {
                    self.apply_ability(actor, spell);
                }
            }
        }
        self.magic.scratch = actors;
    }

    /// An actor is alive again: its abilities come back.
    pub(crate) fn abilities_after_resurrect(&mut self, actor: GlobalFormId) {
        if self.magic.abilities.contains(&actor) {
            for spell in self.actor_spells(actor) {
                self.apply_ability(actor, spell);
            }
        }
    }

    /// Puts the effects of an item on a target (see the module docs).
    pub fn apply_magic(&mut self, c: Cast<'_>) -> Applied {
        let mut out = Applied::default();
        let reanimates = |e: &ItemEffect| e.def.archetype == archetype::REANIMATE;
        let mut dead = self.reference(c.target).is_some_and(|r| r.dead);
        if !self.is_living_kind(c.target) || dead && !c.item.effects.iter().any(reanimates) {
            return out;
        }
        let ability = c.item.kind == MagicKind::Spell && c.item.spell_type == spell_type::ABILITY;
        if self.absorbs(&c) {
            out.kept_off += 1;
            return out;
        }
        // A disease is had or not: one had already is not caught again,
        // and Resist Disease is the chance of not catching it (UESP
        // "Skyrim:Resist Disease"). Its effects' own conditions are the
        // records' chance (`GetRandomPercent`; CK wiki "Creating a
        // Disease Spell").
        let disease = c.item.is_disease();
        if disease {
            let resist = self.av_get(c.target, "diseaseresist").unwrap_or(0.0);
            if self
                .active_effects(c.target)
                .iter()
                .any(|o| o.source == c.item.id)
                || ((self.next_random() % 100) as f32) < resist
            {
                out.kept_off += 1;
                return out;
            }
        }
        if !ability {
            self.ensure_abilities(c.target);
        }
        // Drinking another potion shows the drinker (UESP
        // "Skyrim:Invisibility (effect)").
        if c.item.kind == MagicKind::Potion
            && c.caster == Some(c.target)
            && !c.item.makes_invisible()
        {
            self.break_invisibility(c.target);
        }
        let mut hit_sent = false;
        let mut changed = false;
        let own = !ability && c.caster == Some(c.target) && c.item.cast_by_hand();
        for (index, e) in c.item.effects.iter().enumerate() {
            if c.splash && e.area == 0 || own && e.spares_the_caster() {
                continue;
            }
            let def = &e.def;
            // Only a reanimation touches the dead, and only them.
            let raises = reanimates(e);
            if dead && !raises || raises && (c.caster.is_none() || !self.can_be_raised(c.target)) {
                out.kept_off += 1;
                continue;
            }
            // An ability's effect that is on the actor stays as it is.
            if ability
                && self.active_effects(c.target).iter().any(|o| {
                    o.source == c.item.id && usize::from(o.index) == index && o.caster == c.caster
                })
            {
                continue;
            }
            let dual = c.item.dual_cast;
            if !self.conditions_pass(c.target, c.caster, &e.conditions, dual)
                || !self.conditions_pass(c.target, c.caster, &def.conditions, dual)
            {
                out.kept_off += 1;
                continue;
            }
            if def.level_capped() && self.level_for_magic(c.target) as f32 > e.magnitude {
                out.kept_off += 1;
                continue;
            }
            // Nobody else's harm lands on a ghost or the invulnerable;
            // a hostile spell still strikes the latter.
            if c.caster != Some(c.target)
                && (def.hostile() || def.detrimental())
                && self.unharmed(c.target)
            {
                if def.hostile()
                    && !hit_sent
                    && def.flags & MGEF_NO_HIT_EVENT == 0
                    && !self.is_untouchable(c.target)
                {
                    hit_sent = true;
                    self.commands.push_back(Command::Hit {
                        target: c.target,
                        attacker: c.caster,
                        source: Some(c.item.id),
                        power: false,
                        blocked: false,
                    });
                }
                out.kept_off += 1;
                continue;
            }
            let factor = self.resistance_factor(c.target, def, c.item);
            if factor <= 0.0 {
                out.kept_off += 1;
                continue;
            }
            let no_magnitude = def.flags & MGEF_NO_MAGNITUDE != 0 || !def.modifies();
            // The perks of the caster (Augmented Flames) and of the
            // target on a spell's strength and length.
            let (base_magnitude, base_duration) =
                self.perked_effect(&c, e.magnitude, e.duration as f32, ability);
            let magnitude = if def.archetype == archetype::ACCUMULATE_MAGNITUDE {
                self.accumulated(&c, index, base_magnitude)
            } else if no_magnitude {
                base_magnitude
            } else {
                base_magnitude * factor
            };
            let seconds = if def.flags & MGEF_NO_DURATION != 0 {
                0.0
            } else if no_magnitude {
                base_duration * factor
            } else {
                base_duration
            };
            let constant = c.item.casting == casting::CONSTANT_EFFECT || ability;
            let duration = if constant {
                None
            } else if let Some(dt) = c.seconds {
                // Kept up by the spell; an effect with a time of its own
                // (a slow, a fear) outlasts it by that.
                Some(if def.recovers() || !def.modifies() {
                    seconds.max(CONCENTRATION_LINGER).max(dt)
                } else {
                    CONCENTRATION_LINGER.max(dt)
                })
            } else {
                Some(seconds)
            };
            out.effects += 1;
            out.hostile |= def.hostile();
            // What it does at once.
            let at_once = if def.modifies() && !def.recovers() {
                match (c.seconds, duration) {
                    (Some(dt), _) => Some(magnitude * dt.max(0.0)),
                    (None, Some(d)) if d <= 0.0 => Some(magnitude),
                    _ => None,
                }
            } else {
                None
            };
            // The two cures (`MGEF` archetypes 3 and 29): every disease,
            // every poison on the target ends.
            if matches!(
                def.archetype,
                archetype::CURE_DISEASE | archetype::CURE_POISON
            ) {
                self.cure(c.target, def.archetype);
            }
            let fresh = self.put_effect(
                c.target,
                ActiveEffect {
                    id: 0,
                    effect: def.id,
                    source: c.item.id,
                    index: index as u16,
                    caster: c.caster,
                    magnitude,
                    duration,
                    elapsed: 0.0,
                    concentration: c.seconds.is_some(),
                },
                def,
            );
            changed |=
                (fresh && def.recovers()) || def.archetype == archetype::ACCUMULATE_MAGNITUDE;
            if fresh && c.item.dual_cast {
                self.magic.dual_effects.insert(self.magic.next_id);
            }
            if fresh && def.archetype == archetype::ACCUMULATE_MAGNITUDE {
                // A new ward: what it built is what it has.
                self.magic.built.insert(self.magic.next_id, magnitude);
            }
            if fresh
                && raises
                && let Some(caster) = c.caster
            {
                // The effects after this one are on the living.
                dead = false;
                self.raise(c.target, caster, self.magic.next_id);
                if caster != c.target {
                    let limit = self.summon_limit(caster, c.item.id);
                    self.magic_event(MagicEvent::Raised {
                        caster,
                        corpse: c.target,
                        limit,
                    });
                }
            }
            if fresh && def.archetype == archetype::INVISIBILITY {
                self.magic.unseen.insert(self.magic.next_id, c.target);
            }
            if fresh
                && def.archetype == archetype::BOUND_WEAPON
                && let Some(weapon) = def.associated
            {
                let id = self.magic.next_id;
                self.bind_weapon(id, c.target, weapon, c.item.id, c.item.dual_cast);
            }
            if fresh {
                if def.hostile() && !hit_sent && def.flags & MGEF_NO_HIT_EVENT == 0 {
                    hit_sent = true;
                    self.commands.push_back(Command::Hit {
                        target: c.target,
                        attacker: c.caster,
                        source: Some(c.item.id),
                        power: false,
                        blocked: false,
                    });
                }
                self.commands.push_back(Command::MagicApplied {
                    target: c.target,
                    caster: c.caster,
                    effect: def.id,
                });
                match def.archetype {
                    archetype::STAGGER => self.magic_event(MagicEvent::Stagger {
                        target: c.target,
                        caster: c.caster,
                        magnitude,
                    }),
                    archetype::DISARM => {
                        self.magic_event(MagicEvent::Disarm { target: c.target });
                    }
                    archetype::BANISH => {
                        self.magic_event(MagicEvent::Banish { target: c.target });
                    }
                    archetype::COMMAND_SUMMONED => {
                        if let Some(caster) = c.caster {
                            let limit = self.summon_limit(caster, c.item.id);
                            self.magic_event(MagicEvent::Command {
                                target: c.target,
                                caster,
                                limit,
                            });
                        }
                    }
                    archetype::SUMMON_CREATURE => {
                        if let (Some(caster), Some(creature)) = (c.caster, def.associated) {
                            let limit = self.summon_limit(caster, c.item.id);
                            self.magic_event(MagicEvent::Summon {
                                caster,
                                creature,
                                seconds,
                                limit,
                            });
                        }
                    }
                    archetype::SPAWN_HAZARD => {
                        if let Some(hazard) = def.associated {
                            self.magic_event(MagicEvent::Hazard {
                                target: c.target,
                                caster: c.caster,
                                hazard,
                            });
                        }
                    }
                    _ => {}
                }
            }
            if let Some(amount) = at_once {
                let per = if c.seconds.is_some() {
                    c.seconds.unwrap_or(0.0)
                } else {
                    1.0
                };
                // A ward takes a spell's damage first (not a weapon's
                // enchantment or a poison's).
                let amount = if def.detrimental()
                    && def.actor_value == Some(HEALTH)
                    && c.item.warded()
                    && c.caster != Some(c.target)
                    && self.ward_faces(c.target, c.caster)
                {
                    self.through_ward(c.target, amount)
                } else {
                    amount
                };
                let (dealt, outcome) = self.change_values(c.target, c.caster, def, amount);
                if def.detrimental() && def.actor_value == Some(HEALTH) {
                    out.raw += e.magnitude * per;
                    out.damage += dealt;
                    if outcome.is_some() {
                        out.outcome = outcome;
                    }
                }
                if matches!(
                    outcome,
                    Some(HitOutcome::Killed | HitOutcome::BleedingOut | HitOutcome::Ignored)
                ) && self.reference(c.target).is_some_and(|r| r.dead)
                {
                    break;
                }
            }
        }
        if changed {
            self.recompute_temporary(c.target);
        }
        if disease && out.effects > 0 && c.target == self.player {
            self.push_message(Message::SettingOf("sContractedDisease", c.item.id));
        }
        if out.effects > 0 && !c.splash && !ability {
            self.spell_experience(&c);
        }
        out
    }

    /// Whether the target's Spell Absorption takes all of what reaches
    /// it from elsewhere: its `AbsorbChance` is the chance, and a spell
    /// absorbed gives its base cost in magicka (UESP "Skyrim:Spell
    /// Absorption": diseases, poisons and enchantments too, a spell on
    /// oneself never). TODO(unverified): that a concentration spell is
    /// asked at each of its ticks, and gives the ticks' share.
    fn absorbs(&mut self, c: &Cast<'_>) -> bool {
        if c.caster == Some(c.target)
            || c.item.kind == MagicKind::Potion
            || !(c.item.effects.iter()).any(|e| e.def.hostile() || e.def.detrimental())
        {
            return false;
        }
        let chance = self.av_get(c.target, "absorbchance").unwrap_or(0.0);
        if !(chance > 0.0 && ((self.next_random() % 100) as f32) < chance) {
            return false;
        }
        if c.item.kind == MagicKind::Spell {
            let cost = c.item.base_cost() * c.seconds.unwrap_or(1.0);
            if cost.is_finite() && cost > 0.0 {
                self.av_restore(c.target, MAGICKA, cost);
            }
        }
        true
    }

    /// Ends what the cure `kind` cures on `target`.
    fn cure(&mut self, target: GlobalFormId, kind: u32) {
        let sources: Vec<GlobalFormId> = self
            .active_effects(target)
            .iter()
            .map(|e| e.source)
            .collect();
        let cured: HashSet<GlobalFormId> = sources
            .into_iter()
            .filter(|&s| {
                self.magic_item(s).is_some_and(|i| {
                    if kind == archetype::CURE_DISEASE {
                        i.is_disease()
                    } else {
                        i.kind == MagicKind::Poison
                            || i.kind == MagicKind::Spell && i.spell_type == spell_type::POISON
                    }
                })
            })
            .collect();
        self.dispel_where(target, |e| cured.contains(&e.source));
    }

    /// The school's experience for the player's spell `c` that took
    /// effect: its base cost (per second for a concentration spell, for
    /// the seconds `c` covers) times its main effect's skill usage mult
    /// (UESP "Skyrim:Leveling": the spell's base magicka cost, not what
    /// the caster paid). Spells only: scrolls, staffs, potions and
    /// enchantments teach nothing. TODO(unverified): that it is earned
    /// per target reached (a splash reaching others gives none), and on
    /// every school alike. A ward (an accumulating effect) teaches
    /// nothing for being held: it teaches when it takes a spell's damage
    /// (`through_ward`).
    fn spell_experience(&mut self, c: &Cast<'_>) {
        let player = self.player;
        if c.caster != Some(player)
            || c.item.kind != MagicKind::Spell
            || c.item.spell_type != spell_type::SPELL
            || c.item.staff
        {
            return;
        }
        let (Some(skill), Some(main)) = (c.item.skill(), c.item.main_effect()) else {
            return;
        };
        if main.def.archetype == archetype::ACCUMULATE_MAGNITUDE {
            return;
        }
        let per = if c.item.concentration() {
            c.seconds.unwrap_or(0.0).max(0.0)
        } else {
            1.0
        };
        let base = c.item.base_cost() * per * main.def.skill_usage_mult;
        self.advance_skill(player, skill, base);
    }

    /// The magnitude an accumulating effect (a ward) of `c.item`'s
    /// effect `index` has now: it builds `full` over [`ACCUMULATE_TIME`],
    /// once; what was taken from it stays taken.
    fn accumulated(&mut self, c: &Cast<'_>, index: usize, full: f32) -> f32 {
        let dt = c.seconds.unwrap_or(ACCUMULATE_TIME).max(0.0);
        let step = full * dt / ACCUMULATE_TIME;
        let existing = self
            .active_effects(c.target)
            .iter()
            .find(|o| {
                o.source == c.item.id && usize::from(o.index) == index && o.caster == c.caster
            })
            .map(|o| (o.id, o.magnitude));
        match existing {
            None => step.min(full),
            Some((id, now)) => {
                // Restored from a save: built up already.
                let built = self.magic.built.get(&id).copied().unwrap_or(full);
                let more = (built + step).min(full);
                self.magic.built.insert(id, more);
                now + (more - built).max(0.0)
            }
        }
    }

    /// Whether `from` stands within `target`'s ward's arc. With no
    /// direction to tell (nobody to blame, the same spot, no number) the
    /// ward counts as facing it.
    fn ward_faces(&mut self, target: GlobalFormId, from: Option<GlobalFormId>) -> bool {
        let Some(from) = from.and_then(|f| self.reference(f).map(|r| r.position)) else {
            return true;
        };
        let Some((at, heading)) = self.reference(target).map(|r| (r.position, r.angle[2])) else {
            return true;
        };
        let (dx, dy) = (from[0] - at[0], from[1] - at[1]);
        let far = dx.hypot(dy);
        // A heading of 0 looks along +Y, and turns towards +X.
        let (sin, cos) = heading.sin_cos();
        let ahead = (dx * sin + dy * cos) / far;
        far <= 1.0 || ahead.is_nan() || ahead >= WARD_HALF_ANGLE.cos()
    }

    /// What of `amount` of a spell's damage gets through `target`'s ward:
    /// the ward takes what it has left; one that has nothing left breaks
    /// and ends. The player's ward teaches its school by the damage it
    /// takes, not by the time it is held (UESP "Skyrim:Restoration",
    /// leveling notes, as recalled: UESP refused the fetch when this was
    /// written). TODO(unverified): the scale, here the damage taken
    /// times the ward effect's skill usage mult.
    fn through_ward(&mut self, target: GlobalFormId, amount: f32) -> f32 {
        if amount.is_nan() || amount <= 0.0 {
            return amount;
        }
        let wards: Vec<(u32, f32, Option<&'static str>, f32)> = self
            .active_effects(target)
            .iter()
            .filter_map(|e| {
                let d = self.magic.effects.get(&e.effect)?.as_ref()?;
                d.ward()
                    .then(|| (e.id, e.magnitude, d.skill, d.skill_usage_mult))
            })
            .collect();
        if wards.is_empty() {
            return amount;
        }
        let ids: Vec<u32> = wards.iter().map(|w| w.0).collect();
        let mut left = amount;
        let mut broken = false;
        let mut taught: Vec<(&'static str, f32)> = Vec::new();
        for (id, power, skill, usage) in wards {
            let took = left.min(power.max(0.0));
            left -= took;
            if let Some(skill) = skill
                && took > 0.0
                && usage > 0.0
            {
                taught.push((skill, took * usage));
            }
            if let Some(list) = self.magic.active.get_mut(&target)
                && let Some(e) = list.iter_mut().find(|e| e.id == id)
            {
                e.magnitude = power - took;
            }
            if left > 0.0 || power - took <= 0.0 {
                broken = true;
            }
        }
        if target == self.player {
            for (skill, xp) in taught {
                self.advance_skill(target, skill, xp);
            }
        }
        let absorbed = amount - left;
        if absorbed > 0.0 {
            self.magic_event(MagicEvent::WardHit { target, absorbed });
        }
        if broken {
            self.dispel_where(target, |e| ids.contains(&e.id));
            self.magic_event(MagicEvent::WardBroken { target });
        }
        self.recompute_temporary(target);
        left
    }

    /// `PushActorAway`: the game pushes `target` away from `source`
    /// ([`MagicEvent::Push`]); nothing for a force that is not positive.
    pub fn push_actor_away(&mut self, source: GlobalFormId, target: GlobalFormId, force: f32) {
        if force.is_finite() && force > 0.0 {
            self.magic_event(MagicEvent::Push {
                source,
                target,
                force: force.min(1000.0),
            });
        }
    }

    /// `KnockAreaEffect` ([`MagicEvent::Knock`]); nothing for a magnitude
    /// or radius that is not a positive number.
    pub fn knock_area(&mut self, source: GlobalFormId, magnitude: f32, radius: f32) {
        if magnitude > 0.0 && radius.is_finite() && radius > 0.0 {
            self.magic_event(MagicEvent::Knock {
                source,
                magnitude: magnitude.min(1.0),
                radius,
            });
        }
    }

    fn magic_event(&mut self, e: MagicEvent) {
        if self.magic.events.len() < MAX_MAGIC_EVENTS {
            self.magic.events.push(e);
        }
    }

    /// Adds `e` to `target`'s effects, in place of the one of the same
    /// item, place and caster. Returns whether it is a new effect (not a
    /// concentration spell's kept up).
    fn put_effect(&mut self, target: GlobalFormId, mut e: ActiveEffect, def: &EffectDef) -> bool {
        if !self.magic.active.contains_key(&target) && self.magic.active.len() >= MAX_AFFECTED {
            return false;
        }
        // A bound weapon in the other hand stays: one can be cast into
        // each (UESP "Skyrim:Bound Weapon").
        let other_hand: Vec<u32> = if def.archetype == archetype::BOUND_WEAPON {
            let left = self.bound_left(target, e.source, false);
            let mine = self.magic.bound.iter().filter(|b| b.actor == target);
            mine.filter(|b| !b.both && b.left != left)
                .map(|b| b.effect)
                .collect()
        } else {
            Vec::new()
        };
        let list = self.magic.active.entry(target).or_default();
        let same = list.iter().position(|o| {
            o.source == e.source
                && o.index == e.index
                && o.caster == e.caster
                && !other_hand.contains(&o.id)
        });
        if let Some(i) = same {
            if e.concentration && list[i].concentration {
                // Kept up: the same effect goes on.
                list[i].elapsed = 0.0;
                list[i].duration = e.duration;
                list[i].magnitude = e.magnitude;
                return false;
            }
            let old = list.remove(i);
            self.effect_ended(&old);
        }
        let list = self.magic.active.entry(target).or_default();
        if list.len() >= MAX_EFFECTS {
            return false;
        }
        self.magic.next_id = self.magic.next_id.wrapping_add(1).max(1);
        e.id = self.magic.next_id;
        if !def.scripts.is_empty() {
            self.magic.objects.insert(
                e.id,
                EffectObject {
                    target,
                    caster: e.caster,
                    effect: e.effect,
                    source: e.source,
                    magnitude: e.magnitude,
                    duration: e.duration.unwrap_or(0.0),
                    ended: None,
                },
            );
            self.magic.to_start.push(e.id);
        }
        list.push(e);
        if def.perk.is_some() {
            self.perks.clear_index();
        }
        true
    }

    /// An effect left its actor: its script object is told.
    fn effect_ended(&mut self, e: &ActiveEffect) {
        // A ward's build-up goes with it, and so does what it kept of
        // its cast.
        self.magic.built.remove(&e.id);
        self.magic.dual_effects.remove(&e.id);
        self.raise_ended(e.id);
        self.magic.unseen.remove(&e.id);
        self.unbind_weapon(e.id);
        if (self.magic_effect(e.effect)).is_some_and(|d| d.perk.is_some()) {
            self.perks.clear_index();
        }
        let now = self.clock_real;
        if let Some(o) = self.magic.objects.get_mut(&e.id) {
            o.ended = Some(now);
            self.magic.to_finish.push(e.id);
        }
    }

    /// Deals (a detrimental effect) or restores `amount` of `def`'s actor
    /// values on `target`. Returns the health taken and what that did.
    fn change_values(
        &mut self,
        target: GlobalFormId,
        caster: Option<GlobalFormId>,
        def: &EffectDef,
        amount: f32,
    ) -> (f32, Option<HitOutcome>) {
        if !amount.is_finite() || amount <= 0.0 {
            return (0.0, None);
        }
        // What was on it before it could not be harmed takes nothing.
        // God mode keeps detrimental effects off the player, his own too
        // (CK wiki "Magic Effect").
        if def.detrimental()
            && (caster != Some(target) && self.unharmed(target) || self.is_god(target))
        {
            return (0.0, None);
        }
        let mut values = vec![(def.actor_value, 1.0)];
        if def.archetype == archetype::DUAL_VALUE_MODIFIER {
            values.push((def.second_actor_value, def.second_weight));
        }
        let (mut dealt, mut outcome) = (0.0, None);
        for (av, weight) in values {
            let Some(av) = av else {
                continue;
            };
            let x = amount * weight;
            if x.is_nan() || x <= 0.0 {
                continue;
            }
            if !def.detrimental() {
                self.av_restore(target, av, x);
                continue;
            }
            if av == HEALTH {
                let (by, to) = self.magic.difficulty;
                let x = x * if caster == Some(self.player) {
                    by
                } else if target == self.player && caster.is_some() {
                    to
                } else {
                    1.0
                };
                dealt += x;
                outcome = Some(self.damage_health(target, caster, x));
            } else {
                if let Some(s) = self.actor_values(target).and_then(|v| v.entry(av)) {
                    // Never below nothing left.
                    s.damage = (s.damage - x).max((-s.maximum()).min(0.0));
                }
                if av == MAGICKA {
                    self.magicka_spent(target);
                }
            }
            if def.archetype == archetype::ABSORB
                && let Some(c) = caster
            {
                self.av_restore(c, av, x);
            }
        }
        (dealt, outcome)
    }

    /// Makes the temporary modifiers of `actor`'s values from the effects
    /// on it: the sum of the recovering modifiers, and of the peak ones
    /// of a keyword
    /// on a value the largest each way.
    pub(crate) fn recompute_temporary(&mut self, actor: GlobalFormId) {
        let effects: Vec<(GlobalFormId, f32)> = self
            .active_effects(actor)
            .iter()
            .map(|e| (e.effect, e.magnitude))
            .collect();
        let mut sums: BTreeMap<&'static str, f32> = BTreeMap::new();
        let mut peaks: BTreeMap<(&'static str, bool, GlobalFormId), f32> = BTreeMap::new();
        for (effect, magnitude) in effects {
            let Some(def) = self.magic_effect(effect) else {
                continue;
            };
            if !def.recovers() || !magnitude.is_finite() {
                continue;
            }
            let mut values = vec![(def.actor_value, 1.0)];
            if def.archetype == archetype::DUAL_VALUE_MODIFIER {
                values.push((def.second_actor_value, def.second_weight));
            }
            for (av, weight) in values {
                let Some(av) = av else {
                    continue;
                };
                let x = magnitude * weight;
                // A peak modifier's form is a keyword for those it does
                // not stack with (CK wiki "Magic Effect"); one without,
                // as one of another keyword, adds up.
                // TODO(unverified): that those of one keyword on two
                // values both count.
                let keyword = (def.archetype == archetype::PEAK_VALUE_MODIFIER)
                    .then_some(def.associated)
                    .flatten();
                if let Some(keyword) = keyword {
                    let p = peaks.entry((av, def.detrimental(), keyword)).or_insert(0.0);
                    *p = p.max(x);
                } else {
                    *sums.entry(av).or_insert(0.0) += if def.detrimental() { -x } else { x };
                }
            }
        }
        for ((av, down, _), x) in peaks {
            *sums.entry(av).or_insert(0.0) += if down { -x } else { x };
        }
        // Nothing to add to or take from an actor nothing has touched.
        if sums.is_empty() && !self.actors.values.contains_key(&actor) {
            return;
        }
        let Some(values) = self.actor_values(actor) else {
            return;
        };
        for (name, v) in values.values.iter_mut() {
            if !sums.contains_key(name.as_str()) {
                v.temporary = 0.0;
            }
        }
        for (av, x) in sums {
            if let Some(v) = values.entry(av) {
                v.temporary = x;
            }
        }
        // A fortification that ends does not kill.
        if let Some(h) = values.values.get_mut(HEALTH)
            && h.damage < 0.0
            && h.current() < 1.0
            && h.maximum() >= 1.0
        {
            h.damage = (1.0 - h.maximum()).min(0.0);
        }
    }

    /// Ends the effects on `actor` that `gone` names; returns how many.
    pub(crate) fn dispel_where(
        &mut self,
        actor: GlobalFormId,
        mut gone: impl FnMut(&ActiveEffect) -> bool,
    ) -> usize {
        let Some(list) = self.magic.active.get_mut(&actor) else {
            return 0;
        };
        let mut ended = Vec::new();
        list.retain(|e| {
            let g = gone(e);
            if g {
                ended.push(e.clone());
            }
            !g
        });
        if list.is_empty() {
            self.magic.active.remove(&actor);
        }
        for e in &ended {
            self.effect_ended(e);
        }
        if !ended.is_empty() {
            self.recompute_temporary(actor);
        }
        ended.len()
    }

    /// Ends the invisibility on `actor`: it activated, attacked or used
    /// magic (UESP "Skyrim:Invisibility (effect)",
    /// <https://en.uesp.net/wiki/Skyrim:Invisibility_(effect)>).
    pub(crate) fn break_invisibility(&mut self, actor: GlobalFormId) {
        if self.magic.unseen.values().any(|&a| a == actor) {
            let unseen: Vec<u32> = self.magic.unseen.keys().copied().collect();
            self.dispel_where(actor, |e| unseen.contains(&e.id));
        }
    }

    pub(crate) fn end_ethereal(&mut self, actor: GlobalFormId) {
        if !self.magic_flags(actor).ethereal {
            return;
        }
        let ethereal = |d: &EffectDef| d.archetype == archetype::ETHEREALIZE;
        let gone: Vec<GlobalFormId> = (self.magic.effects.iter())
            .filter(|(_, d)| d.as_ref().is_some_and(|d| ethereal(d)))
            .map(|(&id, _)| id)
            .collect();
        self.dispel_where(actor, |e| gone.contains(&e.effect));
    }

    /// `DispelSpell`: ends what `spell` put on `actor`; true when there
    /// was something.
    pub fn dispel_spell(&mut self, actor: GlobalFormId, spell: GlobalFormId) -> bool {
        self.dispel_where(actor, |e| e.source == spell) > 0
    }

    /// `DispelAllSpells`: ends every effect on `actor` that is not an
    /// ability's.
    pub fn dispel_all(&mut self, actor: GlobalFormId) -> usize {
        self.dispel_where(actor, |e| e.duration.is_some())
    }

    /// How many wards' build-ups are kept (one per ward up at most).
    pub(crate) fn wards_building(&self) -> usize {
        self.magic.built.len()
    }

    /// Ends the effect with this id (an `ActiveMagicEffect`'s `Dispel`).
    pub fn dispel_effect(&mut self, id: u32) -> bool {
        let Some(target) = self.magic.objects.get(&id).map(|o| o.target) else {
            return false;
        };
        self.dispel_where(target, |e| e.id == id) > 0
    }

    /// Advances every effect `dt` seconds: those over time deal or
    /// restore their share, those that ran out end, and the dead lose
    /// theirs.
    pub fn tick_magic(&mut self, dt: f32) {
        if dt.is_nan() || dt <= 0.0 {
            return;
        }
        self.sync_alias_spells();
        self.magic.regen_wait.retain(|_, t| {
            *t -= dt;
            *t > 0.0
        });
        self.magic.recheck_in -= dt;
        if self.magic.recheck_in <= 0.0 {
            self.magic.recheck_in = CONDITION_RECHECK;
            self.recheck_conditions();
        }
        self.check_bound();
        if self.magic.active.is_empty() {
            return;
        }
        // Slow Time's own seconds are the clock's, not the world's it
        // slows (UESP "Skyrim talk:Slow Time", players' counts: 48 s by
        // the wall clock for 16 s with Stability and a potion).
        let unslowed = dt / self.time_rate();
        // Those with an effect that runs out, and the dead (an actor with
        // abilities alone has nothing to advance).
        let mut actors = std::mem::take(&mut self.magic.scratch);
        actors.clear();
        actors.extend(self.magic.active.keys().copied());
        actors.sort_unstable();
        for &actor in &actors {
            let dead = self.reference(actor).is_some_and(|r| r.dead);
            let timed = self
                .active_effects(actor)
                .iter()
                .any(|e| e.duration.is_some());
            if !dead && !timed {
                continue;
            }
            if !dead {
                // What each effect over time deals this tick.
                let mut i = 0;
                while let Some(e) = self.magic.active.get(&actor).and_then(|l| l.get(i)) {
                    i += 1;
                    let step = match e.duration {
                        Some(d) => dt.min(d - e.elapsed).max(0.0),
                        None => 0.0,
                    };
                    if e.concentration || step <= 0.0 {
                        continue;
                    }
                    let (effect, caster, amount) = (e.effect, e.caster, e.magnitude * step);
                    let Some(def) = self.magic_effect(effect) else {
                        continue;
                    };
                    if def.modifies() && !def.recovers() {
                        self.change_values(actor, caster, &def, amount);
                    }
                }
            }
            let dead = dead || self.reference(actor).is_some_and(|r| r.dead);
            let MagicData {
                active, effects, ..
            } = &mut self.magic;
            let Some(list) = active.get_mut(&actor) else {
                continue;
            };
            // Empty until an effect ends.
            let mut ended = Vec::new();
            list.retain_mut(|e| {
                let slows = effects
                    .get(&e.effect)
                    .and_then(|d| d.as_ref())
                    .is_some_and(|d| d.archetype == archetype::SLOW_TIME);
                e.elapsed += if slows { unslowed } else { dt };
                let over = e.duration.is_some_and(|d| e.elapsed >= d);
                let stays = effects
                    .get(&e.effect)
                    .and_then(|d| d.as_ref())
                    .is_some_and(|d| d.flags & MGEF_NO_DEATH_DISPEL != 0);
                let gone = over || (dead && !stays);
                if gone {
                    ended.push(e.clone());
                }
                !gone
            });
            if list.is_empty() {
                active.remove(&actor);
            }
            for e in &ended {
                self.effect_ended(e);
            }
            if !ended.is_empty() {
                self.recompute_temporary(actor);
            }
        }
        self.magic.scratch = actors;
    }

    /// What the difficulty does to the health magic takes: on what the
    /// player deals, and on what it takes.
    pub fn set_magic_difficulty(&mut self, by_player: f32, to_player: f32) {
        let ok = |x: f32| if x.is_finite() && x >= 0.0 { x } else { 1.0 };
        self.magic.difficulty = (ok(by_player), ok(to_player));
    }

    pub fn take_magic_events(&mut self) -> Vec<MagicEvent> {
        std::mem::take(&mut self.magic.events)
    }

    /// Queues a script's cast for the game.
    pub(crate) fn request_cast(&mut self, r: CastRequest) {
        if self.magic.requests.len() >= MAX_MAGIC_EVENTS {
            self.magic.requests.remove(0);
        }
        self.magic.requests.push(r);
    }

    pub fn take_cast_requests(&mut self) -> Vec<CastRequest> {
        std::mem::take(&mut self.magic.requests)
    }

    /// A script casts `item` from `source` at `target`, blaming `caster`:
    /// on oneself it is applied here; anything else is for the game.
    pub(crate) fn script_cast(
        &mut self,
        item: GlobalFormId,
        source: GlobalFormId,
        caster: Option<GlobalFormId>,
        target: Option<GlobalFormId>,
    ) {
        let Some(def) = self.magic_item(item) else {
            return;
        };
        if def.delivery != sky_records::magic::delivery::SELF && !self.is_living_kind(source) {
            self.object_cast(item, source, caster, target);
        } else if def.delivery == sky_records::magic::delivery::SELF {
            self.apply_magic(Cast {
                item: &def,
                target: source,
                caster: caster.or(Some(source)),
                seconds: None,
                splash: false,
            });
        } else {
            self.request_cast(CastRequest {
                item,
                source,
                caster,
                target,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::inherited_scale;
    use sky_records::shout::dual_inherit as inherit;

    #[test]
    fn a_dual_cast_scales_only_what_its_data_says() {
        let both = inherit::PROJECTILE | inherit::HIT_ART;
        assert_eq!(inherited_scale(both, inherit::PROJECTILE, 1.5), 1.5);
        assert_eq!(inherited_scale(both, inherit::HIT_ART, 1.5), 1.5);
        assert_eq!(inherited_scale(both, inherit::EXPLOSION, 1.5), 1.0);
        assert_eq!(inherited_scale(0, inherit::HIT_ART, 1.5), 1.0);
        // A scale that is no number, zero or negative leaves the size.
        for bad in [f32::NAN, f32::INFINITY, 0.0, -2.0] {
            assert_eq!(inherited_scale(both, inherit::HIT_ART, bad), 1.0, "{bad}");
        }
    }
}

//! Combat: who fights whom, the swings, blocks, bashes and shots, the
//! hits and the damage. Archery's own formulas are in [`crate::archery`].
//!
//! The formulas follow UESP (Skyrim:Combat, Armor, Block, One-handed,
//! Difficulty):
//!
//! - Weapon damage: `base × (min + (max − min) × skill / 100)`, ×2 for a
//!   power attack (single weapon). The player's `min`..`max` is
//!   `fDamagePCSkillMin`..`Max` (1.0..1.5, so `1 + skill / 200`); anybody
//!   else's, followers and summons too, `fDamageSkillMin`..`Max` (1.0..3.0,
//!   no master sets them: the CK wiki's "Category:Settings"; `1 + skill /
//!   50`, UESP "Skyrim:One-handed"). Bows and crossbows too
//!   ([`crate::archery::shot_damage`]). Fists do the `UnarmedDamage` actor
//!   value (the race's), with no skill. Smithing is left out; perks come
//!   after (below).
//! - Armor: each worn piece rates `CEILING[base × (1 + 1.5 × skill / 100)]`
//!   for NPCs (`0.4` for the player); the damage reduction is
//!   `rating × 0.12% + 3%` per non-clothing piece, capped at 80%. A shield
//!   is a piece.
//! - Blocking with a weapon takes off `fBlockWeaponBase` plus
//!   `fBlockWeaponScaling` percent per point of the base damage of the
//!   weapon that strikes × `(1 + Block × fBlockSkillMult / 100)`, ×
//!   `fBlockPowerAttackMult` against a power attack, at most `fBlockMax`
//!   (vanilla: 30% + 0.2%, ×2.0, ×0.66, 70%; [`BlockSettings`]).
//! - Blocking with a shield does the same from `fShieldBaseFactor` and
//!   `fShieldScalingFactor` per point of the shield's base armor rating
//!   (vanilla: 45% + 0.2%; [`shield_block`]). A shield is raised beside a
//!   one-handed weapon or nothing; never beside a bow or a weapon held in
//!   both hands.
//! - A bash ([`bash_damage`]) costs `fStaminaBashBase` stamina (35),
//!   staggers whoever it reaches within `fCombatBashReach`, and does
//!   `base × (min + Block / 100 × (max − min))`, where `base` is half the
//!   shield's armor rating or the weapon's damage, and `min`..`max` is
//!   0.05..0.25 for NPCs and 0.1..0.25 for the player ([`BashSettings`]).
//!   With `PowerBashPerk` and the key held, the player's is a power bash:
//!   three times the damage for `fStaminaPowerBashBase` (55). NPCs make
//!   none.
//! - A power attack costs `40 + 2 × weight` stamina; without stamina it is
//!   a normal attack.
//! - Difficulty ([`Difficulty`], Adept by default) multiplies the health
//!   damage the player deals (`fDiffMultHPByPC*`) and takes
//!   (`fDiffMultHPToPC*`): ×2 and ×0.5 at Novice down to ×0.25 and ×3 at
//!   Legendary. Fights between NPCs do not use it.
//!
//! The player ([`PlayerFight`]) fights with what it has equipped
//! ([`crate::inventory`]): it swings, blocks, bashes, draws and looses.
//! At 0 health it dies (the `Kill` path), and everyone stops fighting it.
//!
//! A swing hits on its clip's `HitFrame` (or on a time-out, after
//! [`SWING_HIT`] without a graph; one the graph refuses is dropped, see
//! [`swing`], unless it keeps refusing): the
//! target must be within the weapon's reach (`WEAP` reach ×
//! `fCombatDistance` × the attacker's scale, plus the target's radius) and
//! inside [`HIT_CONE`] of the attacker's facing.
//!
//! Perks ([`sky_runtime::perks`]) change these through their entry
//! points, each with the conditions of its tabs: the attacker's "Mod
//! Attack Damage" (Armsman, Overdraw; on the weapon and the target),
//! "Mod Power Attack Damage" and "Mod Bashing Damage" on a hit's damage
//! before armor, the target's "Mod Incoming Damage", "Mod Armor Rating"
//! on each piece it wears (Juggernaut), "Mod Percent Blocked" on what
//! its block takes off (Shield Wall; `fBlockMax` still caps it), "Mod
//! Power Attack Stamina" on what a power attack costs, and "Apply Combat
//! Hit Spell" on what a hit carries. Spell costs are the runtime's.
//!
//! Detection and sneaking are [`detection`]'s: every running actor
//! senses the player once in [`DETECT_EVERY`] seconds (its line of sight
//! is one ray against the world, at most [`SENSE_RAYS`] rays a frame for
//! everyone; an actor out of rays senses the frame after), and the
//! runtime is told who has detected it. A hit by the sneaking player on
//! one that has not is a sneak attack ([`Blow::sneak`]). The stealth
//! meter ([`Combat::stealth_meter`]) is the most any of those that count
//! on it notices ([`Combat::eye_detected`]).
//! One that fights the player and has not sensed it for
//! [`LOSE_SIGHT_TIME`] while it sneaks gives up.
//!
//! One looking for enemies takes on another than the player only when the
//! world hides none of it from its eyes (a ray to the chest), out of the
//! same rays, four a look. TODO(unverified): how the original senses one
//! actor from another (sight angle, light, hearing).
//!
//! Crime: the player hitting someone who was not fighting it is an
//! assault, killing them a murder; those who have detected the player
//! are the witnesses, and the runtime keeps the bounty
//! ([`sky_runtime::crime`]). A guard (`IsGuard`) who detects a player
//! with a bounty in its crime faction runs up to it and asks for the
//! arrest ([`Combat::take_arrests`]: the host starts its dialogue); once
//! the player resists, that faction's guards attack it on sight until
//! the bounty is settled ([`Combat::crime_settled`]).
//!
//! The brain ([`Combat::think`]): an actor fights the nearest one within
//! [`DETECT_RADIUS`] (the player: once detected) its `Aggression`
//! attacks on sight (CK: aggressive,
//! enemies; very aggressive, enemies and neutrals; frenzied, anyone:
//! [`attacks_on_sight`]), else joins the fight of the nearest one its
//! `Assistance` helps ([`helps`]); who is which is by relationship, else
//! by faction ([`sky_runtime::regard`], friendly fire too); anyone hit
//! fights back. Without a target a block, stagger or flight ends. The runtime's
//! combat targets are the record of who fights whom: one changed from
//! outside the brain (a loaded save) is taken over, and an actor that
//! stops running leaves combat. It draws its weapon (the
//! vanilla graph's `WeapEquip`), runs within reach, faces, swings, now and
//! then blocks or power attacks, and flees once its health falls below
//! what its `Confidence` stands ([`flee_below`]). Death goes through the
//! runtime's `Kill` path; essential and protected actors bleed out.
//!
//! Short of a fight, an actor minds the player who comes near by the
//! radii of its AI data: it warns, attacks or runs ([`comer`]).
//!
//! An actor that carries a bow or crossbow with ammunition for it
//! ([`Gear::can_shoot`]) shoots from afar and takes its melee weapon when
//! the foe comes within [`MELEE_SWITCH`] (and the bow again past
//! [`RANGED_SWITCH`]): it puts one away and draws the other. Shooting, it
//! comes within the weapon's `DNAM` range, draws for the bow's full draw
//! time, and looses at the foe's chest allowing for the drop, off by up
//! to `fBowNPCSpreadAngle` (4°). NPCs do not use up their ammunition
//! (UESP). Arrows ([`archery::Arrow`]) hit the first living actor or wall
//! on their way; one that hits an actor goes to its inventory
//! `iArrowInventoryChance` percent of the time (33), to be taken back
//! from the body; one that hits the world stays there and is taken back
//! with the activate key, the 15 latest at most (UESP "Skyrim:Archery").
//! A save keeps none of them, nor does leaving the space
//! (TODO(unverified): how long the original keeps them). The setting
//! `fAttachedArrowAgeMax` (10 s) is taken to be of the arrows drawn on a
//! body, which are not drawn here (TODO(unverified)).
//!
//! An archer with no line to its foe (one ray, of the same budget)
//! comes closer instead of shooting at the wall.
//!
//! TODO(unverified): that an actor attacked by one it has not detected
//! runs at it all the same (the original searches), how long it keeps
//! looking, that only guards react to a bounty and only once the player
//! resists (the factions' "attack on sight" is not used), how near a
//! guard comes before it speaks, and that an assault counts once a
//! victim.
//! TODO(unverified): the detection radius between NPCs (no line of
//! sight is asked of them), the hit cone (UESP "Skyrim:Block" names a
//! hidden `fCombatHitConeAngle` of 35 degrees, not whether that is the
//! half [`HIT_CONE`] is), the flee thresholds, the attack and block
//! rhythm, and the stagger rule (a power attack, or one breaking a block,
//! always staggers; UESP "Skyrim:Combat" says a power attack has a chance
//! to, and gives none).
//! TODO(unverified): when an NPC bashes ([`BASH_CHANCE`] of the times it
//! would block), the distances it changes weapon at, how long it holds a
//! drawn bow, that a block takes off an arrow's damage as it does a
//! swing's, and that a bash is not reduced by a block.

use std::collections::HashMap;
use std::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_3};
use std::sync::Arc;
use std::time::Instant;

use glam::{Vec2, Vec3};
use sky_ai::{Ai, NavWorld, Order, Rng};
use sky_loadorder::GlobalFormId;
use sky_physics::CollisionWorld;
use sky_physics::Gait;
use sky_runtime::Runtime;
use sky_runtime::actor_values::{Hit, HitOutcome, NAMES};
use sky_runtime::destruction::ObjectHit;
use sky_runtime::magic::{Cast, MagicItem};
pub use sky_runtime::regard::attacks_on_sight;
use sky_runtime::traps::{ObjectShot, TrapHit};
use sky_world::World;
use sky_world::actors::{ActorRecords, EquippedAmmo, EquippedWeapon, WornArmor};

use crate::animation::Animator;
use crate::archery::{self, Arrow, Flight, TrapShot};
use crate::player_graph::{PlayerAct, PlayerGraph};
use sky_runtime::magic::{HAND_LEFT, HAND_RIGHT};

use crate::idles::{IdleTree, project_behavior};
use sky_conditions::Subjects;
use sky_records::package::interrupt;

pub mod attacks;
mod blast;
mod cast_graph;
pub mod comer;
pub mod console_strike;
mod critical;
mod hull;
pub use blast::WentOff;
mod runes;
pub use runes::Lying;
pub mod detection;
pub mod hazards;
pub mod killmove;
mod magic;
mod object_magic;
mod objects;
mod package_act;
mod package_weapon;
pub mod player_turn;
pub mod shout;
mod stagger;
pub mod style;
pub mod summon;
pub mod swing;
mod traps;
pub mod world_blow;

pub use attacks::Swing;
use attacks::angle_between;
pub(crate) use magic::RELEASE_EVENT;
pub use magic::{
    CLOAK_EVERY, CastReport, DEFAULT_SPELL_RANGE, HEAL_BELOW, Knockdown, MAX_SPELL_RANGE,
    NPC_CAST_TIME, NPC_STREAM, NoCast, PUSH_SPEED, RAGDOLL_PUSH, STREAM_RADIUS, SpellBook,
    TOUCH_REACH,
};
pub use style::{Move, Tactics};

/// `fCombatDistance` when the load order has none: units per point of
/// `WEAP` reach.
pub const DEFAULT_COMBAT_DISTANCE: f32 = 141.0;
/// Half the angle in front of an attacker a swing reaches (radians).
pub const HIT_CONE: f32 = 0.6;
/// How far off its heading a foe may be for a flying dragon to breathe or
/// shout at it, radians. TODO(unverified).
pub const AIR_ATTACK_CONE: f32 = 0.5;
/// How far an aggressive actor notices other NPCs (the player goes
/// through [`detection`]).
pub const DETECT_RADIUS: f32 = 2048.0;
/// Line-of-sight rays cast a frame at most, for everyone's senses and
/// the archers' aim.
pub const SENSE_RAYS: usize = 8;
/// How many of them one look for enemies takes at most, nearest first: a
/// crowd behind a wall is gone through over several looks, and leaves rays
/// for the others.
const LOOK_RAYS: usize = 4;
/// Seconds one keeps after a sneaking player it does not sense.
pub const LOSE_SIGHT_TIME: f32 = 30.0;
/// Seconds without sensing the player after which one that fights it has
/// lost it (its lost lines). Within [`detection::POINT_BLANK`] with
/// nothing between them it still knows where the player is.
/// TODO(unverified): the original's lost state is not documented.
pub const LOST_AFTER: f32 = 5.0;
/// How near a guard comes before it asks for the arrest, and the seconds
/// before it asks again.
pub const ARREST_REACH: f32 = 180.0;
pub const ARREST_EVERY: f32 = 12.0;
/// Seconds between an archer's checks of its line to the foe.
pub const AIM_CHECK_EVERY: f32 = 0.5;
/// Share of an actor's height its eyes are at.
pub const EYES: f32 = 0.9;
/// What scripts ask of who sees what ([`crate::sight`]) that is answered a
/// frame at most, three rays each.
pub(crate) const SIGHT_ASKS: usize = 4;
/// Past this a target is lost.
pub const LOSE_RADIUS: f32 = 4096.0;
/// How many times further a flier keeps its target.
pub const FLIER_LOSE_FACTOR: f32 = 3.0;
/// Seconds between an actor's looks for enemies.
pub const DETECT_EVERY: f32 = 1.0;
/// Seconds into a swing it hits, without a graph.
pub const SWING_HIT: f32 = 0.4;
/// Longest a swing lasts (a graph that never raises `attackStop`).
pub const SWING_MAX: f32 = 3.0;
/// Longest a draw or sheathe takes before the weapon is moved anyway.
pub const DRAW_MAX: f32 = 2.0;
/// Seconds between swings.
pub const ATTACK_PAUSE: (f32, f32) = (0.8, 2.0);
/// What a killmove's end does to its victim: all its health.
const KILLMOVE_DAMAGE: f32 = 1.0e9;
/// Seconds a sidestep from a foe's aim lasts.
pub const SIDESTEP_TIME: f32 = 0.8;
/// How near a move's goal counts as there.
pub const MOVE_TOLERANCE: f32 = 32.0;
/// Within this distance a fighter that sees its foe keeps its face to it on
/// the move. TODO(unverified): no public source says how near; chosen to take
/// in the moves about a foe at arm's length.
pub const FACE_FOE_WITHIN: f32 = 512.0;
/// A move that goes no further than [`STALL_WAY`] for this long is over
/// (blocked by a wall or the crowd). TODO(unverified): the original's rule
/// is not documented.
pub const STALL_TIME: f32 = 0.5;
/// Units that count as making way.
pub const STALL_WAY: f32 = 8.0;
pub const POWER_CHANCE: f32 = 0.25;
pub const BLOCK_CHANCE: f32 = 0.3;
/// Seconds a block is held.
pub const BLOCK_TIME: f32 = 1.2;
/// Seconds a stagger stuns.
pub const STAGGER_TIME: f32 = 1.2;
/// A stagger an actor's graph was sent, watched until the actor is back in
/// a stance it fights from. A human graph gets there on its own
/// (`bAttached`, `currentDefaultState`); the draugr, skeleton, falmer,
/// Dwarven automaton, troll and spriggan graphs go to their unarmed one,
/// which takes no attack, until the weapon is taken out again (#315).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Recovery {
    /// Set from the first pass after the stagger was sent: what the graph
    /// raised before it is not about it.
    watching: bool,
    /// `weapForceEquip` was sent in the stagger's window, and taken.
    asked: bool,
    forced: bool,
    /// The graph raised `staggerStop`.
    ended: bool,
    /// The weapon is coming out again ([`Phase::Drawing`]).
    equipping: bool,
}

/// How much further than the world an arrow may meet a thing's collision
/// and still meet the thing: the two rays end on the same surface.
const SAME_HIT: f32 = 1e-3;

/// A staggered actor whose graph has not ended the stagger is waited for
/// this long at most. TODO(unverified): a safeguard, not a vanilla rule.
const STAGGER_MAX: f32 = 4.0;
/// An equip after a stagger is waited for this long at most (a two-handed
/// draw takes about 4 s). TODO(unverified): a safeguard.
const EQUIP_MAX: f32 = 6.0;
/// Seconds of peace before the weapon goes back.
pub const CALM_TIME: f32 = 4.0;
/// How far a fleeing actor runs.
pub const FLEE_DISTANCE: f32 = 1500.0;
/// The player's radius for reach.
pub const PLAYER_RADIUS: f32 = 24.0;
/// The player's height (feet to head) for arrows.
pub const PLAYER_HEIGHT: f32 = 128.0;
/// Of the times an NPC would block a swing, how often it bashes instead.
pub const BASH_CHANCE: f32 = 0.25;
/// Seconds into a bash it hits, and how long it lasts.
pub const BASH_HIT: f32 = 0.3;
pub const BASH_TIME: f32 = 0.9;
/// An actor with a bow takes its melee weapon when the foe is this near,
/// and the bow again when it is farther than [`RANGED_SWITCH`].
pub const MELEE_SWITCH: f32 = 384.0;
pub const RANGED_SWITCH: f32 = 768.0;
/// How far an NPC shoots when its weapon's record gives no range.
pub const DEFAULT_RANGED_RANGE: f32 = 2000.0;
/// Seconds an NPC holds a full draw before loosing.
pub const AIM_HOLD: (f32, f32) = (0.0, 0.6);
/// Share of an actor's height its chest is at: where shots leave from
/// and are aimed at.
pub const CHEST: f32 = 0.75;
/// Arrows in flight or stuck at most; the oldest go first.
pub const MAX_ARROWS: usize = 256;
/// The tag of an arrow's draw id (reference keys are below it).
pub const ARROW_ID: u64 = 1 << 62;
/// `BOD2` armor type of clothing.
const CLOTHING: u32 = 2;
use sky_records::social::{REACTION_ALLY, REACTION_FRIEND, REACTION_NEUTRAL};
/// The `Block` actor value.
const BLOCK: &str = "block";

/// `fDamageSkillMin` and `fDamageSkillMax`: what the weapon skill
/// multiplies the damage by at 0 and at 100, for everyone but the player
/// (summons and followers too).
pub const DAMAGE_SKILL: (f32, f32) = (1.0, 3.0);
/// `fDamagePCSkillMin` and `fDamagePCSkillMax`: the same for the player.
pub const PLAYER_DAMAGE_SKILL: (f32, f32) = (1.0, 1.5);

/// What `skill` multiplies a weapon's damage by, between the `range`'s
/// ends at 0 and 100 and on along that line beyond them.
pub fn skill_damage(skill: f32, (min, max): (f32, f32)) -> f32 {
    let mult = min + (max - min) * skill / 100.0;
    if mult.is_nan() {
        return 0.0;
    }
    // A mod's huge end must not make a blow infinite.
    mult.clamp(0.0, 1e6)
}

/// Weapon damage before armor: `base ×` [`skill_damage`], doubled for a
/// power attack.
pub fn weapon_damage(base: f32, skill: f32, power: bool, range: (f32, f32)) -> f32 {
    base * skill_damage(skill, range) * if power { 2.0 } else { 1.0 }
}

/// `fArmorRatingMax` − 1: how much an NPC's skill at 100 adds to a
/// piece's rating.
pub const NPC_ARMOR_SKILL: f32 = 1.5;
/// `fArmorRatingPCMax` − 1: the same for the player.
pub const PLAYER_ARMOR_SKILL: f32 = 0.4;

/// The rating of one armor piece (`DNAM` rating ×100) worn with `skill`,
/// which at 100 adds `factor` times the rating.
pub fn armor_rating(rating_x100: i32, skill: f32, factor: f32) -> f32 {
    (rating_x100.max(0) as f32 / 100.0 * (1.0 + factor * skill / 100.0)).ceil()
}

/// An NPC's rating of one armor piece, by the vanilla settings.
pub fn npc_armor_rating(rating_x100: i32, skill: f32) -> f32 {
    armor_rating(rating_x100, skill, NPC_ARMOR_SKILL)
}

/// The player's rating of one armor piece, by the vanilla settings: its
/// skill counts for less (`0.4` per point against an NPC's `1.5`).
pub fn player_armor_rating(rating_x100: i32, skill: f32) -> f32 {
    armor_rating(rating_x100, skill, PLAYER_ARMOR_SKILL)
}

/// Fraction of physical damage the armor takes off: `rating × 0.12% + 3%`
/// per piece that is not clothing, at most 80%.
pub fn armor_reduction(rating: f32, pieces: usize) -> f32 {
    ((rating * 0.12 + 3.0 * pieces as f32) / 100.0).clamp(0.0, 0.8)
}

/// What an NPC's worn armor takes off, with its light and heavy armor
/// skills.
pub fn worn_reduction(armor: &[WornArmor], light: f32, heavy: f32) -> f32 {
    worn_reduction_of(armor, light, heavy, false)
}

/// What worn armor takes off, for an NPC or the player
/// ([`npc_armor_rating`], [`player_armor_rating`]).
pub fn worn_reduction_of(armor: &[WornArmor], light: f32, heavy: f32, player: bool) -> f32 {
    let factor = if player {
        PLAYER_ARMOR_SKILL
    } else {
        NPC_ARMOR_SKILL
    };
    worn_reduction_with(armor, light, heavy, factor)
}

/// What worn armor takes off when skill at 100 adds `factor` times a
/// piece's rating ([`armor_rating`]).
pub fn worn_reduction_with(armor: &[WornArmor], light: f32, heavy: f32, factor: f32) -> f32 {
    let (rating, pieces) = worn_rating(armor, light, heavy, factor);
    armor_reduction(rating, pieces)
}

/// The rating of the worn armor and how many pieces have one.
fn worn_rating(armor: &[WornArmor], light: f32, heavy: f32, factor: f32) -> (f32, usize) {
    let mut rating = 0.0;
    let mut pieces = 0;
    for a in armor {
        if a.armor_type == CLOTHING {
            continue;
        }
        let skill = if a.armor_type == 1 { heavy } else { light };
        rating += armor_rating(a.rating, skill, factor);
        pieces += 1;
    }
    (rating, pieces)
}

/// The game settings of a weapon block (`GMST`; the vanilla values by
/// default).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockSettings {
    /// `fBlockWeaponBase`: the share any block takes off.
    pub base: f32,
    /// `fBlockWeaponScaling`: percent more per point of the base damage
    /// of the weapon that strikes.
    pub scaling: f32,
    /// `fBlockSkillMult`: how much Block raises that.
    pub skill_mult: f32,
    /// `fBlockPowerAttackMult`: against a power attack.
    pub power_mult: f32,
    /// `fBlockMax`.
    pub max: f32,
    /// `fShieldBaseFactor`: the share any shield block takes off.
    pub shield_base: f32,
    /// `fShieldScalingFactor`: percent more per point of the shield's
    /// base armor rating.
    pub shield_scaling: f32,
}

impl Default for BlockSettings {
    fn default() -> Self {
        BlockSettings {
            base: 0.3,
            scaling: 0.2,
            skill_mult: 2.0,
            power_mult: 0.66,
            max: 0.7,
            shield_base: 0.45,
            shield_scaling: 0.2,
        }
    }
}

/// Fraction a weapon block takes off a hit: `fBlockWeaponBase` plus
/// `fBlockWeaponScaling` percent per point of the `base` damage of the
/// weapon that strikes (0 for one unarmed; the blocking weapon does not
/// count), raised by the blocker's Block (`1 + skill × fBlockSkillMult /
/// 100`), × `fBlockPowerAttackMult` against a power attack, at most
/// `fBlockMax` (UESP "Skyrim:Block").
pub fn weapon_block(s: &BlockSettings, base: f32, block_skill: f32, power: bool) -> f32 {
    let share = s.base + s.scaling * base * (1.0 + block_skill * s.skill_mult / 100.0) / 100.0;
    (share * if power { s.power_mult } else { 1.0 }).clamp(0.0, s.max.max(0.0))
}

/// Fraction a shield block takes off a hit: `fShieldBaseFactor` plus
/// `fShieldScalingFactor` percent per point of the shield's base armor
/// `rating`, raised by Block as a weapon block's is, ×
/// `fBlockPowerAttackMult` against a power attack, at most `fBlockMax`
/// (UESP "Skyrim:Block", which says 0.015 a point of Block where the data
/// has `fBlockSkillMult` 2 and 85% where it has `fBlockMax` 0.7: #127).
pub fn shield_block(s: &BlockSettings, rating: f32, block_skill: f32, power: bool) -> f32 {
    let share = s.shield_base
        + s.shield_scaling * rating.max(0.0) * (1.0 + block_skill * s.skill_mult / 100.0) / 100.0;
    (share * if power { s.power_mult } else { 1.0 }).clamp(0.0, s.max.max(0.0))
}

/// The game settings of a bash (`GMST`; the vanilla values by default,
/// which the vanilla files leave to the engine).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BashSettings {
    /// `fStaminaBashBase`: what a bash costs.
    pub stamina: f32,
    /// `fStaminaPowerBashBase`: what a power bash costs (55).
    pub power_stamina: f32,
    /// `fCombatBashReach`, in units.
    pub reach: f32,
    /// `fShieldBashMin`..`fShieldBashMax`: an NPC's shield bash.
    pub shield: (f32, f32),
    /// `fShieldBashPCMin`..`fShieldBashPCMax`: the player's.
    pub shield_pc: (f32, f32),
    /// `fWeaponBashMin`..`fWeaponBashMax`: an NPC's weapon bash.
    pub weapon: (f32, f32),
    /// `fWeaponBashPCMin`..`fWeaponBashPCMax`: the player's.
    pub weapon_pc: (f32, f32),
}

impl Default for BashSettings {
    fn default() -> Self {
        BashSettings {
            stamina: 35.0,
            power_stamina: 55.0,
            reach: 141.0,
            shield: (0.05, 0.25),
            shield_pc: (0.1, 0.25),
            weapon: (0.05, 0.25),
            weapon_pc: (0.1, 0.25),
        }
    }
}

/// Damage of a bash before armor: `base × (min + Block / 100 × (max −
/// min))`; `base` is half the shield's base armor rating, or the weapon's
/// base damage.
pub fn bash_damage(base: f32, block_skill: f32, (min, max): (f32, f32)) -> f32 {
    base.max(0.0) * (min + (block_skill / 100.0).clamp(0.0, 1.0) * (max - min))
}

/// How hard the game is: what the player's hits do and what the hits it
/// takes do (UESP Skyrim:Difficulty).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum Difficulty {
    Novice,
    Apprentice,
    /// The vanilla default.
    #[default]
    Adept,
    Expert,
    Master,
    Legendary,
}

impl Difficulty {
    pub const ALL: [Difficulty; 6] = [
        Difficulty::Novice,
        Difficulty::Apprentice,
        Difficulty::Adept,
        Difficulty::Expert,
        Difficulty::Master,
        Difficulty::Legendary,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        match self {
            Difficulty::Novice => "novice",
            Difficulty::Apprentice => "apprentice",
            Difficulty::Adept => "adept",
            Difficulty::Expert => "expert",
            Difficulty::Master => "master",
            Difficulty::Legendary => "legendary",
        }
    }

    /// The ending of its game settings (`fDiffMultHPByPC` + this): very
    /// easy, easy, normal, hard, very hard, legendary.
    pub fn setting_suffix(self) -> &'static str {
        ["VE", "E", "N", "H", "VH", "L"][self.index()]
    }

    /// By name (any case) or by number, 0 novice to 5 legendary.
    pub fn parse(s: &str) -> Option<Difficulty> {
        let s = s.trim();
        Difficulty::ALL
            .into_iter()
            .find(|d| d.name().eq_ignore_ascii_case(s) || s.parse() == Ok(d.index()))
    }
}

impl std::str::FromStr for Difficulty {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Difficulty::parse(s).ok_or_else(|| {
            format!(
                "unknown difficulty {s:?}: novice, apprentice, adept, expert, master, legendary"
            )
        })
    }
}

/// The difficulty multipliers on health damage, by [`Difficulty::index`]
/// (`GMST`; the vanilla values by default, which the vanilla files leave
/// to the engine).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DifficultySettings {
    /// `fDiffMultHPByPC*`: on what the player deals.
    pub by_player: [f32; 6],
    /// `fDiffMultHPToPC*`: on what the player takes.
    pub to_player: [f32; 6],
}

impl Default for DifficultySettings {
    fn default() -> Self {
        DifficultySettings {
            by_player: [2.0, 1.5, 1.0, 0.75, 0.5, 0.25],
            to_player: [0.5, 0.75, 1.0, 1.5, 2.0, 3.0],
        }
    }
}

impl DifficultySettings {
    /// On what a fall costs the player: less below Adept, never more
    /// above it (UESP "Skyrim:Damage", "Difficulty").
    /// TODO(unverified): that "less" is the multiplier of the hits it
    /// takes, and that the others' falls are left as they are.
    pub fn on_player_fall(&self, difficulty: Difficulty) -> f32 {
        self.to_player[difficulty.index()].min(1.0)
    }
}

/// Whether an actor that `can_shoot` and may have a melee weapon fights
/// with its bow at `dist` from its foe: nothing in hand yet, the bow
/// unless the foe is within [`MELEE_SWITCH`]; with the bow in hand, until
/// then; with the melee weapon, only past [`RANGED_SWITCH`]. Without a
/// melee weapon it keeps to the bow.
pub fn shoots_at(can_shoot: bool, has_melee: bool, in_hand: Option<bool>, dist: f32) -> bool {
    if !can_shoot {
        return false;
    }
    if !has_melee {
        return true;
    }
    match in_hand {
        Some(false) => dist > RANGED_SWITCH,
        _ => dist > MELEE_SWITCH,
    }
}

/// What takes a creature out of the stance its warning ends in: its own
/// graph has one of them (the giant's takes `weapUnequip` alone).
const STANCE_OUT: [&str; 2] = ["combatStanceStop", "weapUnequip"];

/// The run of one at `from` away from `threat`, `turned` radians off the
/// straight way.
fn flight(from: Vec3, threat: Vec3, turned: f32) -> Order {
    let away = (from - threat).truncate().normalize_or(Vec2::X);
    let away = Vec2::from_angle(turned).rotate(away) * FLEE_DISTANCE;
    Order::Go {
        goal: from + away.extend(0.0),
        gait: Gait::Run,
        tolerance: 128.0,
        face: None,
    }
}

/// The event of the warning `actor` gives `at`: what the idle tree picks
/// under `ActionIdleWarn` for its graph.
fn warning(
    idles: Option<&IdleTree>,
    rt: &Runtime,
    actor: GlobalFormId,
    at: GlobalFormId,
    a: &Animator,
) -> Option<String> {
    let tree = idles?;
    let root = tree.action("ActionIdleWarn")?;
    let graph = project_behavior(a.project());
    let who = Subjects {
        subject: Some(actor),
        target: Some(at),
    };
    rt.with_queries(|q| {
        tree.pick(root, &graph, who, q)
            .map(|idle| idle.event.clone())
    })
}

/// Whether an actor of `assistance` helps one it regards with `reaction`
/// in a fight (CK: 0 helps nobody, 1 allies, 2 friends and allies).
pub fn helps(assistance: f32, reaction: u32) -> bool {
    match assistance as i32 {
        i32::MIN..=0 => false,
        1 => reaction == REACTION_ALLY,
        _ => matches!(reaction, REACTION_ALLY | REACTION_FRIEND),
    }
}

/// Stamina a power attack with a weapon of `weight` costs.
pub fn power_attack_cost(weight: f32) -> f32 {
    40.0 + 2.0 * weight
}

/// Health fraction under which an actor of `confidence` (0 cowardly .. 4
/// foolhardy) flees. The CK wiki "AI Data Tab" has the ends (a cowardly
/// one always flees, a foolhardy one never) and weighs the others by how
/// the threat compares. TODO(unverified): the health fractions standing
/// for that.
pub fn flee_below(confidence: f32) -> f32 {
    match confidence as i32 {
        i32::MIN..=0 => 1.01,
        1 => 0.5,
        2 => 0.2,
        3 => 0.1,
        _ => 0.0,
    }
}

/// Whether a swing from `from` facing `yaw` reaches a target at `to`
/// (`reach` already holds the target's radius).
pub fn in_reach(from: Vec3, yaw: f32, to: Vec3, reach: f32) -> bool {
    in_arc(from, yaw, HIT_CONE, to, reach)
}

/// [`in_reach`] for a swing that hits within `half` of `yaw`.
fn in_arc(from: Vec3, yaw: f32, half: f32, to: Vec3, reach: f32) -> bool {
    let d = (to - from).truncate();
    if d.length() > reach || (to.z - from.z).abs() > 160.0 {
        return false;
    }
    if d.length() < 1.0 {
        return true;
    }
    angle_between(yaw, d.y.atan2(d.x)).abs() <= half
}

/// What an actor fights with and wears.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Gear {
    /// Its melee weapon (fists without one), in the right hand.
    pub weapon: Option<EquippedWeapon>,
    /// The one-handed weapon in its left hand (dual wielding).
    pub left: Option<EquippedWeapon>,
    /// Its bow or crossbow.
    pub ranged: Option<EquippedWeapon>,
    /// The arrows or bolts it shoots.
    pub ammo: Option<EquippedAmmo>,
    /// Worn armor, the shield included.
    pub armor: Vec<WornArmor>,
}

/// Sneak experience for staying hidden near someone (UESP), and how
/// near (45 feet) and how often.
const HIDDEN_XP: f32 = 2.5;
const SNEAK_XP_RADIUS: f32 = 45.0 * sky_runtime::magic::FEET;
const SNEAK_XP_EVERY: f32 = 1.0;
/// How far apart the capsules of an attacker and its foe are left where
/// the attack's push ends (the controller keeps its own skin of less).
const CONTACT_GAP: f32 = 2.0;
/// Block experience for a shield bash (UESP "Skyrim:Leveling").
const BASH_XP: f32 = 5.0;
/// Sneak experience for a melee sneak attack (UESP).
const SNEAK_ATTACK_XP: f32 = 30.0;
/// Sneak experience for a ranged sneak attack (UESP).
const RANGED_SNEAK_ATTACK_XP: f32 = 2.5;

/// Seconds between asking a graph again to start a draw it did not start.
const NOCK_RETRY: f32 = 0.25;
/// Attacks a graph refuses in a row before the next runs on time-outs all
/// the same: one stuck in a state that hears no attack (a troll after a
/// stagger) would end the fight. Ours, not the original's.
const REFUSALS: u8 = 3;
/// How often it is asked before the draw goes on without it.
const NOCK_TRIES: u8 = 12;

/// Whether the graph `a` stands where it takes an attack: one of its
/// race's `attacks`, or with a bow or crossbow in hand (`bow`: whether a
/// crossbow) the start of a shot. An archer's attack events are not taken
/// then, and a bow shot is none of them.
fn takes_an_attack(
    a: &Animator,
    attacks: &[sky_world::actors::RaceAttack],
    bow: Option<bool>,
) -> bool {
    use sky_records::actors::attack_flags::BASH;
    match bow {
        Some(crossbow) => a.would_take(bow_start_event(crossbow)),
        None => attacks
            .iter()
            .any(|x| x.flags & BASH == 0 && !x.event.is_empty() && a.would_take(&x.event)),
    }
}

/// The human graph's event that starts a shot: the draw runs to
/// `bowDrawn`, and `attackRelease` looses (seen in the vanilla graph).
fn bow_start_event(crossbow: bool) -> &'static str {
    if crossbow {
        "crossbowAttackStart"
    } else {
        "bowAttackStart"
    }
}

impl Gear {
    /// The gear of an actor's appearance.
    pub fn of(a: &sky_world::Appearance) -> Gear {
        let (ranged, ammo) = a.ranged.clone().unzip();
        Gear {
            weapon: a.weapon.clone(),
            left: a.left.clone(),
            ranged,
            ammo,
            armor: a.armor.clone(),
        }
    }

    /// This gear as its records have it, for drawing: armor enchanted at
    /// play is the armor it was made from ([`Runtime::base_item`]).
    pub fn as_drawn(&self, rt: &Runtime) -> Gear {
        let mut out = self.clone();
        for a in &mut out.armor {
            a.form = a.form.map(|f| rt.base_item(f));
        }
        out
    }

    /// The melee weapon in `hand` (`sky_runtime::magic::HAND_*`).
    pub fn hand(&self, hand: usize) -> Option<&EquippedWeapon> {
        if hand == sky_runtime::magic::HAND_LEFT {
            self.left.as_ref()
        } else {
            self.weapon.as_ref()
        }
    }

    /// The weapon `form` as it is held: in either hand, or the bow.
    pub(crate) fn held(&self, form: Option<GlobalFormId>) -> Option<&EquippedWeapon> {
        [&self.weapon, &self.left, &self.ranged]
            .into_iter()
            .flatten()
            .find(|w| Some(w.form) == form)
    }

    /// A one-handed weapon in each hand.
    pub fn dual(&self) -> bool {
        self.left.is_some() && self.weapon.as_ref().is_some_and(|w| !w.info.two_handed())
    }

    /// The weapon in hand when it shoots (`ranged`) or not.
    fn in_hand(&self, ranged: bool) -> Option<&EquippedWeapon> {
        if ranged {
            self.ranged.as_ref()
        } else {
            self.weapon.as_ref()
        }
    }

    /// The hand types an NPC's graph is told as it draws (`ranged`: its
    /// bow) in the graph's own numbering
    /// ([`crate::player_body::graph_hand_type`]): the weapon in hand (0
    /// fists), and in the left hand the second weapon when it wields
    /// two, else the shield it raises, or the weapon in hand again when
    /// it takes both ([`crate::player_body::takes_both_hands`]).
    pub fn graph_hands(&self, ranged: bool) -> crate::player_graph::Hands {
        let ty = |w: &EquippedWeapon| crate::player_body::graph_hand_type(w.info.animation_type);
        let right = self.in_hand(ranged).map_or(0, ty);
        let left = match self.left.as_ref().filter(|_| !ranged && self.dual()) {
            _ if crate::player_body::takes_both_hands(right) => right,
            Some(w) => ty(w),
            None if self.raised_shield(ranged).is_some() => crate::player_graph::HAND_SHIELD,
            None => 0,
        };
        crate::player_graph::Hands { right, left }
    }

    /// The shield it wears.
    pub fn shield(&self) -> Option<&WornArmor> {
        self.armor.iter().find(|a| a.is_shield())
    }

    /// The shield it can raise: none beside a bow or a weapon held in
    /// both hands.
    fn raised_shield(&self, ranged: bool) -> Option<&WornArmor> {
        if ranged || self.weapon.as_ref().is_some_and(|w| w.info.two_handed()) {
            return None;
        }
        self.shield()
    }

    /// Whether the left hand is free for a torch beside what it holds
    /// (`ranged`: its bow): no shield, second weapon or weapon of both,
    /// and no staff, which readies both hands for magic.
    pub fn left_free(&self, ranged: bool) -> bool {
        let hands = self.graph_hands(ranged);
        hands.left == 0 && !crate::player_graph::readies_magic(hands)
    }

    /// Whether it has a bow or crossbow and ammunition that fits it.
    pub fn can_shoot(&self) -> bool {
        match (&self.ranged, &self.ammo) {
            (Some(w), Some(a)) => w.info.shoots(&a.info),
            _ => false,
        }
    }
}

/// What a fighter is doing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Phase {
    /// Weapon away.
    Calm,
    Drawing,
    Ready,
    Attacking {
        power: bool,
        hit: bool,
        /// The hands that swing.
        swing: Swing,
    },
    Blocking,
    /// A bash with the shield or weapon.
    Bashing {
        hit: bool,
    },
    /// Drawing a bow, or holding it drawn.
    Aiming,
    Staggered,
    Fleeing,
    Down,
    Sheathing,
    /// Charging a spell, or keeping a concentration spell up.
    Casting,
    /// Held by a paralysis effect.
    Paralyzed,
    /// Playing a killmove, as the killer or the one killed
    /// ([`killmove`]).
    Paired,
}

/// One actor in (or just out of) combat.
#[derive(Debug, Clone)]
pub struct Fighter {
    pub target: Option<GlobalFormId>,
    pub phase: Phase,
    /// The weapon is in hand (as drawn).
    pub drawn: bool,
    /// Seconds in the phase.
    timer: f32,
    /// Seconds to the next swing.
    pause: f32,
    /// Seconds to the next look for enemies.
    look_in: f32,
    /// The enemies it found hidden in the looks before this one, which
    /// the next look passes over. Not saved: it starts again from the
    /// nearest.
    look_from: usize,
    /// The player has struck it: its friends may take its side, until
    /// it is told to stop fighting or puts its weapon away. Not saved:
    /// after a load nobody new joins for it unless the runtime's saved
    /// assault record says so (the targets of those already helping are
    /// saved).
    struck_by_player: bool,
    /// Seconds without a target.
    calm: f32,
    /// A stagger to send its graph ([`Combat::send_pending`]), and how
    /// strong when a spell's (the graph's `staggerMagnitude`, 0..=1).
    stagger_owed: bool,
    stagger_magnitude: Option<f32>,
    /// The stagger its graph is playing, watched until it ends
    /// ([`Recovery`]).
    recovery: Option<Recovery>,
    /// A block to end in its graph (a stagger broke it).
    block_stop_owed: bool,
    /// A bow's draw to end in its graph (it was broken off).
    attack_stop_owed: bool,
    /// The runtime's combat target as last seen or set: a runtime that
    /// says otherwise was changed from outside (a loaded save).
    synced: Option<GlobalFormId>,
    /// It fights with its bow (the one drawn, or to draw).
    pub ranged: bool,
    /// The hands its graph holds for a spell, in place of its weapon's.
    spell_hands: Option<crate::player_graph::Hands>,
    /// The weapon it wants in hand; differing from `ranged`, it swaps.
    wants_ranged: bool,
    /// Putting one weapon away to draw the other.
    swapping: bool,
    /// The right hand's type its graph was last told with a weapon drawn.
    told_hand: Option<u8>,
    /// Seconds it holds its draw before loosing.
    hold: f32,
    /// Its graph has yet to start the draw: how often it was asked. The
    /// graph takes no attack while the weapon is still coming out.
    nocking: Option<u8>,
    /// Seconds to its next sensing of the player.
    sense_in: f32,
    /// It has detected the player, and how much it notices of it
    /// ([`detection::detection_level`]).
    pub detects_player: bool,
    pub level: f32,
    /// What of `level` is there with nothing to notice
    /// ([`detection::rest_level`]).
    rest: f32,
    /// Whether its record keeps it off the stealth meter, once asked.
    off_meter: Option<bool>,
    /// Nothing stood between its eyes and the player at the last look.
    line: bool,
    /// Seconds it has fought a sneaking player it does not sense.
    unseen: f32,
    /// Seconds it has fought a player it does not sense and is not next
    /// to, sneaking or not.
    unsensed: f32,
    /// Light, noise or sight give it something to notice
    /// ([`detection::noticing`]).
    noticing: bool,
    /// A guard's crime faction (None: not a guard), once asked.
    law: Option<Option<GlobalFormId>>,
    /// Its aggro radii, once asked, and what it does about the player
    /// who came near ([`comer`]).
    radii: Option<Option<comer::Radii>>,
    comer: comer::Comer,
    /// Its graph was sent a warning and may still stand in the combat
    /// stance the warning ends in.
    warned: bool,
    /// Seconds before it asks for the arrest again.
    arrest_in: f32,
    /// The line to its foe (an archer's shot, or whether it keeps its
    /// face to the foe on the move), and the seconds to its next check.
    aim_line: bool,
    aim_in: f32,
    /// What it does about its foe between attacks, and for how many
    /// seconds more ([`style`]).
    maneuver: Option<Maneuver>,
    /// It has stalked its foe (once a fight).
    stalked: bool,
    /// It has seen its foe aim at it (this aim).
    threat_seen: bool,
    /// The race's attack a creature swings ([`attacks::creature_attack`]);
    /// None for a human graph's swing.
    attack_event: Option<String>,
    /// Where that attack hits, and the heading it was begun at. Not saved:
    /// a load drops it, and a swing still under way is judged ahead.
    attack_arc: Option<(attacks::AttackArc, f32)>,
    /// Its graph has the swing or bash under way (not a creature without
    /// the event, nor an actor without a graph: those are timed out), has
    /// not yet said whether it takes it, and the stamina paid for it.
    played: bool,
    asked: bool,
    cost: f32,
    /// Attacks its graph refused in a row ([`REFUSALS`]).
    refusals: u8,
    /// The blows of the swing under way.
    blows: attacks::Blows,
    /// The foe it fought when it went down, fought again when it gets
    /// up (bleedout clears the combat target).
    resume: Option<GlobalFormId>,
}

/// A move about the foe under way.
#[derive(Debug, Clone, Copy)]
struct Maneuver {
    mv: style::Move,
    /// Seconds left of it.
    left: f32,
    /// Where it last made way, and the seconds since: blocked for
    /// [`STALL_TIME`], the move is over.
    from: Vec3,
    still: f32,
}

impl Maneuver {
    fn new(mv: style::Move, left: f32) -> Maneuver {
        Maneuver {
            mv,
            left,
            from: Vec3::MAX,
            still: 0.0,
        }
    }
}

impl Fighter {
    /// What it does about the player who came near ([`comer`]).
    pub fn minding(&self) -> comer::Minding {
        self.comer.minding
    }

    /// The move about its foe it is making ([`style`]).
    pub fn maneuver(&self) -> Option<style::Move> {
        self.maneuver.map(|m| m.mv)
    }

    /// Looks whether the world stands between `from` and `to`, every
    /// [`AIM_CHECK_EVERY`] seconds and out of the frame's `rays`; true when
    /// it is due and none are left.
    fn look(
        &mut self,
        collision: Option<&CollisionWorld>,
        from: Vec3,
        to: Vec3,
        rays: &mut usize,
    ) -> bool {
        let Some(c) = collision.filter(|_| self.aim_in <= 0.0) else {
            return false;
        };
        if *rays == 0 {
            return true;
        }
        *rays -= 1;
        self.aim_in = AIM_CHECK_EVERY;
        let seg = to - from;
        self.aim_line = c.world_ray(from, seg, seg.length()).is_none();
        false
    }

    /// The race's attack a creature last started.
    pub fn attack_event(&self) -> Option<&str> {
        self.attack_event.as_deref()
    }

    /// Seconds before it next picks an attack (or tries to).
    pub fn pause(&self) -> f32 {
        self.pause
    }

    fn new(look_in: f32) -> Fighter {
        Fighter {
            target: None,
            phase: Phase::Calm,
            drawn: false,
            timer: 0.0,
            pause: 0.5,
            look_in,
            look_from: 0,
            struck_by_player: false,
            calm: 0.0,
            stagger_owed: false,
            recovery: None,
            stagger_magnitude: None,
            block_stop_owed: false,
            attack_stop_owed: false,
            synced: None,
            ranged: false,
            spell_hands: None,
            wants_ranged: false,
            swapping: false,
            told_hand: None,
            hold: 0.0,
            nocking: None,
            sense_in: look_in,
            detects_player: false,
            level: f32::NEG_INFINITY,
            rest: 0.0,
            off_meter: None,
            line: true,
            unseen: 0.0,
            unsensed: 0.0,
            noticing: false,
            law: None,
            radii: None,
            comer: comer::Comer::default(),
            warned: false,
            arrest_in: 0.0,
            aim_line: true,
            aim_in: 0.0,
            maneuver: None,
            stalked: false,
            threat_seen: false,
            attack_event: None,
            attack_arc: None,
            played: false,
            asked: false,
            cost: 0.0,
            refusals: 0,
            blows: Default::default(),
            resume: None,
        }
    }

    fn enter(&mut self, phase: Phase) {
        // A draw broken off (a stagger, a flight, the foe gone): the
        // graph is told, or it would keep the drawn pose. The one who
        // looses takes this back.
        self.attack_stop_owed |= self.phase == Phase::Aiming && phase != Phase::Aiming;
        // One that breaks and flees would run with its guard up.
        self.block_stop_owed |= self.phase == Phase::Blocking && phase == Phase::Fleeing;
        self.phase = phase;
        self.timer = 0.0;
        self.blows = attacks::Blows::default();
    }

    /// Whether it stays staggered: for [`STAGGER_TIME`], and longer while
    /// its graph, sent a stagger, still plays it (`armed`: it takes an
    /// attack, [`takes_an_attack`]).
    fn still_staggered(&self, armed: bool) -> bool {
        self.timer <= STAGGER_TIME || self.timer <= STAGGER_MAX && self.recovery.is_some() && !armed
    }

    /// Follows the stagger in the graph `a` ([`Recovery`]). The vanilla
    /// draugr, skeleton and falmer graphs take `weapForceEquip` from their
    /// stagger state only between the clip's `initWinBegin` and
    /// `staggerStop`; the others that need it take it, or `weapEquip`,
    /// from the unarmed state the stagger ends in; the latter is not sent
    /// to a graph already taking attacks (`armed`,
    /// [`takes_an_attack`]). TODO(unverified): when the original engine
    /// sends them; the window is the graphs' own.
    fn recover(&mut self, a: &mut Animator, armed: bool) {
        let Some(mut r) = self.recovery else {
            return;
        };
        if !self.drawn || self.phase == Phase::Sheathing {
            self.recovery = None;
            return;
        }
        if r.equipping {
            // `weaponDraw` comes as the weapon reaches the hand, before the
            // graph takes attacks again: it is waited for.
            if self.phase != Phase::Drawing {
                self.recovery = None;
            } else if armed || self.timer > EQUIP_MAX {
                self.recovery = None;
                self.enter(Phase::Ready);
            }
            return;
        }
        r.forced |= r.asked && a.took("weapForceEquip");
        if !r.watching || !r.ended {
            if r.watching {
                if !r.asked && a.raised("initWinBegin") {
                    r.asked = a.send_event("weapForceEquip");
                }
                r.ended = a.raised("staggerStop");
            }
            r.watching = true;
            self.recovery = Some(r);
            return;
        }
        self.recovery = Some(r);
        if !matches!(self.phase, Phase::Staggered | Phase::Ready) {
            return;
        }
        let equipping = r.forced
            || !armed
                && ["weapForceEquip", "weapEquip"]
                    .iter()
                    .any(|e| a.would_take(e) && a.send_event(e));
        self.recovery = None;
        if equipping {
            // No attack until the weapon is out again.
            self.wait_for_equip();
        }
    }

    /// An equip under way: no attack until the graph takes one again
    /// ([`Fighter::recover`]).
    fn wait_for_equip(&mut self) {
        self.recovery = Some(Recovery {
            equipping: true,
            ..Recovery::default()
        });
        self.enter(Phase::Drawing);
        self.asked = false;
    }

    /// A swing or bash starts, `cost` stamina paid for it; `played`: its
    /// graph was sent the event.
    fn attack(&mut self, phase: Phase, cost: f32, played: bool) {
        self.attack_arc = None;
        self.enter(phase);
        self.cost = cost;
        self.played = played;
        self.asked = played;
    }

    /// Staggered by a hit: a block it held ends. The graph keeps its
    /// own `staggerMagnitude`. TODO(unverified): the original sets it
    /// from the weapon's stagger and the blow.
    fn stagger(&mut self) {
        self.block_stop_owed |= self.phase == Phase::Blocking;
        self.enter(Phase::Staggered);
        self.stagger_owed = true;
        self.stagger_magnitude = None;
    }

    /// Staggered by a spell with `magnitude` (a stagger effect's, 0.75 to
    /// 1.5 for Unrelenting Force's words; the graph takes 0..=1).
    fn stagger_by(&mut self, magnitude: f32) {
        self.stagger();
        self.stagger_magnitude = magnitude.is_finite().then(|| magnitude.clamp(0.0, 1.0));
    }

    /// With nothing to fight: a block, stagger or flight ends (the weapon
    /// stays drawn until it is put away). Returns whether the graph owes a
    /// `blockStop`.
    fn stand_down(&mut self) -> bool {
        let block = match self.phase {
            Phase::Blocking => true,
            Phase::Staggered | Phase::Fleeing | Phase::Aiming | Phase::Casting => false,
            _ => return false,
        };
        self.enter(if self.drawn {
            Phase::Ready
        } else {
            Phase::Calm
        });
        block
    }
}

/// Whether a blow of `kind` staggers: a power attack or a bash.
fn staggers(kind: BlowKind, power: bool) -> bool {
    match kind {
        BlowKind::Melee => power,
        BlowKind::Bash => true,
        BlowKind::Shot | BlowKind::Spell => false,
    }
}

/// How a hit was dealt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlowKind {
    /// A swing (or a punch).
    Melee,
    Bash,
    /// An arrow or bolt.
    Shot,
    /// A spell, an enchantment or a poison.
    Spell,
}

/// A hit that landed, for reports and tests. `raw` is after the
/// attacker's perks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Blow {
    pub attacker: GlobalFormId,
    pub target: GlobalFormId,
    /// Before armor, blocking and difficulty.
    pub raw: f32,
    pub damage: f32,
    pub power: bool,
    pub blocked: bool,
    pub kind: BlowKind,
    pub outcome: HitOutcome,
    /// What a sneak attack multiplied it by (1: not one).
    pub sneak: f32,
    /// It was a critical hit (`combat/critical.rs`).
    pub critical: bool,
    /// The weapon (`WEAP`) that struck; `None` for fists.
    pub source: Option<GlobalFormId>,
    /// What took a blocked hit: the raised shield (`ARMO`) or the
    /// blocking weapon (`WEAP`); `None` when not blocked or blocked bare.
    pub blocked_with: Option<GlobalFormId>,
    /// Where it landed, when known (an arrow's).
    pub at: Option<Vec3>,
}

/// A spell that reached an actor (shown with its effects' hit shaders
/// and art).
#[derive(Debug, Clone)]
pub struct SpellHit {
    pub target: GlobalFormId,
    pub item: std::sync::Arc<sky_runtime::magic::MagicItem>,
    /// Kept up by a concentration spell (it reaches again every frame).
    pub concentration: bool,
}

/// Where a fire-and-forget spell went off (its explosion).
#[derive(Debug, Clone)]
pub struct SpellImpact {
    pub at: Vec3,
    pub item: std::sync::Arc<sky_runtime::magic::MagicItem>,
}

/// How far a bursting shot of an object goes before the world stops it.
/// TODO(unverified): the original fires from the weapon's fire node
/// (`WEAP` `NNAM`), which is not read.
const MUZZLE_CLEAR: f32 = 32.0;
/// How far off a surface a shot that bursts on it goes off.
const BACK_OFF: f32 = 4.0;

/// Spell hits and impacts kept at most until taken.
const MAX_SPELL_EVENTS: usize = 64;

/// A shot the player loosed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shot {
    /// The draw, [`archery::MIN_DRAW_POWER`]..=1.
    pub power: f32,
    /// Its damage before armor.
    pub raw: f32,
    /// Units a second.
    pub speed: f32,
    /// Ammunition left.
    pub left: u32,
}

/// Why the player did not shoot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoShot {
    Dead,
    /// Playing a killmove (either side).
    InKillmove,
    /// No bow or crossbow in hand.
    NoBow,
    /// No ammunition equipped that fits it (none left, too).
    NoAmmo,
    /// Not drawing.
    NotDrawn,
    /// Loosed before the arrow was nocked.
    TooSoon,
}

/// Tuning read from the load order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CombatConfig {
    /// `fCombatDistance`.
    pub combat_distance: f32,
    pub block: BlockSettings,
    pub bash: BashSettings,
    pub difficulty: Difficulty,
    pub difficulty_settings: DifficultySettings,
    /// `fBowNPCSpreadAngle`, in radians: how far off an NPC's shot goes.
    pub npc_spread: f32,
    /// `iArrowInventoryChance` as a share: how often an arrow that hit
    /// an actor can be taken back from it.
    pub arrow_recovery: f32,
    /// `fArmorRatingMax` − 1 and `fArmorRatingPCMax` − 1: what skill at
    /// 100 adds to an armor piece's rating, for an NPC and for the player.
    pub armor_skill: (f32, f32),
    /// [`DAMAGE_SKILL`] and [`PLAYER_DAMAGE_SKILL`] as the load order
    /// sets them.
    pub damage_skill: ((f32, f32), (f32, f32)),
    pub detection: detection::DetectionSettings,
    pub death_force: DeathForce,
    /// `fVATSPlayerMagicTimeSlowdownMult`: how much of the time Slow Time
    /// takes from the world the player keeps ([`Combat::player_pace`]).
    pub magic_slowdown: f32,
    /// `fWarningTimer`: seconds one warned may stay before the attack
    /// ([`comer`]).
    pub warning_timer: f32,
    /// `fCombatApproachTargetSlowdownDistance`: the last units of its way
    /// to its foe a fighter walks. No vanilla master sets it; the CK
    /// wiki's "Category:Settings" lists 96.
    /// TODO(unverified): that it is measured back from where the fighter
    /// stops going on (from the foe itself, a fighter that stops further
    /// off than this would never slow).
    pub slowdown: f32,
    /// `fWeaponTwoHandedAnimationSpeedMult`: how much faster than its
    /// `WEAP` speed says a two-handed melee weapon swings
    /// ([`Combat::swing_speeds`]). No vanilla master sets it; the CK
    /// wiki's "Category:Settings" lists 1.5.
    pub two_handed_speed: f32,
}

/// How hard a killing blow throws the corpse: `fDeathForceDamageMin`/
/// `Max` (the damage range), `fDeathForceForceMin`/`Max` (the melee
/// force over that range) and `fDeathForceRangedForceMin`/`Max` (a
/// shot's).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeathForce {
    pub damage: (f32, f32),
    pub force: (f32, f32),
    pub ranged: (f32, f32),
}

impl Default for DeathForce {
    /// The vanilla masters' values.
    fn default() -> Self {
        DeathForce {
            damage: DEATH_FORCE_DAMAGE,
            force: DEATH_FORCE,
            ranged: DEATH_FORCE_RANGED,
        }
    }
}

/// The vanilla `fDeathForce*` settings ([`DeathForce`]).
const DEATH_FORCE_DAMAGE: (f32, f32) = (1.0, 40.0);
const DEATH_FORCE: (f32, f32) = (4.0, 12.0);
const DEATH_FORCE_RANGED: (f32, f32) = (10.0, 30.0);
/// The mass a death force moves (kg): one body of a human ragdoll.
/// TODO(unverified): how the engine applies the force (to the struck
/// body, as here to the whole ragdoll at that body's mass).
const DEATH_FORCE_MASS: f32 = 8.0;

/// The velocity (game units a second) a killing `blow` gives the
/// corpse, `toward` being from the killer to it: the death force of
/// the blow's damage ([`DeathForce`], linear between the two ends) as
/// an impulse on the body, along `toward` level. A spell's is the
/// melee one. TODO(unverified): the force taken as an impulse in
/// Havok units (N s) on one ragdoll body's mass (8 kg).
pub fn death_push(config: &CombatConfig, blow: &Blow, toward: Vec3) -> Vec3 {
    let f = config.death_force;
    let (lo, hi) = f.damage;
    let t = if hi > lo {
        ((blow.damage - lo) / (hi - lo)).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let (min, max) = if blow.kind == BlowKind::Shot {
        f.ranged
    } else {
        f.force
    };
    let impulse = min + (max - min) * t;
    let speed = impulse / DEATH_FORCE_MASS * sky_physics::HAVOK_SCALE;
    toward.with_z(0.0).normalize_or_zero() * speed
}

impl Default for CombatConfig {
    fn default() -> Self {
        CombatConfig {
            combat_distance: DEFAULT_COMBAT_DISTANCE,
            block: BlockSettings::default(),
            bash: BashSettings::default(),
            difficulty: Difficulty::default(),
            difficulty_settings: DifficultySettings::default(),
            npc_spread: 4f32.to_radians(),
            arrow_recovery: 0.33,
            armor_skill: (NPC_ARMOR_SKILL, PLAYER_ARMOR_SKILL),
            damage_skill: (DAMAGE_SKILL, PLAYER_DAMAGE_SKILL),
            detection: Default::default(),
            death_force: DeathForce::default(),
            magic_slowdown: 0.6,
            warning_timer: 5.0,
            slowdown: 96.0,
            two_handed_speed: 1.5,
        }
    }
}

impl CombatConfig {
    pub fn from_world(world: &World<'_>) -> CombatConfig {
        let d = CombatConfig::default();
        let raw = sky_world::settings::raw_settings(
            world,
            &[
                "fCombatDistance",
                "fBlockWeaponBase",
                "fBlockWeaponScaling",
                "fBlockSkillMult",
                "fBlockPowerAttackMult",
                "fBlockMax",
                "fShieldBaseFactor",
                "fShieldScalingFactor",
                "fStaminaBashBase",
                "fCombatBashReach",
                "fShieldBashMin",
                "fShieldBashMax",
                "fShieldBashPCMin",
                "fShieldBashPCMax",
                "fWeaponBashMin",
                "fWeaponBashMax",
                "fWeaponBashPCMin",
                "fWeaponBashPCMax",
                "fBowNPCSpreadAngle",
                "fAttachedArrowAgeMax",
                "fDiffMultHPByPCVE",
                "fDiffMultHPByPCE",
                "fDiffMultHPByPCN",
                "fDiffMultHPByPCH",
                "fDiffMultHPByPCVH",
                "fDiffMultHPByPCL",
                "fDiffMultHPToPCVE",
                "fDiffMultHPToPCE",
                "fDiffMultHPToPCN",
                "fDiffMultHPToPCH",
                "fDiffMultHPToPCVH",
                "fDiffMultHPToPCL",
                "iArrowInventoryChance",
                "fArmorRatingMax",
                "fArmorRatingPCMax",
                "fDeathForceDamageMin",
                "fDeathForceDamageMax",
                "fDeathForceForceMin",
                "fDeathForceForceMax",
                "fDeathForceRangedForceMin",
                "fDeathForceRangedForceMax",
                "fWarningTimer",
                "fCombatApproachTargetSlowdownDistance",
                "fWeaponTwoHandedAnimationSpeedMult",
                "fDamageSkillMin",
                "fDamageSkillMax",
                "fDamagePCSkillMin",
                "fDamagePCSkillMax",
                "fStaminaPowerBashBase",
                "fVATSPlayerMagicTimeSlowdownMult",
            ],
        );
        let v: Vec<Option<f32>> = raw.iter().map(|b| b.map(f32::from_le_bytes)).collect();
        let or = |i: usize, x: f32| v[i].filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(x);
        let pair = |i: usize, (min, max): (f32, f32)| (or(i, min), or(i + 1, max));
        let ds = d.difficulty_settings;
        // The chance is an integer setting.
        let chance = raw[32]
            .map(i32::from_le_bytes)
            .map_or(d.arrow_recovery, |c| (c as f32 / 100.0).clamp(0.0, 1.0));
        CombatConfig {
            combat_distance: v[0].filter(|d| *d > 0.0).unwrap_or(d.combat_distance),
            block: BlockSettings {
                base: or(1, d.block.base),
                scaling: or(2, d.block.scaling),
                skill_mult: or(3, d.block.skill_mult),
                power_mult: or(4, d.block.power_mult),
                max: or(5, d.block.max),
                shield_base: or(6, d.block.shield_base),
                shield_scaling: or(7, d.block.shield_scaling),
            },
            bash: BashSettings {
                stamina: or(8, d.bash.stamina),
                power_stamina: or(48, d.bash.power_stamina),
                reach: v[9].filter(|r| *r > 0.0).unwrap_or(d.bash.reach),
                shield: pair(10, d.bash.shield),
                shield_pc: pair(12, d.bash.shield_pc),
                weapon: pair(14, d.bash.weapon),
                weapon_pc: pair(16, d.bash.weapon_pc),
            },
            difficulty: d.difficulty,
            difficulty_settings: DifficultySettings {
                by_player: std::array::from_fn(|i| or(20 + i, ds.by_player[i])),
                to_player: std::array::from_fn(|i| or(26 + i, ds.to_player[i])),
            },
            npc_spread: or(18, d.npc_spread.to_degrees()).min(90.0).to_radians(),
            arrow_recovery: chance,
            armor_skill: (
                (or(33, d.armor_skill.0 + 1.0) - 1.0).max(0.0),
                (or(34, d.armor_skill.1 + 1.0) - 1.0).max(0.0),
            ),
            damage_skill: (pair(44, d.damage_skill.0), pair(46, d.damage_skill.1)),
            detection: detection::DetectionSettings::from_world(world),
            death_force: DeathForce {
                damage: pair(35, d.death_force.damage),
                force: pair(37, d.death_force.force),
                ranged: pair(39, d.death_force.ranged),
            },
            magic_slowdown: or(49, d.magic_slowdown).min(1.0),
            warning_timer: or(41, d.warning_timer),
            slowdown: or(42, d.slowdown),
            two_handed_speed: v[43]
                .filter(|m| m.is_finite() && *m > 0.0)
                .unwrap_or(d.two_handed_speed),
        }
    }
}

impl CombatConfig {
    /// The skill's damage range for the player, or for anybody else.
    pub fn damage_range(&self, player: bool) -> (f32, f32) {
        if player {
            self.damage_skill.1
        } else {
            self.damage_skill.0
        }
    }
}

/// The gait of a fighter with `to_go` units left of its way to its foe:
/// it walks the last `slowdown` of them, unless the foe moves faster than
/// it `walk`s and would leave it behind (by a tenth more, so that a foe at
/// its own pace does not set it to and fro).
fn approach_gait(to_go: f32, slowdown: f32, foe_speed: f32, walk: f32) -> Gait {
    if to_go <= slowdown && foe_speed <= walk * 1.1 {
        Gait::Walk
    } else {
        Gait::Run
    }
}

/// Where someone stands, for the brain.
#[derive(Debug, Clone, Copy)]
struct Spot {
    feet: Vec3,
    yaw: f32,
    radius: f32,
    /// Feet to head.
    height: f32,
    scale: f32,
}

impl Spot {
    fn chest(&self) -> Vec3 {
        self.feet + Vec3::Z * self.height * CHEST
    }
}

/// The player's side of a fight: the host says where it looks and what
/// keys it holds.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PlayerFight {
    /// Where it faces (radians, as an actor's yaw).
    pub yaw: f32,
    /// It holds its block up.
    pub blocking: bool,
    /// Seconds it has been drawing its bow.
    pub draw: Option<f32>,
    /// Where its spells leave from, and the direction it aims them
    /// along (without them: its chest, along `yaw`).
    pub eye: Option<Vec3>,
    pub aim: Option<Vec3>,
    /// It sneaks ([`Combat::player_sneak`]).
    pub sneaking: bool,
    /// The light on it, 0 (dark) to 100 (daylight); without one,
    /// [`detection::DEFAULT_LIGHT`].
    pub light: Option<f32>,
    /// It is outdoors.
    pub exterior: bool,
    /// The runtime's inventory revision its gear was made from.
    revision: Option<u64>,
    /// The ammunition that was on when its gear was last made: run out,
    /// the bow takes another. Not saved.
    ammo: Option<GlobalFormId>,
    /// Its melee swing or bash under way ([`swing`]).
    swing: Option<swing::PlayerSwing>,
    /// The next swing of a combo started.
    chained: bool,
    /// Its stagger under way ([`stagger`]).
    stagger: Option<stagger::Stagger>,
}

/// The player as the others sense it, and what they make of it.
#[derive(Debug, Default)]
struct Stealth {
    /// Where the player was a frame ago: what it moves at.
    last_feet: Option<Vec3>,
    player_speed: f32,
    sneaker: detection::Sneaker,
    /// Rays left this frame.
    rays: usize,
    /// Where in the running actors the rays are handed out from: the
    /// first one that went without last frame, so later actors are not
    /// always last.
    ray_start: usize,
    /// The most anyone notices of the player, as a meter.
    meter: f32,
    /// Someone that counts on the meter has detected the player.
    detected: bool,
    /// What the runtime was last told.
    told_sneaking: bool,
    told_blocking: bool,
    /// Seconds hidden near someone towards the next Sneak experience.
    hidden_for: f32,
}

/// Arrows stuck in the world at most (UESP "Skyrim:Archery": "Only 15
/// missed arrows or bolts can be present at once").
const MAX_STUCK: usize = 15;

/// How much of a stuck arrow stands out, and how near the crosshair's
/// ray must pass it (TODO(unverified): the original's pick of an arrow).
const ARROW_LENGTH: f32 = 60.0;
const ARROW_GRAB: f32 = 10.0;

/// The arrows in flight and stuck in the world.
#[derive(Debug, Default)]
struct Arrows {
    list: Vec<Arrow>,
    /// Draw ids of those gone since the last take.
    gone: Vec<u64>,
    /// Arrows loosed so far.
    count: u64,
}

impl Arrows {
    /// Looses `ammo` from `weapon` at `from` along `dir` with `power` of
    /// the draw; returns its speed.
    #[allow(clippy::too_many_arguments)]
    fn launch(
        &mut self,
        shooter: GlobalFormId,
        weapon: &EquippedWeapon,
        ammo: &EquippedAmmo,
        from: Vec3,
        dir: Vec3,
        power: f32,
        raw: f32,
    ) -> f32 {
        let flight = Flight::of(ammo.projectile.as_ref());
        let speed = flight.speed * power.clamp(0.0, 1.0);
        if self.list.len() >= MAX_ARROWS {
            let old = self.list.remove(0);
            self.drop_id(old.id);
        }
        self.count += 1;
        self.list.push(Arrow {
            id: ARROW_ID | (self.count & (ARROW_ID - 1)),
            shooter,
            weapon: Some(weapon.form),
            ammo: ammo.form,
            model: ammo
                .projectile
                .as_ref()
                .and_then(|p| p.model.clone())
                .unwrap_or_else(|| archery::DEFAULT_ARROW_MODEL.to_owned()),
            position: from,
            velocity: dir.normalize_or(Vec3::X) * speed,
            flight,
            raw,
            age: 0.0,
            flown: 0.0,
            stuck: None,
            spell: None,
            trap: None,
            burst: (ammo.projectile.as_ref()).and_then(|p| p.explosion.filter(|_| p.explodes)),
            order: None,
        });
        speed
    }

    fn drop_id(&mut self, id: u64) {
        if self.gone.len() < MAX_ARROWS * 4 {
            self.gone.push(id);
        }
    }
}

/// A hit to apply ([`Combat::apply`]).
struct Strike {
    attacker: GlobalFormId,
    target: GlobalFormId,
    /// The weapon (`WEAP`).
    source: Option<GlobalFormId>,
    /// The hand it is held in (`sky_runtime::magic::HAND_*`).
    hand: usize,
    raw: f32,
    power: bool,
    blocking: bool,
    kind: BlowKind,
    /// Whoever it hits takes it for no fight (`UseWeapon`).
    quiet: bool,
}

/// The fights of the running actors. See the module docs.
#[derive(Debug)]
pub struct Combat {
    pub config: CombatConfig,
    /// The player's seconds in one of the world's, above 1 under Slow Time
    /// ([`Combat::player_pace`]); set each frame, so never saved.
    player_rate: f32,
    gear: HashMap<GlobalFormId, Gear>,
    /// Changes with every actor's gear set or forgotten (for what keeps
    /// an index of it).
    gear_stamp: u64,
    fighters: HashMap<GlobalFormId, Fighter>,
    /// Weapons drawn or put away since the last take: the actor and the
    /// weapon now in its hand (0 melee, 1 ranged).
    weapon_changes: Vec<(GlobalFormId, Option<u8>)>,
    blows: Vec<Blow>,
    /// Swings and arrows that met the world ([`world_blow`]).
    world_blows: Vec<world_blow::WorldBlow>,
    arrows: Arrows,
    /// Who casts what ([`magic`]).
    spells: magic::Spells,
    /// What stays on the ground ([`hazards`]).
    hazards: hazards::Hazards,
    /// The runes laid ([`runes`]).
    runes: runes::Runes,
    /// The spells on things that break now ([`objects`]).
    on_things: objects::OnThings,
    pub player: PlayerFight,
    stealth: Stealth,
    /// Guards that reached the player to arrest it, with their faction.
    arrests: Vec<(GlobalFormId, GlobalFormId)>,
    /// The one a blow of the player's is landing on now: what the blow
    /// carries is part of its crime.
    striking: Option<GlobalFormId>,
    /// Actors the player assaulted that nobody saw yet: reported once
    /// someone has the player detected.
    /// TODO(unverified): not saved; after a load they are not reported.
    unreported: std::collections::HashSet<GlobalFormId>,
    /// The factions the player owes a bounty, and whether it resists
    /// their arrest: kept between frames, so as not to allocate.
    wanted: Vec<(GlobalFormId, bool)>,
    /// Actors that stopped running: the runtime ends their combat on the
    /// next think.
    left: Vec<GlobalFormId>,
    rng: Rng,
    /// The idle tree, for the killmoves ([`Combat::set_idles`]).
    idles: Option<std::sync::Arc<crate::idles::IdleTree>>,
    /// The killmoves playing.
    killmoves: Vec<killmove::Killmove>,
    /// The paired clips' offsets and times ([`Combat::set_pairings`]).
    pairings: Option<killmove::Pairings>,
    /// Where the host holds the player while it is a killmove's victim.
    player_held: Option<(Vec3, f32)>,
    /// Paired events for the player's graph, for the host.
    player_paired: Vec<String>,
    /// Those killed by a decapitating killmove or clip, for the host.
    decapitated: Vec<GlobalFormId>,
    /// Actors a Disarm effect reached, for the session to disarm.
    pub(crate) disarms: Vec<GlobalFormId>,
    /// The disarmed NPCs that may take their weapon up again: the actor,
    /// the fallen reference and the seconds since (`session/disarm.rs`).
    pub(crate) grabs: Vec<(GlobalFormId, GlobalFormId, f32)>,
    /// NPCs whose hands the runtime is yet to be told of
    /// ([`Runtime::set_held`]: `GetEquippedItemType` reads them).
    held_owed: Vec<GlobalFormId>,
    /// Each NPC's combat style's tactics, with the style its package
    /// named when they were read: read again when that changes.
    tactics: HashMap<GlobalFormId, (Option<GlobalFormId>, Tactics)>,
    /// Each attacker's race's attacks, read once.
    race_attacks: HashMap<GlobalFormId, std::sync::Arc<[sky_world::actors::RaceAttack]>>,
    /// Creatures summoned, at their casters' side ([`summon`]).
    summoned: Vec<summon::Summoned>,
    /// Summoned creatures that went, for the host.
    dismissed: Vec<GlobalFormId>,
    /// Raised ones sent away, whose effects are to end.
    released: Vec<GlobalFormId>,
    /// Spells that reached an actor, and those that went off somewhere,
    /// for the host to show.
    spell_hits: Vec<SpellHit>,
    impacts: Vec<SpellImpact>,
    /// Time the last think and resolve took.
    pub last_time: std::time::Duration,
}

impl Default for Combat {
    fn default() -> Self {
        Combat::new(CombatConfig::default())
    }
}

/// Departed actors kept at most until the next think.
const MAX_LEFT: usize = 4096;

/// Blows kept at most until taken.
const MAX_BLOWS: usize = 256;
/// Disarms kept at once.
pub(crate) const MAX_DISARMS: usize = 64;

impl Combat {
    pub fn new(config: CombatConfig) -> Combat {
        Combat {
            config,
            player_rate: 1.0,
            gear: HashMap::new(),
            gear_stamp: 0,
            fighters: HashMap::new(),
            weapon_changes: Vec::new(),
            blows: Vec::new(),
            world_blows: Vec::new(),
            spell_hits: Vec::new(),
            impacts: Vec::new(),
            arrows: Arrows::default(),
            spells: Default::default(),
            hazards: Default::default(),
            runes: Default::default(),
            on_things: Default::default(),
            player: PlayerFight::default(),
            stealth: Stealth::default(),
            arrests: Vec::new(),
            striking: None,
            unreported: std::collections::HashSet::new(),
            wanted: Vec::new(),
            left: Vec::new(),
            rng: Rng::new(0xc0ba7),
            race_attacks: HashMap::new(),
            tactics: HashMap::new(),
            held_owed: Vec::new(),
            idles: None,
            killmoves: Vec::new(),
            pairings: None,
            player_held: None,
            player_paired: Vec::new(),
            decapitated: Vec::new(),
            disarms: Vec::new(),
            grabs: Vec::new(),
            summoned: Vec::new(),
            dismissed: Vec::new(),
            released: Vec::new(),
            last_time: std::time::Duration::ZERO,
        }
    }

    /// The idle tree the killmoves are picked from.
    pub fn set_idles(&mut self, idles: std::sync::Arc<crate::idles::IdleTree>) {
        self.idles = Some(idles);
    }

    /// The killmoves playing.
    pub fn killmoves(&self) -> &[killmove::Killmove] {
        &self.killmoves
    }

    /// The killmove `victim` plays, to change its pairing (tests stand in
    /// for a paired clip with it).
    #[doc(hidden)]
    pub fn killmove_of_mut(&mut self, victim: GlobalFormId) -> Option<&mut killmove::Killmove> {
        self.killmoves.iter_mut().find(|k| k.victim == victim)
    }

    /// Where the killmoves' paired clips put the victim and when it dies
    /// (without them: [`killmove::Pairing::fallback`]).
    pub fn set_pairings(&mut self, pairings: killmove::Pairings) {
        self.pairings = Some(pairings);
    }

    /// Where the player stands and faces (radians counterclockwise from
    /// +x) while a killmove holds it as its victim: the host keeps its
    /// body there and takes no movement.
    pub fn player_held(&self) -> Option<(Vec3, f32)> {
        self.player_held
    }

    /// Whether the actor is held in a killmove (either side): its graph
    /// plays the pair, nothing else moves it.
    pub fn in_pair(&self, actor: GlobalFormId) -> bool {
        self.in_killmove(actor)
    }

    /// Whether `actor` plays the victim's side of a killmove (its pose
    /// is the paired clip's `2_` tracks).
    pub fn is_victim(&self, actor: GlobalFormId) -> bool {
        self.killmoves.iter().any(|k| k.victim == actor)
    }

    /// The paired events the player's graph is to play (its killmoves).
    pub fn take_player_paired(&mut self) -> Vec<String> {
        std::mem::take(&mut self.player_paired)
    }

    /// The spells that reached an actor since the last take.
    pub fn take_spell_hits(&mut self) -> Vec<SpellHit> {
        std::mem::take(&mut self.spell_hits)
    }

    /// Where spells went off since the last take.
    pub fn take_impacts(&mut self) -> Vec<SpellImpact> {
        std::mem::take(&mut self.impacts)
    }

    /// The host is to take `actor`'s head off (a clip said so).
    pub fn behead(&mut self, actor: GlobalFormId) {
        if self.decapitated.len() < MAX_BLOWS && !self.decapitated.contains(&actor) {
            self.decapitated.push(actor);
        }
    }

    /// Those a killmove beheaded since the last take.
    pub fn take_decapitated(&mut self) -> Vec<GlobalFormId> {
        std::mem::take(&mut self.decapitated)
    }

    /// The world's clock and the player's own, in real seconds of each:
    /// 1 and 1, or slowed by the player's Slow Time. The player keeps part
    /// of the time the world loses (CK wiki "Perk Entry Point", "Modify
    /// Player Magic Slowdown": at 1 he moves at normal speed; the game
    /// setting's 0.6 gives 0.72 at the first word, UESP "Skyrim:Slow
    /// Time" saying 70%). TODO(unverified): that it is linear in the
    /// world's, as here.
    pub fn player_pace(&mut self, rt: &Runtime) -> (f32, f32) {
        use sky_records::perk::entry_point::MOD_PLAYER_MAGIC_SLOWDOWN;
        let world = rt.time_rate();
        let mut player = 1.0;
        if world < 1.0 {
            let (me, kept) = (rt.player(), self.config.magic_slowdown);
            let kept = rt.perk_value(me, MOD_PLAYER_MAGIC_SLOWDOWN, kept, [None, None]);
            let kept = if kept.is_finite() { kept } else { 0.0 };
            player = world + (1.0 - world) * kept.clamp(0.0, 1.0);
        }
        self.player_rate = player / world;
        (world, player)
    }

    /// What `actor` fights with.
    pub fn set_gear(&mut self, actor: GlobalFormId, gear: Gear) {
        self.gear.insert(actor, gear);
        self.gear_stamp += 1;
        if self.held_owed.len() < MAX_LEFT {
            self.held_owed.push(actor);
        }
    }

    pub fn gear(&self, actor: GlobalFormId) -> Option<&Gear> {
        self.gear.get(&actor)
    }

    /// Every actor's gear.
    pub fn gears(&self) -> impl Iterator<Item = (GlobalFormId, &Gear)> {
        self.gear.iter().map(|(id, g)| (*id, g))
    }

    /// A number that changes whenever an actor's gear is set or
    /// forgotten.
    pub fn gear_stamp(&self) -> u64 {
        self.gear_stamp
    }

    /// What `actor` wears and holds: its weapons, ammunition and armor
    /// (pickpocketing keeps them on it).
    pub fn worn(&self, actor: GlobalFormId) -> Vec<GlobalFormId> {
        let Some(g) = self.gear.get(&actor) else {
            return Vec::new();
        };
        let mut out: Vec<GlobalFormId> = [&g.weapon, &g.left, &g.ranged]
            .into_iter()
            .flatten()
            .map(|w| w.form)
            .chain(g.ammo.as_ref().map(|a| a.form))
            .chain(g.armor.iter().filter_map(|a| a.form))
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Forgets an actor that stopped running; its combat in the runtime
    /// ends on the next [`Combat::think`] unless it runs again by then.
    pub fn forget(&mut self, actor: GlobalFormId) {
        self.gear.remove(&actor);
        self.gear_stamp += 1;
        self.fighters.remove(&actor);
        self.spells.forget(actor);
        self.tactics.remove(&actor);
        self.race_attacks.remove(&actor);
        self.grabs.retain(|g| g.0 != actor);
        if self.killmoves.iter().any(|k| k.attacker == actor) {
            self.player_held = None;
        }
        if self.left.len() < MAX_LEFT {
            self.left.push(actor);
        }
    }

    /// Forgets who is owed an end of combat or their hands back: a load
    /// swaps the runtime, and nothing of it is theirs.
    pub(crate) fn forget_departed(&mut self) {
        self.left.clear();
        self.held_owed.clear();
        self.disarms.clear();
        self.grabs.clear();
    }

    /// Whether `actor` swings an attack that keeps its heading and takes
    /// its clips' turn ([`attacks::AttackArc::turns`]).
    pub fn swing_turns(&self, actor: GlobalFormId) -> bool {
        self.fighters.get(&actor).is_some_and(|f| {
            matches!(f.phase, Phase::Attacking { .. }) && f.attack_arc.is_some_and(|(a, _)| a.turns)
        })
    }

    /// `push`, the root motion of `actor`'s attack or bash, cut where
    /// its capsule would meet its foe's ([`attacks::stop_at`]).
    pub(crate) fn stop_push(
        &self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        player: (GlobalFormId, Vec3),
        actor: GlobalFormId,
        push: Vec3,
    ) -> Vec3 {
        let Some(foe) = self
            .fighters
            .get(&actor)
            .filter(|f| matches!(f.phase, Phase::Attacking { .. } | Phase::Bashing { .. }))
            .and_then(|f| f.target)
        else {
            return push;
        };
        let foe_id = foe;
        let (Some(me), Some(foe)) = (
            Self::spot(ai, scales, actor),
            Self::spot_of(ai, scales, player, foe),
        ) else {
            return push;
        };
        // One well above or below is not in the way.
        if (foe.feet.z - me.feet.z).abs() > me.height {
            return push;
        }
        let contact = hull::side(ai, actor, &me, foe.feet)
            + hull::side(ai, foe_id, &foe, me.feet)
            + CONTACT_GAP;
        let cut = attacks::stop_at(push.truncate(), (foe.feet - me.feet).truncate(), contact);
        cut.extend(push.z)
    }

    pub fn fighter(&self, actor: GlobalFormId) -> Option<&Fighter> {
        self.fighters.get(&actor)
    }

    /// Fights `actor` by `tactics` in place of its combat style's (tests).
    pub fn set_tactics(&mut self, actor: GlobalFormId, tactics: Tactics) {
        self.tactics.insert(actor, (None, tactics));
    }

    /// The "Flight" tab of `actor`'s combat style (the default's before
    /// it has been looked at in a fight): what a dragon does
    /// ([`sky_ai::dragon::Brain`]).
    pub fn flight_style(&self, actor: GlobalFormId) -> sky_records::magic::CombatStyleFlight {
        self.tactics
            .get(&actor)
            .map_or_else(Default::default, |(_, t)| t.flight)
    }

    /// The actors fighting `target` now, by form.
    pub fn attackers(&self, target: GlobalFormId) -> Vec<GlobalFormId> {
        let mut out: Vec<GlobalFormId> = self
            .fighters
            .iter()
            .filter(|(_, f)| f.target == Some(target))
            .map(|(&id, _)| id)
            .collect();
        out.sort_unstable();
        out
    }

    /// Whether `actor`'s weapons are out, and whether its left hand is
    /// free for a torch.
    pub fn torch_hand(&self, actor: GlobalFormId) -> (bool, bool) {
        if self.spells.acting.hands_up(actor) {
            return (false, false);
        }
        match self.fighters.get(&actor) {
            Some(f) if f.phase != Phase::Calm => {
                let gear = self.gear.get(&actor);
                (f.drawn, gear.is_none_or(|g| g.left_free(f.ranged)))
            }
            _ => (false, true),
        }
    }

    /// What `actor`'s left hand goes back to once it holds no torch.
    pub fn left_hand(&self, actor: GlobalFormId) -> u8 {
        let Some(gear) = self.gear.get(&actor) else {
            return 0;
        };
        match self.fighters.get(&actor) {
            Some(f) if f.phase != Phase::Calm => gear.graph_hands(f.ranged).left,
            _ if gear.shield().is_some() => crate::player_graph::HAND_SHIELD,
            _ => 0,
        }
    }

    /// Actors fighting now.
    pub fn fighting(&self) -> usize {
        self.fighters
            .values()
            .filter(|f| f.target.is_some())
            .count()
    }

    /// Weapons drawn or sheathed since the last call, for the renderer:
    /// the actor and the weapon now in its hand (0 melee, 1 ranged; None
    /// when both are away).
    pub fn take_weapon_changes(&mut self) -> Vec<(GlobalFormId, Option<u8>)> {
        std::mem::take(&mut self.weapon_changes)
    }

    /// The arrows in flight and stuck in the world.
    pub fn arrows(&self) -> &[Arrow] {
        &self.arrows.list
    }

    /// Draw ids of the arrows that are gone since the last call.
    pub fn take_arrows_gone(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.arrows.gone)
    }

    /// Hits landed since the last call.
    pub fn take_blows(&mut self) -> Vec<Blow> {
        std::mem::take(&mut self.blows)
    }

    /// How `id` stands to the player for its ambient lines
    /// ([`detection::mood`]): calm, alert, fighting or having lost it.
    pub fn mood(&self, rt: &Runtime, id: GlobalFormId) -> sky_runtime::ambient::Mood {
        use sky_runtime::ambient::Mood;
        let player = rt.player();
        let fights = rt.combat_target(id);
        let Some(f) = self.fighters.get(&id) else {
            return if fights == Some(player) {
                Mood::Combat
            } else {
                Mood::Calm
            };
        };
        let stance = detection::Stance {
            fights_player: fights == Some(player),
            fights_other: fights.is_some_and(|t| t != player),
            detects: f.detects_player,
            lost: f.unsensed >= LOST_AFTER,
            noticing: f.noticing,
        };
        detection::mood(&stance, || {
            let aggression = rt.actor_value(id, "aggression").unwrap_or(0.0);
            aggression >= 1.0
                && attacks_on_sight(aggression, rt.regard(id, player))
                && !rt.magic_flags(id).calmed
                && !rt.is_bleeding_out(id)
        })
    }

    /// The player as detection last took it.
    pub fn sneaker(&self) -> &detection::Sneaker {
        &self.stealth.sneaker
    }

    /// The stealth meter, what the HUD's eye shows: 0 while nobody
    /// notices the player, 1 once someone has detected it. Only actors
    /// that count on it move it ([`Combat::eye_detected`]).
    pub fn stealth_meter(&self) -> f32 {
        self.stealth.meter
    }

    /// Whether the eye shows the player detected: an actor that counts on
    /// the meter has detected it. Left out are those whose record says
    /// "Doesn't affect stealth meter"; those a script set so
    /// (`SetNotShowOnStealthMeter`), while not hostile to the player; the
    /// player's teammates (UESP "Skyrim:Sneak", "Followers": unlike the
    /// temporary followers of quests, regular ones do not open the eye)
    /// and its summoned. They all detect, witness and count for sneak
    /// attacks and experience as anyone does.
    /// TODO(unverified): that every teammate is such a regular follower,
    /// and that the player's summoned are left out as its followers are.
    pub fn eye_detected(&self) -> bool {
        self.stealth.detected
    }

    /// Whether any running actor has detected the player.
    pub fn player_detected(&self) -> bool {
        self.fighters.values().any(|f| f.detects_player)
    }

    /// The running actors that have detected the player, sorted: the
    /// witnesses of what it does.
    pub fn witnesses(&self, rt: &Runtime) -> Vec<GlobalFormId> {
        let mut out: Vec<GlobalFormId> = self
            .fighters
            .iter()
            .filter(|(id, f)| f.detects_player && !rt.is_dead(**id))
            .map(|(&id, _)| id)
            .collect();
        out.sort_unstable();
        out
    }

    /// The crime faction of the first witness ([`Combat::witnesses`])
    /// that has one, without listing them.
    pub fn witness_faction(&self, rt: &Runtime) -> Option<GlobalFormId> {
        self.fighters
            .iter()
            .filter(|(id, f)| f.detects_player && !rt.is_dead(**id))
            .filter_map(|(&id, _)| Some((id, rt.actor_crime_faction(id)?)))
            .min_by_key(|&(id, _)| id)
            .map(|(_, f)| f)
    }

    /// The player starts or stops sneaking (not while dead). Returns
    /// whether it sneaks now.
    pub fn player_sneak(&mut self, rt: &Runtime, on: bool) -> bool {
        self.player.sneaking = on && !rt.is_dead(rt.player());
        self.player.sneaking
    }

    /// Guards that came up to the player to arrest it since the last
    /// call, with their crime faction: the host starts their dialogue.
    pub fn take_arrests(&mut self) -> Vec<(GlobalFormId, GlobalFormId)> {
        std::mem::take(&mut self.arrests)
    }

    /// The player's bounty with `faction` was settled (paid, or served):
    /// those of the faction stop fighting it.
    pub fn crime_settled(&mut self, rt: &mut Runtime, faction: GlobalFormId) {
        // What the bounty forgot is not reported later either.
        self.unreported.retain(|&v| rt.was_assaulted(v));
        let player = rt.player();
        for (&id, f) in &mut self.fighters {
            let fights = f.target == Some(player) || f.resume == Some(player);
            if fights && rt.actor_crime_faction(id) == Some(faction) {
                f.target = None;
                f.synced = None;
                f.resume = None;
                rt.set_combat_target(id, None);
            }
        }
    }

    /// Who is owed a stagger at the next [`Combat::send_pending`].
    pub(crate) fn staggering(&self) -> impl Iterator<Item = GlobalFormId> + '_ {
        let owed = self.fighters.iter().filter(|(_, f)| f.stagger_owed);
        owed.map(|(id, _)| *id)
    }

    /// Staggers a running actor, as a blow does.
    pub fn stagger_actor(&mut self, actor: GlobalFormId) {
        if actor == GlobalFormId::new(0, crate::player_body::PLAYER_REF) {
            self.stagger_player(actor, None);
        } else if let Some(f) = self.fighters.get_mut(&actor) {
            f.stagger();
        }
    }

    /// Has `actor` fight `target` (as `StartCombat`).
    pub fn start(&mut self, actor: GlobalFormId, target: GlobalFormId) {
        self.fighters
            .entry(actor)
            .or_insert_with(|| Fighter::new(0.0))
            .target = Some(target);
    }

    fn spot(ai: &Ai, scales: &HashMap<GlobalFormId, f32>, id: GlobalFormId) -> Option<Spot> {
        let a = ai.actor(id)?;
        Some(Spot {
            feet: a.feet(),
            yaw: a.yaw(),
            radius: a.capsule().radius,
            height: a.capsule().height,
            scale: scales.get(&id).copied().unwrap_or(1.0),
        })
    }

    fn spot_of(
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        player: (GlobalFormId, Vec3),
        id: GlobalFormId,
    ) -> Option<Spot> {
        if id == player.0 {
            return Some(Spot {
                feet: player.1,
                yaw: 0.0,
                radius: PLAYER_RADIUS,
                height: PLAYER_HEIGHT,
                scale: 1.0,
            });
        }
        Self::spot(ai, scales, id)
    }

    /// Whether `id` fights with its bow now: an NPC by its fighter, the
    /// player whenever it has one equipped.
    pub(crate) fn shooting(&self, id: GlobalFormId) -> bool {
        match self.fighters.get(&id) {
            Some(f) => f.ranged,
            None => self.gear.get(&id).is_some_and(|g| g.ranged.is_some()),
        }
    }

    /// The stuck arrow the ray from `origin` along `dir` (a unit vector)
    /// meets within `reach`: its draw id, its `AMMO` and how far along
    /// the ray.
    pub fn arrow_under(
        &self,
        origin: Vec3,
        dir: Vec3,
        reach: f32,
    ) -> Option<(u64, GlobalFormId, f32)> {
        let stuck = (self.arrows.list.iter()).filter(|a| a.stuck.is_some() && a.spell.is_none());
        let met = stuck.filter_map(|a| {
            let tail = a.position - a.direction() * ARROW_LENGTH;
            let along = archery::ray_passes(origin, dir, tail, a.position, ARROW_GRAB)?;
            (along <= reach).then_some((a.id, a.ammo, along))
        });
        met.min_by(|a, b| a.2.total_cmp(&b.2))
    }

    /// The stuck arrow `id` is taken: it is gone from the world.
    pub fn take_arrow(&mut self, id: u64) {
        let before = self.arrows.list.len();
        self.arrows.list.retain(|a| a.id != id || a.stuck.is_none());
        if self.arrows.list.len() < before {
            self.arrows.drop_id(id);
        }
    }

    /// Takes away the arrows and missiles in the air or stuck: they are in
    /// the space, or the game, left behind. They are reported gone
    /// ([`Combat::take_arrows_gone`]).
    pub fn drop_arrows(&mut self) {
        for a in std::mem::take(&mut self.arrows.list) {
            self.arrows.drop_id(a.id);
        }
        // What the world was just met by is left there.
        self.world_blows.clear();
        // What was about to go off stays where it was.
        self.spells.blasts.clear();
        self.hazards.clear();
        self.runes.clear();
        self.on_things.clear();
    }

    /// A saved game was loaded: arrows in the air or stuck belong to the
    /// game left behind, and so do the player's raised block and its
    /// draw. Its gear is made again at the next [`Combat::sync_player`].
    /// The arrows are reported gone ([`Combat::take_arrows_gone`]).
    /// The killmoves playing end with no blow (a save keeps none): their
    /// victims, beheaded or not, are as the save has them.
    pub fn loaded(&mut self) {
        self.drop_arrows();
        self.killmoves.clear();
        self.player_held = None;
        self.player_paired.clear();
        self.decapitated.clear();
        self.disarms.clear();
        self.grabs.clear();
        self.blows.clear();
        self.world_blows.clear();
        self.drop_player_stagger();
        self.player.blocking = false;
        self.player.draw = None;
        self.player_end_swing();
        self.player.revision = None;
        self.player.ammo = None;
        self.player.sneaking = false;
        self.stealth = Stealth::default();
        self.arrests.clear();
        self.unreported.clear();
        self.drop_acts();
        self.spells.clear();
        // Hits and impacts not yet taken are the old game's.
        self.spell_hits.clear();
        self.impacts.clear();
        // Summons belong to the game left behind: the host took them out
        // of it ([`Combat::drop_summons`]) before the load, and an id of
        // theirs may name a reference of the loaded game. The save's own
        // are brought back by the host ([`Combat::summoned`]).
        self.summoned.clear();
        self.dismissed.clear();
        self.released.clear();
        // Whoever was casting starts over: its cast is not saved. What
        // anyone had detected is sensed again. A foe kept for when one
        // gets up from bleeding out is the old game's: the save says
        // whom it fights. So is the foe it fights now: one down in the
        // loaded save would keep it for when it gets up before the next
        // frame reads the save's.
        for f in self.fighters.values_mut() {
            f.resume = None;
            f.attack_arc = None;
            f.target = None;
            f.synced = None;
            f.radii = None;
            f.comer.leave();
            if matches!(f.phase, Phase::Casting | Phase::Paired) {
                f.enter(Phase::Ready);
            }
            f.detects_player = false;
            f.level = f32::NEG_INFINITY;
            f.noticing = false;
            f.unsensed = 0.0;
            f.sense_in = 0.0;
            f.unseen = 0.0;
        }
    }

    /// Makes the player's gear from what it has equipped, when its
    /// inventory changed (a load included).
    pub fn sync_player(&mut self, db: &impl ActorRecords, rt: &mut Runtime) {
        let rev = rt.inventory_revision();
        if self.player.revision == Some(rev) {
            return;
        }
        self.player.revision = Some(rev);
        let player = rt.player();
        let made = crate::crafting::MadeRecords::new(db, rt, player);
        let mut gear = crate::inventory::gear_of(&made, &rt.inventory(player));
        // The last of the ammunition that was on is shot, dropped or
        // sold: the bow takes the weakest of what is left.
        let spent = self.player.ammo.filter(|&a| rt.item_count(player, a) == 0);
        if spent.is_some() && crate::inventory::arm(&made, rt, player).is_some() {
            gear = crate::inventory::gear_of(&made, &rt.inventory(player));
        }
        self.player.ammo = gear.ammo.as_ref().map(|a| a.form);
        if !gear.can_shoot() {
            self.player.draw = None;
        }
        if gear.ranged.is_some() {
            self.player.blocking = false;
        }
        // A weapon or shield taken in hand puts that hand's spell away.
        crate::inventory::put_away_spells(rt, player, &gear);
        self.gear.insert(player, gear);
        self.gear_stamp += 1;
    }

    /// How far `actor`'s `swing` reaches, before its scale: as the weapon
    /// of its hand does, or the fist. TODO(unverified): both hands reach as
    /// the right.
    fn swing_reach(&self, rt: &Runtime, actor: GlobalFormId, swing: Swing) -> f32 {
        let gear = self.gear.get(&actor);
        let weapon = gear.and_then(|g| g.hand(swing.hands()[0]));
        weapon_reach(weapon, &self.config, rt, actor)
    }

    /// Chooses what each running actor does this frame (before the AI
    /// moves them): targets, orders, and the graph events of draws,
    /// swings and blocks. Lines of sight are asked of `collision` (the
    /// world's; without one nothing is in the way).
    #[allow(clippy::too_many_arguments)]
    pub fn think(
        &mut self,
        ai: &mut Ai,
        animators: &mut HashMap<GlobalFormId, Animator>,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        player: Vec3,
        (collision, nav): (Option<&CollisionWorld>, &NavWorld),
        dt: f32,
    ) {
        let t0 = Instant::now();
        let player_id = rt.player();
        self.give_knocks(ai);
        self.age_summons(rt, dt);
        rt.regenerate(dt);
        rt.age_friend_hits(dt);
        let player_dead = rt.is_dead(player_id);
        if player_dead {
            self.player.blocking = false;
            self.player.draw = None;
            self.player.sneaking = false;
        } else if let Some(held) = &mut self.player.draw {
            *held += dt;
        }
        self.sense_player(rt, player, dt);
        // The factions the player owes a bounty, and whether it resists
        // their arrest (nobody, nearly always).
        let mut wanted = std::mem::take(&mut self.wanted);
        wanted.clear();
        if !player_dead {
            rt.wanted_into(&mut wanted);
        }
        for (actor, target) in rt.take_combat_requests() {
            match target {
                Some(t) => self.start(actor, t),
                None => {
                    if let Some(f) = self.fighters.get_mut(&actor) {
                        f.target = None;
                        f.struck_by_player = false;
                    }
                }
            }
        }
        let ids: Vec<GlobalFormId> = ai.actors().iter().map(|a| a.reference).collect();
        let running: std::collections::HashSet<GlobalFormId> = ids.iter().copied().collect();
        // Fighters that stopped running are dropped, and their combat ends.
        if self.fighters.len() > ids.len() {
            let left = &mut self.left;
            self.fighters.retain(|id, _| {
                let keep = running.contains(id);
                if !keep {
                    left.push(*id);
                }
                keep
            });
        }
        for id in std::mem::take(&mut self.left) {
            if !running.contains(&id) {
                if rt.combat_target(id).is_some() {
                    rt.set_combat_target(id, None);
                }
                rt.forget_detection(id);
            }
        }
        for id in std::mem::take(&mut self.held_owed) {
            let hands = self.gear.get(&id).map_or([None; 2], |g| {
                let right = g.weapon.as_ref().or(g.ranged.as_ref()).map(|w| w.form);
                let left = g
                    .left
                    .as_ref()
                    .map(|w| w.form)
                    .or_else(|| g.shield().and_then(|s| s.form));
                [left, right]
            });
            rt.set_held(id, hands);
        }
        self.advance_killmoves(
            ai,
            animators,
            scales,
            (rt, collision, nav),
            (player_id, player),
            dt,
        );
        self.advance_player_stagger(dt);
        self.aim_summons(ai, scales, rt, (player_id, player));
        // Who fought whom last frame, for those who help.
        let fights: Vec<(GlobalFormId, GlobalFormId)> = self
            .fighters
            .iter()
            .filter_map(|(&id, f)| f.target.map(|t| (id, t)))
            .collect();
        // Those the player has struck: see `takes_a_side`.
        let struck: std::collections::HashSet<GlobalFormId> = self
            .fighters
            .iter()
            .filter_map(|(&id, f)| f.struck_by_player.then_some(id))
            .collect();
        // Who was mid-swing last frame, for those who block or bash.
        let swinging: std::collections::HashSet<GlobalFormId> = self
            .fighters
            .iter()
            .filter(|(_, f)| matches!(f.phase, Phase::Attacking { hit: false, .. }))
            .map(|(&id, _)| id)
            .collect();
        // Who was staggered or blocking, for the power attack chances.
        let staggered: std::collections::HashSet<GlobalFormId> = self
            .fighters
            .iter()
            .filter(|(_, f)| f.phase == Phase::Staggered)
            .map(|(&id, _)| id)
            .chain(self.player_staggered().then(|| rt.player()))
            .collect();
        let mut guarding: std::collections::HashSet<GlobalFormId> = self
            .fighters
            .iter()
            .filter(|(_, f)| f.phase == Phase::Blocking)
            .map(|(&id, _)| id)
            .collect();
        if self.player.blocking {
            guarding.insert(player_id);
        }
        // Who aims a bow or a spell, for those who sidestep it.
        let mut aiming: std::collections::HashSet<GlobalFormId> = self
            .fighters
            .iter()
            .filter(|(_, f)| matches!(f.phase, Phase::Aiming | Phase::Casting))
            .map(|(&id, _)| id)
            .collect();
        if self.player.draw.is_some() {
            aiming.insert(player_id);
        }
        // Who swings a power attack, for the bash chance.
        let powering: std::collections::HashSet<GlobalFormId> = self
            .fighters
            .iter()
            .filter(|(_, f)| {
                matches!(
                    f.phase,
                    Phase::Attacking {
                        power: true,
                        hit: false,
                        ..
                    }
                )
            })
            .map(|(&id, _)| id)
            .collect();
        // Rays go first to the first actor that went without last frame.
        let start = if ids.is_empty() {
            0
        } else {
            self.stealth.ray_start % ids.len()
        };
        let mut starved = None;
        // Someone near the sneaking player that does not see it.
        let mut hidden_near = false;
        for k in 0..ids.len() {
            let id = ids[(start + k) % ids.len()];
            if rt.is_dead(id) || rt.is_disabled(id) {
                if let Some(f) = self.fighters.get_mut(&id) {
                    f.target = None;
                    f.synced = None;
                    f.comer.leave();
                    f.level = f32::NEG_INFINITY;
                    f.noticing = false;
                    f.unsensed = 0.0;
                    if std::mem::take(&mut f.detects_player) {
                        rt.set_detected(id, player_id, false);
                    }
                }
                continue;
            }
            let Some(me) = Self::spot(ai, scales, id) else {
                continue;
            };
            // Its package may name another style than its own (CK wiki
            // "Package (Form)").
            let over = ai
                .actor(id)
                .and_then(|a| a.package())
                .and_then(|p| p.combat_style);
            let tactics = match self.tactics.get(&id) {
                Some(&(read_for, t)) if read_for == over => t,
                before => {
                    if before.is_some() {
                        self.spells.restyle(id);
                    }
                    let style = over
                        .and_then(|s| rt.combat_style_record(s))
                        .or_else(|| rt.combat_style(id));
                    let t = Tactics::of(style.as_ref());
                    self.tactics.insert(id, (over, t));
                    t
                }
            };
            let paired = self
                .killmoves
                .iter()
                .any(|k| k.attacker == id || k.victim == id);
            if paired {
                continue;
            }
            let look = self.rng.range(0.0, DETECT_EVERY);
            let race_attacks = self
                .fighters
                .get(&id)
                .is_some_and(|f| f.recovery.is_some())
                .then(|| self.race_attack_list(rt, id));
            let fighter = self
                .fighters
                .entry(id)
                .or_insert_with(|| Fighter::new(look));
            fighter.timer += dt;
            fighter.pause -= dt;
            fighter.look_in -= dt;
            fighter.sense_in -= dt;
            fighter.arrest_in -= dt;
            fighter.aim_in -= dt;
            if self.stealth.sneaker.sneaking
                && !fighter.detects_player
                && (player - me.feet).length() < SNEAK_XP_RADIUS
            {
                hidden_near = true;
            }
            // Its senses: what it notices of the player.
            if fighter.sense_in <= 0.0 {
                let set = &self.config.detection;
                let to = player - me.feet;
                let distance = to.length();
                let near = !player_dead && distance < set.reach(self.player.exterior);
                let sensed = if !near {
                    Some((f32::NEG_INFINITY, 0.0, false))
                } else {
                    let line = match collision {
                        None => Some(true),
                        Some(_) if self.stealth.rays == 0 => {
                            starved = starved.or(Some(k));
                            None
                        }
                        Some(c) => {
                            self.stealth.rays -= 1;
                            let eye = me.feet + Vec3::Z * me.height * EYES;
                            let share = if self.stealth.sneaker.sneaking {
                                0.5
                            } else {
                                CHEST
                            };
                            let seg = player + Vec3::Z * PLAYER_HEIGHT * share - eye;
                            Some(c.world_ray(eye, seg, seg.length()).is_none())
                        }
                    };
                    line.map(|line| {
                        fighter.line = line;
                        let facing = angle_between(me.yaw, to.y.atan2(to.x)).abs();
                        let sight = detection::Sight {
                            distance,
                            line,
                            in_cone: facing <= set.view_cone * 0.5,
                            exterior: self.player.exterior,
                            detector_skill: rt.actor_value(id, "sneak").unwrap_or(15.0),
                            alert: fighter.target.is_some(),
                        };
                        let sneaker = &self.stealth.sneaker;
                        let level = detection::detection_level(set, sneaker, &sight);
                        let rest = detection::rest_level(set, sneaker, &sight);
                        let noticing = detection::noticing(set, sneaker, &sight, level);
                        (level, rest, noticing)
                    })
                };
                // Out of rays: it looks again next frame.
                if let Some((level, rest, noticing)) = sensed {
                    fighter.sense_in = DETECT_EVERY;
                    fighter.level = level;
                    fighter.rest = rest;
                    fighter.noticing = noticing;
                    let on = level > 0.0;
                    if on != fighter.detects_player {
                        fighter.detects_player = on;
                        rt.set_detected(id, player_id, on);
                    }
                }
            }
            // Going down: the runtime has already dropped the foe, which
            // the fighter still knows; it fights it again once up.
            if fighter.phase != Phase::Down && rt.is_bleeding_out(id) {
                fighter.resume = fighter.resume.or(fighter.target).or(fighter.synced);
            }
            // A runtime changed from outside (a loaded save) says whom it
            // fights.
            let in_runtime = rt.combat_target(id);
            if in_runtime != fighter.synced {
                fighter.target = in_runtime;
                fighter.synced = in_runtime;
            }
            // Down: nothing until it gets up.
            if rt.is_bleeding_out(id) {
                if fighter.phase != Phase::Down {
                    let blocking = fighter.phase == Phase::Blocking;
                    fighter.enter(Phase::Down);
                    fighter.comer.leave();
                    fighter.target = None;
                    fighter.synced = None;
                    if let Some(a) = animators.get_mut(&id) {
                        if blocking {
                            a.set_variable("iWantBlock", 0.0);
                        }
                        a.send_event("bleedOutStart");
                    }
                    rt.set_combat_target(id, None);
                    ai.set_combat(id, Some(Order::Stand));
                }
                continue;
            }
            if fighter.phase == Phase::Down {
                fighter.enter(if fighter.drawn {
                    Phase::Ready
                } else {
                    Phase::Calm
                });
                if let Some(a) = animators.get_mut(&id) {
                    a.send_event("bleedOutStop");
                }
                eprintln!(
                    "bleedout: {id:?} is up with {:.0}% of its health",
                    100.0 * rt.actor_value_percentage(id, "health").unwrap_or(1.0)
                );
                // Up again: back at the foe it fought, if it still can be
                // fought (and nobody gave it another meanwhile).
                if let Some(t) = fighter.resume.take()
                    && fighter.target.is_none()
                    && t != id
                    && !rt.is_dead(t)
                    && !rt.is_disabled(t)
                    && !rt.is_bleeding_out(t)
                {
                    fighter.target = Some(t);
                }
            }
            // Held by magic: the paralysed do nothing, the calmed do not
            // fight.
            let spellbound = rt.magic_flags(id);
            if spellbound.paralyzed {
                if fighter.phase != Phase::Paralyzed {
                    let blocking = fighter.phase == Phase::Blocking;
                    fighter.enter(Phase::Paralyzed);
                    self.spells.cancel(id);
                    fighter.comer.leave();
                    if blocking && let Some(a) = animators.get_mut(&id) {
                        a.set_variable("iWantBlock", 0.0);
                        a.send_event("blockStop");
                    }
                }
                ai.set_combat(id, Some(Order::Stand));
                continue;
            }
            if fighter.phase == Phase::Paralyzed {
                fighter.enter(if fighter.drawn {
                    Phase::Ready
                } else {
                    Phase::Calm
                });
            }
            if spellbound.calmed {
                fighter.target = None;
                fighter.look_in = DETECT_EVERY;
            }
            // The target: kept while it can be fought, else looked for.
            if let Some(t) = fighter.target {
                // One in the air strafes from further than the sight of one
                // on foot: its circles pass the radius of a walker's.
                // TODO(unverified): the distance a flier loses its foe at.
                let lose = if ai.is_flying(id) {
                    LOSE_RADIUS * FLIER_LOSE_FACTOR
                } else {
                    LOSE_RADIUS
                };
                let gone = rt.is_dead(t)
                    || rt.is_disabled(t)
                    || rt.is_bleeding_out(t)
                    || Self::spot_of(ai, scales, (player_id, player), t)
                        .is_none_or(|s| s.feet.distance(me.feet) > lose);
                // A sneaking player it has lost for long enough.
                if t == player_id && !fighter.detects_player && self.stealth.sneaker.sneaking {
                    fighter.unseen += dt;
                } else {
                    fighter.unseen = 0.0;
                }
                let next_to = fighter.line && player.distance(me.feet) <= detection::POINT_BLANK;
                // One running away has its back to the foe it knows of.
                if t == player_id
                    && !fighter.detects_player
                    && !next_to
                    && fighter.phase != Phase::Fleeing
                {
                    fighter.unsensed += dt;
                } else {
                    fighter.unsensed = 0.0;
                }
                if gone || fighter.unseen > LOSE_SIGHT_TIME {
                    fighter.target = None;
                    fighter.unseen = 0.0;
                    fighter.unsensed = 0.0;
                }
            } else {
                fighter.unsensed = 0.0;
            }
            // The law: a guard of a faction the player owes.
            let mut arresting = None;
            // TODO(unverified): one the player struck asks as well, where
            // the original has it fight until the player yields by
            // sheathing its weapon.
            if (fighter.target.is_none() || fighter.target == Some(player_id))
                && fighter.detects_player
                && !wanted.is_empty()
            {
                let law = *fighter.law.get_or_insert_with(|| {
                    rt.is_guard(id)
                        .then(|| rt.actor_crime_faction(id))
                        .flatten()
                });
                match law.and_then(|f| wanted.iter().find(|w| w.0 == f)) {
                    // A calm guard leaves off though the arrest is
                    // resisted (UESP "Skyrim:Crime": a strong enough
                    // Calm stops the guards from attacking).
                    Some(&(_, true)) if !spellbound.calmed => fighter.target = Some(player_id),
                    Some(&(_, true)) => {}
                    Some(&(faction, false)) => {
                        fighter.target = None;
                        arresting = Some(faction);
                    }
                    None => {}
                }
            }
            if fighter.target.is_none() && fighter.look_in <= 0.0 {
                fighter.look_in = DETECT_EVERY;
                let (mut rays, mut short) = (self.stealth.rays, false);
                let (from, mut passed, mut asked, mut more) = (fighter.look_from, 0, 0, false);
                let sight = |o: GlobalFormId| {
                    let Some(c) = collision else {
                        return Some(true);
                    };
                    if passed < from {
                        passed += 1;
                        return Some(false);
                    }
                    if asked == LOOK_RAYS {
                        more = true;
                        return Some(false);
                    }
                    let foe = Self::spot_of(ai, scales, (player_id, player), o)?;
                    let Some(left) = rays.checked_sub(1) else {
                        short = true;
                        return None;
                    };
                    rays = left;
                    asked += 1;
                    let eye = me.feet + Vec3::Z * me.height * EYES;
                    let seg = foe.chest() - eye;
                    Some(c.world_ray(eye, seg, seg.length()).is_none())
                };
                fighter.target = Self::look_for_foe(
                    ai,
                    scales,
                    rt,
                    (player_id, player),
                    &ids,
                    &fights,
                    &struck,
                    id,
                    me.feet,
                    spellbound.frenzied,
                    fighter.detects_player,
                    sight,
                );
                self.stealth.rays = rays;
                let unfinished = fighter.target.is_none() && (short || more);
                fighter.look_from = if unfinished { from + asked } else { 0 };
                // Out of rays: it looks again next frame.
                if short {
                    fighter.look_in = 0.0;
                    starved = starved.or(Some(k));
                }
                // Fighting the player for what it did to a friend: the
                // player attacked first.
                if fighter.target == Some(player_id)
                    && !spellbound.frenzied
                    && Self::joins_the_victim(rt, id, player_id, &fights)
                {
                    rt.note_assaulted(id);
                }
            }
            // Short of a fight, it minds the player who comes near.
            let ignores = ai
                .actor(id)
                .and_then(|a| a.package())
                .is_some_and(|p| p.ignore_combat);
            let radii = *fighter
                .radii
                .get_or_insert_with(|| rt.ai_data(id).and_then(|d| comer::Radii::of(&d)));
            let mut minds = comer::Act::Nothing;
            if let Some(radii) = radii {
                let free = fighter.target.is_none()
                    && arresting.is_none()
                    && !ignores
                    && !spellbound.calmed
                    && !spellbound.afraid
                    && !player_dead
                    && self.summoned.iter().all(|s| s.creature != id)
                    && !rt.is_player_teammate(id)
                    && !helps(2.0, rt.regard(id, player_id))
                    && rt.package_allows(id, interrupt::AGGRO_RADIUS);
                minds = if free {
                    let coward = rt.actor_value(id, "confidence").unwrap_or(2.0) < 1.0;
                    fighter.comer.react(
                        radii,
                        coward,
                        fighter.detects_player,
                        player.distance(me.feet),
                        self.config.warning_timer,
                        dt,
                    )
                } else {
                    fighter.comer.leave()
                };
                if minds == comer::Act::Attack {
                    fighter.target = Some(player_id);
                }
            }
            if in_runtime != fighter.target {
                rt.set_combat_target(id, fighter.target);
            }
            fighter.synced = fighter.target;
            let gear = self.gear.get(&id);
            let mut anim = animators.get_mut(&id);
            // The equip clears what the graph goes back to the readied
            // weapon by: told again while it is out (a stagger or a shout
            // would end in the unarmed stance, which hears no attack).
            if !fighter.drawn || fighter.phase == Phase::Sheathing {
                fighter.spell_hands = None;
            } else if let Some(a) = anim.as_deref_mut() {
                match fighter.spell_hands {
                    Some(h) => {
                        for c in crate::player_graph::drawn_state(Some(h)) {
                            if let crate::player_graph::Cmd::Var(v, x) = c {
                                a.set_variable(v, x);
                            }
                        }
                    }
                    None => {
                        let hands = gear
                            .map(|g| g.graph_hands(fighter.ranged))
                            .unwrap_or_default();
                        crate::player_graph::hold_weapon(a, Some(hands));
                    }
                }
            }
            // Asked only while a stagger is followed.
            let armed = race_attacks.is_some_and(|list| {
                let bow = fighter.ranged.then(|| Self::has_crossbow(gear));
                anim.as_deref()
                    .is_some_and(|a| takes_an_attack(a, &list, bow))
            });
            if let Some(a) = anim.as_deref_mut() {
                fighter.recover(a, armed);
            }
            // Restrained: it has seen what there is to see, and does not
            // fight (nor turn to a foe or a comer). TODO(unverified): the
            // page says only that it does not move.
            if rt.is_restrained(id) {
                if fighter.stand_down()
                    && let Some(a) = anim.as_deref_mut()
                {
                    a.set_variable("iWantBlock", 0.0);
                    a.send_event("blockStop");
                }
                self.spells.cancel(id);
                fighter.comer.leave();
                ai.set_combat(id, None);
                continue;
            }
            if let (None, Some(faction)) = (fighter.target, arresting) {
                // It comes up to the player and asks.
                let near = player.distance(me.feet) <= ARREST_REACH;
                if near && fighter.arrest_in <= 0.0 {
                    fighter.arrest_in = ARREST_EVERY;
                    if self.arrests.len() < MAX_BLOWS {
                        self.arrests.push((id, faction));
                    }
                }
                let to = player - me.feet;
                ai.set_combat(
                    id,
                    Some(if near {
                        Order::Face(to.y.atan2(to.x))
                    } else {
                        Order::Go {
                            goal: player,
                            gait: Gait::Run,
                            tolerance: ARREST_REACH * 0.6,
                            face: None,
                        }
                    }),
                );
                continue;
            }
            // A package that ignores combat moves it instead of the fight:
            // it keeps its foe and does what the peaceful do.
            let Some(target) = fighter.target.filter(|_| !ignores) else {
                // Peace: a block, draw, stagger or flight ends; the weapon
                // goes back after a while.
                let aiming = fighter.phase == Phase::Aiming;
                if fighter.stand_down()
                    && let Some(a) = anim.as_deref_mut()
                {
                    a.set_variable("iWantBlock", 0.0);
                    a.send_event("blockStop");
                }
                if aiming && let Some(a) = anim.as_deref_mut() {
                    a.send_event("attackStop");
                }
                fighter.swapping = false;
                fighter.maneuver = None;
                fighter.stalked = false;
                fighter.calm += dt;
                // A draw the foe did not wait for is over in its time
                // (only [`Phase::Ready`] puts the weapon away).
                if fighter.phase == Phase::Drawing && fighter.timer > DRAW_MAX {
                    fighter.recovery = None;
                    Self::finish_draw(fighter, id, &mut self.weapon_changes, Some(true));
                    fighter.enter(Phase::Ready);
                }
                self.spells.cancel(id);
                self.spells.forget(id);
                // Its seat or bed is waiting: the weapon goes away first,
                // or it would get back in with it in hand.
                let seated = minds == comer::Act::Nothing && ai.furniture.seat_of(id).is_some();
                // What it does about one who came near, if anything.
                let order = match minds {
                    comer::Act::Warn { play } => {
                        if play && let Some(a) = anim.as_deref_mut() {
                            let idles = self.idles.as_deref();
                            if let Some(event) = warning(idles, rt, id, player_id, a) {
                                fighter.warned |= a.send_event(&event);
                            }
                        }
                        let to = player - me.feet;
                        Some(Order::Face(to.y.atan2(to.x)))
                    }
                    comer::Act::Flee => {
                        if let Some(a) = anim.as_deref_mut() {
                            a.hurry();
                        }
                        let way = fighter.comer.way(ai.combat_stopped(id), dt);
                        Some(flight(me.feet, player, way))
                    }
                    comer::Act::Nothing | comer::Act::Attack => {
                        // Also while it comes out or the clip that puts it
                        // away ends: the graph would not sit down.
                        let waits = seated
                            && (fighter.drawn
                                || matches!(fighter.phase, Phase::Drawing | Phase::Sheathing)
                                || anim.as_deref().is_some_and(|a| a.sheathing()));
                        waits.then_some(Order::Stand)
                    }
                };
                if order.is_some() || ai.combat(id).is_some() {
                    ai.set_combat(id, order);
                }
                // The warning over, out of the stance, once the graph
                // takes it (not in the middle of the warning's clip).
                if fighter.warned
                    && minds == comer::Act::Nothing
                    && let Some(a) = anim.as_deref_mut()
                    && let Some(out) = STANCE_OUT.iter().find(|e| a.would_take(e))
                {
                    a.send_event(out);
                    fighter.warned = false;
                }
                // Its package has the weapon out (an armed one's only; not
                // on a seat, whose graph would not take the equip).
                // TODO(unverified): fists and spells are left away, and the
                // weapon goes away as after a fight once the package ends.
                // An act (a `UseWeapon`) draws by its own order.
                let held = (ai.actor(id).and_then(|a| a.package()))
                    .is_some_and(|p| p.weapon_drawn && p.act.is_none())
                    && gear.is_some_and(|g| g.weapon.is_some() || g.ranged.is_some());
                if held
                    && !fighter.drawn
                    && matches!(fighter.phase, Phase::Calm | Phase::Sheathing)
                    && ai.furniture.seat_of(id).is_none()
                    && anim.as_deref().is_none_or(|a| !a.posed() && !a.busy())
                {
                    fighter.ranged = gear.is_some_and(|g| g.weapon.is_none());
                    let anim = anim.as_deref_mut();
                    Self::start_draw(fighter, id, gear, anim, &mut self.weapon_changes);
                }
                // For its seat, once the graph takes it: not mid-draw.
                let now = seated
                    && anim.as_deref().is_none_or(|a| {
                        a.would_take("Unequip") || a.would_take("combatStanceStop")
                    });
                if fighter.drawn
                    && (now || (!held && fighter.calm > CALM_TIME))
                    && fighter.phase == Phase::Ready
                {
                    fighter.enter(Phase::Sheathing);
                    fighter.struck_by_player = false;
                    if let Some(a) = anim {
                        crate::player_graph::hold_weapon(a, None);
                        // A creature has no weapon to put away: out of
                        // its combat stance.
                        if !a.send_event("Unequip") {
                            a.send_event("combatStanceStop");
                        }
                    }
                }
                Self::finish_draw(fighter, id, &mut self.weapon_changes, None);
                continue;
            };
            fighter.calm = 0.0;
            fighter.warned = false;
            let Some(foe) = Self::spot_of(ai, scales, (player_id, player), target) else {
                continue;
            };
            let to = foe.feet - me.feet;
            let facing = to.y.atan2(to.x);
            let health = rt.actor_value_percentage(id, "health").unwrap_or(1.0);
            let confidence = rt.actor_value(id, "confidence").unwrap_or(2.0);
            if health < flee_below(confidence) || spellbound.afraid {
                if fighter.phase != Phase::Fleeing {
                    fighter.enter(Phase::Fleeing);
                    rt.flee_bark(id);
                }
                if let Some(a) = anim.as_deref_mut() {
                    a.hurry();
                }
                ai.set_combat(id, Some(flight(me.feet, foe.feet, 0.0)));
                continue;
            }
            // The bow from afar, the blade up close.
            let dist = to.truncate().length();
            if matches!(fighter.phase, Phase::Calm | Phase::Ready) {
                fighter.wants_ranged = tactics.shoots(
                    gear.is_some_and(Gear::can_shoot),
                    gear.is_some_and(|g| g.weapon.is_some()),
                    fighter.drawn.then_some(fighter.ranged),
                    dist,
                );
            }
            // A draw a stagger broke off: the weapon comes out first.
            if fighter.phase == Phase::Ready && !fighter.drawn {
                fighter.enter(Phase::Calm);
            }
            match fighter.phase {
                // Putting one weapon away to draw the other.
                Phase::Sheathing if fighter.swapping => {
                    if fighter.timer > DRAW_MAX || anim.is_none() {
                        Self::finish_draw(fighter, id, &mut self.weapon_changes, Some(false));
                    }
                    ai.set_combat(id, Some(Order::Face(facing)));
                    continue;
                }
                Phase::Calm | Phase::Sheathing => {
                    // On furniture, or getting off it: up first. A seated
                    // graph takes the equip and then never takes the exit
                    // (Face makes the AI leave the marker).
                    if let Some(a) = anim.as_deref_mut()
                        && (a.posed() || a.busy())
                    {
                        a.hurry();
                        ai.set_combat(id, Some(Order::Face(facing)));
                        continue;
                    }
                    if fighter.phase == Phase::Calm {
                        fighter.ranged = fighter.wants_ranged;
                    }
                    Self::start_draw(fighter, id, gear, anim, &mut self.weapon_changes);
                    ai.set_combat(id, Some(Order::Face(facing)));
                    continue;
                }
                Phase::Drawing => {
                    // Getting up (from a ragdoll), a graph
                    // takes no equip: it is asked again until it does,
                    // and the draw's time waits for it.
                    if fighter.asked
                        && let Some(a) = anim.as_deref_mut()
                    {
                        if a.busy() {
                            fighter.timer = 0.0;
                        } else if fighter.timer >= NOCK_RETRY {
                            a.send_event("WeapEquip");
                        }
                    }
                    // An equip after a stagger is ended by its graph
                    // ([`Fighter::recover`]); without one, by this time.
                    let equipping = fighter.recovery.is_some_and(|r| r.equipping);
                    if fighter.timer > DRAW_MAX && !(equipping && anim.is_some()) {
                        fighter.recovery = None;
                        Self::finish_draw(fighter, id, &mut self.weapon_changes, Some(true));
                        fighter.enter(Phase::Ready);
                    }
                    ai.set_combat(id, Some(Order::Face(facing)));
                    continue;
                }
                Phase::Staggered => {
                    // A pushed actor stays staggered while it slides.
                    if !fighter.still_staggered(armed) && !ai.is_knocked(id) {
                        fighter.enter(Phase::Ready);
                    }
                    ai.set_combat(id, Some(Order::Stand));
                    continue;
                }
                // A side or back attack is not turned to its foe: its own
                // clips turn the body.
                Phase::Attacking { .. } if fighter.attack_arc.is_some_and(|(a, _)| a.turns) => {
                    ai.set_combat(id, Some(Order::Stand));
                    continue;
                }
                Phase::Attacking { .. } | Phase::Bashing { .. } | Phase::Casting => {
                    ai.set_combat(id, Some(Order::Face(facing)));
                    continue;
                }
                // The draw held long enough: loose.
                Phase::Aiming => {
                    ai.set_combat(id, Some(Order::Face(facing)));
                    if let Some(tries) = fighter.nocking {
                        match anim.as_deref_mut() {
                            // The draw started: it is held from now.
                            Some(a) if a.raised("BowDraw") => {
                                fighter.nocking = None;
                                fighter.timer = 0.0;
                            }
                            Some(a) if fighter.timer >= NOCK_RETRY && tries < NOCK_TRIES => {
                                a.send_event(bow_start_event(Self::has_crossbow(gear)));
                                fighter.nocking = Some(tries + 1);
                                fighter.timer = 0.0;
                            }
                            Some(_) if tries < NOCK_TRIES => {}
                            // No graph, or one that never draws: the
                            // time alone decides.
                            _ => fighter.nocking = None,
                        }
                        if fighter.nocking.is_some() {
                            continue;
                        }
                    }
                    if fighter.timer < fighter.hold {
                        continue;
                    }
                    fighter.enter(Phase::Ready);
                    fighter.attack_stop_owed = false;
                    fighter.pause = self.rng.range(ATTACK_PAUSE.0, ATTACK_PAUSE.1);
                    if let Some(a) = anim {
                        a.send_event("attackRelease");
                    }
                    if let Some(g) = gear
                        && let (Some(w), Some(ammo)) = (&g.ranged, &g.ammo)
                    {
                        let skill = NAMES
                            .get(w.info.skill as usize)
                            .and_then(|n| rt.actor_value(id, n))
                            .unwrap_or(0.0);
                        let raw = archery::shot_damage(
                            f32::from(w.info.damage),
                            ammo.info.damage,
                            skill,
                            1.0,
                            self.config.damage_range(false),
                        );
                        let flight = Flight::of(ammo.projectile.as_ref());
                        let from = me.chest();
                        let dir = archery::spread(
                            archery::aim(from, foe.chest(), flight.speed, flight.gravity),
                            self.config.npc_spread,
                            self.rng.range(0.0, 1.0),
                            self.rng.range(0.0, 1.0),
                        );
                        // NPCs do not use up their ammunition.
                        self.arrows.launch(id, w, ammo, from, dir, 1.0, raw);
                    }
                    continue;
                }
                Phase::Blocking => {
                    if fighter.timer > BLOCK_TIME {
                        fighter.enter(Phase::Ready);
                        if let Some(a) = anim {
                            a.set_variable("iWantBlock", 0.0);
                            a.send_event("blockStop");
                        }
                    }
                    ai.set_combat(id, Some(Order::Face(facing)));
                    continue;
                }
                // Health back above what it stands: it fights again.
                Phase::Fleeing => {
                    fighter.stand_down();
                    continue;
                }
                Phase::Ready | Phase::Down | Phase::Paralyzed | Phase::Paired => {}
            }
            // In the air (a dragon flying): it breathes or shouts at a foe
            // it faces, by its style's flying attack chance, and does
            // nothing else; its flight is the dragon brain's.
            let airborne = ai.is_flying(id);
            if airborne {
                let faces = angle_between(me.yaw, facing).abs() < AIR_ATTACK_CONE;
                if !faces || fighter.pause > 0.0 {
                    continue;
                }
                // A failed roll waits out a pause before the next one, so
                // the chance is by attack, not by frame.
                if self.rng.range(0.0, 1.0) >= tactics.flying_attack() {
                    fighter.pause = self.rng.range(ATTACK_PAUSE.0, ATTACK_PAUSE.1);
                    continue;
                }
            }
            // What its weapon does in a blow, by its style's weight.
            let (damage, by) = match gear.and_then(|g| g.in_hand(fighter.ranged)) {
                Some(w) => (
                    f32::from(w.info.damage),
                    if fighter.ranged {
                        tactics.weight_ranged
                    } else {
                        tactics.weight_melee
                    },
                ),
                None => (
                    rt.actor_value(id, "unarmeddamage").unwrap_or(0.0),
                    tactics.weight_unarmed,
                ),
            };
            let weapon_score = damage * by;
            // A spell, when it knows one that helps now.
            if fighter.pause <= 0.0 {
                let weapon_reach = reach_of(&self.gear, &self.config, rt, id, me.scale)
                    + hull::apart(ai, (id, &me), (target, &foe));
                let situation = magic::Situation {
                    dist,
                    weapon_reach,
                    weapon_score,
                    health,
                    target,
                    player: player_id,
                    summoned: self.summoned.iter().any(|s| s.caster == id),
                    corpse: &|spell| corpse_near(ai, rt, (id, me.feet), spell),
                };
                if self
                    .spells
                    .starts_cast(&self.gear, &mut self.rng, rt, id, over, &situation)
                {
                    fighter.enter(Phase::Casting);
                    ai.set_combat(id, Some(Order::Face(facing)));
                    continue;
                }
                // It swings or shoots now: the weapon is back in hand. A
                // staff that cast stays as it is.
                let hands = gear
                    .map(|g| g.graph_hands(fighter.ranged))
                    .unwrap_or_default();
                if let Some(was) = fighter.spell_hands
                    && was != hands
                    && let Some(a) = anim.as_deref_mut()
                {
                    fighter.spell_hands = None;
                    cast_graph::ready_hands(a, was, hands);
                    fighter.told_hand = Some(hands.right);
                    self.weapon_changes
                        .push((id, Some(u8::from(fighter.ranged))));
                    // The graph takes no attack while the weapon comes
                    // back: one sent now would be lost.
                    if !crate::player_graph::readies_magic(hands) {
                        fighter.wait_for_equip();
                        ai.set_combat(id, Some(Order::Face(facing)));
                        continue;
                    }
                }
            }
            if airborne {
                // Nothing to swing, shoot or bash at from the air.
                continue;
            }
            // The other weapon, or what it has in hand is of another type
            // than its graph plays (disarmed): this one goes away first.
            let other = fighter.told_hand.is_some_and(|told| {
                gear.is_none_or(|g| g.graph_hands(fighter.ranged).right != told)
            });
            if fighter.drawn && (other || fighter.wants_ranged != fighter.ranged) {
                fighter.swapping = true;
                fighter.enter(Phase::Sheathing);
                match anim {
                    Some(a) => {
                        crate::player_graph::hold_weapon(a, None);
                        a.send_event("Unequip");
                    }
                    None => Self::finish_draw(fighter, id, &mut self.weapon_changes, Some(false)),
                }
                ai.set_combat(id, Some(Order::Face(facing)));
                continue;
            }
            if fighter.ranged {
                // Within the weapon's range, it stands, draws and looses.
                let bow = gear.and_then(|g| g.ranged.as_ref());
                let range = bow
                    .map(|w| w.info.range_max)
                    .filter(|r| r.is_finite() && *r > 0.0)
                    .unwrap_or(DEFAULT_RANGED_RANGE)
                    .min(DETECT_RADIUS);
                if dist > range {
                    ai.set_combat(
                        id,
                        Some(Order::Go {
                            goal: foe.feet,
                            gait: Gait::Run,
                            tolerance: (range * 0.8).max(64.0),
                            face: None,
                        }),
                    );
                    continue;
                }
                // Something in the way of the shot: it comes closer.
                if fighter.look(collision, me.chest(), foe.chest(), &mut self.stealth.rays) {
                    starved = starved.or(Some(k));
                }
                if !fighter.aim_line {
                    ai.set_combat(
                        id,
                        Some(Order::Go {
                            goal: foe.feet,
                            gait: Gait::Run,
                            tolerance: 96.0,
                            face: None,
                        }),
                    );
                    continue;
                }
                ai.set_combat(id, Some(Order::Face(facing)));
                if fighter.pause > 0.0 || angle_between(me.yaw, facing).abs() > HIT_CONE * 0.8 {
                    continue;
                }
                let speed = bow.map_or(1.0, |w| w.info.speed);
                fighter.hold =
                    archery::full_draw_time(speed) + self.rng.range(AIM_HOLD.0, AIM_HOLD.1);
                fighter.enter(Phase::Aiming);
                fighter.nocking = None;
                if let Some(a) = anim {
                    let crossbow = bow
                        .is_some_and(|w| w.info.animation_type == sky_world::actors::ANIM_CROSSBOW);
                    a.send_event(bow_start_event(crossbow));
                    fighter.nocking = Some(0);
                }
                continue;
            }
            let reach = reach_of(&self.gear, &self.config, rt, id, me.scale)
                + hull::apart(ai, (id, &me), (target, &foe));
            // The style's moves: it stalks before it first closes in,
            // sidesteps a foe that aims at it, and circles, falls back
            // or flanks between attacks.
            if tactics.moves {
                if !fighter.stalked {
                    fighter.stalked = true;
                    if tactics.stalk_time > 0.0 {
                        fighter.maneuver = Some(Maneuver::new(
                            style::Move::Stalk(reach * 2.0),
                            tactics.stalk_time,
                        ));
                    }
                }
                if aiming.contains(&target) {
                    if !std::mem::replace(&mut fighter.threat_seen, true)
                        && self.rng.range(0.0, 1.0) < tactics.avoid_threat
                    {
                        let side = if self.rng.range(0.0, 1.0) < 0.5 {
                            0.5
                        } else {
                            -0.5
                        };
                        fighter.maneuver =
                            Some(Maneuver::new(style::Move::Sidestep(side), SIDESTEP_TIME));
                    }
                } else {
                    fighter.threat_seen = false;
                }
            }
            if staggered.contains(&target) {
                fighter.pause -= dt * tactics.attack_staggered;
            }
            // Near a foe it sees, it keeps its face to it on the move;
            // round a wall or far off, it faces the way it goes.
            let near = dist <= FACE_FOE_WITHIN;
            if near
                && (fighter.maneuver.is_some() || dist > reach * 0.9)
                && fighter.look(collision, me.chest(), foe.chest(), &mut self.stealth.rays)
            {
                starved = starved.or(Some(k));
            }
            let face = (near && fighter.aim_line).then_some(facing);
            if let Some(mut m) = fighter.maneuver {
                m.left -= dt;
                let goal = style::move_goal(m.mv, me.feet, foe.feet);
                let way = (goal - me.feet).truncate();
                let arrived = way.length() < MOVE_TOLERANCE;
                let between = matches!(m.mv, style::Move::Stalk(_) | style::Move::Sidestep(_))
                    || fighter.pause > 0.0;
                // With no sideways speed, what would take a step aside is
                // stood out, facing the foe.
                let stands = face.is_some()
                    && way.dot(Vec2::from_angle(facing)).abs() < way.length() * FRAC_1_SQRT_2
                    && !ai.actor(id).is_some_and(|a| {
                        let s = a.movement().run;
                        s.left > 0.0 && s.right > 0.0
                    });
                // Turning about to set off is no stall: a slow turner takes
                // longer than the half second over it.
                let turns =
                    face.is_none() && angle_between(me.yaw, way.y.atan2(way.x)).abs() > FRAC_PI_3;
                if arrived || stands || me.feet.distance(m.from) > STALL_WAY {
                    (m.from, m.still) = (me.feet, 0.0);
                } else if !turns {
                    m.still += dt;
                }
                if m.left > 0.0
                    && between
                    && m.still < STALL_TIME
                    && !(arrived && matches!(m.mv, style::Move::Flank(_)))
                {
                    fighter.maneuver = Some(m);
                    ai.set_combat(
                        id,
                        Some(if stands {
                            Order::Face(facing)
                        } else {
                            Order::Go {
                                goal,
                                gait: Gait::Run,
                                tolerance: MOVE_TOLERANCE,
                                face,
                            }
                        }),
                    );
                    continue;
                }
                fighter.maneuver = None;
            }
            // It goes on while further than this from its foe.
            let stops = reach * 0.9;
            // One whose spells reach from here, and that it sees the foe
            // from, stays. TODO(unverified): a style names no distance.
            let holds = face.is_some()
                && dist > stops
                && self.spells.holds_range(rt, id, dist, weapon_score);
            if dist > stops && !holds {
                let foe_speed = if target == player_id {
                    self.stealth.player_speed
                } else {
                    ai.actor(target).map_or(0.0, |a| a.speed())
                };
                let walk = ai.actor(id).map_or(0.0, |a| a.movement().walk.forward);
                // Round a wall the way is longer than the line to the foe.
                let way = ai.actor(id).and_then(|a| a.way_left());
                let to_go = dist.max(way.unwrap_or(0.0)) - stops;
                let gait = approach_gait(to_go, self.config.slowdown, foe_speed, walk);
                ai.set_combat(
                    id,
                    Some(Order::Go {
                        goal: foe.feet,
                        gait,
                        tolerance: (reach * 0.6).max(32.0),
                        face,
                    }),
                );
                continue;
            }
            ai.set_combat(id, Some(Order::Face(facing)));
            if holds || fighter.pause > 0.0 {
                continue;
            }
            // A creature swings as soon as one of its attacks covers the
            // foe, to the side or behind too; a human graph's swing, and
            // a block or bash, once the foe is ahead.
            let bearing = angle_between(me.yaw, facing);
            let ahead = bearing.abs() <= HIT_CONE * 0.8;
            let creature = anim
                .as_deref()
                .filter(|a| a.project().event(Swing::Right.event(false)).is_none());
            let list = creature.map(|_| self.race_attack_list(rt, id));
            let cover = creature.zip(list.as_deref()).map(|(a, list)| {
                let p = a.project();
                attacks::Cover::of(list, |e| p.event(e).is_some(), bearing)
            });
            // One with no attack at all is timed out as before.
            let cover = cover.filter(|c| !c.none());
            let affords = rt.actor_value(id, "stamina").unwrap_or(0.0) >= 1.0;
            let cover = cover.map(|c| c.affording(affords));
            let covered = cover.map_or(ahead, |c| c.starts(ahead));
            let Some(fighter) = self.fighters.get_mut(&id) else {
                continue;
            };
            if !ahead && !covered {
                continue;
            }
            let ally = fights.iter().any(|&(o, t)| o != id && t == target);
            // The foe swinging at it: block now and then, or bash.
            if ahead
                && swinging.contains(&target)
                && self.rng.range(0.0, 1.0) < tactics.block_chance
            {
                let cost = self.config.bash.stamina;
                let bash_chance = if powering.contains(&target) {
                    tactics.bash_power_attack
                } else {
                    tactics.bash_attack
                };
                let bash_reach =
                    self.config.bash.reach * me.scale + hull::apart(ai, (id, &me), (target, &foe));
                let bash = dist <= bash_reach
                    && rt.actor_value(id, "stamina").unwrap_or(0.0) >= 1.0
                    && self.rng.range(0.0, 1.0) < bash_chance;
                if bash {
                    let cost = rt.spend_stamina(id, cost);
                    rt.bash_bark(id);
                    let played = anim.is_some_and(|a| a.send_event("bashStart"));
                    fighter.attack(Phase::Bashing { hit: false }, cost, played);
                } else {
                    fighter.enter(Phase::Blocking);
                    if let Some(a) = anim {
                        a.set_variable("iWantBlock", 1.0);
                        a.send_event("blockStart");
                    }
                }
                let pause = tactics.pause(ally);
                fighter.pause = self.rng.range(pause.0, pause.1);
                continue;
            }
            if !covered {
                continue;
            }
            let dual = self.gear.get(&id).is_some_and(|g| g.dual());
            let power_chance =
                tactics.power_chance(staggered.contains(&target), guarding.contains(&target));
            let power = affords && self.rng.range(0.0, 1.0) < power_chance;
            let power = cover.map_or(power, |c| c.kind(power));
            let swing = attacks::pick_swing(dual, power, self.rng.range(0.0, 1.0));
            let cost = if power {
                let full = self.swing_cost(rt, id, swing);
                rt.spend_stamina(id, full)
            } else {
                0.0
            };
            let project = anim.as_deref().map(|a| Arc::clone(a.project()));
            let foe_yaw = if target == player_id {
                self.player.yaw
            } else {
                foe.yaw
            };
            let started = if ahead {
                self.start_killmove(
                    ai,
                    rt,
                    (id, me.feet, me.yaw),
                    (target, foe.feet, foe_yaw),
                    (swing, power),
                    project.as_ref(),
                    anim.as_deref(),
                )
            } else {
                None
            };
            let Some(fighter) = self.fighters.get_mut(&id) else {
                continue;
            };
            if let Some(event) = started {
                fighter.enter(Phase::Paired);
                if let Some(a) = anim {
                    a.play_pair(&event, true);
                }
                continue;
            }
            let phase = Phase::Attacking {
                power,
                hit: false,
                swing,
            };
            fighter.attack(phase, cost, false);
            let pause = tactics.pause(ally);
            fighter.pause = self.rng.range(pause.0, pause.1);
            if tactics.moves {
                let rolls = [
                    self.rng.range(0.0, 1.0),
                    self.rng.range(0.0, 1.0),
                    self.rng.range(0.0, 1.0),
                ];
                fighter.maneuver = style::pick_move(&tactics, rolls, ally, reach)
                    .map(|m| Maneuver::new(m, fighter.pause + SWING_MAX));
            }
            let speeds = self.swing_speeds(rt, id);
            let mut arc = None;
            if let Some(a) = anim {
                let mut played = false;
                let event = if a.project().event(swing.event(power)).is_some() {
                    start_swing(a, speeds, swing, power);
                    played = true;
                    None
                } else {
                    // A creature: one of its race's attacks.
                    let list = self.race_attack_list(rt, id);
                    let roll = self.rng.range(0.0, 1.0);
                    // Of those the graph takes where it stands (a race
                    // lists the attacks of every weapon); any it has when
                    // none is taken.
                    let p = a.project();
                    let of = |has: &dyn Fn(&str) -> bool| {
                        attacks::creature_attack(&list, has, power, roll, bearing)
                    };
                    let pick = of(&|e| a.would_take(e)).or_else(|| of(&|e| p.event(e).is_some()));
                    arc = pick.map(|x| (attacks::AttackArc::of(x), me.yaw));
                    let pick = pick.map(|x| x.event.clone());
                    if let Some(e) = &pick {
                        played = a.send_event(e);
                    }
                    pick
                };
                if let Some(f) = self.fighters.get_mut(&id) {
                    f.attack_event = event;
                    f.attack_arc = arc;
                    f.cost = cost;
                    f.played = played;
                    f.asked = played;
                }
            }
        }
        // Sneak experience: hidden from someone near (UESP: 2.5 for
        // becoming hidden within about 45 feet). TODO(unverified): earned
        // once a second while it lasts.
        if hidden_near && !rt.is_dead(player_id) {
            self.stealth.hidden_for += dt;
            while self.stealth.hidden_for >= SNEAK_XP_EVERY {
                self.stealth.hidden_for -= SNEAK_XP_EVERY;
                rt.advance_skill(player_id, "sneak", HIDDEN_XP);
            }
        } else {
            self.stealth.hidden_for = 0.0;
        }
        self.fill_stealth_meter(rt, player_id);
        self.stealth.ray_start = starved.map_or(0, |k| start + k);
        self.lead_summons(ai, scales, rt, (player_id, player));
        // Assaults nobody saw: reported once someone has the player
        // detected (the victim itself, once it turned to fight).
        if !self.unreported.is_empty() {
            // Nor what a script's cleared bounty forgot.
            self.unreported
                .retain(|&v| !rt.is_dead(v) && !rt.is_disabled(v) && rt.was_assaulted(v));
            if self.fighters.values().any(|f| f.detects_player) {
                let witnesses = self.witnesses(rt);
                let victims: Vec<GlobalFormId> = self.unreported.iter().copied().collect();
                for v in victims {
                    self.report_assault(rt, v, &witnesses);
                }
            }
        }
        self.wanted = wanted;
        self.last_time = t0.elapsed();
    }

    /// The meter: the most any of those that count on it notices
    /// ([`Combat::eye_detected`] says who does).
    fn fill_stealth_meter(&mut self, rt: &Runtime, player: GlobalFormId) {
        let (mut meter, mut detected) = (0.0_f32, false);
        for (&id, f) in &mut self.fighters {
            let noticed = detection::meter(f.rest, f.level);
            if noticed <= 0.0 && !f.detects_player {
                continue;
            }
            let summoned = self
                .summoned
                .iter()
                .any(|s| s.creature == id && s.caster == player);
            if summoned
                || rt.is_player_teammate(id)
                || *f
                    .off_meter
                    .get_or_insert_with(|| rt.base_off_stealth_meter(id))
            {
                continue;
            }
            if rt.is_not_shown_on_stealth_meter(id) && f.target != Some(player) {
                let aggression = rt.actor_value(id, "aggression").unwrap_or(0.0);
                let on_sight = attacks_on_sight(aggression, rt.regard(id, player));
                if !on_sight || rt.magic_flags(id).calmed {
                    continue;
                }
            }
            meter = meter.max(noticed);
            detected |= f.detects_player;
        }
        self.stealth.meter = meter;
        self.stealth.detected = detected;
    }

    /// What the others can sense of the player this frame: how it moves
    /// (from where it was a frame ago), the light on it, its skill and
    /// what it wears, after its perks. The runtime is told when it
    /// starts or stops sneaking or blocking.
    fn sense_player(&mut self, rt: &mut Runtime, feet: Vec3, dt: f32) {
        use sky_records::perk::entry_point as ep;
        let id = rt.player();
        let speed = match self.stealth.last_feet {
            Some(last) if dt > 0.0 => (feet - last).truncate().length() / dt,
            _ => 0.0,
        };
        self.stealth.last_feet = Some(feet);
        self.stealth.player_speed = speed;
        self.stealth.rays = SENSE_RAYS;
        let sneaking = self.player.sneaking;
        if sneaking != self.stealth.told_sneaking {
            self.stealth.told_sneaking = sneaking;
            rt.set_sneaking(id, sneaking);
        }
        if self.player.blocking != self.stealth.told_blocking {
            self.stealth.told_blocking = self.player.blocking;
            rt.set_blocking(id, self.player.blocking);
        }
        let weight: f32 = self
            .gear
            .get(&id)
            .map_or(0.0, |g| g.armor.iter().map(|a| a.weight).sum());
        // Muffle takes its share of the armor's weight from the noise
        // (UESP "Skyrim:Muffle (effect)",
        // <https://en.uesp.net/wiki/Skyrim:Muffle_(effect)>).
        let muffle = rt.actor_value(id, "movementnoisemult").unwrap_or(0.0);
        let weight = weight * (1.0 - muffle.clamp(0.0, 1.0));
        let invisible = rt.magic_flags(id).invisible;
        let none = [None, None];
        let light = self.player.light.unwrap_or(detection::DEFAULT_LIGHT);
        self.stealth.sneaker = detection::Sneaker {
            sneaking,
            moving: speed > detection::MOVING_SPEED,
            running: speed > detection::RUNNING_SPEED,
            light: rt.perk_value(id, ep::MOD_DETECTION_LIGHT, light, none),
            skill: rt.perk_value(
                id,
                ep::MOD_DETECTION_SNEAK_SKILL,
                self.config
                    .detection
                    .player_skill(rt.actor_value(id, "sneak").unwrap_or(15.0)),
                none,
            ),
            weight,
            noise_mult: rt.perk_value(id, ep::MOD_DETECTION_MOVEMENT, 1.0, none),
            invisible,
        };
    }

    /// Whom `id` (its feet at `at`) takes on: the nearest one within
    /// [`DETECT_RADIUS`] that it sees (the player: once it `sees_player`,
    /// another: as `sight` answers, None with no ray left to ask with) and
    /// its `Aggression` attacks on sight ([`attacks_on_sight`]), or else the
    /// foe of the nearest one in `fights` its `Assistance` helps
    /// ([`helps`]).
    #[allow(clippy::too_many_arguments)]
    fn look_for_foe(
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &Runtime,
        player: (GlobalFormId, Vec3),
        ids: &[GlobalFormId],
        fights: &[(GlobalFormId, GlobalFormId)],
        struck: &std::collections::HashSet<GlobalFormId>,
        id: GlobalFormId,
        at: Vec3,
        frenzied: bool,
        sees_player: bool,
        mut sight: impl FnMut(GlobalFormId) -> Option<bool>,
    ) -> Option<GlobalFormId> {
        let fightable = |o: GlobalFormId| {
            o != id && !rt.is_dead(o) && !rt.is_disabled(o) && !rt.is_bleeding_out(o)
        };
        // The player by its senses, the others by how near they are.
        let near = |o: GlobalFormId| {
            if o == player.0 && !sees_player {
                return None;
            }
            Self::spot_of(ai, scales, player, o)
                .map(|s| s.feet.distance(at))
                .filter(|d| o == player.0 || *d <= DETECT_RADIUS)
        };
        // A teammate takes on whoever fights the player or another
        // teammate, and never starts on them: an ally of the player (CK wiki
        // "SetPlayerTeammate", the console function).
        let team = rt.is_player_teammate(id) && !frenzied;
        let ours = |o: GlobalFormId| o == player.0 || (team && rt.is_player_teammate(o));
        if team {
            let enemy = fights
                .iter()
                .filter(|&&(who, foe)| ours(foe) && !ours(who) && fightable(who))
                .filter_map(|&(who, _)| Some((Self::spot_of(ai, scales, player, who)?, who)))
                .map(|(s, who)| (s.feet.distance(at), who))
                .filter(|(d, _)| *d <= DETECT_RADIUS)
                .min_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((_, who)) = enemy {
                return Some(who);
            }
        }
        let aggression = rt.actor_value(id, "aggression").unwrap_or(0.0);
        if aggression >= 1.0 || frenzied {
            let mut foes: Vec<(f32, GlobalFormId)> = ids
                .iter()
                .copied()
                .chain(std::iter::once(player.0))
                .filter(|&o| fightable(o) && !(team && ours(o)))
                .filter_map(|o| Some((near(o)?, o)))
                .filter(|&(_, o)| frenzied || attacks_on_sight(aggression, rt.regard(id, o)))
                .collect();
            foes.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, o) in foes {
                // The player was sensed already.
                if o == player.0 || sight(o)? {
                    return Some(o);
                }
            }
        }
        let assistance = rt.actor_value(id, "assistance").unwrap_or(0.0);
        if assistance < 1.0 {
            return None;
        }
        let mut best: Option<(f32, GlobalFormId)> = None;
        for &(friend, foe) in fights {
            if friend == id
                || foe == id
                || (team && ours(foe))
                || !fightable(foe)
                || rt.is_dead(friend)
                || (foe == player.0 && !Self::takes_a_side(rt, id, friend, player.0, struck))
            {
                continue;
            }
            let Some(d) = Self::spot_of(ai, scales, player, friend)
                .map(|s| s.feet.distance(at))
                .filter(|d| *d <= DETECT_RADIUS)
            else {
                continue;
            };
            if best.is_some_and(|(b, _)| b <= d) {
                continue;
            }
            // Never against its own allies and friends.
            if helps(assistance, rt.regard(id, friend)) && !helps(2.0, rt.regard(id, foe)) {
                best = Some((d, foe));
            }
        }
        best.map(|(_, foe)| foe)
    }

    /// Whether `id` may help `friend` against the player: the player
    /// struck the friend, or the friend or `id` is one that attacks the
    /// player on sight. A friend that fights the player otherwise (a
    /// script set it on) draws nobody in: the opening's dragon, under a
    /// truce with Ralof, is no reason for Ralof to kill the prisoner.
    /// TODO(unverified): the original's rule.
    fn takes_a_side(
        rt: &Runtime,
        id: GlobalFormId,
        friend: GlobalFormId,
        player: GlobalFormId,
        struck: &std::collections::HashSet<GlobalFormId>,
    ) -> bool {
        let hostile = |who: GlobalFormId| {
            let aggression = rt.actor_value(who, "aggression").unwrap_or(0.0);
            attacks_on_sight(aggression, rt.regard(who, player))
        };
        struck.contains(&friend) || rt.was_assaulted(friend) || hostile(friend) || hostile(id)
    }

    /// Whether the bow of `gear` is a crossbow.
    fn has_crossbow(gear: Option<&Gear>) -> bool {
        gear.and_then(|g| g.ranged.as_ref())
            .is_some_and(|w| w.info.animation_type == sky_world::actors::ANIM_CROSSBOW)
    }

    /// The weapon of `fighter.ranged` starts coming out.
    fn start_draw(
        fighter: &mut Fighter,
        id: GlobalFormId,
        gear: Option<&Gear>,
        anim: Option<&mut Animator>,
        changes: &mut Vec<(GlobalFormId, Option<u8>)>,
    ) {
        fighter.swapping = false;
        fighter.enter(Phase::Drawing);
        let hands = gear
            .map(|g| g.graph_hands(fighter.ranged))
            .unwrap_or_default();
        match anim {
            // A creature: no weapon to draw, into its combat
            // stance.
            Some(a) if a.project().event("WeapEquip").is_none() => {
                a.send_event("combatStanceStart");
                fighter.drawn = true;
                changes.push((id, Some(u8::from(fighter.ranged))));
            }
            Some(a) => {
                a.set_variable("iRightHandType", f32::from(hands.right));
                a.set_variable("iLeftHandType", f32::from(hands.left));
                crate::player_graph::hold_weapon(a, Some(hands));
                a.send_event("WeapEquip");
                fighter.asked = true;
                fighter.told_hand = Some(hands.right);
            }
            None => {
                fighter.drawn = true;
                changes.push((id, Some(u8::from(fighter.ranged))));
            }
        }
    }

    /// The weapon in hand (`Some(true)`) or away once a draw or sheathe
    /// ends; `None`: by the phase's own clock.
    fn finish_draw(
        fighter: &mut Fighter,
        id: GlobalFormId,
        changes: &mut Vec<(GlobalFormId, Option<u8>)>,
        force: Option<bool>,
    ) {
        let want = match (force, fighter.phase) {
            (Some(w), _) => w,
            (None, Phase::Sheathing) if fighter.timer > DRAW_MAX => false,
            _ => return,
        };
        if fighter.drawn != want {
            fighter.drawn = want;
            changes.push((id, want.then_some(u8::from(fighter.ranged))));
        }
        if !want {
            fighter.enter(Phase::Calm);
        }
    }

    /// After the graphs advanced: draws and sheathes land, swings and
    /// bashes that reached their hit frame hit, those that ended free the
    /// fighter, and the arrows fly `dt` seconds (stopped by `collision`,
    /// the world's, when given).
    #[allow(clippy::too_many_arguments)]
    pub fn resolve(
        &mut self,
        ai: &Ai,
        animators: &HashMap<GlobalFormId, Animator>,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        player: Vec3,
        player_graph: Option<&PlayerGraph>,
        collision: Option<&CollisionWorld>,
        dt: f32,
    ) {
        let t0 = Instant::now();
        let player_id = rt.player();
        let mine = dt * self.player_rate;
        self.advance_player_swing(ai, scales, rt, player, player_graph, collision, mine);
        let graphed = player_graph.is_some();
        self.player_power_step(ai, scales, rt, player, collision, graphed, mine);
        let ids: Vec<GlobalFormId> = self.fighters.keys().copied().collect();
        for id in ids {
            let anim = animators.get(&id);
            // The graph would not play it: no hit, as the player's
            // ([`swing`]), unless it keeps refusing ([`REFUSALS`]).
            if let Some(f) = self.fighters.get_mut(&id)
                && matches!(f.phase, Phase::Attacking { .. } | Phase::Bashing { .. })
                && std::mem::take(&mut f.asked)
            {
                match anim {
                    Some(a) if a.attack_refused() => {
                        f.refusals = f.refusals.saturating_add(1);
                        if f.refusals < REFUSALS {
                            rt.restore_actor_value(id, "stamina", f.cost);
                            f.enter(Phase::Ready);
                        } else {
                            f.played = false;
                        }
                    }
                    // Not updated yet (a far actor).
                    Some(a) if !a.attack_answered() => f.asked = true,
                    Some(_) => f.refusals = 0,
                    None => {}
                }
            }
            // What a graph that does not play it raises is not the swing's:
            // it is timed out.
            let played = anim.filter(|_| self.fighters.get(&id).is_some_and(|f| f.played));
            // A swing's clip plays at its weapon's speed: its time too.
            let pace = match self.fighters.get(&id).map(|f| f.phase) {
                Some(Phase::Attacking { swing, .. }) if anim.is_some() => {
                    self.swing_speeds(rt, id)[swing.speed_of()]
                }
                _ => 1.0,
            };
            let Some(f) = self.fighters.get_mut(&id) else {
                continue;
            };
            if let Some(a) = anim {
                if f.phase == Phase::Drawing && a.took("WeapEquip") {
                    f.asked = false;
                }
                let again = f.recovery.is_some_and(|r| r.equipping);
                if a.raised("weaponDraw") && f.phase == Phase::Drawing && !again {
                    Self::finish_draw(f, id, &mut self.weapon_changes, Some(true));
                    f.enter(Phase::Ready);
                }
                if a.raised("weaponSheathe") && f.phase == Phase::Sheathing {
                    Self::finish_draw(f, id, &mut self.weapon_changes, Some(false));
                }
            }
            match f.phase {
                Phase::Attacking { power, hit, swing } => {
                    let raised = |e: &str| played.is_some_and(|a| a.raised(e));
                    let (at_hit, over) = swing::marks(
                        false,
                        f.timer * pace,
                        anim.map(|_| &raised as &dyn Fn(&str) -> bool),
                    );
                    // Without a graph to count its blows they land as one.
                    let hands = if anim.is_some() {
                        let frame = raised("HitFrame");
                        f.blows.step(swing, power, frame, !hit && at_hit)
                    } else {
                        (!hit && at_hit).then(|| swing.blows(power))
                    };
                    if let Some(hands) = hands {
                        f.phase = Phase::Attacking {
                            power,
                            hit: true,
                            swing,
                        };
                        // The same swing goes on: its blows are kept.
                        if let Some(target) = f.target {
                            self.strike(
                                ai,
                                scales,
                                rt,
                                (player_id, player),
                                id,
                                target,
                                (swing, power, hands),
                            );
                        }
                    }
                    if over && let Some(f) = self.fighters.get_mut(&id) {
                        f.enter(Phase::Ready);
                    }
                }
                Phase::Bashing { hit } => {
                    let raised = |e: &str| played.is_some_and(|a| a.raised(e));
                    let (at_hit, over) = swing::marks(
                        true,
                        f.timer,
                        anim.map(|_| &raised as &dyn Fn(&str) -> bool),
                    );
                    if !hit && at_hit {
                        f.phase = Phase::Bashing { hit: true };
                        if let Some(target) = f.target {
                            self.bash(ai, scales, rt, (player_id, player), id, target);
                        }
                    }
                    if over && let Some(f) = self.fighters.get_mut(&id) {
                        f.enter(Phase::Ready);
                    }
                }
                _ => {}
            }
        }
        self.magic(ai, scales, rt, (player_id, player), collision, dt);
        self.fly(ai, scales, rt, (player_id, player), collision, dt);
        self.rune_step(ai, rt, (player_id, player));
        self.explosions(ai, scales, rt, (player_id, player), collision);
        self.hazard_step(ai, rt, (player_id, player), collision, dt);
        self.on_things.pass(dt);
        self.last_time += t0.elapsed();
    }

    /// Looses what an object fired ([`sky_runtime::Runtime::take_shots`]):
    /// a dart out of its port.
    pub fn trap_shot(&mut self, shot: ObjectShot) {
        let weapon = EquippedWeapon {
            form: shot.weapon,
            // Only its form goes with the arrow.
            info: Default::default(),
        };
        self.arrows.launch(
            shot.source,
            &weapon,
            &shot.ammo,
            Vec3::from(shot.from),
            Vec3::from(shot.direction),
            1.0,
            shot.damage,
        );
        if let Some(a) = self.arrows.list.last_mut() {
            a.trap = Some(TrapShot {
                enchantment: shot.enchantment,
            });
        }
    }

    /// A shot of an object reaches `target`: no one is blamed, so no crime
    /// and nobody turns hostile. Armour, difficulty and the ethereal as
    /// for a trap's other hits.
    fn trap_arrow_lands(
        &mut self,
        rt: &mut Runtime,
        a: &Arrow,
        target: GlobalFormId,
        enchantment: Option<&MagicItem>,
    ) {
        let hit = TrapHit {
            target,
            trap: a.shooter,
            damage: a.raw,
            pushback: 0.0,
            velocity: a.velocity.to_array(),
            stagger: 0.0,
        };
        let Some(outcome) = self.trap_hit(rt, &hit) else {
            return;
        };
        if let Some(item) = enchantment
            && matches!(outcome, HitOutcome::Damaged(_))
        {
            rt.apply_magic(Cast {
                item,
                target,
                caster: None,
                seconds: None,
                splash: false,
            });
        }
    }

    /// Sets off what `a` bursts into at `at`; a shot of an object is
    /// nobody's doing. A practice shot (`DoNoDamage`) sets nothing off,
    /// TODO(unverified): whether the game shows its explosion.
    fn burst(&mut self, a: &Arrow, at: Vec3) {
        let Some(expl) = a.burst.filter(|_| !a.order.is_some_and(|o| o.harmless)) else {
            return;
        };
        self.spells.blasts.add(blast::SetOff {
            expl,
            at,
            blame: a.trap.is_none().then_some(a.shooter),
            spare: None,
            flown: a.trap.is_none(),
            draw: true,
            carries: None,
        });
    }

    /// Flies the arrows `dt` seconds: one hits the first living actor on
    /// its way (never its shooter) unless the world is nearer, where it
    /// sticks for a while.
    fn fly(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        player: (GlobalFormId, Vec3),
        collision: Option<&CollisionWorld>,
        dt: f32,
    ) {
        if self.arrows.list.is_empty() {
            return;
        }
        let list = std::mem::take(&mut self.arrows.list);
        let mut keep = Vec::with_capacity(list.len());
        let player_alive = !rt.is_dead(player.0);
        // Not asked for arrows that only stick in the wall.
        let things = match list.iter().any(|a| a.stuck.is_none()) {
            true => objects::Things::of(rt, collision),
            false => Default::default(),
        };
        for mut a in list {
            if let Some(stuck) = &mut a.stuck {
                *stuck += dt;
                keep.push(a);
                continue;
            }
            let (from, to) = a.step(dt);
            let seg = to - from;
            let len = seg.length();
            // A ballista's bolt leaves from its origin, on the floor: one
            // that bursts is not set off within [`MUZZLE_CLEAR`] of it.
            let skip = match a.trap.is_some() && a.burst.is_some() {
                true => (MUZZLE_CLEAR - (a.flown - len)).clamp(0.0, len),
                false => 0.0,
            };
            let start = from + seg.normalize_or_zero() * skip;
            let wall = collision
                // Not stopped by the object it left, nor what that is in.
                .and_then(
                    |c| match a.trap.is_some() || !rt.is_living_kind(a.shooter) {
                        true => c.world_ray_past(a.shooter.0, start, seg, len - skip),
                        false => c.world_ray(start, seg, len - skip),
                    },
                )
                .map(|d| ((skip + d) / len.max(1e-6)).clamp(0.0, 1.0));
            let mut best: Option<(f32, GlobalFormId)> = None;
            let mut consider = |id: GlobalFormId, t: Option<f32>| {
                // Arrows and missiles fly through a ghost or one ethereal.
                if let Some(t) = t
                    && best.is_none_or(|(b, _)| t < b)
                    && !rt.is_untouchable(id)
                {
                    best = Some((t, id));
                }
            };
            for actor in ai.actors() {
                let id = actor.reference;
                if id == a.shooter || rt.is_dead(id) || rt.is_disabled(id) {
                    continue;
                }
                if a.order.is_some_and(|o| o.passes(id)) {
                    continue;
                }
                consider(id, hull::shot(actor, from, to, a.flight.radius));
            }
            if a.shooter != player.0 && player_alive && !a.order.is_some_and(|o| o.passes(player.0))
            {
                let radius = PLAYER_RADIUS + a.flight.radius;
                let t = archery::segment_hits_cylinder(from, to, player.1, radius, PLAYER_HEIGHT);
                consider(player.0, t);
            }
            // A spell's missile meets what breaks on the way to whoever
            // or whatever stops it.
            if let Some(item) = &a.spell {
                let until = (best.map(|b| b.0).into_iter())
                    .chain(wall.map(|w| w + SAME_HIT))
                    .fold(1.0_f32, f32::min);
                for thing in things.touched(from, from + seg * until) {
                    self.spell_on_thing(rt, thing, a.shooter, item);
                }
            }
            // A thing that breaks, met before anyone and before the
            // wall, which its own collision is part of: hence the slack.
            if a.spell.is_none()
                && let Some((t, thing, guarded)) = things.crossed(from, to)
                && best.is_none_or(|(b, _)| t <= b)
                && wall.is_none_or(|w| t <= w + SAME_HIT)
            {
                let hit = ObjectHit {
                    attacker: a.trap.is_none().then_some(a.shooter),
                    source: a.weapon,
                    damage: a.raw,
                    ..Default::default()
                };
                rt.hit_object(thing, hit);
                if !guarded {
                    self.burst(&a, from + seg * t - a.direction() * BACK_OFF);
                    self.arrows.drop_id(a.id);
                    continue;
                }
            }
            match (best, wall) {
                (Some((t, target)), wall) if wall.is_none_or(|w| t <= w) => {
                    if let Some(trap) = a.trap.clone() {
                        self.trap_arrow_lands(rt, &a, target, trap.enchantment.as_deref());
                        self.burst(&a, from + seg * t);
                        self.arrows.drop_id(a.id);
                        continue;
                    }
                    if let Some(item) = a.spell.clone() {
                        let at = from + seg * t;
                        let (shooter, dir) = (a.shooter, a.direction());
                        self.missile_lands(ai, rt, player, shooter, &item, Some(target), at, dir);
                        self.arrows.drop_id(a.id);
                        continue;
                    }
                    if let Some(order) = a.order {
                        self.ordered_hit(ai, scales, rt, player, &a, target, order);
                        self.arrows.drop_id(a.id);
                        continue;
                    }
                    let blocking = self.blocks(ai, scales, player, target, from);
                    let next = self.blows.len();
                    let blow = self.apply(
                        rt,
                        Strike {
                            attacker: a.shooter,
                            target,
                            source: a.weapon,
                            hand: sky_runtime::magic::HAND_RIGHT,
                            raw: a.raw,
                            power: false,
                            blocking,
                            kind: BlowKind::Shot,
                            quiet: false,
                        },
                    );
                    if let Some(b) = self.blows.get_mut(next) {
                        b.at = Some(from + seg * t);
                    }
                    // Now and then the arrow can be taken back from it.
                    if blow.outcome != HitOutcome::Ignored
                        && !rt.is_bound_arrow(a.ammo)
                        && self.rng.range(0.0, 1.0) < self.config.arrow_recovery
                    {
                        rt.add_item(target, a.ammo, 1);
                    }
                    self.burst(&a, from + seg * t);
                    self.arrows.drop_id(a.id);
                }
                (_, Some(w)) if a.burst.is_some() => {
                    // It goes off just off the surface: nothing is left.
                    a.position = from + seg * w;
                    self.order_ends(ai, scales, rt, player, &a);
                    self.burst(&a, from + seg * w - a.direction() * BACK_OFF);
                    self.arrows.drop_id(a.id);
                }
                (_, Some(w)) if a.spell.is_some() => {
                    // A spell does not stick: it bursts where it lands.
                    if let Some(item) = a.spell.clone() {
                        let (at, dir) = (from + seg * w, a.direction());
                        self.missile_lands(ai, rt, player, a.shooter, &item, None, at, dir);
                    }
                    self.arrows.drop_id(a.id);
                }
                (_, Some(w)) => {
                    a.position = from + seg * w;
                    a.stuck = Some(0.0);
                    self.order_ends(ai, scales, rt, player, &a);
                    if let Some(c) = collision {
                        let who = (a.shooter, a.weapon);
                        self.arrow_meets_world(c, who, (from, a.position), a.velocity, true);
                    }
                    keep.push(a);
                }
                _ if a.spent() => {
                    self.order_ends(ai, scales, rt, player, &a);
                    self.arrows.drop_id(a.id);
                }
                _ => {
                    // A splash on the way.
                    if let Some(c) = collision
                        && a.spell.is_none()
                    {
                        let who = (a.shooter, a.weapon);
                        self.arrow_meets_world(c, who, (from, to), a.velocity, false);
                    }
                    keep.push(a)
                }
            }
        }
        // Arrows loosed meanwhile (none today) stay.
        keep.append(&mut self.arrows.list);
        self.arrows.list = keep;
        let stuck = self.arrows.list.iter().filter(|a| a.stuck.is_some());
        let over = stuck.count().saturating_sub(MAX_STUCK);
        for _ in 0..over {
            let Some(i) = self.arrows.list.iter().position(|a| a.stuck.is_some()) else {
                break;
            };
            let old = self.arrows.list.remove(i);
            self.arrows.drop_id(old.id);
        }
    }

    /// A swing of `attacker` at `target`: lands when within reach.
    #[allow(clippy::too_many_arguments)]
    fn strike(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        player: (GlobalFormId, Vec3),
        attacker: GlobalFormId,
        target: GlobalFormId,
        (swing, power, hands): (Swing, bool, &[usize]),
    ) -> Option<Blow> {
        rt.break_invisibility(attacker);
        let me = Self::spot(ai, scales, attacker)?;
        let foe = Self::spot_of(ai, scales, player, target)?;
        let reach = self.swing_reach(rt, attacker, swing) * me.scale;
        // A creature's attack hits where its race says; one that turns
        // the body, from the heading it was begun at.
        let arc = self.fighters.get(&attacker).and_then(|f| f.attack_arc);
        let (yaw, half) = match arc {
            Some((a, begun)) => (if a.turns { begun } else { me.yaw } + a.toward, a.half),
            None => (me.yaw, HIT_CONE),
        };
        if !hull::arc_meets(ai, (attacker, &me), (target, &foe), (yaw, half, reach)) {
            return None;
        }
        let blocking = self.blocks(ai, scales, player, target, me.feet);
        self.hit_with(rt, attacker, target, (swing, power, hands), blocking)
    }

    /// Each of `hands` hits `target` (the last blow is
    /// returned), the attack's type said to the runtime meanwhile (for
    /// the perks that ask `IsAttackType`).
    fn hit_with(
        &mut self,
        rt: &mut Runtime,
        attacker: GlobalFormId,
        target: GlobalFormId,
        (swing, power, hands): (Swing, bool, &[usize]),
        blocking: bool,
    ) -> Option<Blow> {
        let info = self.attack_info(rt, attacker, swing, power);
        rt.set_attack_type(attacker, info.attack_type);
        // The attack's own spell (`ATKD`; CK wiki "Race": "applied to the
        // target hit by that attack"). TODO(unverified): on a blocked hit
        // too, and an area one on the one hit alone.
        let spell = info.spell.and_then(|s| rt.magic_item(s));
        let mut last = None;
        for &hand in hands {
            let (raw, source) = self.swing(rt, attacker, hand, info.damage_mult);
            last = Some(self.apply(
                rt,
                Strike {
                    attacker,
                    target,
                    source,
                    hand,
                    raw,
                    power,
                    blocking,
                    kind: BlowKind::Melee,
                    quiet: false,
                },
            ));
            if rt.is_dead(target) {
                break;
            }
            if let Some(item) = &spell
                && last
                    .as_ref()
                    .is_some_and(|b| b.outcome != HitOutcome::Ignored)
            {
                self.touch(rt, attacker, target, item, None, false);
            }
        }
        rt.set_attack_type(attacker, None);
        last
    }

    /// What `attacker`'s race's attack data says of the swing.
    fn attack_info(
        &mut self,
        rt: &Runtime,
        attacker: GlobalFormId,
        swing: Swing,
        power: bool,
    ) -> attacks::AttackInfo {
        let list = self.race_attack_list(rt, attacker);
        // A creature's swing is the race's attack it started.
        let event = self
            .fighters
            .get(&attacker)
            .and_then(|f| f.attack_event.clone())
            // The player's out of a sprint ([`Combat::sprint_attack`]).
            .or_else(|| {
                let s = self.player.swing.as_ref();
                let s = s.filter(|_| attacker == rt.player())?;
                s.sprint.map(str::to_owned)
            })
            .unwrap_or_else(|| swing.event(power).to_owned());
        attacks::attack_info(&list, &event, power)
    }

    /// `actor`'s race's attacks (kept once asked).
    fn race_attack_list(
        &mut self,
        rt: &Runtime,
        actor: GlobalFormId,
    ) -> std::sync::Arc<[sky_world::actors::RaceAttack]> {
        self.race_attacks
            .entry(actor)
            .or_insert_with(|| rt.race_attacks(actor).into())
            .clone()
    }

    /// The stamina a power attack of `swing` costs: each weapon's
    /// (perks included), the dual power attack's three by its stamina
    /// multiplier each (UESP "Skyrim:Combat": three power attacks, at
    /// half). TODO(unverified): that all of it is paid at the start.
    fn swing_cost(&mut self, rt: &Runtime, actor: GlobalFormId, swing: Swing) -> f32 {
        let mult = self.attack_info(rt, actor, swing, true).stamina_mult;
        let gear = self.gear.get(&actor);
        let cost: f32 = swing
            .blows(true)
            .iter()
            .map(|&h| {
                let w = gear.and_then(|g| g.hand(h));
                power_cost(
                    rt,
                    actor,
                    w.map(|w| w.form),
                    w.map_or(0.0, |w| w.info.weight),
                )
            })
            .sum();
        cost * if swing == Swing::Dual { mult } else { 1.0 }
    }

    /// A bash of `attacker` at `target`: lands within the bash reach.
    fn bash(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        player: (GlobalFormId, Vec3),
        attacker: GlobalFormId,
        target: GlobalFormId,
    ) -> Option<Blow> {
        let me = Self::spot(ai, scales, attacker)?;
        let foe = Self::spot_of(ai, scales, player, target)?;
        let reach = self.config.bash.reach * me.scale;
        let arc = (me.yaw, HIT_CONE, reach);
        if !hull::arc_meets(ai, (attacker, &me), (target, &foe), arc) {
            return None;
        }
        let (raw, source) = self.bash_raw(rt, attacker);
        Some(self.apply(
            rt,
            Strike {
                attacker,
                target,
                source,
                hand: sky_runtime::magic::HAND_RIGHT,
                raw,
                power: false,
                blocking: false,
                kind: BlowKind::Bash,
                quiet: false,
            },
        ))
    }

    /// Whether `target` blocks a hit coming from `from`: it holds a block
    /// and faces it.
    fn blocks(
        &self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        player: (GlobalFormId, Vec3),
        target: GlobalFormId,
        from: Vec3,
    ) -> bool {
        let facing = |feet: Vec3, yaw: f32| {
            let toward = (from - feet).truncate();
            angle_between(yaw, toward.y.atan2(toward.x)).abs() <= HIT_CONE
        };
        if target == player.0 {
            return self.player.blocking && facing(player.1, self.player.yaw);
        }
        let Some(me) = Self::spot(ai, scales, target) else {
            return false;
        };
        self.fighters
            .get(&target)
            .is_some_and(|f| f.phase == Phase::Blocking && facing(me.feet, me.yaw))
    }

    /// Damage before armor of `attacker`'s weapon in `hand` (fists
    /// without one) by the attack's multiplier `mult`, and the weapon.
    fn swing(
        &self,
        rt: &Runtime,
        attacker: GlobalFormId,
        hand: usize,
        mult: f32,
    ) -> (f32, Option<GlobalFormId>) {
        let weapon = self.gear.get(&attacker).and_then(|g| g.hand(hand));
        let (base, skill) = match weapon {
            Some(w) => (
                f32::from(w.info.damage),
                NAMES
                    .get(w.info.skill as usize)
                    .and_then(|n| rt.actor_value(attacker, n))
                    .unwrap_or(0.0),
            ),
            None => (
                rt.actor_value(attacker, "unarmeddamage").unwrap_or(0.0),
                0.0,
            ),
        };
        // Fists have no weapon skill to multiply by.
        let range = match weapon {
            Some(_) => self.config.damage_range(attacker == rt.player()),
            None => (1.0, 1.0),
        };
        (
            weapon_damage(base, skill, false, range) * mult,
            weapon.map(|w| w.form),
        )
    }

    /// Damage of `attacker`'s bash before armor, and the weapon when it
    /// bashes with one: with the shield it can raise, else with what it
    /// holds.
    fn bash_raw(&self, rt: &Runtime, attacker: GlobalFormId) -> (f32, Option<GlobalFormId>) {
        let player = attacker == rt.player();
        let skill = rt.actor_value(attacker, BLOCK).unwrap_or(0.0);
        let ranged = self.shooting(attacker);
        let gear = self.gear.get(&attacker);
        let b = &self.config.bash;
        if let Some(shield) = gear.and_then(|g| g.raised_shield(ranged)) {
            let base = shield.rating.max(0) as f32 / 100.0 * 0.5;
            let range = if player { b.shield_pc } else { b.shield };
            return (bash_damage(base, skill, range), None);
        }
        let weapon = gear.and_then(|g| g.in_hand(ranged));
        let base = match weapon {
            Some(w) => f32::from(w.info.damage),
            None => rt.actor_value(attacker, "unarmeddamage").unwrap_or(0.0),
        };
        let range = if player { b.weapon_pc } else { b.weapon };
        (bash_damage(base, skill, range), weapon.map(|w| w.form))
    }

    /// What `actor` carries on its body and in its hands weighs, after
    /// its perks on each armor piece ("Mod Armor Weight": Conditioning,
    /// Unhindered, the Steed Stone's).
    pub fn worn_weight(&self, rt: &Runtime, actor: GlobalFormId) -> f32 {
        use sky_records::perk::entry_point::MOD_ARMOR_WEIGHT;
        let Some(gear) = self.gear.get(&actor) else {
            return 0.0;
        };
        let weapons = [&gear.weapon, &gear.left, &gear.ranged];
        let held: f32 = weapons
            .iter()
            .copied()
            .flatten()
            .map(|w| w.info.weight)
            .sum();
        let worn: f32 = gear
            .armor
            .iter()
            .map(|a| rt.perk_value(actor, MOD_ARMOR_WEIGHT, a.weight, [a.form, None]))
            .sum();
        (held + worn).max(0.0)
    }

    /// What `actor` walks, runs and sprints at, of its movement type's
    /// speeds: its `SpeedMult`, less what it wears
    /// ([`attacks::move_mult`]).
    pub fn move_mult(&self, rt: &Runtime, actor: GlobalFormId) -> f32 {
        let speed = rt.actor_value(actor, "speedmult").unwrap_or(100.0);
        attacks::move_mult(speed, self.worn_weight(rt, actor))
    }

    /// The share the target's block takes off the hit `s`: its shield's
    /// when it can raise one, else a weapon block's, by the weapon that
    /// strikes (none: `fBlockWeaponBase` alone).
    fn block_share(&self, rt: &Runtime, s: &Strike) -> f32 {
        let (target, power) = (s.target, s.power);
        let skill = rt.actor_value(target, BLOCK).unwrap_or(0.0);
        let gear = self.gear.get(&target);
        if let Some(shield) = gear.and_then(|g| g.raised_shield(self.shooting(target))) {
            let rating = shield.rating.max(0) as f32 / 100.0;
            return shield_block(&self.config.block, rating, skill, power);
        }
        let struck_with = self.gear.get(&s.attacker).and_then(|g| g.held(s.source));
        let base = struck_with.map_or(0.0, |w| f32::from(w.info.damage));
        weapon_block(&self.config.block, base, skill, power)
    }

    /// What `target` blocks with: its raised shield, else its weapon.
    fn blocked_with(&self, target: GlobalFormId) -> Option<GlobalFormId> {
        let gear = self.gear.get(&target)?;
        if let Some(shield) = gear.raised_shield(self.shooting(target)) {
            return shield.form;
        }
        gear.weapon.as_ref().map(|w| w.form)
    }

    /// The difficulty's multiplier on a hit by `attacker` on `target`.
    fn difficulty_mult(
        &self,
        player: GlobalFormId,
        attacker: GlobalFormId,
        target: GlobalFormId,
    ) -> f32 {
        let i = self.config.difficulty.index();
        let d = &self.config.difficulty_settings;
        if attacker == player {
            d.by_player[i]
        } else if target == player {
            d.to_player[i]
        } else {
            1.0
        }
    }

    /// The player raises (or lowers) its block: with a shield, a melee
    /// weapon or a torch (UESP "Skyrim:Torch": one bashes, which takes a
    /// raised block), never with a bow in hand or bare fists. Returns
    /// whether it blocks now.
    pub fn player_block(&mut self, rt: &Runtime, on: bool) -> bool {
        let player = rt.player();
        let can = self.gear.get(&player).is_some_and(|g| {
            g.ranged.is_none()
                && (g.weapon.is_some()
                    || g.raised_shield(false).is_some()
                    || rt.equipped_item_type(player, HAND_LEFT) == 11)
        });
        self.player.blocking = on && can && !rt.is_dead(player) && !self.in_killmove(player);
        self.player.blocking
    }

    /// Whether the player has its block up.
    pub fn player_blocks_now(&self) -> bool {
        self.player.blocking
    }

    /// Whether the player's raised guard lets it not sprint. With the
    /// perk Shield Charge and a shield up it does: the perk is about
    /// sprinting with a shield raised (UESP "Skyrim:Block").
    /// TODO(unverified): the rule without the perk, and that a guard
    /// raised in a sprint ends it (only a player's report on the talk
    /// page: a weapon's guard lets no sprint start).
    pub fn guard_bars_sprint(&self, rt: &Runtime) -> bool {
        // The perk `ShieldCharge`.
        let shield_charge = GlobalFormId::new(0, 0x0005_8F6A);
        let me = rt.player();
        let gear = self.gear.get(&me);
        let shield = gear.is_some_and(|g| g.raised_shield(false).is_some());
        self.player.blocking && !(shield && rt.has_perk(me, shield_charge))
    }

    /// The player can act no more (paralysed, dead): its block and its
    /// draw end, with no arrow loosed. Returns whether it was blocking
    /// and whether it was drawing.
    pub fn player_drop(&mut self) -> (bool, bool) {
        let drawing = self.player.draw.take().is_some();
        (std::mem::take(&mut self.player.blocking), drawing)
    }

    /// The player swings (fists, or its melee weapon) facing `yaw` from
    /// `feet`: the nearest running actor in reach takes the hit, and
    /// fights back. Holding its block, it bashes instead
    /// ([`Combat::player_bash`]). A power attack costs stamina and is a
    /// normal one without any. Nothing with a bow in hand (see
    /// [`Combat::player_draw`]) or when dead. It has no collision world, so
    /// it meets actors only, no thing that breaks.
    pub fn player_attack(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        feet: Vec3,
        yaw: f32,
        power: bool,
    ) -> Option<Blow> {
        self.player_swing(ai, scales, rt, (feet, yaw), Swing::Right, power, None, None)
    }

    /// Like [`Combat::player_attack`], with the hands that swing: a whole
    /// swing at once, pressed and hit now (the game presses
    /// [`Combat::player_press`] and lets the graph say when it hits).
    #[allow(clippy::too_many_arguments)]
    pub fn player_swing(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        at: (Vec3, f32),
        swing: Swing,
        power: bool,
        graph: Option<&Animator>,
        collision: Option<&CollisionWorld>,
    ) -> Option<Blow> {
        self.player_end_swing();
        let press = self.player_press(ai, scales, rt, at, swing, power, graph, collision);
        if press != swing::Press::Started {
            return None;
        }
        let blow = self.land_player_swing(ai, scales, rt, at, collision);
        self.player_end_swing();
        blow
    }

    /// Starts the killmove the idle tree picks for this attack, if any
    /// (see [`killmove`]); returns the attacker's paired event. The
    /// victim is lined up and its graph told at the next think.
    /// `project` is the attacker's behavior project (the human one
    /// without) and `graph` its graph: no pair starts that it would not
    /// play.
    #[allow(clippy::too_many_arguments)]
    fn start_killmove(
        &mut self,
        ai: &Ai,
        rt: &mut Runtime,
        (attacker, feet, yaw): (GlobalFormId, Vec3, f32),
        (target, foe_feet, foe_yaw): (GlobalFormId, Vec3, f32),
        (swing, power): (Swing, bool),
        project: Option<&Arc<sky_hkx::graph::Project>>,
        graph: Option<&Animator>,
    ) -> Option<String> {
        let tree = self.idles.clone()?;
        let player = rt.player();
        // The player is a victim too: the host holds its body.
        let present = target == player || ai.actor(target).is_some();
        if rt.is_dead(target) || !present || attacker == target {
            return None;
        }
        let health = rt.actor_value(target, "health").unwrap_or(0.0);
        // `ShouldAttackKill`: the blow takes the last of its health and
        // the blow can kill it (an essential actor bleeds out, a
        // protected one too unless the player strikes).
        // Nor does a killmove play on a ghost, one ethereal, the
        // invulnerable or the player in god mode.
        let can_die = !(target == player && rt.god())
            && !rt.is_untouchable(target)
            && !rt.is_invulnerable(target)
            && may_be_killed(
                rt.is_essential(target),
                rt.is_protected(target),
                attacker == rt.player(),
            );
        let would_kill = can_die
            && health > 0.0
            && self.blow_estimate(rt, attacker, target, swing, power) >= health;
        if !would_kill {
            return None;
        }
        let last_hostile = killmove::last_hostile(
            attacker,
            target,
            feet,
            self.fighters.iter().filter_map(|(&o, f)| {
                let at = ai.actor(o)?.feet();
                Some((o, f.target, at, !rt.is_dead(o)))
            }),
        );
        let phase = |id| self.fighters.get(&id).map(|f| f.phase);
        let ask = killmove::KillAsk {
            attacker,
            target,
            attacker_feet: feet,
            attacker_yaw: yaw,
            target_feet: foe_feet,
            target_yaw: foe_yaw,
            would_kill,
            last_hostile,
            attacker_staggered: phase(attacker) == Some(Phase::Staggered),
            target_staggered: phase(target) == Some(Phase::Staggered),
            attacker_paired: self.in_killmove(attacker),
            target_paired: self.in_killmove(target),
        };
        let behavior = project
            .map(|p| crate::idles::project_behavior(p))
            .unwrap_or_else(|| killmove::HUMAN_BEHAVIOR.to_owned());
        let behavior = behavior.as_str();
        let rng = &mut self.rng;
        let node = rt.with_queries(|q| {
            killmove::pick(&tree, behavior, &ask, (swing, power), q, rng).cloned()
        })?;
        let decapitation = killmove::decapitates(&node);
        self.push_killmove(
            rt,
            (attacker, target),
            swing,
            (node.id, node.event, decapitation),
            project,
            graph,
        )
    }

    /// The pair of `idle`'s paired event starts, if the killer's graph
    /// plays it.
    fn push_killmove(
        &mut self,
        rt: &mut Runtime,
        (attacker, target): (GlobalFormId, GlobalFormId),
        swing: Swing,
        (idle, event, decapitation): (GlobalFormId, String, bool),
        project: Option<&Arc<sky_hkx::graph::Project>>,
        graph: Option<&Animator>,
    ) -> Option<String> {
        let player = rt.player();
        let clip = match graph {
            Some(a) if a.would_play(&event) => Some(killmove::paired_file(a.project(), &event)?),
            Some(_) => return None,
            None => None,
        };
        let weapon = self.gear.get(&attacker).and_then(|g| {
            let hand = swing.hands()[0];
            g.hand(hand).map(|w| w.form)
        });
        let pairing = self
            .pairings
            .as_ref()
            .and_then(|p| p.pairing(project, &event))
            .unwrap_or_else(killmove::Pairing::fallback);
        self.killmoves.push(killmove::Killmove {
            attacker,
            victim: target,
            idle,
            event: event.clone(),
            decapitation,
            weapon,
            pairing,
            clip,
            timer: 0.0,
            aligned: false,
            beheaded: false,
        });
        if let Some(f) = self.fighters.get_mut(&target) {
            f.enter(Phase::Paired);
        }
        if target == player {
            // Held by the pair: what the player drew, raised or charged
            // is let go.
            self.release_player();
        }
        Some(event)
    }

    /// What `attacker`'s attack would take off `target`'s health, unblocked:
    /// each weapon's damage with the attack's multiplier, the perks, the
    /// target's armor and the difficulty.
    fn blow_estimate(
        &mut self,
        rt: &mut Runtime,
        attacker: GlobalFormId,
        target: GlobalFormId,
        swing: Swing,
        power: bool,
    ) -> f32 {
        use sky_records::perk::entry_point as ep;
        let info = self.attack_info(rt, attacker, swing, power);
        rt.set_attack_type(attacker, info.attack_type);
        let player = rt.player();
        let difficulty = self.difficulty_mult(player, attacker, target);
        let mut total = 0.0;
        for &hand in swing.blows(power) {
            let (raw, source) = self.swing(rt, attacker, hand, info.damage_mult);
            let tabs = [source, Some(target)];
            let mut raw = rt.perk_value(attacker, ep::MOD_ATTACK_DAMAGE, raw, tabs);
            if power {
                raw = rt.perk_value(attacker, ep::MOD_POWER_ATTACK_DAMAGE, raw, tabs);
            }
            raw = rt
                .perk_value(
                    target,
                    ep::MOD_INCOMING_DAMAGE,
                    raw,
                    [Some(attacker), source],
                )
                .max(0.0);
            let armor = self.armor_against(rt, attacker, target, source);
            total += raw * (1.0 - armor) * difficulty;
        }
        rt.set_attack_type(attacker, None);
        total
    }

    /// The share of a hit `target`'s worn armor takes off.
    fn armor_of(&self, rt: &Runtime, target: GlobalFormId) -> f32 {
        let (rating, pieces) = self.gear.get(&target).map_or((0.0, 0), |g| {
            worn_rating(
                &perked_armor(rt, target, &g.armor),
                rt.actor_value(target, "lightarmor").unwrap_or(0.0),
                rt.actor_value(target, "heavyarmor").unwrap_or(0.0),
                if target == rt.player() {
                    self.config.armor_skill.1
                } else {
                    self.config.armor_skill.0
                },
            )
        });
        armor_reduction(rating + damage_resist(rt, target), pieces)
    }

    /// The player lets go of its draw, its block and what it casts (a
    /// killmove holds it, or it sits down): nothing is shot or cast. What
    /// its graph is to be told of it (a killmove's pair takes the graph
    /// over, and tells it nothing).
    pub fn release_player(&mut self) -> Vec<PlayerAct> {
        self.drop_player_stagger();
        self.player_end_swing();
        let mut told = Vec::new();
        if self.player.draw.take().is_some() {
            told.push(PlayerAct::BowRelease);
        }
        if std::mem::take(&mut self.player.blocking) {
            told.push(PlayerAct::Block(false));
        }
        for hand in [HAND_LEFT, HAND_RIGHT] {
            if self.player_casting(hand).is_some() {
                told.push(PlayerAct::Cast {
                    right: hand == HAND_RIGHT,
                    on: false,
                });
            }
        }
        self.drop_player_casts();
        told
    }

    /// Whether `actor` plays a killmove, either side.
    pub(crate) fn in_killmove(&self, actor: GlobalFormId) -> bool {
        self.killmoves
            .iter()
            .any(|k| k.attacker == actor || k.victim == actor)
    }

    /// The killmoves go on: each victim is lined up where its pairing
    /// puts it (its graph told) and both held; the head of a beheading
    /// comes off when its clip says, and the victim dies by the killer's
    /// weapon when its clip says (see [`killmove`]).
    fn advance_killmoves(
        &mut self,
        ai: &mut Ai,
        animators: &mut HashMap<GlobalFormId, Animator>,
        scales: &HashMap<GlobalFormId, f32>,
        (rt, collision, nav): (&mut Runtime, Option<&CollisionWorld>, &NavWorld),
        player: (GlobalFormId, Vec3),
        dt: f32,
    ) {
        if self.killmoves.is_empty() {
            self.player_held = None;
            return;
        }
        let mut done = Vec::new();
        let mut held = None;
        // Where the pair puts the victim of a killer at `feet`, set on
        // the landscape when the killer stands on it and nothing else is
        // to stand on there; off the land, on the stairs or floor there
        // (see [`killmove::ON_FLOOR`]).
        let place = |feet: Vec3, yaw, k: &killmove::Killmove| {
            let (at, face) = killmove::align(feet, yaw, &k.pairing);
            let land = |p: Vec3| collision?.terrain_height(p, killmove::LAND_REACH);
            let on_land = land(feet).is_some_and(|z| (z - feet.z).abs() <= killmove::ON_LAND);
            let spot = at.with_z(feet.z);
            let bare = |z: &f32| {
                let from = spot + Vec3::Z * killmove::LAND_REACH;
                let top =
                    collision.and_then(|c| c.fixed_ground_below(from, 2.0 * killmove::LAND_REACH));
                top.is_none_or(|top| top - z <= killmove::ON_LAND)
            };
            // The walkable floor at `p`: its mesh stops short of the edges
            // of a stair, so one just off it counts.
            let floor = |p: Vec3| {
                let (_, on) = nav.locate(p)?;
                (on.truncate().distance(p.truncate()) <= killmove::BESIDE).then_some(on.z)
            };
            let near = |a: f32, b: f32| (a - b).abs() <= killmove::ON_FLOOR;
            let stair = || {
                let mine = floor(feet).filter(|&z| near(z, feet.z))?;
                // On flat floor the pair's height is right as it is.
                let under = floor(spot).filter(|&z| (z - mine).abs() > killmove::LEVEL)?;
                let from = spot.with_z(under + killmove::LAND_REACH);
                let top = collision?.fixed_ground_below(from, 2.0 * killmove::LAND_REACH)?;
                (near(top, under) && (top - feet.z).abs() <= killmove::PAIRED_DISTANCE)
                    .then_some(top)
            };
            let ground = land(spot).filter(|z| on_land && bare(z)).or_else(stair);
            let at = ground.map_or(at, |z| at.with_z(z + k.pairing.offset.z));
            (at, face)
        };
        for (i, k) in self.killmoves.iter_mut().enumerate() {
            k.timer += dt;
            let killer = if k.attacker == player.0 {
                Some((player.1, self.player.yaw))
            } else {
                Self::spot(ai, scales, k.attacker).map(|s| (s.feet, s.yaw))
            };
            // Broken: a side died or left, or the killer no longer plays it.
            let away =
                |id| id != player.0 && (rt.is_disabled(id) || Self::spot(ai, scales, id).is_none());
            let shaken = k.attacker != player.0
                && self
                    .fighters
                    .get(&k.attacker)
                    .is_none_or(|f| f.phase != Phase::Paired);
            let mid = k.timer > killmove::PAIR_SLACK
                && k.timer < k.pairing.kill_at - killmove::PAIR_SLACK;
            let left = mid
                && k.clip.as_ref().is_some_and(|(clip, _)| {
                    animators
                        .get(&k.attacker)
                        .is_some_and(|a| a.clips().iter().all(|c| c.animation != *clip))
                });
            let gone = killer.is_none()
                || away(k.attacker)
                || away(k.victim)
                || rt.is_dead(k.attacker)
                || rt.is_dead(k.victim)
                || rt.is_bleeding_out(k.attacker)
                || rt.magic_flags(k.attacker).paralyzed
                || shaken
                || left;
            // A pair already broken does not tell the victim.
            if !k.aligned
                && !gone
                && let Some((feet, yaw)) = killer
            {
                k.aligned = true;
                let (at, face) = place(feet, yaw, k);
                if k.victim == player.0 {
                    held = Some((at, face));
                } else {
                    ai.teleport(k.victim, at);
                    ai.set_yaw(k.victim, face);
                    ai.hold(k.victim, true);
                }
                if k.attacker != player.0 {
                    ai.hold(k.attacker, true);
                }
                let file = k.clip.as_ref().map(|c| c.1.as_str());
                if let Some(a) = animators.get_mut(&k.victim) {
                    killmove::play_victim(a, &k.event, file);
                } else if k.victim == player.0 && self.player_paired.len() < MAX_BLOWS {
                    self.player_paired.push(k.event.clone());
                }
            } else if k.victim == player.0
                && let Some((feet, yaw)) = killer
            {
                held = Some(place(feet, yaw, k));
            }
            if k.decapitation
                && !k.beheaded
                && !gone
                && k.pairing.decapitate_at.is_some_and(|t| k.timer >= t)
            {
                // A victim that can no longer die (made essential since
                // the pair began) keeps its head.
                let by_player = k.attacker == player.0;
                if may_be_killed(
                    rt.is_essential(k.victim),
                    rt.is_protected(k.victim),
                    by_player,
                ) {
                    k.beheaded = true;
                    if self.decapitated.len() < MAX_BLOWS {
                        self.decapitated.push(k.victim);
                    }
                } else {
                    k.decapitation = false;
                }
            }
            if k.timer >= k.pairing.kill_at || gone {
                done.push((i, gone));
                // The player's pair ends: it is no longer held.
                if k.victim == player.0 {
                    held = None;
                }
            }
        }
        self.player_held = held;
        for (i, broken) in done.into_iter().rev() {
            let k = self.killmoves.remove(i);
            ai.hold(k.victim, false);
            ai.hold(k.attacker, false);
            for id in [k.attacker, k.victim] {
                if let Some(f) = self.fighters.get_mut(&id)
                    && f.phase == Phase::Paired
                {
                    f.enter(Phase::Ready);
                }
            }
            if broken {
                for id in [k.attacker, k.victim] {
                    if !rt.is_dead(id) {
                        self.stop_pair(animators, id, player.0);
                    }
                }
            }
            if rt.is_dead(k.victim) {
                continue;
            }
            let killer_there = !rt.is_dead(k.attacker)
                && (k.attacker == player.0 || Self::spot(ai, scales, k.attacker).is_some());
            if !killer_there || broken {
                // Broken before the blow: a victim
                // whose head is off dies all the same; the others live.
                if k.beheaded {
                    self.kill_headless(rt, k.victim, k.attacker);
                }
                continue;
            }
            let blow = self.apply(
                rt,
                Strike {
                    attacker: k.attacker,
                    target: k.victim,
                    source: k.weapon,
                    hand: sky_runtime::magic::HAND_RIGHT,
                    raw: KILLMOVE_DAMAGE,
                    power: true,
                    blocking: false,
                    kind: BlowKind::Melee,
                    quiet: false,
                },
            );
            // A beheading whose clip names no cut: the head comes off as
            // the victim dies.
            if k.decapitation
                && !k.beheaded
                && blow.outcome == HitOutcome::Killed
                && self.decapitated.len() < MAX_BLOWS
            {
                self.decapitated.push(k.victim);
            }
            // One the blow did not kill gets out of the pair.
            if blow.outcome != HitOutcome::Killed {
                self.stop_pair(animators, k.victim, player.0);
            }
            // A victim without its head does not walk away.
            if k.beheaded && blow.outcome != HitOutcome::Killed {
                self.kill_headless(rt, k.victim, k.attacker);
            }
        }
    }

    /// Takes `id` out of the pair: its graph ([`Animator::stop_pair`]),
    /// or the player's graphs, which the host tells
    /// ([`Combat::take_player_paired`]).
    fn stop_pair(
        &mut self,
        animators: &mut HashMap<GlobalFormId, Animator>,
        id: GlobalFormId,
        player: GlobalFormId,
    ) {
        if let Some(a) = animators.get_mut(&id) {
            a.stop_pair();
        } else if id == player && self.player_paired.len() < MAX_BLOWS {
            self.player_paired.push(killmove::PAIR_STOP.to_owned());
        }
    }

    /// Kills `victim`, whose head `killer`'s killmove cut off, even if it
    /// was made essential since: no actor lives without its head. The
    /// death is a killing blow ([`Combat::take_blows`]): its corpse is
    /// thrown as by the killmove's own.
    fn kill_headless(&mut self, rt: &mut Runtime, victim: GlobalFormId, killer: GlobalFormId) {
        if !rt.kill_outright(victim, Some(killer)) {
            return;
        }
        if self.blows.len() < MAX_BLOWS {
            self.blows.push(Blow {
                attacker: killer,
                target: victim,
                raw: KILLMOVE_DAMAGE,
                damage: KILLMOVE_DAMAGE,
                power: true,
                blocked: false,
                kind: BlowKind::Melee,
                outcome: HitOutcome::Killed,
                sneak: 1.0,
                critical: false,
                source: None,
                blocked_with: None,
                at: None,
            });
        }
    }

    /// The nearest living running actor within `reach` in front of the
    /// player.
    fn player_target(
        ai: &Ai,
        rt: &Runtime,
        feet: Vec3,
        yaw: f32,
        reach: f32,
    ) -> Option<GlobalFormId> {
        ai.actors()
            .iter()
            .filter(|a| !rt.is_dead(a.reference) && !rt.is_disabled(a.reference))
            .filter(|a| hull::swing_meets(a, feet, yaw, reach))
            .filter(|a| !rt.is_untouchable(a.reference))
            .min_by(|a, b| a.feet().distance(feet).total_cmp(&b.feet().distance(feet)))
            .map(|a| a.reference)
    }

    /// The player bashes with its shield or weapon, a whole bash at once
    /// (see [`Combat::player_swing`]): it costs `fStaminaBashBase` stamina
    /// (nothing happens without it), and the nearest actor within the bash
    /// reach is hit and staggered.
    pub fn player_bash(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        feet: Vec3,
        yaw: f32,
    ) -> Option<Blow> {
        let blocking = std::mem::replace(&mut self.player.blocking, true);
        let at = (feet, yaw);
        let blow = self.player_swing(ai, scales, rt, at, Swing::Right, false, None, None);
        self.player.blocking = blocking;
        blow
    }

    /// Puts ammunition on a bow or crossbow the player has in hand with
    /// none that fits ([`crate::inventory::arm`]).
    pub fn player_arm(&mut self, db: &impl ActorRecords, rt: &mut Runtime) {
        let player = rt.player();
        let made = crate::crafting::MadeRecords::new(db, rt, player);
        if crate::inventory::arm(&made, rt, player).is_some() {
            self.sync_player(db, rt);
        }
    }

    /// The player starts drawing its bow (or loading its crossbow); the
    /// draw goes on until [`Combat::player_loose`].
    pub fn player_draw(&mut self, rt: &Runtime) -> Result<(), NoShot> {
        let player = rt.player();
        if rt.is_dead(player) || rt.magic_flags(player).paralyzed {
            return Err(NoShot::Dead);
        }
        if self.in_killmove(player) {
            return Err(NoShot::InKillmove);
        }
        let gear = self.gear.get(&player).ok_or(NoShot::NoBow)?;
        if gear.ranged.is_none() {
            return Err(NoShot::NoBow);
        }
        let ammo = gear.ammo.as_ref().filter(|_| gear.can_shoot());
        if ammo.is_none_or(|a| rt.item_count(player, a.form) == 0) {
            return Err(NoShot::NoAmmo);
        }
        self.player.draw.get_or_insert(0.0);
        Ok(())
    }

    /// Whether the player has a bow drawn or is drawing it.
    pub fn player_drawing(&self) -> bool {
        self.player.draw.is_some()
    }

    /// The player looses from `from` along `dir`: one arrow leaves its
    /// inventory and flies with the power of the draw. A bow loosed
    /// before the arrow is nocked, or a crossbow before it is loaded
    /// (TODO(unverified): taken as a bow's full draw time), does not
    /// shoot.
    pub fn player_loose(
        &mut self,
        rt: &mut Runtime,
        from: Vec3,
        dir: Vec3,
    ) -> Result<Shot, NoShot> {
        let player = rt.player();
        let held = self.player.draw.take().ok_or(NoShot::NotDrawn)?;
        if rt.is_dead(player) {
            return Err(NoShot::Dead);
        }
        if self.in_killmove(player) {
            return Err(NoShot::InKillmove);
        }
        let gear = self.gear.get(&player).ok_or(NoShot::NoBow)?;
        let bow = gear.ranged.as_ref().ok_or(NoShot::NoBow)?;
        let ammo = gear
            .ammo
            .as_ref()
            .filter(|_| gear.can_shoot())
            .ok_or(NoShot::NoAmmo)?;
        let speed = bow.info.speed;
        let power = if bow.info.animation_type == sky_world::actors::ANIM_CROSSBOW {
            if held < archery::full_draw_time(speed) {
                return Err(NoShot::TooSoon);
            }
            1.0
        } else {
            archery::draw_power(held, speed).ok_or(NoShot::TooSoon)?
        };
        // God mode's arrows do not run out.
        if !rt.god() && rt.remove_item(player, ammo.form, 1) == 0 {
            return Err(NoShot::NoAmmo);
        }
        let skill = NAMES
            .get(bow.info.skill as usize)
            .and_then(|n| rt.actor_value(player, n))
            .unwrap_or(0.0);
        let raw = archery::shot_damage(
            f32::from(bow.info.damage),
            ammo.info.damage,
            skill,
            power,
            self.config.damage_range(true),
        );
        rt.break_invisibility(player);
        rt.end_ethereal(player);
        let left = rt.item_count(player, ammo.form);
        let speed = self.arrows.launch(player, bow, ammo, from, dir, power, raw);
        rt.remark_on_player(sky_runtime::remarks::Deed::Shoot);
        Ok(Shot {
            power,
            raw,
            speed,
            left,
        })
    }

    /// Armor, block and difficulty on a hit, the damage, and what it does
    /// to the target's fight.
    fn apply(&mut self, rt: &mut Runtime, s: Strike) -> Blow {
        use sky_records::perk::entry_point as ep;
        let player = rt.player();
        // A blow goes through a ghost or one ethereal: no perks, no crime,
        // no effects.
        if rt.is_untouchable(s.target) {
            return Blow {
                attacker: s.attacker,
                target: s.target,
                raw: s.raw,
                damage: 0.0,
                power: s.power,
                blocked: false,
                kind: s.kind,
                outcome: HitOutcome::Ignored,
                sneak: 1.0,
                critical: false,
                source: s.source,
                blocked_with: None,
                at: None,
            };
        }
        // The perks of the one who hits, then of the one hit.
        let tabs = [s.source, Some(s.target)];
        let mut raw = s.raw;
        match s.kind {
            BlowKind::Melee | BlowKind::Shot => {
                raw = rt.perk_value(s.attacker, ep::MOD_ATTACK_DAMAGE, raw, tabs);
                if s.power {
                    raw = rt.perk_value(s.attacker, ep::MOD_POWER_ATTACK_DAMAGE, raw, tabs);
                }
            }
            BlowKind::Bash => {
                raw = rt.perk_value(s.attacker, ep::MOD_BASHING_DAMAGE, raw, tabs);
            }
            BlowKind::Spell => {}
        }
        raw = rt
            .perk_value(
                s.target,
                ep::MOD_INCOMING_DAMAGE,
                raw,
                [Some(s.attacker), s.source],
            )
            .max(0.0);
        // A sneak attack: the sneaking player on one that has not
        // detected it and does not fight it.
        let unaware = self
            .fighters
            .get(&s.target)
            .is_none_or(|f| !f.detects_player && f.target != Some(player));
        let sneak = if s.attacker == player
            && s.target != player
            && self.player.sneaking
            && unaware
            && matches!(s.kind, BlowKind::Melee | BlowKind::Shot)
        {
            let weapon = self.gear.get(&player).and_then(|g| g.held(s.source));
            let base = self.config.detection.sneak_attack(weapon.map(|w| &w.info));
            rt.perk_value(player, ep::MOD_SNEAK_ATTACK_MULT, base, tabs)
                .max(1.0)
        } else {
            1.0
        };
        // Whether the player had attacked the one hit first, and whether
        // it is an enemy anyway: asked before the blow (its death forgets
        // the first).
        let begun = rt.was_assaulted(s.target);
        let enemy = self.enemy_of_its_own(rt, s.target, player, begun);
        if s.target != player {
            rt.set_blocking(s.target, s.blocking);
        }
        let weapon = matches!(s.kind, BlowKind::Melee | BlowKind::Shot);
        let armor = if weapon {
            self.armor_against(rt, s.attacker, s.target, s.source)
        } else {
            self.armor_of(rt, s.target)
        };
        let crit = weapon
            .then(|| self.critical(rt, s.attacker, s.target, s.source))
            .flatten();
        let block = if s.blocking {
            let share = self.block_share(rt, &s);
            rt.perk_value(s.target, ep::MOD_PERCENT_BLOCKED, share, [None, None])
                .clamp(0.0, self.config.block.max.max(share))
        } else {
            0.0
        };
        let bonus = crit.map_or(0.0, |c| c.damage);
        let damage = (raw * sneak * (1.0 - armor) + bonus)
            * (1.0 - block)
            * self.difficulty_mult(player, s.attacker, s.target);
        // The player's crime is one for the blow and all it carries, judged
        // by how it left the victim: until then its magic charges nothing.
        let crime = s.attacker == player && s.target != player;
        if matches!(s.kind, BlowKind::Melee | BlowKind::Shot)
            && (rt.actor_value(s.target, "health")).is_some_and(|h| h > 0.0 && damage >= h)
            // One the blow only brings down lives: its trap goes on once,
            // with the rest of the weapon's magic.
            && !rt.is_essential(s.target)
            && !(rt.is_protected(s.target) && s.attacker != player)
        {
            self.striking = crime.then_some(s.target);
            self.trap_before_death(rt, s.attacker, s.target, s.source, s.hand);
        }
        let outcome = rt.hit(Hit {
            target: s.target,
            attacker: Some(s.attacker),
            source: s.source,
            damage,
            power: s.power,
            blocked: s.blocking,
        });
        // A blow taken on a block costs stamina, by what came in.
        if s.blocking && s.kind != BlowKind::Spell && outcome != HitOutcome::Ignored {
            rt.block_stamina(s.target, raw * sneak);
        }
        if s.target == player {
            // Dead (or down): its block and draw end.
            if !matches!(outcome, HitOutcome::Damaged(_)) {
                self.player.blocking = false;
                self.player.draw = None;
            } else if !s.quiet && staggers(s.kind, s.power) {
                self.stagger_player(player, None);
            }
        } else if matches!(outcome, HitOutcome::Damaged(_)) && !s.quiet {
            // An arrow meant for someone else that hits a friend or an
            // ally of the shooter starts no fight between them.
            // TODO(unverified): what the original does about stray shots.
            let stray = s.kind == BlowKind::Shot
                && self
                    .fighters
                    .get(&s.attacker)
                    .is_some_and(|f| f.target.is_some() && f.target != Some(s.target))
                && matches!(
                    rt.regard(s.target, s.attacker),
                    REACTION_ALLY | REACTION_FRIEND
                );
            // The target fights back; a power attack or a bash staggers it.
            let f = self.answer(rt, s.attacker, s.target, stray);
            let staggers = staggers(s.kind, s.power);
            // Nothing staggers one held by a killmove or paralysis, or
            // down. TODO(unverified): the original's rule; its graphs
            // play no stagger from those states.
            let held = matches!(f.phase, Phase::Paired | Phase::Paralyzed | Phase::Down);
            if staggers && !held && !matches!(f.phase, Phase::Fleeing | Phase::Drawing) {
                f.stagger();
                self.spells.cancel(s.target);
            }
        }
        let blow = Blow {
            attacker: s.attacker,
            target: s.target,
            raw,
            damage,
            power: s.power,
            blocked: s.blocking,
            kind: s.kind,
            outcome,
            sneak,
            critical: crit.is_some() && outcome != HitOutcome::Ignored,
            source: s.source,
            blocked_with: if s.blocking {
                self.blocked_with(s.target)
            } else {
                None
            },
            at: None,
        };
        if self.blows.len() < MAX_BLOWS {
            self.blows.push(blow);
        }
        if sneak > 1.0 && outcome != HitOutcome::Ignored {
            rt.notify(format!("Sneak attack for {sneak:.1}X damage"));
        }
        self.skill_experience(rt, &s, raw, block, sneak, outcome);
        self.striking = crime.then_some(s.target);
        // What the weapon carries: its enchantment, a poison, and the
        // spells the attacker's perks put on a hit.
        if outcome != HitOutcome::Ignored && s.kind != BlowKind::Spell {
            let point = if s.kind == BlowKind::Bash {
                ep::APPLY_BASHING_SPELL
            } else {
                self.weapon_magic(rt, s.attacker, s.target, s.source, s.hand);
                ep::APPLY_COMBAT_HIT_SPELL
            };
            let mut spells = rt.perk_spells(s.attacker, point, tabs);
            spells.extend(crit.and_then(|c| c.effect_for(outcome == HitOutcome::Killed)));
            for spell in spells {
                if let Some(item) = rt.magic_item(spell) {
                    self.touch(rt, s.attacker, s.target, &item, None, false);
                }
            }
        }
        self.striking = None;
        if crime {
            let outcome = if outcome != HitOutcome::Ignored && rt.is_dead(s.target) {
                HitOutcome::Killed
            } else {
                outcome
            };
            self.player_crime(rt, s.target, (enemy, begun), outcome, sneak <= 1.0);
        }
        blow
    }

    /// The skill experience a blow gives the player (UESP
    /// "Skyrim:Leveling"; `docs/progression.md`): its weapon's skill the
    /// weapon's base damage (not what it dealt: perks, tempering and power
    /// attacks add nothing); Block 5 for a bash, and the raw damage it
    /// blocked; Sneak 30 for a melee sneak attack, 2.5 for a ranged one;
    /// the armor skills the raw damage it took past its block, shared by
    /// the light and heavy pieces it wears. TODO(unverified): the share
    /// between light and heavy pieces, and that the armor learns from
    /// what the block let through.
    fn skill_experience(
        &self,
        rt: &mut Runtime,
        s: &Strike,
        raw: f32,
        block: f32,
        sneak: f32,
        outcome: HitOutcome,
    ) {
        let player = rt.player();
        if outcome == HitOutcome::Ignored || s.attacker == s.target {
            return;
        }
        if s.attacker == player {
            match s.kind {
                BlowKind::Melee | BlowKind::Shot => {
                    let weapon = self.gear.get(&player).and_then(|g| g.held(s.source));
                    if let Some(w) = weapon
                        && let Some(skill) = NAMES.get(w.info.skill as usize)
                    {
                        rt.advance_skill(player, skill, f32::from(w.info.damage));
                    }
                    if sneak > 1.0 {
                        let base = if s.kind == BlowKind::Melee {
                            SNEAK_ATTACK_XP
                        } else {
                            RANGED_SNEAK_ATTACK_XP
                        };
                        rt.advance_skill(player, "sneak", base);
                    }
                }
                BlowKind::Bash => {
                    rt.advance_skill(player, "block", BASH_XP);
                }
                BlowKind::Spell => {}
            }
        } else if s.target == player && s.kind != BlowKind::Spell {
            if block > 0.0 {
                rt.advance_skill(player, "block", raw * block);
            }
            let taken = raw * (1.0 - block);
            let Some(g) = self.gear.get(&player) else {
                return;
            };
            let light = g.armor.iter().filter(|a| a.armor_type == 0).count() as f32;
            let heavy = g.armor.iter().filter(|a| a.armor_type == 1).count() as f32;
            let worn = light + heavy;
            if worn > 0.0 && taken > 0.0 {
                if light > 0.0 {
                    rt.advance_skill(player, "lightarmor", taken * light / worn);
                }
                if heavy > 0.0 {
                    rt.advance_skill(player, "heavyarmor", taken * heavy / worn);
                }
            }
        }
    }

    /// Whether `target` is `attacker`'s enemy of its own accord, asked
    /// before the blow: the player hurting it is no crime. It attacks the
    /// player on sight (a bandit that has not noticed it yet), whoever
    /// struck first; or it fights `attacker` already, the player not
    /// having `begun` it.
    fn enemy_of_its_own(
        &self,
        rt: &mut Runtime,
        target: GlobalFormId,
        attacker: GlobalFormId,
        begun: bool,
    ) -> bool {
        let fights = self
            .fighters
            .get(&target)
            .is_some_and(|f| f.target == Some(attacker));
        (fights && !begun) || rt.attacks_player_on_sight(target)
    }

    /// The player hurt `victim` (a blow, a spell): an assault unless the
    /// victim was an `enemy` of its own accord
    /// ([`Combat::enemy_of_its_own`]), once a victim (`begun`: the player
    /// had attacked it already; both asked before the blow); a
    /// murder when it dies of what the player started, alone when one
    /// blow did it all (UESP "Skyrim:Crime"). Nothing for harm that is no
    /// crime (a wild animal). The witnesses are those that have detected
    /// the player. Unless the blow was a sneak attack (`aware`), the
    /// victim knows who hit it and is a witness itself. An assault nobody
    /// saw stays to be reported: by a later blow, or once someone has the
    /// player detected ([`Combat::think`]).
    fn player_crime(
        &mut self,
        rt: &mut Runtime,
        victim: GlobalFormId,
        (enemy, begun): (bool, bool),
        outcome: HitOutcome,
        aware: bool,
    ) {
        use sky_runtime::crime::CrimeKind;
        // A blow on a teammate is no crime. TODO(unverified).
        if outcome == HitOutcome::Ignored || rt.is_player_teammate(victim) {
            return;
        }
        if aware {
            self.alert_to_player(rt, victim);
        }
        if let Some(f) = self.fighters.get_mut(&victim) {
            f.struck_by_player = true;
        }
        if enemy || !rt.harm_is_crime(victim) {
            return;
        }
        if outcome != HitOutcome::Killed {
            let witnesses = self.witnesses(rt);
            if !begun {
                rt.note_assaulted(victim);
                rt.story_assault(victim);
                self.report_assault(rt, victim, &witnesses);
            } else if self.unreported.contains(&victim) {
                self.report_assault(rt, victim, &witnesses);
            }
        } else if !begun {
            let witnesses = self.witnesses(rt);
            rt.commit_crime(CrimeKind::Murder, victim, &witnesses);
        }
        // The one the player had started on: the runtime noted its death
        // ([`Combat::report_murders`], once the frame's harm is done).
    }

    /// Reports the murder of those the player attacked first and has
    /// killed since ([`Runtime::take_murders`]), by a blow or not. One
    /// that died `away` from here (a damage effect that ran on after the
    /// player left) was seen by nobody here. Where it is decides, not
    /// whether it still runs: the dead and the thrown down do not.
    pub(crate) fn report_murders(
        &mut self,
        rt: &mut Runtime,
        away: impl Fn(&Runtime, GlobalFormId) -> bool,
    ) {
        for victim in rt.take_murders() {
            if away(rt, victim) {
                continue;
            }
            let witnesses = self.witnesses(rt);
            rt.commit_crime(sky_runtime::crime::CrimeKind::Murder, victim, &witnesses);
        }
    }

    /// Whether `id`, now fighting the player, does so to help one the
    /// player attacked first (its own `Aggression` would not).
    /// TODO(unverified): that the original counts such a helper as
    /// attacked first; no public page was found to say.
    fn joins_the_victim(
        rt: &mut Runtime,
        id: GlobalFormId,
        player: GlobalFormId,
        fights: &[(GlobalFormId, GlobalFormId)],
    ) -> bool {
        let aggression = rt.actor_value(id, "aggression").unwrap_or(0.0);
        if attacks_on_sight(aggression, rt.regard(id, player)) {
            return false;
        }
        let assistance = rt.actor_value(id, "assistance").unwrap_or(0.0);
        fights.iter().any(|&(friend, foe)| {
            foe == player
                && friend != id
                && rt.was_assaulted(friend)
                && helps(assistance, rt.regard(id, friend))
        })
    }

    /// The assault on `victim` with `witnesses`: reported when there is
    /// one, otherwise kept to be reported later.
    fn report_assault(
        &mut self,
        rt: &mut Runtime,
        victim: GlobalFormId,
        witnesses: &[GlobalFormId],
    ) {
        use sky_runtime::crime::CrimeKind;
        if witnesses.is_empty() {
            if self.unreported.len() < MAX_LEFT {
                self.unreported.insert(victim);
            }
        } else {
            self.unreported.remove(&victim);
            rt.commit_crime(CrimeKind::Assault, victim, witnesses);
        }
    }

    /// `victim` was hit by the player and saw who did it: it has the
    /// player detected (until its senses say otherwise).
    /// TODO(unverified): the original alerts the victim of a blow to its
    /// attacker; how long it keeps it detected is not known.
    fn alert_to_player(&mut self, rt: &mut Runtime, victim: GlobalFormId) {
        let player = rt.player();
        if rt.is_dead(victim) {
            return;
        }
        if let Some(f) = self.fighters.get_mut(&victim) {
            f.level = f.level.max(1.0);
            if !f.detects_player {
                f.detects_player = true;
                rt.set_detected(victim, player, true);
            }
        }
    }

    /// `target` was attacked by `attacker`: it fights back unless it
    /// fights someone already (or the hit was `stray`).
    fn provoke_unless(
        &mut self,
        attacker: GlobalFormId,
        target: GlobalFormId,
        stray: bool,
    ) -> &mut Fighter {
        let look = self.rng.range(0.0, DETECT_EVERY);
        let f = self
            .fighters
            .entry(target)
            .or_insert_with(|| Fighter::new(look));
        if f.target.is_none() && !stray {
            f.target = Some(attacker);
        }
        f
    }

    /// A hostile spell of `attacker` reached `target`: it fights back. A
    /// spell's area that catches a friend or an ally of the caster starts
    /// no fight between them.
    fn provoke(
        &mut self,
        rt: &mut Runtime,
        attacker: GlobalFormId,
        target: GlobalFormId,
        area: bool,
    ) {
        let stray = area && matches!(rt.regard(target, attacker), REACTION_ALLY | REACTION_FRIEND);
        rt.count_friend_hit(attacker, target);
        self.answer(rt, attacker, target, stray);
    }

    /// `target` was struck by `attacker`. A friend or an ally of the
    /// player takes its counted blows ([`Runtime::forgives`]) and, past
    /// them, turns on it even from another foe. So does at once a neutral
    /// one the player strikes that would not have started on it (CK wiki
    /// "Friendly Fire", <https://ck.uesp.net/wiki/Friendly_Fire>: in or
    /// out of combat). Anyone else fights back unless it fights someone
    /// already (or the hit was `stray`).
    fn answer(
        &mut self,
        rt: &Runtime,
        attacker: GlobalFormId,
        target: GlobalFormId,
        stray: bool,
    ) -> &mut Fighter {
        let forgiven = rt.forgives(target, attacker);
        // A summon never fights its caster.
        let mine = self
            .summoned
            .iter()
            .any(|s| s.creature == target && s.caster == attacker);
        let f = self.provoke_unless(attacker, target, stray || forgiven.is_some());
        let neutral = || {
            let aggression = rt.actor_value(target, "aggression").unwrap_or(0.0);
            attacker == rt.player()
                && rt.regard(target, attacker) == REACTION_NEUTRAL
                && !attacks_on_sight(aggression, REACTION_NEUTRAL)
        };
        if forgiven == Some(false) || (forgiven.is_none() && !stray && !mine && neutral()) {
            f.target = Some(attacker);
        }
        f
    }

    /// Takes the graph events `actor` owes (a shout's `shoutStart` and
    /// exhale), in order: the player's go to its own graph, not to
    /// an [`Animator`] of [`Combat::send_pending`].
    pub fn take_owed_events(&mut self, actor: GlobalFormId) -> Vec<&'static str> {
        let mut owed = Vec::new();
        self.spells.shout_events.retain(|&(id, event)| {
            if id == actor {
                owed.push(event);
            }
            id != actor
        });
        owed
    }

    /// The graph events casts and shouts owe, not sent yet.
    pub(crate) fn owed_events(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.spells.shout_events.iter().map(|&(_, event)| event)
    }

    /// Sends the graph events fighters owe (a stagger decided while
    /// resolving another's swing).
    pub fn send_pending(&mut self, animators: &mut HashMap<GlobalFormId, Animator>) {
        for (id, f) in &mut self.fighters {
            let Some(a) = animators.get_mut(id) else {
                continue;
            };
            if std::mem::take(&mut f.block_stop_owed) {
                a.set_variable("iWantBlock", 0.0);
                a.send_event("blockStop");
            }
            if std::mem::take(&mut f.attack_stop_owed) {
                a.send_event("attackStop");
            }
            if std::mem::take(&mut f.stagger_owed) {
                if let Some(m) = f.stagger_magnitude.take() {
                    a.set_variable("staggerMagnitude", m);
                }
                a.send_event("staggerStart");
                if f.drawn && a.project().event("staggerStop").is_some() {
                    f.recovery = Some(Recovery::default());
                }
            }
        }
        for (id, event) in std::mem::take(&mut self.spells.shout_events) {
            if let Some(a) = animators.get_mut(&id) {
                let drawn = self.fighters.get(&id).is_some_and(|f| f.drawn);
                if let Some(ranged) = ["DrawMelee", "DrawRanged"].iter().position(|&e| e == event) {
                    let gear = self.gear.get(&id);
                    let hands = gear.map(|g| g.graph_hands(ranged == 1)).unwrap_or_default();
                    a.set_variable("iRightHandType", f32::from(hands.right));
                    a.set_variable("iLeftHandType", f32::from(hands.left));
                    crate::player_graph::hold_weapon(a, Some(hands));
                    a.send_event("WeapEquip");
                    continue;
                }
                by_order(a, event);
                shout::send_owed(a, event, drawn);
                if shout::is_sprint(event) {
                    a.follow_root_motion(event);
                }
            }
        }
    }
}

/// What one that casts by order owes its graph beside the event: its
/// hands up for magic and down again, and what it casts with, as the
/// player's graph is told (`docs/actors.md`).
fn by_order(a: &mut Animator, event: &str) {
    match event {
        "Magic_Equip" => {
            let magic = crate::player_graph::HAND_MAGIC;
            let hands = crate::player_graph::Hands {
                right: magic,
                left: magic,
            };
            a.set_variable("iRightHandType", f32::from(magic));
            a.set_variable("iLeftHandType", f32::from(magic));
            crate::player_graph::hold_weapon(a, Some(hands));
        }
        "BeginCastRight" => a.set_variable("bWantCastRight", 1.0),
        "BeginCastLeft" => a.set_variable("bWantCastLeft", 1.0),
        "CastStop" => {
            a.set_variable("bWantCastRight", 0.0);
            a.set_variable("bWantCastLeft", 0.0);
        }
        "Unequip" => crate::player_graph::hold_weapon(a, None),
        _ => {}
    }
}

/// How far a caster looks for a corpse to raise.
const CORPSE_NEAR: f32 = 1500.0;

/// The nearest corpse `spell` of the NPC `caster`, at `at`, would raise:
/// one it would not (ash, too high a level) would be tried for ever.
fn corpse_near(
    ai: &Ai,
    rt: &Runtime,
    (caster, at): (GlobalFormId, Vec3),
    spell: &MagicItem,
) -> Option<GlobalFormId> {
    ai.actors()
        .iter()
        .filter(|a| rt.is_dead(a.reference) && !rt.is_disabled(a.reference))
        .map(|a| (a.reference, a.feet().distance(at)))
        .filter(|&(c, d)| d <= CORPSE_NEAR && rt.would_raise(spell, caster, c))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|c| c.0)
}

/// What a power attack with `weapon` (None: fists) of `weight` costs
/// `actor`, after its perks ("Mod Power Attack Stamina", whose tab 1 is
/// the weapon: Fighting Stance checks its type).
/// Starts `swing` in an actor's graph, at `speeds`
/// ([`Combat::swing_speeds`]).
pub fn start_swing(a: &mut Animator, [right, left]: [f32; 2], swing: Swing, power: bool) {
    a.set_variable("weaponSpeedMult", right);
    a.set_variable("leftWeaponSpeedMult", left);
    a.send_event(swing.event(power));
}

fn power_cost(rt: &Runtime, actor: GlobalFormId, weapon: Option<GlobalFormId>, weight: f32) -> f32 {
    rt.perk_value(
        actor,
        sky_records::perk::entry_point::MOD_POWER_ATTACK_STAMINA,
        power_attack_cost(weight),
        [weapon, None],
    )
    .max(0.0)
}

/// `armor` as `wearer`'s perks rate each piece ("Mod Armor Rating", on
/// the piece: Juggernaut and the like). A piece whose record is not
/// known is left as it is.
fn perked_armor(rt: &Runtime, wearer: GlobalFormId, armor: &[WornArmor]) -> Vec<WornArmor> {
    armor
        .iter()
        .map(|a| {
            let mut a = *a;
            if let Some(form) = a.form {
                let rated = rt.perk_value(
                    wearer,
                    sky_records::perk::entry_point::MOD_ARMOR_RATING,
                    a.rating as f32,
                    [Some(form), None],
                );
                a.rating = rated.clamp(0.0, i32::MAX as f32).round() as i32;
            }
            a
        })
        .collect()
}

/// The armor points of spells, abilities and stones (`DamageResist`:
/// Oakflesh, the Lord Stone; UESP "Skyrim:Armor": they add to the
/// rating).
pub(crate) fn damage_resist(rt: &Runtime, actor: GlobalFormId) -> f32 {
    let r = rt.actor_value(actor, "damageresist").unwrap_or(0.0);
    if r.is_finite() { r.max(0.0) } else { 0.0 }
}

/// Reach of `actor`'s weapon (or fists) in units, at its scale.
fn reach_of(
    gear: &HashMap<GlobalFormId, Gear>,
    config: &CombatConfig,
    rt: &Runtime,
    actor: GlobalFormId,
    scale: f32,
) -> f32 {
    let weapon = gear.get(&actor).and_then(|g| g.weapon.as_ref());
    weapon_reach(weapon, config, rt, actor) * scale
}

/// How far `actor` reaches with `weapon`, or with its fists.
fn weapon_reach(
    weapon: Option<&EquippedWeapon>,
    config: &CombatConfig,
    rt: &Runtime,
    actor: GlobalFormId,
) -> f32 {
    match weapon {
        Some(w) => w.info.reach.max(0.1) * config.combat_distance,
        // The race's unarmed reach (`UnarmedReach`), in units.
        None => rt
            .actor_value(actor, "unarmedreach")
            .filter(|r| *r > 0.0)
            .unwrap_or(0.7 * config.combat_distance),
    }
}

/// Whether a blow can kill an actor: an essential one never dies (it
/// bleeds out), a protected one only to the player.
pub fn may_be_killed(essential: bool, protected: bool, by_player: bool) -> bool {
    !essential && (!protected || by_player)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fighter runs up and walks the last stretch, unless its foe would
    /// leave it behind.
    #[test]
    fn a_fighter_walks_the_last_stretch_to_its_foe() {
        assert_eq!(approach_gait(200.0, 96.0, 0.0, 80.0), Gait::Run);
        assert_eq!(approach_gait(96.0, 96.0, 0.0, 80.0), Gait::Walk);
        assert_eq!(approach_gait(40.0, 96.0, 370.0, 80.0), Gait::Run);
        assert_eq!(approach_gait(40.0, 0.0, 0.0, 80.0), Gait::Run);
    }

    #[test]
    fn npcs_tell_their_graph_the_graph_s_hand_types() {
        let w = |animation_type| EquippedWeapon {
            form: GlobalFormId(0x100 + u64::from(animation_type)),
            info: sky_world::actors::WeaponInfo {
                animation_type,
                ..Default::default()
            },
        };
        let sword = Gear {
            weapon: Some(w(1)),
            ..Default::default()
        };
        let h = sword.graph_hands(false);
        assert_eq!((h.right, h.left), (2, 0), "a sword is the graph's 2");
        let dagger_pair = Gear {
            weapon: Some(w(2)),
            left: Some(w(1)),
            ..Default::default()
        };
        let h = dagger_pair.graph_hands(false);
        assert_eq!((h.right, h.left), (1, 2));
        let crossbow = Gear {
            weapon: Some(w(1)),
            ranged: Some(w(9)),
            ..Default::default()
        };
        let h = crossbow.graph_hands(true);
        assert_eq!((h.right, h.left), (12, 12), "in both hands");
        let shield = Gear {
            weapon: Some(w(4)),
            armor: vec![WornArmor {
                slots: sky_world::actors::SHIELD_SLOT,
                ..Default::default()
            }],
            ..Default::default()
        };
        let h = shield.graph_hands(false);
        assert_eq!((h.right, h.left), (4, crate::player_graph::HAND_SHIELD));
        assert_eq!(Gear::default().graph_hands(false).right, 0);
        // A torch goes beside a sword or fists, not beside the others.
        let staff = Gear {
            weapon: Some(w(8)),
            ..Default::default()
        };
        assert!(sword.left_free(false) && Gear::default().left_free(false));
        for taken in [&dagger_pair, &shield, &staff] {
            assert!(!taken.left_free(false));
        }
        assert!(!crossbow.left_free(true));
    }

    #[test]
    #[ignore = "needs SKYRIM_DATA"]
    fn an_npcs_shout_stopped_as_it_starts_leaves_the_inhale() {
        let Some(data) = std::env::var_os("SKYRIM_DATA").map(std::path::PathBuf::from) else {
            return;
        };
        let archives = ["Skyrim - Meshes0.bsa", "Skyrim - Meshes1.bsa"]
            .into_iter()
            .chain(["Skyrim - Animations.bsa", "Skyrim - Misc.bsa", "Update.bsa"]);
        let vfs = sky_vfs::Vfs::builder()
            .archives(archives.map(|n| data.join(n)).filter(|p| p.exists()))
            .build()
            .expect("vfs");
        let project = crate::animation::vfs_projects(std::sync::Arc::new(vfs))(
            "meshes/actors/character/defaultmale.hkx",
        )
        .expect("the male project");
        let npc = GlobalFormId(0x1234);
        let mut animators = HashMap::from([(npc, Animator::new(project, 0.0))]);
        let step = |animators: &mut HashMap<GlobalFormId, Animator>, seconds: f32| {
            let a = animators.get_mut(&npc).expect("npc");
            for _ in 0..(seconds * 30.0) as usize {
                a.update(Vec3::ZERO, 0.0, 0.0, None, 1.0 / 30.0);
            }
            a.clips()
                .iter()
                .filter_map(|c| a.project().animation_path(c.animation))
                .any(|p| p.to_ascii_lowercase().contains("shout"))
        };
        step(&mut animators, 1.0);
        let mut c = Combat::default();
        c.spells.owe(npc, "shoutStart");
        c.send_pending(&mut animators);
        assert!(step(&mut animators, 0.5), "it inhales");
        c.spells.owe(npc, "shoutStop");
        c.send_pending(&mut animators);
        assert!(!step(&mut animators, 2.0), "a later stop");
        // Started and stopped before its graph updated.
        c.spells.owe(npc, "shoutStart");
        c.spells.owe(npc, "shoutStop");
        c.send_pending(&mut animators);
        assert!(!step(&mut animators, 3.0), "it stays in the inhale");
    }

    #[test]
    fn the_players_owed_events_are_taken_apart_in_order() {
        let (player, npc) = (GlobalFormId(0x14), GlobalFormId(0x1234));
        let mut c = Combat::default();
        c.spells.owe(player, "shoutStart");
        c.spells.owe(npc, "shoutStart");
        c.spells.owe(player, "shoutRelease");
        assert_eq!(c.take_owed_events(player), ["shoutStart", "shoutRelease"]);
        assert!(c.take_owed_events(player).is_empty());
        assert_eq!(c.spells.shout_events, [(npc, "shoutStart")]);
    }

    #[test]
    fn only_a_mortal_blow_can_kill() {
        assert!(may_be_killed(false, false, false));
        assert!(
            may_be_killed(false, true, true),
            "the player kills the protected"
        );
        assert!(!may_be_killed(false, true, false), "an NPC does not");
        assert!(
            !may_be_killed(true, false, true),
            "nobody kills the essential"
        );
        assert!(!may_be_killed(true, true, true));
    }

    #[test]
    fn weapon_damage_follows_skill_and_power() {
        // An iron sword (7) at One-handed 20: 7 × 1.1.
        let pc = PLAYER_DAMAGE_SKILL;
        assert!((weapon_damage(7.0, 20.0, false, pc) - 7.7).abs() < 1e-5);
        assert!((weapon_damage(7.0, 20.0, true, pc) - 15.4).abs() < 1e-5);
        assert_eq!(weapon_damage(4.0, 0.0, false, pc), 4.0);
        // Anybody else: 1 + skill / 50.
        assert!((weapon_damage(7.0, 50.0, false, DAMAGE_SKILL) - 14.0).abs() < 1e-5);
        assert_eq!(weapon_damage(4.0, 0.0, false, DAMAGE_SKILL), 4.0);
        // A skill drained far below zero or a mod's odd ends never heal.
        assert_eq!(weapon_damage(4.0, -100.0, false, DAMAGE_SKILL), 0.0);
        assert_eq!(skill_damage(f32::NAN, DAMAGE_SKILL), 0.0);
        assert_eq!(skill_damage(100.0, (1.0, f32::MAX)), 1e6);
    }

    #[test]
    fn armor_rates_by_skill_and_caps_at_eighty_percent() {
        // Iron helmet 15 (×100 in the record) at Heavy Armor 20: 15 × 1.3.
        assert_eq!(npc_armor_rating(1500, 20.0), 20.0);
        assert_eq!(npc_armor_rating(1000, 0.0), 10.0);
        // 100 rating and 4 pieces: 12% + 12%.
        assert!((armor_reduction(100.0, 4) - 0.24).abs() < 1e-6);
        assert_eq!(armor_reduction(1000.0, 5), 0.8);
        let worn = [
            WornArmor {
                rating: 2500,
                armor_type: 1,
                slots: 4,
                weight: 0.0,
                form: None,
            },
            WornArmor {
                rating: 0,
                armor_type: CLOTHING,
                slots: 8,
                weight: 0.0,
                form: None,
            },
        ];
        // Clothing counts for nothing: 25 × 1.0 at skill 0, one piece.
        assert!((worn_reduction(&worn, 0.0, 0.0) - (25.0 * 0.12 + 3.0) / 100.0).abs() < 1e-6);
    }

    #[test]
    fn weapon_blocks_take_off_a_share_set_by_the_game_settings() {
        let b = BlockSettings::default();
        // Vanilla: 30 + 0.2 × 10 × (1 + 20 × 2.0 / 100) = 32.8%.
        assert!((weapon_block(&b, 10.0, 20.0, false) - 0.328).abs() < 1e-5);
        assert!((weapon_block(&b, 10.0, 20.0, true) - 0.328 * 0.66).abs() < 1e-5);
        // Capped at `fBlockMax`.
        assert_eq!(weapon_block(&b, 1000.0, 100.0, false), 0.7);
        let custom = BlockSettings {
            base: 0.5,
            scaling: 0.0,
            max: 0.6,
            ..b
        };
        assert_eq!(weapon_block(&custom, 10.0, 20.0, false), 0.5);
        assert_eq!(
            weapon_block(
                &BlockSettings {
                    base: 0.9,
                    ..custom
                },
                0.0,
                0.0,
                false
            ),
            0.6
        );
    }

    #[test]
    fn aggression_picks_whom_an_actor_attacks_on_sight() {
        use sky_records::social::{
            REACTION_ALLY, REACTION_ENEMY, REACTION_FRIEND, REACTION_NEUTRAL,
        };
        let all = [
            REACTION_NEUTRAL,
            REACTION_ENEMY,
            REACTION_ALLY,
            REACTION_FRIEND,
        ];
        let attacked = |aggression| {
            all.into_iter()
                .filter(|&r| attacks_on_sight(aggression, r))
                .collect::<Vec<_>>()
        };
        // Unaggressive: nobody.
        assert!(attacked(0.0).is_empty());
        // Aggressive: enemies.
        assert_eq!(attacked(1.0), [REACTION_ENEMY]);
        // Very aggressive (vanilla bandits): enemies and neutrals.
        assert_eq!(attacked(2.0), [REACTION_NEUTRAL, REACTION_ENEMY]);
        // Frenzied: anyone, friends and allies too.
        assert_eq!(attacked(3.0).len(), 4);
    }

    #[test]
    fn assistance_picks_whom_an_actor_helps() {
        use sky_records::social::{
            REACTION_ALLY, REACTION_ENEMY, REACTION_FRIEND, REACTION_NEUTRAL,
        };
        // Helps nobody.
        assert!(!helps(0.0, REACTION_ALLY));
        // Helps allies.
        assert!(helps(1.0, REACTION_ALLY));
        assert!(!helps(1.0, REACTION_FRIEND));
        // Helps friends and allies.
        assert!(helps(2.0, REACTION_FRIEND));
        assert!(helps(2.0, REACTION_ALLY));
        assert!(!helps(2.0, REACTION_NEUTRAL));
        assert!(!helps(2.0, REACTION_ENEMY));
    }

    #[test]
    fn a_swing_s_arc_ends_with_the_next_swing_and_with_a_load() {
        let arc = attacks::AttackArc::of(&sky_world::actors::RaceAttack {
            attack_angle: 180.0,
            strike_angle: 65.0,
            ..Default::default()
        });
        let mut f = Fighter::new(0.0);
        f.attack_arc = Some((arc, 1.0));
        f.attack(Phase::Bashing { hit: false }, 0.0, false);
        assert!(f.attack_arc.is_none());
        let mut combat = Combat::default();
        let id = GlobalFormId::new(0, 0x14d);
        f.attack_arc = Some((arc, 1.0));
        f.phase = Phase::Attacking {
            power: false,
            hit: false,
            swing: Swing::Right,
        };
        combat.fighters.insert(id, f);
        assert!(combat.swing_turns(id));
        combat.loaded();
        assert!(!combat.swing_turns(id));
    }

    #[test]
    fn a_stagger_breaks_a_block() {
        let mut f = Fighter::new(0.0);
        f.enter(Phase::Blocking);
        f.stagger();
        assert_eq!(f.phase, Phase::Staggered);
        assert!(f.stagger_owed && f.block_stop_owed);
        let mut f = Fighter::new(0.0);
        f.enter(Phase::Ready);
        f.stagger();
        assert!(f.stagger_owed && !f.block_stop_owed);
        // Nor does a flight leave a guard up (#696, entry 7).
        f.enter(Phase::Blocking);
        f.enter(Phase::Fleeing);
        assert!(f.block_stop_owed);
    }

    #[test]
    fn without_a_target_a_fighter_stands_down() {
        for phase in [Phase::Blocking, Phase::Staggered, Phase::Fleeing] {
            let mut f = Fighter::new(0.0);
            f.drawn = true;
            f.enter(phase);
            let block_stop = f.stand_down();
            assert_eq!(f.phase, Phase::Ready, "{phase:?}");
            assert_eq!(block_stop, phase == Phase::Blocking, "{phase:?}");
        }
        // A fighter whose weapon is away stays calm; one mid-draw or
        // mid-swing finishes first.
        for phase in [Phase::Calm, Phase::Drawing, Phase::Sheathing] {
            let mut f = Fighter::new(0.0);
            f.enter(phase);
            assert!(!f.stand_down());
            assert_eq!(f.phase, phase);
        }
    }

    #[test]
    fn power_attacks_cost_by_weight() {
        assert_eq!(power_attack_cost(9.0), 58.0);
    }

    #[test]
    fn the_cowardly_flee_at_once_and_the_foolhardy_never() {
        assert!(flee_below(0.0) > 1.0);
        assert!(flee_below(1.0) > flee_below(2.0));
        assert_eq!(flee_below(4.0), 0.0);
    }

    #[test]
    fn swings_reach_what_is_close_and_in_front() {
        let o = Vec3::ZERO;
        assert!(in_reach(o, 0.0, Vec3::new(100.0, 0.0, 0.0), 150.0));
        assert!(
            !in_reach(o, 0.0, Vec3::new(200.0, 0.0, 0.0), 150.0),
            "too far"
        );
        assert!(
            !in_reach(o, 0.0, Vec3::new(-100.0, 0.0, 0.0), 150.0),
            "behind"
        );
        assert!(
            !in_reach(o, 0.0, Vec3::new(0.0, 100.0, 0.0), 150.0),
            "aside"
        );
        assert!(in_reach(o, 1.5, Vec3::new(0.0, 100.0, 0.0), 150.0));
        assert!(
            !in_reach(o, 0.0, Vec3::new(100.0, 0.0, 400.0), 150.0),
            "a floor up"
        );
    }

    #[test]
    fn angles_wrap() {
        assert!((angle_between(3.0, -3.0) - (std::f32::consts::TAU - 6.0)).abs() < 1e-5);
        assert!((angle_between(0.0, 1.0) - 1.0).abs() < 1e-6);
    }
}

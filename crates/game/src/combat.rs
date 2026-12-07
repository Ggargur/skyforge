//! Melee combat: who fights whom, the swings, the hits and the damage.
//!
//! The formulas follow UESP (Skyrim:Combat, Armor, Block, One-handed):
//!
//! - Weapon damage: `base × (1 + skill / 200)`, ×2 for a power attack
//!   (single weapon); fists use the `UnarmedDamage` actor value (the
//!   race's) the same way. Smithing, perks and difficulty are left out
//!   (difficulty is 1.0 at Adept, and only hits involving the player use
//!   it).
//! - Armor: each worn piece rates `CEILING[base × (1 + 1.5 × skill / 100)]`
//!   for NPCs (`0.4` for the player); the damage reduction is
//!   `rating × 0.12% + 3%` per non-clothing piece, capped at 80%.
//! - Blocking with a weapon takes off `fBlockWeaponBase` plus
//!   `fBlockWeaponScaling` percent per point of the blocking weapon's base
//!   damage × `(1 + Block × fBlockSkillMult / 100)`, ×
//!   `fBlockPowerAttackMult` against a power attack, at most `fBlockMax`
//!   (vanilla: 30% + 0.2%, ×2.0, ×0.66, 70%; [`BlockSettings`]).
//! - A power attack costs `40 + 2 × weight` stamina; without stamina it is
//!   a normal attack.
//!
//! A swing hits on its clip's `HitFrame` (or after [`SWING_HIT`] without a
//! graph): the target must be within the weapon's reach (`WEAP` reach ×
//! `fCombatDistance` × the attacker's scale, plus the target's radius) and
//! inside [`HIT_CONE`] of the attacker's facing.
//!
//! The brain ([`Combat::think`]): an actor fights the nearest one within
//! [`DETECT_RADIUS`] its `Aggression` attacks on sight (CK: aggressive,
//! enemies; very aggressive, enemies and neutrals; frenzied, anyone but
//! allies and friends: [`attacks_on_sight`]), else joins the fight of the
//! nearest one its `Assistance` helps ([`helps`]); anyone hit fights
//! back. Without a target a block, stagger or flight ends. The runtime's
//! combat targets are the record of who fights whom: one changed from
//! outside the brain (a loaded save) is taken over, and an actor that
//! stops running leaves combat. It draws its weapon (the
//! vanilla graph's `WeapEquip`), runs within reach, faces, swings, now and
//! then blocks or power attacks, and flees once its health falls below
//! what its `Confidence` stands ([`flee_below`]). Death goes through the
//! runtime's `Kill` path; essential and protected actors bleed out.
//!
//! TODO(unverified): the detection radius, the hit cone, the flee
//! thresholds, the attack and block rhythm, and the stagger rule (a power
//! attack, or one breaking a block, staggers) are not documented.

use std::collections::HashMap;
use std::time::Instant;

use glam::{Vec2, Vec3};
use sky_ai::{Ai, Order, Rng};
use sky_loadorder::GlobalFormId;
use sky_physics::Gait;
use sky_runtime::Runtime;
use sky_runtime::actor_values::{Hit, HitOutcome, NAMES};
use sky_world::World;
use sky_world::actors::{EquippedWeapon, WornArmor};

use crate::animation::Animator;

/// `fCombatDistance` when the load order has none: units per point of
/// `WEAP` reach.
pub const DEFAULT_COMBAT_DISTANCE: f32 = 141.0;
/// Half the angle in front of an attacker a swing reaches (radians).
pub const HIT_CONE: f32 = 0.6;
/// How far an aggressive actor notices enemies.
pub const DETECT_RADIUS: f32 = 2048.0;
/// Past this a target is lost.
pub const LOSE_RADIUS: f32 = 4096.0;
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
pub const POWER_CHANCE: f32 = 0.25;
pub const BLOCK_CHANCE: f32 = 0.3;
/// Seconds a block is held.
pub const BLOCK_TIME: f32 = 1.2;
/// Seconds a stagger stuns.
pub const STAGGER_TIME: f32 = 1.2;
/// Seconds of peace before the weapon goes back.
pub const CALM_TIME: f32 = 4.0;
/// How far a fleeing actor runs.
pub const FLEE_DISTANCE: f32 = 1500.0;
/// The player's radius for reach.
pub const PLAYER_RADIUS: f32 = 24.0;
/// `BOD2` armor type of clothing.
const CLOTHING: u32 = 2;
use sky_records::social::{REACTION_ALLY, REACTION_ENEMY, REACTION_FRIEND, REACTION_NEUTRAL};
/// The `Block` actor value.
const BLOCK: &str = "block";

/// Weapon damage before armor: `base × (1 + skill / 200)`, doubled for a
/// power attack.
pub fn weapon_damage(base: f32, skill: f32, power: bool) -> f32 {
    base * (1.0 + skill / 200.0) * if power { 2.0 } else { 1.0 }
}

/// An NPC's rating of one armor piece (`DNAM` rating ×100, its skill).
pub fn npc_armor_rating(rating_x100: i32, skill: f32) -> f32 {
    (rating_x100.max(0) as f32 / 100.0 * (1.0 + 1.5 * skill / 100.0)).ceil()
}

/// Fraction of physical damage the armor takes off: `rating × 0.12% + 3%`
/// per piece that is not clothing, at most 80%.
pub fn armor_reduction(rating: f32, pieces: usize) -> f32 {
    ((rating * 0.12 + 3.0 * pieces as f32) / 100.0).clamp(0.0, 0.8)
}

/// What an NPC's worn armor takes off, with its light and heavy armor
/// skills.
pub fn worn_reduction(armor: &[WornArmor], light: f32, heavy: f32) -> f32 {
    let mut rating = 0.0;
    let mut pieces = 0;
    for a in armor {
        if a.armor_type == CLOTHING {
            continue;
        }
        let skill = if a.armor_type == 1 { heavy } else { light };
        rating += npc_armor_rating(a.rating, skill);
        pieces += 1;
    }
    armor_reduction(rating, pieces)
}

/// The game settings of a weapon block (`GMST`; the vanilla values by
/// default).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockSettings {
    /// `fBlockWeaponBase`: the share any block takes off.
    pub base: f32,
    /// `fBlockWeaponScaling`: percent more per point of the blocking
    /// weapon's damage.
    pub scaling: f32,
    /// `fBlockSkillMult`: how much Block raises that.
    pub skill_mult: f32,
    /// `fBlockPowerAttackMult`: against a power attack.
    pub power_mult: f32,
    /// `fBlockMax`.
    pub max: f32,
}

impl Default for BlockSettings {
    fn default() -> Self {
        BlockSettings {
            base: 0.3,
            scaling: 0.2,
            skill_mult: 2.0,
            power_mult: 0.66,
            max: 0.7,
        }
    }
}

/// Fraction a weapon block takes off a hit: `fBlockWeaponBase` plus
/// `fBlockWeaponScaling` percent per point of the blocking weapon's
/// `base` damage, raised by Block (`1 + skill × fBlockSkillMult / 100`),
/// × `fBlockPowerAttackMult` against a power attack, at most `fBlockMax`.
/// TODO(unverified): the scaling taken as percent per point.
pub fn weapon_block(s: &BlockSettings, base: f32, block_skill: f32, power: bool) -> f32 {
    let share = s.base + s.scaling * base * (1.0 + block_skill * s.skill_mult / 100.0) / 100.0;
    (share * if power { s.power_mult } else { 1.0 }).clamp(0.0, s.max.max(0.0))
}

/// Whether an actor of `aggression` attacks on sight one it regards with
/// `reaction` (CK: 1 aggressive, enemies; 2 very aggressive, enemies and
/// neutrals; 3 frenzied, anyone; here anyone but allies and friends).
pub fn attacks_on_sight(aggression: f32, reaction: u32) -> bool {
    match aggression as i32 {
        i32::MIN..=0 => false,
        1 => reaction == REACTION_ENEMY,
        2 => matches!(reaction, REACTION_ENEMY | REACTION_NEUTRAL),
        _ => !matches!(reaction, REACTION_ALLY | REACTION_FRIEND),
    }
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
/// foolhardy) flees. TODO(unverified).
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
    let d = (to - from).truncate();
    if d.length() > reach || (to.z - from.z).abs() > 160.0 {
        return false;
    }
    if d.length() < 1.0 {
        return true;
    }
    angle_between(yaw, d.y.atan2(d.x)).abs() <= HIT_CONE
}

/// `b - a` wrapped into `-π..=π`.
fn angle_between(a: f32, b: f32) -> f32 {
    let d = (b - a).rem_euclid(std::f32::consts::TAU);
    if d > std::f32::consts::PI {
        d - std::f32::consts::TAU
    } else {
        d
    }
}

/// What an actor fights with and wears.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Gear {
    pub weapon: Option<EquippedWeapon>,
    pub armor: Vec<WornArmor>,
}

impl Gear {
    /// The `WEAP` animation type the graph plays (0: fists).
    fn hand_type(&self) -> u8 {
        self.weapon.as_ref().map_or(0, |w| w.info.animation_type)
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
    },
    Blocking,
    Staggered,
    Fleeing,
    Down,
    Sheathing,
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
    /// Seconds without a target.
    calm: f32,
    /// A stagger to send its graph ([`Combat::send_pending`]).
    stagger_owed: bool,
    /// A block to end in its graph (a stagger broke it).
    block_stop_owed: bool,
    /// The runtime's combat target as last seen or set: a runtime that
    /// says otherwise was changed from outside (a loaded save).
    synced: Option<GlobalFormId>,
}

impl Fighter {
    fn new(look_in: f32) -> Fighter {
        Fighter {
            target: None,
            phase: Phase::Calm,
            drawn: false,
            timer: 0.0,
            pause: 0.5,
            look_in,
            calm: 0.0,
            stagger_owed: false,
            block_stop_owed: false,
            synced: None,
        }
    }

    fn enter(&mut self, phase: Phase) {
        self.phase = phase;
        self.timer = 0.0;
    }

    /// Staggered by a hit: a block it held ends.
    fn stagger(&mut self) {
        self.block_stop_owed |= self.phase == Phase::Blocking;
        self.enter(Phase::Staggered);
        self.stagger_owed = true;
    }

    /// With nothing to fight: a block, stagger or flight ends (the weapon
    /// stays drawn until it is put away). Returns whether the graph owes a
    /// `blockStop`.
    fn stand_down(&mut self) -> bool {
        let block = match self.phase {
            Phase::Blocking => true,
            Phase::Staggered | Phase::Fleeing => false,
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

/// A hit that landed, for reports and tests.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Blow {
    pub attacker: GlobalFormId,
    pub target: GlobalFormId,
    /// Before armor and blocking.
    pub raw: f32,
    pub damage: f32,
    pub power: bool,
    pub blocked: bool,
    pub outcome: HitOutcome,
}

/// Tuning read from the load order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CombatConfig {
    /// `fCombatDistance`.
    pub combat_distance: f32,
    pub block: BlockSettings,
}

impl Default for CombatConfig {
    fn default() -> Self {
        CombatConfig {
            combat_distance: DEFAULT_COMBAT_DISTANCE,
            block: BlockSettings::default(),
        }
    }
}

impl CombatConfig {
    pub fn from_world(world: &World<'_>) -> CombatConfig {
        let d = CombatConfig::default();
        let v = sky_world::settings::float_settings(
            world,
            &[
                "fCombatDistance",
                "fBlockWeaponBase",
                "fBlockWeaponScaling",
                "fBlockSkillMult",
                "fBlockPowerAttackMult",
                "fBlockMax",
            ],
        );
        let or = |i: usize, x: f32| v[i].filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(x);
        CombatConfig {
            combat_distance: v[0].filter(|d| *d > 0.0).unwrap_or(d.combat_distance),
            block: BlockSettings {
                base: or(1, d.block.base),
                scaling: or(2, d.block.scaling),
                skill_mult: or(3, d.block.skill_mult),
                power_mult: or(4, d.block.power_mult),
                max: or(5, d.block.max),
            },
        }
    }
}

/// Where someone stands, for the brain.
#[derive(Debug, Clone, Copy)]
struct Spot {
    feet: Vec3,
    yaw: f32,
    radius: f32,
    scale: f32,
}

/// The fights of the running actors. See the module docs.
#[derive(Debug)]
pub struct Combat {
    pub config: CombatConfig,
    gear: HashMap<GlobalFormId, Gear>,
    fighters: HashMap<GlobalFormId, Fighter>,
    /// Weapons drawn or put away since the last take: (actor, drawn).
    weapon_changes: Vec<(GlobalFormId, bool)>,
    blows: Vec<Blow>,
    /// Actors that stopped running: the runtime ends their combat on the
    /// next think.
    left: Vec<GlobalFormId>,
    rng: Rng,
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

impl Combat {
    pub fn new(config: CombatConfig) -> Combat {
        Combat {
            config,
            gear: HashMap::new(),
            fighters: HashMap::new(),
            weapon_changes: Vec::new(),
            blows: Vec::new(),
            left: Vec::new(),
            rng: Rng::new(0xc0ba7),
            last_time: std::time::Duration::ZERO,
        }
    }

    /// What `actor` fights with.
    pub fn set_gear(&mut self, actor: GlobalFormId, gear: Gear) {
        self.gear.insert(actor, gear);
    }

    pub fn gear(&self, actor: GlobalFormId) -> Option<&Gear> {
        self.gear.get(&actor)
    }

    /// Forgets an actor that stopped running; its combat in the runtime
    /// ends on the next [`Combat::think`] unless it runs again by then.
    pub fn forget(&mut self, actor: GlobalFormId) {
        self.gear.remove(&actor);
        self.fighters.remove(&actor);
        if self.left.len() < MAX_LEFT {
            self.left.push(actor);
        }
    }

    pub fn fighter(&self, actor: GlobalFormId) -> Option<&Fighter> {
        self.fighters.get(&actor)
    }

    /// Actors fighting now.
    pub fn fighting(&self) -> usize {
        self.fighters
            .values()
            .filter(|f| f.target.is_some())
            .count()
    }

    /// Weapons drawn (true) or sheathed since the last call, for the
    /// renderer.
    pub fn take_weapon_changes(&mut self) -> Vec<(GlobalFormId, bool)> {
        std::mem::take(&mut self.weapon_changes)
    }

    /// Hits landed since the last call.
    pub fn take_blows(&mut self) -> Vec<Blow> {
        std::mem::take(&mut self.blows)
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
                scale: 1.0,
            });
        }
        Self::spot(ai, scales, id)
    }

    fn reach(&self, rt: &Runtime, actor: GlobalFormId, scale: f32) -> f32 {
        reach_of(&self.gear, &self.config, rt, actor, scale)
    }

    /// Chooses what each running actor does this frame (before the AI
    /// moves them): targets, orders, and the graph events of draws,
    /// swings and blocks.
    #[allow(clippy::too_many_arguments)]
    pub fn think(
        &mut self,
        ai: &mut Ai,
        animators: &mut HashMap<GlobalFormId, Animator>,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        player: Vec3,
        dt: f32,
    ) {
        let t0 = Instant::now();
        let player_id = rt.player();
        rt.regenerate(dt);
        for (actor, target) in rt.take_combat_requests() {
            match target {
                Some(t) => self.start(actor, t),
                None => {
                    if let Some(f) = self.fighters.get_mut(&actor) {
                        f.target = None;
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
            if !running.contains(&id) && rt.combat_target(id).is_some() {
                rt.set_combat_target(id, None);
            }
        }
        // Who fought whom last frame, for those who help.
        let fights: Vec<(GlobalFormId, GlobalFormId)> = self
            .fighters
            .iter()
            .filter_map(|(&id, f)| f.target.map(|t| (id, t)))
            .collect();
        for &id in &ids {
            if rt.is_dead(id) || rt.is_disabled(id) {
                if let Some(f) = self.fighters.get_mut(&id) {
                    f.target = None;
                    f.synced = None;
                }
                continue;
            }
            let Some(me) = Self::spot(ai, scales, id) else {
                continue;
            };
            let look = self.rng.range(0.0, DETECT_EVERY);
            let fighter = self
                .fighters
                .entry(id)
                .or_insert_with(|| Fighter::new(look));
            fighter.timer += dt;
            fighter.pause -= dt;
            fighter.look_in -= dt;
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
            }
            // The target: kept while it can be fought, else looked for.
            if let Some(t) = fighter.target {
                let gone = rt.is_dead(t)
                    || rt.is_disabled(t)
                    || rt.is_bleeding_out(t)
                    || Self::spot_of(ai, scales, (player_id, player), t)
                        .is_none_or(|s| s.feet.distance(me.feet) > LOSE_RADIUS);
                if gone {
                    fighter.target = None;
                }
            }
            if fighter.target.is_none() && fighter.look_in <= 0.0 {
                fighter.look_in = DETECT_EVERY;
                fighter.target = Self::look_for_foe(
                    ai,
                    scales,
                    rt,
                    (player_id, player),
                    &ids,
                    &fights,
                    id,
                    me.feet,
                );
            }
            if in_runtime != fighter.target {
                rt.set_combat_target(id, fighter.target);
            }
            fighter.synced = fighter.target;
            let hand = self.gear.get(&id).map_or(0, Gear::hand_type);
            let mut anim = animators.get_mut(&id);
            let Some(target) = fighter.target else {
                // Peace: a block, stagger or flight ends; the weapon goes
                // back after a while.
                if fighter.stand_down()
                    && let Some(a) = anim.as_deref_mut()
                {
                    a.set_variable("iWantBlock", 0.0);
                    a.send_event("blockStop");
                }
                fighter.calm += dt;
                if ai.combat(id).is_some() {
                    ai.set_combat(id, None);
                }
                if fighter.drawn && fighter.calm > CALM_TIME && fighter.phase == Phase::Ready {
                    fighter.enter(Phase::Sheathing);
                    if let Some(a) = anim {
                        a.set_variable("bAttached", 0.0);
                        a.send_event("Unequip");
                    }
                }
                Self::finish_draw(fighter, id, &mut self.weapon_changes, None);
                continue;
            };
            fighter.calm = 0.0;
            let Some(foe) = Self::spot_of(ai, scales, (player_id, player), target) else {
                continue;
            };
            let to = foe.feet - me.feet;
            let facing = to.y.atan2(to.x);
            let health = rt.actor_value_percentage(id, "health").unwrap_or(1.0);
            let confidence = rt.actor_value(id, "confidence").unwrap_or(2.0);
            if health < flee_below(confidence) {
                if fighter.phase != Phase::Fleeing {
                    fighter.enter(Phase::Fleeing);
                }
                let away = (-to.truncate()).normalize_or(Vec2::X) * FLEE_DISTANCE;
                ai.set_combat(
                    id,
                    Some(Order::Go {
                        goal: me.feet + away.extend(0.0),
                        gait: Gait::Run,
                        tolerance: 128.0,
                    }),
                );
                continue;
            }
            match fighter.phase {
                Phase::Calm | Phase::Sheathing => {
                    fighter.enter(Phase::Drawing);
                    match anim {
                        Some(a) => {
                            a.set_variable("iRightHandType", f32::from(hand));
                            a.set_variable("iLeftHandType", 0.0);
                            a.set_variable("bAttached", 1.0);
                            a.set_variable("currentDefaultState", 10.0);
                            a.send_event("WeapEquip");
                        }
                        None => {
                            fighter.drawn = true;
                            self.weapon_changes.push((id, true));
                        }
                    }
                    ai.set_combat(id, Some(Order::Face(facing)));
                    continue;
                }
                Phase::Drawing => {
                    if fighter.timer > DRAW_MAX {
                        Self::finish_draw(fighter, id, &mut self.weapon_changes, Some(true));
                        fighter.enter(Phase::Ready);
                    }
                    ai.set_combat(id, Some(Order::Face(facing)));
                    continue;
                }
                Phase::Staggered => {
                    if fighter.timer > STAGGER_TIME {
                        fighter.enter(Phase::Ready);
                    }
                    ai.set_combat(id, Some(Order::Stand));
                    continue;
                }
                Phase::Attacking { .. } => {
                    ai.set_combat(id, Some(Order::Face(facing)));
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
                Phase::Ready | Phase::Down => {}
            }
            let reach = reach_of(&self.gear, &self.config, rt, id, me.scale) + foe.radius;
            let dist = to.truncate().length();
            if dist > reach * 0.9 {
                ai.set_combat(
                    id,
                    Some(Order::Go {
                        goal: foe.feet,
                        gait: Gait::Run,
                        tolerance: (reach * 0.6).max(32.0),
                    }),
                );
                continue;
            }
            ai.set_combat(id, Some(Order::Face(facing)));
            if fighter.pause > 0.0 || angle_between(me.yaw, facing).abs() > HIT_CONE * 0.8 {
                continue;
            }
            // The foe swinging at it: block now and then.
            let foe_swings = self
                .fighters
                .get(&target)
                .is_some_and(|f| matches!(f.phase, Phase::Attacking { hit: false, .. }));
            let Some(fighter) = self.fighters.get_mut(&id) else {
                continue;
            };
            if foe_swings && self.rng.range(0.0, 1.0) < BLOCK_CHANCE {
                fighter.enter(Phase::Blocking);
                if let Some(a) = animators.get_mut(&id) {
                    a.set_variable("iWantBlock", 1.0);
                    a.send_event("blockStart");
                }
                fighter.pause = self.rng.range(ATTACK_PAUSE.0, ATTACK_PAUSE.1);
                continue;
            }
            let weight = self
                .gear
                .get(&id)
                .and_then(|g| g.weapon.as_ref())
                .map_or(0.0, |w| w.info.weight);
            let stamina = rt.actor_value(id, "stamina").unwrap_or(0.0);
            let power = stamina >= 1.0 && self.rng.range(0.0, 1.0) < POWER_CHANCE;
            if power {
                rt.damage_actor_value(id, "stamina", power_attack_cost(weight));
            }
            fighter.enter(Phase::Attacking { power, hit: false });
            fighter.pause = self.rng.range(ATTACK_PAUSE.0, ATTACK_PAUSE.1);
            if let Some(a) = animators.get_mut(&id) {
                a.send_event(if power {
                    "attackPowerStartInPlace"
                } else {
                    "attackStart"
                });
            }
        }
        self.last_time = t0.elapsed();
    }

    /// Whom `id` (its feet at `at`) takes on: the nearest one within
    /// [`DETECT_RADIUS`] its `Aggression` attacks on sight
    /// ([`attacks_on_sight`]), or else the foe of the nearest one in
    /// `fights` its `Assistance` helps ([`helps`]).
    #[allow(clippy::too_many_arguments)]
    fn look_for_foe(
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &Runtime,
        player: (GlobalFormId, Vec3),
        ids: &[GlobalFormId],
        fights: &[(GlobalFormId, GlobalFormId)],
        id: GlobalFormId,
        at: Vec3,
    ) -> Option<GlobalFormId> {
        let fightable = |o: GlobalFormId| {
            o != id && !rt.is_dead(o) && !rt.is_disabled(o) && !rt.is_bleeding_out(o)
        };
        let near = |o: GlobalFormId| {
            Self::spot_of(ai, scales, player, o)
                .map(|s| s.feet.distance(at))
                .filter(|d| *d <= DETECT_RADIUS)
        };
        let aggression = rt.actor_value(id, "aggression").unwrap_or(0.0);
        if aggression >= 1.0 {
            let mut best: Option<(f32, GlobalFormId)> = None;
            for o in ids.iter().copied().chain(std::iter::once(player.0)) {
                if !fightable(o) {
                    continue;
                }
                let Some(d) = near(o) else {
                    continue;
                };
                if best.is_some_and(|(b, _)| b <= d) {
                    continue;
                }
                if attacks_on_sight(aggression, rt.actor_reaction(id, o)) {
                    best = Some((d, o));
                }
            }
            if best.is_some() {
                return best.map(|(_, o)| o);
            }
        }
        let assistance = rt.actor_value(id, "assistance").unwrap_or(0.0);
        if assistance < 1.0 {
            return None;
        }
        let mut best: Option<(f32, GlobalFormId)> = None;
        for &(friend, foe) in fights {
            if friend == id || foe == id || !fightable(foe) || rt.is_dead(friend) {
                continue;
            }
            let Some(d) = near(friend) else {
                continue;
            };
            if best.is_some_and(|(b, _)| b <= d) {
                continue;
            }
            // Never against its own allies and friends.
            if helps(assistance, rt.actor_reaction(id, friend))
                && !helps(2.0, rt.actor_reaction(id, foe))
            {
                best = Some((d, foe));
            }
        }
        best.map(|(_, foe)| foe)
    }

    /// The weapon in hand (`Some(true)`) or away once a draw or sheathe
    /// ends; `None`: by the phase's own clock.
    fn finish_draw(
        fighter: &mut Fighter,
        id: GlobalFormId,
        changes: &mut Vec<(GlobalFormId, bool)>,
        force: Option<bool>,
    ) {
        let want = match (force, fighter.phase) {
            (Some(w), _) => w,
            (None, Phase::Sheathing) if fighter.timer > DRAW_MAX => false,
            _ => return,
        };
        if fighter.drawn != want {
            fighter.drawn = want;
            changes.push((id, want));
        }
        if !want {
            fighter.enter(Phase::Calm);
        }
    }

    /// After the graphs advanced: draws and sheathes land, swings that
    /// reached their hit frame hit, swings that ended free the fighter.
    pub fn resolve(
        &mut self,
        ai: &Ai,
        animators: &HashMap<GlobalFormId, Animator>,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        player: Vec3,
    ) {
        let t0 = Instant::now();
        let player_id = rt.player();
        let ids: Vec<GlobalFormId> = self.fighters.keys().copied().collect();
        for id in ids {
            let anim = animators.get(&id);
            let Some(f) = self.fighters.get_mut(&id) else {
                continue;
            };
            if let Some(a) = anim {
                if a.raised("weaponDraw") && f.phase == Phase::Drawing {
                    Self::finish_draw(f, id, &mut self.weapon_changes, Some(true));
                    f.enter(Phase::Ready);
                }
                if a.raised("weaponSheathe") && f.phase == Phase::Sheathing {
                    Self::finish_draw(f, id, &mut self.weapon_changes, Some(false));
                }
            }
            let Phase::Attacking { power, hit } = f.phase else {
                continue;
            };
            let at_hit = match anim {
                Some(a) => a.raised("HitFrame") || f.timer > SWING_MAX * 0.5,
                None => f.timer >= SWING_HIT,
            };
            let over = match anim {
                Some(a) => a.raised("attackStop") || f.timer > SWING_MAX,
                None => f.timer >= SWING_HIT * 2.5,
            };
            if !hit && at_hit {
                f.phase = Phase::Attacking { power, hit: true };
                if let Some(target) = f.target {
                    self.strike(ai, scales, rt, (player_id, player), id, target, power);
                }
            }
            if over && let Some(f) = self.fighters.get_mut(&id) {
                f.enter(Phase::Ready);
            }
        }
        self.last_time += t0.elapsed();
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
        power: bool,
    ) -> Option<Blow> {
        let me = Self::spot(ai, scales, attacker)?;
        let foe = Self::spot_of(ai, scales, player, target)?;
        let reach = self.reach(rt, attacker, me.scale) + foe.radius;
        if !in_reach(me.feet, me.yaw, foe.feet, reach) {
            return None;
        }
        let blocking = self.blocks(ai, scales, target, me.feet);
        self.land(rt, attacker, me.feet, target, power, blocking)
    }

    /// Whether `target` blocks a swing from `from`: it holds a block and
    /// faces the swing.
    fn blocks(
        &self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        target: GlobalFormId,
        from: Vec3,
    ) -> bool {
        let Some(me) = Self::spot(ai, scales, target) else {
            return false;
        };
        let toward = (from - me.feet).truncate();
        self.fighters.get(&target).is_some_and(|f| {
            f.phase == Phase::Blocking
                && angle_between(me.yaw, toward.y.atan2(toward.x)).abs() <= HIT_CONE
        })
    }

    /// The player swings (fists, or `weapon`) facing `yaw` from `feet`:
    /// the nearest running actor in reach takes the hit, and fights back.
    pub fn player_attack(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        feet: Vec3,
        yaw: f32,
        power: bool,
    ) -> Option<Blow> {
        let player = rt.player();
        let reach = self.reach(rt, player, 1.0);
        let target = ai
            .actors()
            .iter()
            .filter(|a| !rt.is_dead(a.reference) && !rt.is_disabled(a.reference))
            .filter(|a| in_reach(feet, yaw, a.feet(), reach + a.capsule().radius))
            .min_by(|a, b| a.feet().distance(feet).total_cmp(&b.feet().distance(feet)))?
            .reference;
        let blocking = self.blocks(ai, scales, target, feet);
        self.land(rt, player, feet, target, power, blocking)
    }

    /// Damage, the hit, and what it does to the target's fight.
    fn land(
        &mut self,
        rt: &mut Runtime,
        attacker: GlobalFormId,
        from: Vec3,
        target: GlobalFormId,
        power: bool,
        blocking: bool,
    ) -> Option<Blow> {
        let weapon = self.gear.get(&attacker).and_then(|g| g.weapon.clone());
        let (base, skill) = match &weapon {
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
        let raw = weapon_damage(base, skill, power);
        let armor = match self.gear.get(&target) {
            Some(g) => worn_reduction(
                &g.armor,
                rt.actor_value(target, "lightarmor").unwrap_or(0.0),
                rt.actor_value(target, "heavyarmor").unwrap_or(0.0),
            ),
            None => 0.0,
        };
        let block = if blocking {
            // The blocking weapon's damage (fists: the blocker's unarmed
            // damage).
            let blocker = match self.gear.get(&target).and_then(|g| g.weapon.as_ref()) {
                Some(w) => f32::from(w.info.damage),
                None => rt.actor_value(target, "unarmeddamage").unwrap_or(0.0),
            };
            let skill = rt.actor_value(target, BLOCK).unwrap_or(0.0);
            weapon_block(&self.config.block, blocker, skill, power)
        } else {
            0.0
        };
        let damage = raw * (1.0 - armor) * (1.0 - block);
        let outcome = rt.hit(Hit {
            target,
            attacker: Some(attacker),
            source: weapon.as_ref().map(|w| w.form),
            damage,
            power,
            blocked: blocking,
        });
        // The target fights back, and a power attack staggers it.
        let player = rt.player();
        if target != player && matches!(outcome, HitOutcome::Damaged(_)) {
            let look = self.rng.range(0.0, DETECT_EVERY);
            let f = self
                .fighters
                .entry(target)
                .or_insert_with(|| Fighter::new(look));
            if f.target.is_none() {
                f.target = Some(attacker);
            }
            if power && !matches!(f.phase, Phase::Fleeing | Phase::Drawing) {
                f.stagger();
            }
        }
        let _ = from;
        let blow = Blow {
            attacker,
            target,
            raw,
            damage,
            power,
            blocked: blocking,
            outcome,
        };
        if self.blows.len() < MAX_BLOWS {
            self.blows.push(blow);
        }
        Some(blow)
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
            if std::mem::take(&mut f.stagger_owed) {
                a.send_event("staggerStart");
            }
        }
    }
}

/// Reach of `actor`'s weapon (or fists) in units, at its scale.
fn reach_of(
    gear: &HashMap<GlobalFormId, Gear>,
    config: &CombatConfig,
    rt: &Runtime,
    actor: GlobalFormId,
    scale: f32,
) -> f32 {
    let units = match gear.get(&actor).and_then(|g| g.weapon.as_ref()) {
        Some(w) => w.info.reach.max(0.1) * config.combat_distance,
        // The race's unarmed reach (`UnarmedReach`), in units.
        None => rt
            .actor_value(actor, "unarmedreach")
            .filter(|r| *r > 0.0)
            .unwrap_or(0.7 * config.combat_distance),
    };
    units * scale
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weapon_damage_follows_skill_and_power() {
        // An iron sword (7) at One-handed 20: 7 × 1.1.
        assert!((weapon_damage(7.0, 20.0, false) - 7.7).abs() < 1e-5);
        assert!((weapon_damage(7.0, 20.0, true) - 15.4).abs() < 1e-5);
        assert_eq!(weapon_damage(4.0, 0.0, false), 4.0);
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
            },
            WornArmor {
                rating: 0,
                armor_type: CLOTHING,
                slots: 8,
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
        use sky_records::social::{REACTION_ALLY, REACTION_FRIEND, REACTION_NEUTRAL};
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
        // Frenzied: anyone but allies and friends.
        assert_eq!(attacked(3.0), [REACTION_NEUTRAL, REACTION_ENEMY]);
    }

    #[test]
    fn assistance_picks_whom_an_actor_helps() {
        use sky_records::social::{REACTION_ALLY, REACTION_FRIEND, REACTION_NEUTRAL};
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

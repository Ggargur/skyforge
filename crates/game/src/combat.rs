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
//! - Blocking with a weapon takes off `30 + 0.2 × attacker's base damage ×
//!   (1 + Block × 1.5 / 100)` percent, ×0.66 against a power attack,
//!   capped at 85%.
//! - A power attack costs `40 + 2 × weight` stamina; without stamina it is
//!   a normal attack.
//!
//! A swing hits on its clip's `HitFrame` (or after [`SWING_HIT`] without a
//! graph): the target must be within the weapon's reach (`WEAP` reach ×
//! `fCombatDistance` × the attacker's scale, plus the target's radius) and
//! inside [`HIT_CONE`] of the attacker's facing.
//!
//! The brain ([`Combat::think`]): an aggressive actor (`Aggression` ≥ 1)
//! fights the nearest enemy (by faction reaction) within
//! [`DETECT_RADIUS`]; anyone hit fights back. It draws its weapon (the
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
/// `GetCombatState`-style reaction code of enemies.
const REACTION_ENEMY: u32 = 1;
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

/// Fraction a weapon block takes off a hit by a weapon of `base` damage.
pub fn weapon_block(base: f32, block_skill: f32, power: bool) -> f32 {
    let pct =
        (30.0 + 0.2 * base * (1.0 + block_skill * 1.5 / 100.0)) * if power { 0.66 } else { 1.0 };
    (pct / 100.0).clamp(0.0, 0.85)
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
        }
    }

    fn enter(&mut self, phase: Phase) {
        self.phase = phase;
        self.timer = 0.0;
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
}

impl Default for CombatConfig {
    fn default() -> Self {
        CombatConfig {
            combat_distance: DEFAULT_COMBAT_DISTANCE,
        }
    }
}

impl CombatConfig {
    pub fn from_world(world: &World<'_>) -> CombatConfig {
        CombatConfig {
            combat_distance: crate::physics::game_setting_f32(world, "fCombatDistance")
                .filter(|d| *d > 0.0)
                .unwrap_or(DEFAULT_COMBAT_DISTANCE),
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
    rng: Rng,
    /// Time the last think and resolve took.
    pub last_time: std::time::Duration,
}

impl Default for Combat {
    fn default() -> Self {
        Combat::new(CombatConfig::default())
    }
}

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

    /// Forgets an actor that stopped running.
    pub fn forget(&mut self, actor: GlobalFormId) {
        self.gear.remove(&actor);
        self.fighters.remove(&actor);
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
        // Fighters that stopped running are dropped.
        if self.fighters.len() > ids.len() {
            let running: std::collections::HashSet<GlobalFormId> = ids.iter().copied().collect();
            self.fighters.retain(|id, _| running.contains(id));
        }
        for &id in &ids {
            if rt.is_dead(id) || rt.is_disabled(id) {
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
            // Down: nothing until it gets up.
            if rt.is_bleeding_out(id) {
                if fighter.phase != Phase::Down {
                    fighter.enter(Phase::Down);
                    fighter.target = None;
                    if let Some(a) = animators.get_mut(&id) {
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
                if rt.actor_value(id, "aggression").unwrap_or(0.0) >= 1.0 {
                    let mut best: Option<(f32, GlobalFormId)> = None;
                    let others = ids.iter().copied().chain(std::iter::once(player_id));
                    for o in others {
                        if o == id || rt.is_dead(o) || rt.is_disabled(o) || rt.is_bleeding_out(o) {
                            continue;
                        }
                        let Some(s) = Self::spot_of(ai, scales, (player_id, player), o) else {
                            continue;
                        };
                        let d = s.feet.distance(me.feet);
                        if d > DETECT_RADIUS || best.is_some_and(|(b, _)| b <= d) {
                            continue;
                        }
                        if rt.actor_reaction(id, o) == REACTION_ENEMY {
                            best = Some((d, o));
                        }
                    }
                    fighter.target = best.map(|(_, o)| o);
                }
            }
            if rt.combat_target(id) != fighter.target {
                rt.set_combat_target(id, fighter.target);
            }
            let hand = self.gear.get(&id).map_or(0, Gear::hand_type);
            let anim = animators.get_mut(&id);
            let Some(target) = fighter.target else {
                // Peace: the weapon goes back after a while.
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
            if health < flee_below(confidence) || fighter.phase == Phase::Fleeing {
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
                Phase::Ready | Phase::Fleeing | Phase::Down => {}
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
            let fighter = self.fighters.get_mut(&id).expect("inserted above");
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
        let toward_attacker = (me.feet - foe.feet).truncate();
        let blocking = self.fighters.get(&target).is_some_and(|f| {
            f.phase == Phase::Blocking
                && angle_between(
                    f_yaw(ai, target, foe.yaw),
                    toward_attacker.y.atan2(toward_attacker.x),
                )
                .abs()
                    <= HIT_CONE
        });
        self.land(rt, attacker, me.feet, target, power, blocking)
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
        let _ = scales;
        let blocking = self
            .fighters
            .get(&target)
            .is_some_and(|f| f.phase == Phase::Blocking);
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
            weapon_block(base, rt.actor_value(target, BLOCK).unwrap_or(0.0), power)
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
                f.enter(Phase::Staggered);
                f.stagger_owed = true;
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
            if std::mem::take(&mut f.stagger_owed)
                && let Some(a) = animators.get_mut(id)
            {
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
        // TODO(unverified): the race's unarmed reach is taken as units.
        None => rt
            .actor_value(actor, "unarmedreach")
            .filter(|r| *r > 0.0)
            .unwrap_or(0.7 * config.combat_distance),
    };
    units * scale
}

/// The yaw of a running actor (`fallback` for the player).
fn f_yaw(ai: &Ai, id: GlobalFormId, fallback: f32) -> f32 {
    ai.actor(id).map_or(fallback, sky_ai::AiActor::yaw)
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
    fn weapon_blocks_take_off_a_share_capped_at_85_percent() {
        // 30 + 0.2 × 10 × (1 + 0.3) = 32.6%.
        assert!((weapon_block(10.0, 20.0, false) - 0.326).abs() < 1e-5);
        assert!((weapon_block(10.0, 20.0, true) - 0.326 * 0.66).abs() < 1e-5);
        assert_eq!(weapon_block(1000.0, 100.0, false), 0.85);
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

//! Actor values (health, magicka, stamina, skills, AI attributes and the
//! rest) and combat state, per actor, as plain data.
//!
//! # Model (CK wiki `Actor.psc` docs, UESP)
//!
//! An actor value has a **base**, a **permanent** modifier
//! (`ModActorValue`, `ForceActorValue`), a **temporary** modifier (magic
//! effects; nothing sets it yet) and a **damage** modifier, never above 0
//! (`DamageActorValue`, `RestoreActorValue`, hits). The current value
//! (`GetActorValue`) is their sum; the maximum is the sum without the
//! damage, and `GetActorValuePercentage` is current over maximum.
//!
//! Values are made on first use: an NPC's from its records
//! ([`sky_world::actor_stats::base_stats`]: race, class, level, `DNAM`,
//! `AIDT`), the player's from its base with health, magicka and stamina
//! 100 (UESP "Skyrim:Attributes"). Names are case-insensitive; a name
//! nobody set reads its default ([`default_value`]), 0 for most.
//!
//! # Health and death
//!
//! Damage that takes health to 0 or below kills the actor through the
//! same path as `Kill` ([`Runtime::kill`](crate::Runtime::kill)): an essential actor, or a
//! protected one hit by anyone but the player, does not die but bleeds
//! out instead (health held at 0). Down, it gets back `fBleedoutRecover`
//! of its maximum health a second (or its own rate when faster) and gets
//! up at its class's `Bleedout Default` share of it, `fBleedoutDefault`
//! when the class gives none. TODO(unverified): how those settings
//! combine (and the `ACBS` bleedout override, unused) is inferred from
//! their names and values.
//!
//! # Regeneration (UESP "Skyrim:Health", "Skyrim:Stamina",
//! "Skyrim:Magicka")
//!
//! Per second: maximum × `HealRate` % × `HealRateMult` %; stamina and
//! magicka alike with their rates. In combat an NPC's health regenerates
//! × `fCombatHealthRegenRateMult` (0 in vanilla: not at all) and the
//! player's × its `CombatHealthRegenMult` actor value (0.7); stamina and
//! magicka × `fCombatStaminaRegenRateMult` and
//! `fCombatMagickaRegenRateMult` (UESP's 5% → 1.75% and 3% → 0.99%). The
//! settings are read from the load order ([`AvSettings`]). Dead actors do
//! not regenerate. An essential actor that is up and out of combat
//! regenerates health `fEssentialNonCombatHealRateBonus` (5) times as
//! fast, and only gets up from bleedout with `fEssentialHealthPercentReGain`
//! (0.3) of its health back ([`crate::bleedout`]; TODO(unverified): the
//! settings' roles are read from their names).
//!
//! # Stamina spent ([`Runtime::spend_stamina`](crate::Runtime::spend_stamina))
//!
//! Any action goes ahead with a point of stamina left and takes what
//! there is. What it lacks becomes a pause: the seconds the missing
//! stamina would take to come back, at most `fStaminaRegenDelayMax` (5);
//! stamina restored by an amount ends it (UESP "Skyrim:Stamina").
//! Emptied, it waits `fDamagedStaminaRegenDelay` (0.5) at least:
//! TODO(unverified), that setting's role is read from its name, as
//! magicka's. Sprinting costs `fSprintStaminaDrainMult` ×
//! (`fSprintStaminaWeightBase` + worn weight ×
//! `fSprintStaminaWeightMult`) a second (CK wiki "Category:Settings";
//! UESP "Skyrim:Stamina": 7 a second, 2% more a unit of weight), and
//! nothing regenerates meanwhile. A blocked blow costs
//! `fStaminaBlockBase` + `fStaminaBlockDmgMult` × the incoming damage
//! (the same CK page).

use std::collections::{BTreeMap, HashMap};

use sky_loadorder::GlobalFormId;
use sky_world::actor_stats::{BaseStats, FIRST_SKILL_AV};

use crate::fall::FallRule;
use crate::state::{Command, State};

/// Names of the actor values by index (the CK's actor value list, as
/// Papyrus names them), lowercase. Index 6 to 23 are the skills.
pub const NAMES: [&str; 45] = [
    "aggression",
    "confidence",
    "energy",
    "morality",
    "mood",
    "assistance",
    "onehanded",
    "twohanded",
    "marksman",
    "block",
    "smithing",
    "heavyarmor",
    "lightarmor",
    "pickpocket",
    "lockpicking",
    "sneak",
    "alchemy",
    "speechcraft",
    "alteration",
    "conjuration",
    "destruction",
    "illusion",
    "restoration",
    "enchanting",
    "health",
    "magicka",
    "stamina",
    "healrate",
    "magickarate",
    "staminarate",
    "speedmult",
    "inventoryweight",
    "carryweight",
    "critchance",
    "meleedamage",
    "unarmeddamage",
    "mass",
    "voicepoints",
    "voicerate",
    "damageresist",
    "poisonresist",
    "fireresist",
    "electricresist",
    "frostresist",
    "magicresist",
];

pub const HEALTH: &str = "health";
pub const MAGICKA: &str = "magicka";
pub const STAMINA: &str = "stamina";
/// The longest pause stamina takes, whatever the settings or a save say.
pub const MAX_STAMINA_WAIT: f32 = 60.0;
/// How long a frame of sprinting holds stamina's regeneration.
const SPRINT_HOLD: f32 = 0.1;
/// The player's health regeneration multiplier in combat (UESP:
/// `CombatHealthRegenMult` 0.7).
pub const COMBAT_HEALTH_REGEN: f32 = 0.7;

/// Game settings the actor values follow, from the load order (the
/// vanilla values when it has none).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AvSettings {
    /// `fCombatHealthRegenRateMult`: NPCs' health regeneration in combat.
    pub combat_health_regen: f32,
    /// `fCombatStaminaRegenRateMult`.
    pub combat_stamina_regen: f32,
    /// `fCombatMagickaRegenRateMult`.
    pub combat_magicka_regen: f32,
    /// `fSprintStaminaDrainMult`, `fSprintStaminaWeightBase` and
    /// `Mult`: see [`AvSettings::sprint_cost`].
    pub sprint_drain: f32,
    pub sprint_weight_base: f32,
    pub sprint_weight_mult: f32,
    /// `fDamagedStaminaRegenDelay` and `fStaminaRegenDelayMax`.
    pub stamina_delay: f32,
    pub stamina_delay_max: f32,
    /// `fStaminaBlockBase` and `fStaminaBlockDmgMult`.
    pub block_stamina_base: f32,
    pub block_stamina_mult: f32,
    /// `fBleedoutDefault`: health share to get up at, when the class has
    /// none.
    pub bleedout_default: f32,
    /// `fBleedoutRecover`: health share regained a second while down.
    pub bleedout_recover: f32,
    /// `fBleedoutMin`: seconds an actor stays down at least.
    pub bleedout_min: f32,
    /// `fEssentialHealthPercentReGain`.
    pub essential_regain: f32,
    /// `fEssentialNonCombatHealRateBonus`.
    pub essential_bonus: f32,
    /// `fActorSwimBreathBase`, `Mult` and `Damage` ([`crate::breath`]).
    pub breath_base: f32,
    pub breath_mult: f32,
    pub breath_damage: f32,
    /// `fJumpFallHeightMin`, `Mult` and `Exponent`, the player's
    /// ([`crate::fall`]).
    pub fall: FallRule,
    /// The same ending in `NPC`: everybody else's.
    pub fall_npc: FallRule,
}

impl Default for AvSettings {
    fn default() -> Self {
        AvSettings {
            combat_health_regen: 0.0,
            combat_stamina_regen: 0.35,
            combat_magicka_regen: 0.33,
            sprint_drain: 7.0,
            sprint_weight_base: 1.0,
            sprint_weight_mult: 0.02,
            stamina_delay: 0.5,
            stamina_delay_max: 5.0,
            block_stamina_base: 0.0,
            block_stamina_mult: 0.25,
            bleedout_default: 0.15,
            bleedout_recover: 0.05,
            bleedout_min: 5.0,
            essential_regain: 0.3,
            essential_bonus: 5.0,
            breath_base: 10.0,
            breath_mult: 0.2,
            breath_damage: 0.08,
            fall: FallRule {
                min: 600.0,
                mult: 0.1,
                exponent: 1.45,
            },
            fall_npc: FallRule {
                min: 450.0,
                mult: 0.1,
                exponent: 1.65,
            },
        }
    }
}

impl AvSettings {
    /// Stamina a second of sprinting costs with `weight` worn.
    pub fn sprint_cost(&self, weight: f32) -> f32 {
        let weight = if weight.is_finite() {
            weight.max(0.0)
        } else {
            0.0
        };
        self.sprint_drain * (self.sprint_weight_base + weight * self.sprint_weight_mult)
    }

    /// Stamina blocking a blow of `damage` costs.
    pub fn block_cost(&self, damage: f32) -> f32 {
        self.block_stamina_base + self.block_stamina_mult * damage.max(0.0)
    }

    pub fn from_world(world: &sky_world::World<'_>) -> AvSettings {
        let d = AvSettings::default();
        let v = sky_world::settings::float_settings(
            world,
            &[
                "fCombatHealthRegenRateMult",
                "fCombatStaminaRegenRateMult",
                "fCombatMagickaRegenRateMult",
                "fBleedoutDefault",
                "fBleedoutRecover",
                "fBleedoutMin",
                "fEssentialHealthPercentReGain",
                "fEssentialNonCombatHealRateBonus",
                "fActorSwimBreathBase",
                "fActorSwimBreathMult",
                "fActorSwimBreathDamage",
                "fJumpFallHeightMin",
                "fJumpFallHeightMult",
                "fJumpFallHeightExponent",
                "fJumpFallHeightMinNPC",
                "fJumpFallHeightMultNPC",
                "fJumpFallHeightExponentNPC",
                "fSprintStaminaDrainMult",
                "fSprintStaminaWeightBase",
                "fSprintStaminaWeightMult",
                "fDamagedStaminaRegenDelay",
                "fStaminaRegenDelayMax",
                "fStaminaBlockBase",
                "fStaminaBlockDmgMult",
            ],
        );
        let or = |i: usize, x: f32| v[i].filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(x);
        AvSettings {
            combat_health_regen: or(0, d.combat_health_regen),
            combat_stamina_regen: or(1, d.combat_stamina_regen),
            combat_magicka_regen: or(2, d.combat_magicka_regen),
            sprint_drain: or(17, d.sprint_drain),
            sprint_weight_base: or(18, d.sprint_weight_base),
            sprint_weight_mult: or(19, d.sprint_weight_mult),
            stamina_delay: or(20, d.stamina_delay).min(MAX_STAMINA_WAIT),
            stamina_delay_max: or(21, d.stamina_delay_max).min(MAX_STAMINA_WAIT),
            block_stamina_base: or(22, d.block_stamina_base),
            block_stamina_mult: or(23, d.block_stamina_mult),
            bleedout_default: or(3, d.bleedout_default),
            bleedout_recover: or(4, d.bleedout_recover),
            bleedout_min: or(5, d.bleedout_min),
            essential_regain: or(6, d.essential_regain),
            essential_bonus: or(7, d.essential_bonus),
            breath_base: or(8, d.breath_base),
            breath_mult: or(9, d.breath_mult),
            breath_damage: or(10, d.breath_damage),
            fall: FallRule {
                min: or(11, d.fall.min),
                mult: or(12, d.fall.mult),
                exponent: or(13, d.fall.exponent),
            },
            fall_npc: FallRule {
                min: or(14, d.fall_npc.min),
                mult: or(15, d.fall_npc.mult),
                exponent: or(16, d.fall_npc.exponent),
            },
        }
    }

    /// The bleedout rules these settings give.
    pub fn bleedout(&self) -> crate::bleedout::BleedoutRules {
        crate::bleedout::BleedoutRules {
            default_share: self.bleedout_default,
            recover_rate: self.bleedout_recover,
            min_time: self.bleedout_min,
            essential_share: self.essential_regain,
            essential_bonus: self.essential_bonus,
        }
    }
}
/// Actor values one actor keeps at most (scripts can name any); past it
/// new names are ignored.
pub const MAX_VALUES: usize = 256;

/// The canonical (lowercase) name of an actor value; `Archery` and
/// `Speech` are the menu names of `Marksman` and `Speechcraft`.
pub fn canonical(name: &str) -> String {
    let n = name.trim().to_ascii_lowercase();
    match n.as_str() {
        "archery" => "marksman".to_owned(),
        "speech" => "speechcraft".to_owned(),
        _ => n,
    }
}

/// Whether `name`, as [`canonical`] gives it, is an actor value's.
pub fn is_name(name: &str) -> bool {
    (0..)
        .map_while(crate::conditions::actor_value_name)
        .any(|n| n == name)
}

/// What a name nobody set reads. TODO(unverified): the defaults besides
/// the multipliers UESP gives (100%) and `CombatHealthRegenMult` (0.7).
pub fn default_value(name: &str) -> f32 {
    match name {
        "speedmult" | "healratemult" | "magickaratemult" | "staminaratemult" => 100.0,
        "combathealthregenmult" => COMBAT_HEALTH_REGEN,
        // `ShoutRecoveryMult`: 1, lowered by the Blessing of Talos and
        // the Amulet of Talos (UESP "Skyrim:Shouts").
        "attackdamagemult" | "weaponspeedmult" | "shoutrecoverymult" => 1.0,
        _ => 0.0,
    }
}

/// One actor value.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AvState {
    pub base: f32,
    pub permanent: f32,
    pub temporary: f32,
    /// At most 0.
    pub damage: f32,
}

impl AvState {
    /// As a save takes it: a script (`SetActorValue` and the like) can
    /// make a value infinite, which the reader refuses.
    pub(crate) fn storable(&self) -> AvState {
        let finite = |x: f32| {
            if x.is_nan() {
                0.0
            } else {
                x.clamp(f32::MIN, f32::MAX)
            }
        };
        AvState {
            base: finite(self.base),
            permanent: finite(self.permanent),
            temporary: finite(self.temporary),
            damage: finite(self.damage),
        }
    }

    pub fn of(base: f32) -> AvState {
        AvState {
            base,
            ..AvState::default()
        }
    }

    pub fn current(&self) -> f32 {
        self.base + self.permanent + self.temporary + self.damage
    }

    pub fn maximum(&self) -> f32 {
        self.base + self.permanent + self.temporary
    }
}

/// The part of the player's `CarryWeight` base that is its race's, kept
/// among its values: a save without it holds only the level-ups' gains.
pub(crate) const CARRY_BASE: &str = "carrybase";

/// An actor's values: plain data, kept per reference.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ActorValues {
    /// By canonical name.
    pub values: BTreeMap<String, AvState>,
    /// Essential (or protected) at 0 health: down until it recovers.
    pub bleeding_out: bool,
    /// The health share it gets up at: its base's bleedout override or
    /// its class's `Bleedout Default` (0: `fBleedoutDefault`; see
    /// [`crate::bleedout::own_share`]).
    pub bleedout_default: f32,
    /// Seconds it has been down (not saved).
    pub bleedout_time: f32,
    /// `SetNoBleedoutRecovery`: kept down, not regenerating.
    pub no_bleedout_recovery: bool,
    /// Seconds until stamina comes back again (see the module docs).
    pub stamina_wait: f32,
}

impl ActorValues {
    /// Values from an NPC's records.
    pub fn from_stats(s: &BaseStats) -> ActorValues {
        let mut v = BTreeMap::new();
        let mut put = |n: &str, x: f32| {
            v.insert(n.to_owned(), AvState::of(x));
        };
        put(HEALTH, s.health);
        put(MAGICKA, s.magicka);
        put(STAMINA, s.stamina);
        if s.carry_weight.is_finite() && s.carry_weight > 0.0 {
            put("carryweight", s.carry_weight);
        }
        if s.speed_mult > 0.0 {
            put("speedmult", s.speed_mult);
        }
        put("healrate", s.health_rate);
        put("magickarate", s.magicka_rate);
        put("staminarate", s.stamina_rate);
        put("unarmeddamage", s.unarmed_damage);
        put("unarmedreach", s.unarmed_reach);
        put("aggression", f32::from(s.ai.aggression));
        put("confidence", f32::from(s.ai.confidence));
        put("energy", f32::from(s.ai.energy));
        put("morality", f32::from(s.ai.morality));
        put("mood", f32::from(s.ai.mood));
        put("assistance", f32::from(s.ai.assistance));
        for (i, &x) in s.skills.iter().enumerate() {
            put(NAMES[FIRST_SKILL_AV as usize + i], x);
        }
        ActorValues {
            values: v,
            bleeding_out: false,
            bleedout_default: crate::bleedout::own_share(
                s.flags,
                s.bleedout_override,
                s.bleedout_default,
            ),
            bleedout_time: 0.0,
            no_bleedout_recovery: false,
            stamina_wait: 0.0,
        }
    }

    pub fn get(&self, name: &str) -> f32 {
        self.values
            .get(name)
            .map_or_else(|| default_value(name), AvState::current)
    }

    pub fn state(&self, name: &str) -> AvState {
        self.values
            .get(name)
            .copied()
            .unwrap_or_else(|| AvState::of(default_value(name)))
    }

    /// The value to change, made from its default; None past
    /// [`MAX_VALUES`].
    pub fn entry(&mut self, name: &str) -> Option<&mut AvState> {
        if !self.values.contains_key(name) {
            if self.values.len() >= MAX_VALUES {
                return None;
            }
            self.values
                .insert(name.to_owned(), AvState::of(default_value(name)));
        }
        self.values.get_mut(name)
    }

    /// Current over maximum (1 when the maximum is not positive).
    pub fn percentage(&self, name: &str) -> f32 {
        let s = self.state(name);
        let max = s.maximum();
        if max > 0.0 {
            (s.current() / max).clamp(0.0, 1.0)
        } else {
            1.0
        }
    }
}

/// Combat state as `GetCombatState` reports it: 0 not in combat, 1 in
/// combat, 2 searching.
pub const COMBAT_NONE: i32 = 0;
pub const COMBAT_ACTIVE: i32 = 1;

/// What a hit did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HitOutcome {
    /// Health left.
    Damaged(f32),
    /// Down, bleeding out (essential or protected).
    BleedingOut,
    Killed,
    /// Not a living actor (dead already, or no values).
    Ignored,
}

/// A melee hit, for [`Runtime::hit`](crate::Runtime::hit).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub target: GlobalFormId,
    pub attacker: Option<GlobalFormId>,
    /// The weapon (`WEAP`), None for fists.
    pub source: Option<GlobalFormId>,
    /// Health to take, after armor and blocking.
    pub damage: f32,
    pub power: bool,
    pub blocked: bool,
}

/// Combat state of the actors (as the game's AI reports it) and the
/// requests scripts make.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CombatData {
    /// Actor to its combat target.
    pub targets: HashMap<GlobalFormId, GlobalFormId>,
    /// `StartCombat` (Some target) and `StopCombat` (None), oldest first.
    pub requests: Vec<(GlobalFormId, Option<GlobalFormId>)>,
}

/// Requests kept at most; older ones are dropped.
pub const MAX_COMBAT_REQUESTS: usize = 256;

impl State {
    /// Whether `id` is the player or a placed actor.
    pub fn is_living_kind(&mut self, id: GlobalFormId) -> bool {
        id == self.player || self.is_actor(id)
    }

    /// The actor values of `id` (the player or a placed actor) to change,
    /// made on first use and its level decided; None for anything else.
    pub fn actor_values(&mut self, id: GlobalFormId) -> Option<&mut ActorValues> {
        self.decide_level(id);
        if !self.actors.values.contains_key(&id) {
            let level = self.world.leveling().kept(id);
            let v = match self.actors.looked_values.remove(&id) {
                Some((at, v)) if Some(at) == level => v,
                _ => self.initial_values(id)?,
            };
            self.actors.values.insert(id, v);
        }
        self.actors.values.get_mut(&id)
    }

    /// The actor values of `id` to read: for an actor whose level nothing
    /// has decided, nothing is stored or decided.
    pub(crate) fn peek_values(&mut self, id: GlobalFormId) -> Option<&ActorValues> {
        if self.actors.values.contains_key(&id) {
            return self.actors.values.get(&id);
        }
        if !self.is_undecided(id) {
            return self.actor_values(id).map(|v| &*v);
        }
        let level = self.world.look_level(id);
        if self
            .actors
            .looked_values
            .get(&id)
            .is_none_or(|l| l.0 != level)
        {
            let v = self.initial_values(id)?;
            self.actors.looked_values.insert(id, (level, v));
        }
        self.actors.looked_values.get(&id).map(|l| &l.1)
    }

    fn initial_values(&mut self, id: GlobalFormId) -> Option<ActorValues> {
        let (base, player) = if id == self.player {
            (self.player_base, true)
        } else {
            (self.actor_base(id)?, false)
        };
        let world = self.world.clone();
        let level = self.leveled_at(id);
        let stats = match sky_world::actor_stats::base_stats(&*world, base, id.0, level) {
            Ok(s) => s,
            Err(e) => {
                self.data_errors.push(format!("{id:?} actor values: {e}"));
                BaseStats {
                    health: 1.0,
                    ..BaseStats::default()
                }
            }
        };
        let mut v = ActorValues::from_stats(&stats);
        if player {
            // The race's carry weight (300 for the playable ones) is the
            // player's too; level-ups add to it.
            let race = v.state("carryweight").base;
            v.values.insert(CARRY_BASE.to_owned(), AvState::of(race));
            for n in [HEALTH, MAGICKA, STAMINA] {
                v.values.insert(n.to_owned(), AvState::of(100.0));
            }
        }
        Some(v)
    }

    /// Gives the player of a loaded save the race's carry weight, when the
    /// save was written without it.
    pub(crate) fn restore_carry_weight(&mut self) {
        let player = self.player;
        let lacks = |v: &ActorValues| !v.values.contains_key(CARRY_BASE);
        if !self.actors.values.get(&player).is_some_and(lacks) {
            return;
        }
        let Some(race) = self.initial_values(player).map(|v| v.state(CARRY_BASE)) else {
            return;
        };
        if let Some(v) = self.actors.values.get_mut(&player) {
            let mut carry = v.state("carryweight");
            carry.base += race.base;
            v.values.insert("carryweight".to_owned(), carry);
            v.values.insert(CARRY_BASE.to_owned(), race);
        }
    }

    /// `GetActorValue`.
    pub fn av_get(&mut self, id: GlobalFormId, name: &str) -> Option<f32> {
        let n = canonical(name);
        Some(self.peek_values(id)?.get(&n))
    }

    /// `GetActorValueMax`.
    pub fn av_max(&mut self, id: GlobalFormId, name: &str) -> Option<f32> {
        let n = canonical(name);
        Some(self.peek_values(id)?.state(&n).maximum())
    }

    /// `GetBaseActorValue`.
    pub fn av_base(&mut self, id: GlobalFormId, name: &str) -> Option<f32> {
        let n = canonical(name);
        Some(self.peek_values(id)?.state(&n).base)
    }

    /// `GetActorValuePercentage`.
    pub fn av_percentage(&mut self, id: GlobalFormId, name: &str) -> Option<f32> {
        let n = canonical(name);
        Some(self.peek_values(id)?.percentage(&n))
    }

    /// `SetActorValue`: the base.
    pub fn av_set_base(&mut self, id: GlobalFormId, name: &str, value: f32) {
        let n = canonical(name);
        if let Some(s) = self.actor_values(id).and_then(|v| v.entry(&n)) {
            s.base = value;
        }
        self.after_change(id, &n);
    }

    /// `ModActorValue`: the permanent modifier.
    pub fn av_mod(&mut self, id: GlobalFormId, name: &str, amount: f32) {
        let n = canonical(name);
        if let Some(s) = self.actor_values(id).and_then(|v| v.entry(&n)) {
            s.permanent += amount;
        }
        self.after_change(id, &n);
    }

    /// `ForceActorValue`: the permanent modifier set so that the current
    /// value is `value`.
    pub fn av_force(&mut self, id: GlobalFormId, name: &str, value: f32) {
        let n = canonical(name);
        if let Some(s) = self.actor_values(id).and_then(|v| v.entry(&n)) {
            s.permanent = value - s.base - s.temporary - s.damage;
        }
        self.after_change(id, &n);
    }

    /// `RestoreActorValue`: takes back damage, never above the maximum.
    pub fn av_restore(&mut self, id: GlobalFormId, name: &str, amount: f32) {
        let n = canonical(name);
        if let Some(s) = self.actor_values(id).and_then(|v| v.entry(&n)) {
            s.damage = (s.damage + amount.max(0.0)).min(0.0);
        }
        // Stamina given back by an amount ends its pause.
        if n == STAMINA
            && amount > 0.0
            && let Some(v) = self.actors.values.get_mut(&id)
        {
            v.stamina_wait = 0.0;
        }
        self.after_change(id, &n);
    }

    /// `DamageActorValue` by a script (no attacker); health at 0 kills.
    pub fn av_damage(&mut self, id: GlobalFormId, name: &str, amount: f32) -> HitOutcome {
        let n = canonical(name);
        if n == HEALTH {
            // God mode does not keep scripted damage off (UESP
            // "Skyrim:Console": the Soul Cairn's lightning, the harmful
            // light and darkness).
            let god = std::mem::take(&mut self.god);
            let outcome = self.damage_health(id, None, amount);
            self.god = god;
            return outcome;
        }
        if let Some(s) = self.actor_values(id).and_then(|v| v.entry(&n)) {
            s.damage -= amount.max(0.0);
            return HitOutcome::Damaged(s.current());
        }
        HitOutcome::Ignored
    }

    /// `actor` pays `cost` stamina for an action; returns what it had
    /// of it to give (see the module docs).
    pub fn spend_stamina(&mut self, actor: GlobalFormId, cost: f32) -> f32 {
        if !(cost.is_finite() && cost > 0.0) {
            return 0.0;
        }
        // Nothing taken, nothing to give back.
        if self.is_god(actor) {
            return 0.0;
        }
        let set = self.av_settings();
        let fighting = self.fighting(actor);
        let Some(v) = self.actor_values(actor) else {
            return 0.0;
        };
        let rate = v.get("staminarate") / 100.0 * v.get("staminaratemult") / 100.0;
        let factor = if fighting {
            set.combat_stamina_regen
        } else {
            1.0
        };
        let Some(s) = v.entry(STAMINA) else {
            return 0.0;
        };
        let (had, per_second) = (s.current().max(0.0), s.maximum().max(0.0) * rate * factor);
        let taken = cost.min(had);
        s.damage -= taken;
        if cost >= had {
            let lack = cost - had;
            // Without regeneration the lack would last for good.
            let pause = if lack <= 0.0 {
                0.0
            } else if per_second > 0.0 {
                (lack / per_second).min(set.stamina_delay_max)
            } else {
                set.stamina_delay_max
            };
            v.stamina_wait = v.stamina_wait.max(pause.max(set.stamina_delay));
        }
        taken
    }

    /// `dt` seconds of `actor` sprinting with `weight` worn.
    pub fn sprint(&mut self, actor: GlobalFormId, weight: f32, dt: f32) {
        if !(dt.is_finite() && dt > 0.0) {
            return;
        }
        let cost = self.av_settings().sprint_cost(weight) * dt;
        self.spend_stamina(actor, cost);
        if let Some(v) = self.actors.values.get_mut(&actor) {
            v.stamina_wait = v.stamina_wait.max(SPRINT_HOLD);
        }
    }

    /// Whether `actor` is in combat: it has a target, or (the player,
    /// who is given none) somebody has it for one.
    fn fighting(&self, actor: GlobalFormId) -> bool {
        let targets = &self.actors.combat.targets;
        targets.contains_key(&actor)
            || actor == self.player && targets.values().any(|&t| t == actor)
    }

    /// Health 0 or below after a change kills (or downs) the actor.
    fn after_change(&mut self, id: GlobalFormId, name: &str) {
        if name == HEALTH && self.av_get(id, HEALTH).is_some_and(|h| h <= 0.0) {
            self.damage_health(id, None, 0.0);
        }
    }

    /// Takes `amount` health; at 0 the actor dies by `attacker` or bleeds
    /// out (see the module docs).
    pub fn damage_health(
        &mut self,
        id: GlobalFormId,
        attacker: Option<GlobalFormId>,
        amount: f32,
    ) -> HitOutcome {
        if self.reference(id).is_some_and(|r| r.dead) {
            return HitOutcome::Ignored;
        }
        // A ghost and the invulnerable keep what they have, as the player
        // does in god mode.
        if amount > 0.0 && (self.unharmed(id) || self.is_god(id)) {
            let left = self.av_get(id, HEALTH);
            return left.map_or(HitOutcome::Ignored, HitOutcome::Damaged);
        }
        let Some(v) = self.actor_values(id) else {
            return HitOutcome::Ignored;
        };
        let Some(s) = v.entry(HEALTH) else {
            return HitOutcome::Ignored;
        };
        s.damage -= amount.max(0.0);
        // Health never goes below 0.
        let floor = -s.maximum();
        s.damage = s.damage.max(floor.min(0.0));
        let left = s.current();
        if left > 0.0 {
            return HitOutcome::Damaged(left);
        }
        // Neither dies nor goes down until `EndDeferredKill`.
        if self.hold_death(id, attacker) {
            return HitOutcome::Damaged(left);
        }
        if self.kill(id, attacker) {
            HitOutcome::Killed
        } else if self.go_down(id) {
            HitOutcome::BleedingOut
        } else {
            HitOutcome::Ignored
        }
    }

    /// Puts `id` down, bleeding out, at 0 health (see
    /// [`crate::bleedout`]): `OnEnterBleedout` goes to its scripts the
    /// first time. Returns whether it is down (only the player and
    /// living actors go down; the dead do not).
    pub fn go_down(&mut self, id: GlobalFormId) -> bool {
        if self.reference(id).is_some_and(|r| r.dead) {
            return false;
        }
        if id != self.player && !self.is_living_kind(id) {
            return false;
        }
        let Some(v) = self.actor_values(id) else {
            return false;
        };
        let newly = !v.bleeding_out;
        v.bleeding_out = true;
        if newly {
            v.bleedout_time = 0.0;
        }
        if let Some(s) = v.entry(HEALTH) {
            s.damage = -s.maximum().max(0.0);
        }
        if newly {
            self.commands
                .push_back(Command::EnteredBleedout { actor: id });
            self.set_combat_target(id, None);
        }
        true
    }

    /// `SetNoBleedoutRecovery`: holds `id` down (no regeneration, no
    /// getting up) until cleared.
    pub fn set_no_bleedout_recovery(&mut self, id: GlobalFormId, on: bool) {
        if let Some(v) = self.actor_values(id) {
            v.no_bleedout_recovery = on;
        }
    }

    /// `GetNoBleedoutRecovery`.
    pub fn no_bleedout_recovery(&self, id: GlobalFormId) -> bool {
        self.actors
            .values
            .get(&id)
            .is_some_and(|v| v.no_bleedout_recovery)
    }

    /// A melee hit: `OnHit` to the target's scripts, then the damage.
    pub fn hit(&mut self, h: Hit) -> HitOutcome {
        // A blow goes through a ghost or one ethereal: no `OnHit`.
        if self.reference(h.target).is_some_and(|r| r.dead) || self.is_untouchable(h.target) {
            return HitOutcome::Ignored;
        }
        self.commands.push_back(Command::Hit {
            target: h.target,
            attacker: h.attacker,
            source: h.source,
            power: h.power,
            blocked: h.blocked,
        });
        let outcome = self.damage_health(h.target, h.attacker, h.damage);
        // Before the lines: theirs ask `GetFriendHit`. A blow that leaves
        // it down does not count: the fight that excused it is dropped.
        if let (Some(attacker), HitOutcome::Damaged(_)) = (h.attacker, outcome) {
            self.count_friend_hit(attacker, h.target);
        }
        self.hit_barks(&h, outcome);
        outcome
    }

    /// Whether `id` is down, bleeding out.
    pub fn is_bleeding_out(&self, id: GlobalFormId) -> bool {
        self.actors.values.get(&id).is_some_and(|v| v.bleeding_out)
    }

    /// Regenerates every actor whose values exist for `dt` seconds (see
    /// the module docs).
    pub fn regenerate(&mut self, dt: f32) {
        let set = self.av_settings();
        let rules = set.bleedout();
        let player_fought = self.fighting(self.player);
        let ids: Vec<GlobalFormId> = self
            .actors
            .values
            .iter()
            .filter(|(_, v)| {
                v.bleeding_out
                    || v.stamina_wait > 0.0
                    || [HEALTH, MAGICKA, STAMINA]
                        .iter()
                        .any(|n| v.values.get(*n).is_some_and(|s| s.damage < 0.0))
            })
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            // A death that waits is not healed away.
            let waits = matches!(self.actors.deferred.get(&id), Some(Some(_)));
            if self.reference(id).is_some_and(|r| r.dead) {
                continue;
            }
            let player = id == self.player;
            let fighting = self.actors.combat.targets.contains_key(&id) || player && player_fought;
            let essential = !player && self.is_essential(id).unwrap_or(false);
            // Magicka just spent waits (`fDamagedMagickaRegenDelay`).
            let magicka_waits = self.magicka_waits(id);
            let Some(v) = self.actors.values.get_mut(&id) else {
                continue;
            };
            // Stamina's pause runs out, and it comes back for what is left.
            let stamina_dt = (dt - v.stamina_wait).max(0.0);
            v.stamina_wait = (v.stamina_wait - dt).max(0.0);
            let health_combat = if player {
                v.get("combathealthregenmult")
            } else {
                set.combat_health_regen
            };
            for (name, rate, mult, combat) in [
                (HEALTH, "healrate", "healratemult", health_combat),
                (
                    STAMINA,
                    "staminarate",
                    "staminaratemult",
                    set.combat_stamina_regen,
                ),
                (
                    MAGICKA,
                    "magickarate",
                    "magickaratemult",
                    set.combat_magicka_regen,
                ),
            ] {
                if name == HEALTH && waits {
                    continue;
                }
                let mut per_second = v.get(rate) / 100.0 * v.get(mult) / 100.0;
                let mut factor = if fighting { combat } else { 1.0 };
                if name == HEALTH && v.bleeding_out {
                    per_second =
                        crate::bleedout::regen_rate(&rules, per_second, v.no_bleedout_recovery);
                    factor = 1.0;
                } else if name == HEALTH {
                    factor *= crate::bleedout::regen_bonus(&rules, essential, fighting);
                }
                let Some(s) = v.values.get_mut(name) else {
                    continue;
                };
                if name == MAGICKA && magicka_waits {
                    continue;
                }
                if s.damage < 0.0 {
                    let dt = if name == STAMINA { stamina_dt } else { dt };
                    let gain = s.maximum().max(0.0) * per_second * factor * dt;
                    s.damage = (s.damage + gain.max(0.0)).min(0.0);
                }
            }
            if v.bleeding_out {
                v.bleedout_time += dt;
                let get_up =
                    crate::bleedout::get_up_share_of(&rules, v.bleedout_default, essential);
                if crate::bleedout::gets_up(
                    &rules,
                    v.bleedout_time,
                    v.no_bleedout_recovery,
                    v.percentage(HEALTH),
                    get_up,
                ) {
                    v.bleeding_out = false;
                    v.bleedout_time = 0.0;
                }
            }
        }
    }

    /// The game settings of the actor values (read by `Runtime::new`).
    pub fn av_settings(&self) -> AvSettings {
        self.actors.settings
    }

    /// The actors whose combat target is `target`.
    pub fn attackers_of(&self, target: GlobalFormId) -> Vec<GlobalFormId> {
        self.actors
            .combat
            .targets
            .iter()
            .filter(|(_, t)| **t == target)
            .map(|(a, _)| *a)
            .collect()
    }

    /// The combat target of `id`, if it is in combat.
    pub fn combat_target(&self, id: GlobalFormId) -> Option<GlobalFormId> {
        self.actors.combat.targets.get(&id).copied()
    }

    /// Sets (Some) or ends (None) the combat of `id`; a change sends
    /// `OnCombatStateChanged` to its scripts. Returns whether it changed.
    pub fn set_combat_target(&mut self, id: GlobalFormId, target: Option<GlobalFormId>) -> bool {
        let old = match target {
            Some(t) => self.actors.combat.targets.insert(id, t),
            None => self.actors.combat.targets.remove(&id),
        };
        if old == target {
            return false;
        }
        self.commands.push_back(Command::CombatState {
            actor: id,
            target,
            state: if target.is_some() {
                COMBAT_ACTIVE
            } else {
                COMBAT_NONE
            },
        });
        true
    }

    /// Queues a script's `StartCombat` / `StopCombat` for the game.
    pub fn request_combat(&mut self, id: GlobalFormId, target: Option<GlobalFormId>) {
        let r = &mut self.actors.combat.requests;
        if r.len() >= MAX_COMBAT_REQUESTS {
            r.remove(0);
        }
        r.push((id, target));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The record's speed multiplier is the base `SpeedMult`; none, or a
    /// 0, leaves the usual 100.
    #[test]
    fn a_record_s_speed_multiplier_is_the_base_speed_mult() {
        for (record, base) in [(70.0, 70.0), (150.0, 150.0), (0.0, 100.0)] {
            let stats = BaseStats {
                speed_mult: record,
                ..BaseStats::default()
            };
            let v = ActorValues::from_stats(&stats);
            assert_eq!(v.state("speedmult").base, base);
        }
    }
}

//! Progression: the player's skills going up with use, its level going
//! up with its skills, the level-up choice and the perk points.
//!
//! Sources: UESP "Skyrim:Leveling", "Skyrim:Skills", "Skyrim:Perks",
//! "Skyrim:Attributes"; the `AVIF` records (`AVSK`, the perk trees) and
//! the game settings of the load order.
//!
//! # Skills
//!
//! The eighteen skills ([`SKILLS`]) learn by use. A use worth `base`
//! experience gives the skill `Skill Use Mult × base + Skill Use Offset`
//! (the skill's `AVIF` `AVSK`); the skill goes up from level `L` once it
//! has `Skill Improve Mult × L^fSkillUseCurve + Skill Improve Offset`,
//! the rest carried over, up to 100. With an improve mult of 2 that is
//! 528,804 experience from 15 to 100, Sneak's (0.5 + 120) 142,401, as
//! UESP's table has them. What a use is worth is the caller's (see
//! `docs/progression.md`): the base damage of the weapon that hit, the
//! raw damage blocked or taken in armor, the spell's base cost, the
//! value of what was traded, made or improved...
//!
//! Only the player learns; skill books, trainers and scripts
//! (`Game.IncrementSkill`, `Game.AdvanceSkill`) raise a skill too.
//!
//! # Level
//!
//! Each level a skill reaches gives the player that level ×
//! `fXPPerSkillRank` (1) experience towards its own next level, which
//! takes `fXPLevelUpBase + level × fXPLevelUpMult` (75 + 25 × level: 100
//! to reach level 2, `12.5 N² + 62.5 N − 75` in all to reach level `N`).
//! The level does not go up by itself: once the experience is there the
//! HUD says so, and the player levels up in the level-up menu, choosing
//! health, magicka or stamina (`iAVDhmsLevelUp`, 10; stamina also gives
//! `fLevelUpCarryWeightMod`, 5, carry weight), and gets a perk point.
//! The experience needed is taken off and the rest kept, so several
//! level-ups may wait in turn.
//!
//! # Perks
//!
//! A perk point buys a perk of a skill's tree ([`crate::perk_tree`]).
//!
//! # Saved
//!
//! The level, the experience towards the next one, the perk points and
//! the levels leveled things keep ([`ProgressionSnapshot`]); the skills'
//! experience is saved with barter's (`BRTR`, where it was first kept).

use std::collections::HashMap;

use sky_loadorder::GlobalFormId;
pub use sky_world::leveling::{LevelLocks, MAX_LOCKS};
pub use sky_world::placed_rolls::PlacedRoll;
use sky_world::settings::SkillLearning;

use crate::actor_values::{HEALTH, MAGICKA, STAMINA};
use crate::natives::lock;
use crate::runtime::Runtime;
use crate::state::State;

/// The highest a skill goes by use.
pub const MAX_SKILL: f32 = 100.0;
/// Skill increases from one award of experience, at most.
pub const MAX_SKILL_UPS: u32 = 100;
/// Skill-ups waiting for the HUD, at most.
pub const MAX_SKILL_UP_QUEUE: usize = 16;
/// The highest level kept.
pub const MAX_LEVEL: u16 = 65_000;
/// The most perk points kept.
pub const MAX_PERK_POINTS: u32 = 65_535;

/// A skill: its actor value, its `AVIF` and its learning values when the
/// load order has none.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Skill {
    /// The actor value name (lowercase, as Papyrus names it).
    pub av: &'static str,
    /// The `AVIF` editor id.
    pub record: &'static str,
    /// The learning values of the vanilla masters.
    pub learning: SkillLearning,
}

const fn learn(
    use_mult: f32,
    use_offset: f32,
    improve_mult: f32,
    improve_offset: f32,
) -> SkillLearning {
    SkillLearning {
        use_mult,
        use_offset,
        improve_mult,
        improve_offset,
    }
}

/// The skills in actor value order (6 to 23). Illusion's record keeps
/// the old school's name, `AVMysticism`. The learning values are the
/// masters' (`AVSK`), used when the load order has none.
pub const SKILLS: [Skill; 18] = [
    Skill {
        av: "onehanded",
        record: "AVOneHanded",
        learning: learn(6.3, 0.0, 2.0, 0.0),
    },
    Skill {
        av: "twohanded",
        record: "AVTwoHanded",
        learning: learn(5.95, 0.0, 2.0, 0.0),
    },
    Skill {
        av: "marksman",
        record: "AVMarksman",
        learning: learn(9.3, 0.0, 2.0, 0.0),
    },
    Skill {
        av: "block",
        record: "AVBlock",
        learning: learn(8.1, 0.0, 2.0, 0.0),
    },
    Skill {
        av: "smithing",
        record: "AVSmithing",
        learning: learn(1.0, 0.0, 0.25, 300.0),
    },
    Skill {
        av: "heavyarmor",
        record: "AVHeavyArmor",
        learning: learn(3.8, 0.0, 2.0, 0.0),
    },
    Skill {
        av: "lightarmor",
        record: "AVLightArmor",
        learning: learn(4.0, 0.0, 2.0, 0.0),
    },
    Skill {
        av: "pickpocket",
        record: "AVPickpocket",
        learning: learn(8.1, 0.0, 0.25, 250.0),
    },
    Skill {
        av: "lockpicking",
        record: "AVLockpicking",
        learning: learn(45.0, 10.0, 0.25, 300.0),
    },
    Skill {
        av: "sneak",
        record: "AVSneak",
        learning: learn(11.25, 0.0, 0.5, 120.0),
    },
    Skill {
        av: "alchemy",
        record: "AVAlchemy",
        learning: learn(0.75, 0.0, 1.6, 65.0),
    },
    Skill {
        av: "speechcraft",
        record: "AVSpeechcraft",
        learning: learn(0.36, 0.0, 2.0, 0.0),
    },
    Skill {
        av: "alteration",
        record: "AVAlteration",
        learning: learn(3.0, 0.0, 2.0, 0.0),
    },
    Skill {
        av: "conjuration",
        record: "AVConjuration",
        learning: learn(2.1, 0.0, 2.0, 0.0),
    },
    Skill {
        av: "destruction",
        record: "AVDestruction",
        learning: learn(1.35, 0.0, 2.0, 0.0),
    },
    Skill {
        av: "illusion",
        record: "AVMysticism",
        learning: learn(4.6, 0.0, 2.0, 0.0),
    },
    Skill {
        av: "restoration",
        record: "AVRestoration",
        learning: learn(2.0, 0.0, 2.0, 0.0),
    },
    Skill {
        av: "enchanting",
        record: "AVEnchanting",
        learning: learn(900.0, 0.0, 1.0, 170.0),
    },
];

/// The skill with actor value `name` (any case).
pub fn skill(name: &str) -> Option<&'static Skill> {
    SKILLS.iter().find(|s| s.av.eq_ignore_ascii_case(name))
}

/// Experience a use worth `base` gives.
pub fn use_xp(learn: &SkillLearning, base: f32) -> f32 {
    learn.use_mult * base + learn.use_offset
}

/// Experience to raise a skill from `level` to the next.
pub fn skill_cost(learn: &SkillLearning, level: f32, curve: f32) -> f32 {
    learn.improve_mult * level.max(0.0).powf(curve) + learn.improve_offset
}

/// What the player chooses at a level-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attribute {
    Health,
    Magicka,
    Stamina,
}

impl Attribute {
    pub fn av(self) -> &'static str {
        match self {
            Attribute::Health => HEALTH,
            Attribute::Magicka => MAGICKA,
            Attribute::Stamina => STAMINA,
        }
    }
}

/// The game settings progression reads, once.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProgressionSettings {
    /// `fSkillUseCurve`.
    pub skill_use_curve: f32,
    /// `fXPLevelUpBase`.
    pub level_base: f32,
    /// `fXPLevelUpMult`.
    pub level_mult: f32,
    /// `fXPPerSkillRank`.
    pub per_skill_rank: f32,
    /// `iAVDhmsLevelUp`: what the chosen attribute gains.
    pub attribute_gain: f32,
    /// `fLevelUpCarryWeightMod`: carry weight with stamina.
    pub carry_weight_gain: f32,
}

impl Default for ProgressionSettings {
    /// The vanilla values (UESP "Skyrim:Leveling").
    fn default() -> Self {
        ProgressionSettings {
            skill_use_curve: 1.95,
            level_base: 75.0,
            level_mult: 25.0,
            per_skill_rank: 1.0,
            attribute_gain: 10.0,
            carry_weight_gain: 5.0,
        }
    }
}

impl ProgressionSettings {
    pub fn from_world(world: &sky_world::World<'_>) -> ProgressionSettings {
        let d = ProgressionSettings::default();
        let raw = sky_world::settings::raw_settings(
            world,
            &[
                "fSkillUseCurve",
                "fXPLevelUpBase",
                "fXPLevelUpMult",
                "fXPPerSkillRank",
                "iAVDhmsLevelUp",
                "fLevelUpCarryWeightMod",
            ],
        );
        let float = |i: usize, d: f32| {
            raw[i]
                .map(f32::from_le_bytes)
                .filter(|v| v.is_finite())
                .unwrap_or(d)
        };
        ProgressionSettings {
            skill_use_curve: float(0, d.skill_use_curve),
            level_base: float(1, d.level_base),
            level_mult: float(2, d.level_mult),
            per_skill_rank: float(3, d.per_skill_rank),
            attribute_gain: raw[4].map_or(d.attribute_gain, |b| i32::from_le_bytes(b) as f32),
            carry_weight_gain: float(5, d.carry_weight_gain),
        }
    }

    /// Experience to go from `level` to the next.
    pub fn level_cost(&self, level: u16) -> f32 {
        (self.level_base + f32::from(level) * self.level_mult).max(1.0)
    }
}

/// A skill that went up, for the HUD.
#[derive(Debug, Clone, PartialEq)]
pub struct SkillUp {
    /// The actor value name (`speechcraft`).
    pub skill: String,
    pub level: u32,
    /// The player's level then.
    pub player_level: u16,
    /// The level meter before and after (1 or more: a level-up waits).
    pub meter: (f32, f32),
}

/// Saved progression ([`crate::RuntimeSnapshot::progression`]).
#[derive(Debug, Clone, PartialEq)]
pub struct ProgressionSnapshot {
    pub level: u16,
    /// Experience towards the next level.
    pub xp: f32,
    pub perk_points: u32,
    /// The levels leveled things keep ([`sky_world::leveling`]).
    pub locks: LevelLocks,
    /// Trainings taken at this level ([`crate::training`]).
    pub trained: u8,
    /// How many times each skill was made legendary, in [`SKILLS`]
    /// order.
    pub legendary: [u8; 18],
}

impl Default for ProgressionSnapshot {
    fn default() -> Self {
        ProgressionSnapshot {
            level: 1,
            xp: 0.0,
            perk_points: 0,
            locks: LevelLocks::default(),
            trained: 0,
            legendary: [0; 18],
        }
    }
}

impl ProgressionSnapshot {
    /// A level as a save holds it, `what` naming whose (the player's, or
    /// a zone's or reference's kept one): 1 to [`MAX_LEVEL`].
    pub fn saved_level(what: &str, level: u32) -> Result<u16, String> {
        match u16::try_from(level) {
            Ok(l) if (1..=MAX_LEVEL).contains(&l) => Ok(l),
            _ => Err(format!("{what} {level}")),
        }
    }

    /// How many kept levels a save may hold of each kind (`zones` and
    /// `references`).
    pub fn check_counts(zones: usize, references: usize) -> Result<(), String> {
        if zones > MAX_LOCKS || references > MAX_LOCKS {
            return Err("too many kept levels".into());
        }
        Ok(())
    }

    /// Whether a save may hold this: what a decoder refuses. A level of 0
    /// or past [`MAX_LEVEL`], experience that is not a finite amount (or
    /// is negative), more perk points than [`MAX_PERK_POINTS`] and more
    /// kept levels than there can be. [`Runtime::restore`] puts the same
    /// limits right instead (clamping) for a snapshot that did not come
    /// through a decoder.
    pub fn check(&self) -> Result<(), String> {
        Self::saved_level("player level", u32::from(self.level))?;
        if !self.xp.is_finite() || self.xp < 0.0 {
            return Err(format!("level experience {}", self.xp));
        }
        if self.perk_points > MAX_PERK_POINTS {
            return Err(format!("{} perk points", self.perk_points));
        }
        if self.trained > crate::training::MAX_TRAININGS_PER_LEVEL {
            return Err(format!("{} trainings", self.trained));
        }
        if let Some(n) = self
            .legendary
            .iter()
            .find(|&&n| n > crate::training::MAX_LEGENDARY)
        {
            return Err(format!("a skill made legendary {n} times"));
        }
        Self::check_counts(self.locks.zones.len(), self.locks.references.len())?;
        for &l in self
            .locks
            .zones
            .values()
            .chain(self.locks.references.values())
        {
            Self::saved_level("kept level", u32::from(l))?;
        }
        if self.locks.rolls.len() > MAX_LOCKS {
            return Err("too many placed rolls".into());
        }
        for roll in self.locks.rolls.values() {
            roll.check()?;
        }
        Ok(())
    }
}

#[derive(Debug)]
pub(crate) struct ProgressionData {
    settings: Option<ProgressionSettings>,
    /// The skills' learning values, read once.
    learning: HashMap<&'static str, SkillLearning>,
    pub(crate) level: u16,
    pub(crate) xp: f32,
    pub(crate) perk_points: u32,
    /// The skills' perk trees, read once each.
    pub(crate) trees: HashMap<&'static str, Option<std::sync::Arc<crate::perk_tree::PerkTree>>>,
    /// The skill whose use is being counted, while its perks are asked
    /// (`EPMagic_IsAdvanceSkill`).
    pub(crate) advancing: Option<i32>,
}

impl Default for ProgressionData {
    fn default() -> Self {
        ProgressionData {
            settings: None,
            learning: HashMap::new(),
            level: 1,
            xp: 0.0,
            perk_points: 0,
            trees: HashMap::new(),
            advancing: None,
        }
    }
}

impl State {
    /// The progression game settings (read once).
    pub fn progression_settings(&mut self) -> ProgressionSettings {
        if let Some(s) = self.progression.settings {
            return s;
        }
        let s = ProgressionSettings::from_world(&self.world);
        self.progression.settings = Some(s);
        s
    }

    /// The learning values of `skill` (the load order's `AVSK`, else the
    /// masters'); None for an actor value that is no skill.
    pub fn skill_learning(&mut self, skill: &str) -> Option<SkillLearning> {
        let s = crate::progression::skill(skill)?;
        if let Some(l) = self.progression.learning.get(s.av) {
            return Some(*l);
        }
        if self.progression.learning.is_empty() {
            let names: Vec<&str> = SKILLS.iter().map(|s| s.record).collect();
            let read = sky_world::settings::skill_learning(&self.world, &names);
            for (k, r) in SKILLS.iter().zip(read) {
                self.progression
                    .learning
                    .insert(k.av, r.unwrap_or(k.learning));
            }
        }
        self.progression.learning.get(s.av).copied()
    }

    /// The player's level.
    pub fn player_level(&self) -> u16 {
        self.progression.level
    }

    /// Sets the player's level (`SetLevel`, a new game, a load): what
    /// leveled things are made at from now on.
    pub fn set_player_level(&mut self, level: u16) {
        let level = level.clamp(1, MAX_LEVEL);
        self.attach_leveling();
        let before = self.progression.level;
        self.set_level(level);
        // Leveled actors' factions are read again here, in the level-up's
        // menu or the load, not at the next change of location.
        if level != before && self.lookups.persistent_actors.is_some() {
            self.warm_actor_factions();
        }
    }

    /// The level, in the world too when this game owns its leveling.
    fn set_level(&mut self, level: u16) {
        self.progression.level = level;
        if self.level_hold_attached() {
            self.world.leveling().set_player_level(level);
        }
    }

    /// The player's experience towards its next level.
    pub fn player_xp(&self) -> f32 {
        self.progression.xp
    }

    /// The level meter: the share of the way to the next level (1 or
    /// more when a level-up waits).
    pub fn level_meter(&mut self) -> f32 {
        let s = self.progression_settings();
        self.progression.xp / s.level_cost(self.progression.level)
    }

    /// Whether a level-up waits for the player's choice.
    pub fn level_up_ready(&mut self) -> bool {
        self.level_meter() >= 1.0
    }

    /// The perk points the player has to spend.
    pub fn perk_points(&self) -> u32 {
        self.progression.perk_points
    }

    pub fn set_perk_points(&mut self, n: u32) {
        self.progression.perk_points = n.min(MAX_PERK_POINTS);
    }

    /// Gives the player `xp` experience towards its level.
    pub fn add_player_xp(&mut self, xp: f32) {
        if xp.is_finite() && xp > 0.0 {
            self.progression.xp = (self.progression.xp + xp).min(f32::MAX / 2.0);
        }
    }

    /// The player levels up, choosing `attribute`: false when no
    /// level-up waits (see the module docs).
    pub fn level_up(&mut self, attribute: Attribute) -> bool {
        if !self.level_up_ready() {
            return false;
        }
        let s = self.progression_settings();
        let player = self.player;
        self.progression.xp = (self.progression.xp - s.level_cost(self.progression.level)).max(0.0);
        let level = self.progression.level.saturating_add(1);
        self.set_player_level(level);
        let av = attribute.av();
        let base = self.av_base(player, av).unwrap_or(100.0);
        self.av_set_base(player, av, base + s.attribute_gain);
        if attribute == Attribute::Stamina {
            let carry = self.av_base(player, "carryweight").unwrap_or(0.0);
            self.av_set_base(player, "carryweight", carry + s.carry_weight_gain);
        }
        self.set_perk_points(self.progression.perk_points.saturating_add(1));
        // Each level has trainings of its own.
        self.training.trained = 0;
        self.increment_stat(crate::stats::LEVEL_INCREASES, 1);
        self.tell(crate::story_events::EVENT_LEVEL, |_, e| {
            e.values[0] = level.into();
        });
        true
    }

    /// Sets `actor`'s `skill` to `level` (a skill book, a trainer, a
    /// script); for the player each level gained counts towards its own
    /// level and the HUD hears of it. The experience towards the next
    /// level is kept. Returns the levels gained.
    pub fn raise_skill_to(&mut self, actor: GlobalFormId, skill: &str, level: f32) -> u32 {
        let Some(k) = crate::progression::skill(skill) else {
            return 0;
        };
        let Some(was) = self.av_base(actor, k.av) else {
            return 0;
        };
        let level = level.min(MAX_SKILL).floor();
        if !level.is_finite() || level <= was {
            return 0;
        }
        let ups = (level - was.floor()).max(0.0) as u32;
        self.av_set_base(actor, k.av, level);
        if actor == self.player && ups > 0 {
            if level >= MAX_SKILL {
                self.barter.skill_xp.remove(k.av);
            }
            self.skill_rose(k.av, was.floor() as u32, level as u32);
        }
        ups
    }

    /// The player's `skill` went from `from` to `to`: the experience for
    /// its level and the HUD's note.
    fn skill_rose(&mut self, skill: &str, from: u32, to: u32) {
        let s = self.progression_settings();
        let before = self.level_meter();
        let gained: f32 = (from + 1..=to).map(|l| l as f32 * s.per_skill_rank).sum();
        self.add_player_xp(gained);
        let ups = i32::try_from(to.saturating_sub(from)).unwrap_or(i32::MAX);
        self.increment_stat(crate::stats::SKILL_INCREASES, ups);
        let after = self.level_meter();
        self.tell(crate::story_events::EVENT_SKILL, |_, e| {
            e.values[0] = crate::conditions::actor_value_index(skill).unwrap_or(-1);
        });
        self.push_skill_up(SkillUp {
            skill: skill.to_string(),
            level: to,
            player_level: self.progression.level,
            meter: (before, after),
        });
    }

    /// Gives `actor` (only the player learns) experience in `skill` for
    /// a use worth `base_xp`; returns how many levels it went up.
    pub fn advance_skill(&mut self, actor: GlobalFormId, skill: &str, base_xp: f32) -> u32 {
        if actor != self.player || !base_xp.is_finite() || base_xp <= 0.0 {
            return 0;
        }
        let (Some(k), Some(learn)) = (crate::progression::skill(skill), self.skill_learning(skill))
        else {
            return 0;
        };
        let gained = use_xp(&learn, base_xp);
        // "Mod Skill Use": the Lover Stone's 15% for every skill, the
        // Guardian Stones' 20% for their own (UESP "Skyrim:The Guardian
        // Stones"; `EPMagic_IsAdvanceSkill` of `doomWarriorPerk`).
        self.progression.advancing = crate::conditions::actor_value_index(k.av);
        let gained = self.perk_value(
            actor,
            sky_records::perk::entry_point::MOD_SKILL_USE,
            gained,
            [None, None],
        );
        self.progression.advancing = None;
        if !gained.is_finite() || gained <= 0.0 {
            return 0;
        }
        self.add_skill_xp(actor, skill, gained)
    }

    /// Gives the player `xp` skill experience (after the use multiplier),
    /// as `Game.AdvanceSkill` does; returns the levels gained.
    pub fn add_skill_xp(&mut self, actor: GlobalFormId, skill: &str, xp: f32) -> u32 {
        if actor != self.player || !xp.is_finite() || xp <= 0.0 {
            return 0;
        }
        let Some(k) = crate::progression::skill(skill) else {
            return 0;
        };
        let Some(learn) = self.skill_learning(k.av) else {
            return 0;
        };
        let curve = self.progression_settings().skill_use_curve;
        let was = self.av_base(actor, k.av).unwrap_or(15.0).max(0.0);
        let mut level = was;
        let entry = self.barter.skill_xp.entry(k.av.to_string()).or_insert(0.0);
        *entry = (*entry + xp).min(f32::MAX / 2.0);
        let mut ups = 0;
        while level < MAX_SKILL && ups < MAX_SKILL_UPS {
            let need = skill_cost(&learn, level, curve);
            if !need.is_finite() || need <= 0.0 || *entry < need {
                break;
            }
            *entry -= need;
            level += 1.0;
            ups += 1;
        }
        if level >= MAX_SKILL {
            *entry = 0.0;
        }
        if ups > 0 {
            self.av_set_base(actor, k.av, level);
            self.skill_rose(k.av, was.floor() as u32, level as u32);
        }
        ups
    }

    /// Queues `up` for the game to announce ([`Runtime::take_skill_ups`]).
    pub(crate) fn push_skill_up(&mut self, up: SkillUp) {
        let q = &mut self.barter.skill_ups;
        if q.len() >= MAX_SKILL_UP_QUEUE {
            q.pop_front();
        }
        q.push_back(up);
    }

    /// The player's experience towards `skill`'s next level.
    pub fn skill_xp(&self, skill: &str) -> f32 {
        let name = crate::progression::skill(skill).map_or(skill, |s| s.av);
        self.barter.skill_xp.get(name).copied().unwrap_or(0.0)
    }

    /// The player's share (0 to 1) of the way to `skill`'s next level
    /// (the skill meters); 0 for an actor value that is no skill.
    pub fn skill_progress(&mut self, skill: &str) -> f32 {
        let Some(learn) = self.skill_learning(skill) else {
            return 0.0;
        };
        let curve = self.progression_settings().skill_use_curve;
        let player = self.player;
        let level = self.av_base(player, skill).unwrap_or(15.0).max(0.0);
        let need = skill_cost(&learn, level, curve);
        if level >= MAX_SKILL || !need.is_finite() || need <= 0.0 {
            return 0.0;
        }
        (self.skill_xp(skill) / need).clamp(0.0, 1.0)
    }

    pub(crate) fn progression_snapshot(&self) -> ProgressionSnapshot {
        ProgressionSnapshot {
            level: self.progression.level,
            xp: self.progression.xp,
            perk_points: self.progression.perk_points,
            locks: self.level_locks(),
            trained: self.training.trained,
            legendary: self.training.legendary,
        }
    }

    pub(crate) fn restore_progression(&mut self, s: &ProgressionSnapshot) {
        self.set_level(s.level.clamp(1, MAX_LEVEL));
        self.progression.xp = if s.xp.is_finite() { s.xp.max(0.0) } else { 0.0 };
        self.progression.perk_points = s.perk_points.min(MAX_PERK_POINTS);
        let allowed = self.training_settings().allowed_per_level;
        self.training.trained = s.trained.min(allowed);
        self.training.legendary = s.legendary.map(|n| n.min(crate::training::MAX_LEGENDARY));
        self.training.clear_requests();
        self.hold_level_locks(s.locks.clone());
    }
}

impl Runtime {
    /// `actor`'s level (`GetLevel`): the player's, or a leveled actor's
    /// level where it stands, or its record's.
    pub fn actor_level(&self, actor: GlobalFormId) -> Option<i32> {
        lock(&self.shared).actor_level(actor)
    }

    /// The player's level.
    pub fn player_level(&self) -> u16 {
        lock(&self.shared).player_level()
    }

    /// Sets the player's level (`SetLevel`).
    pub fn set_player_level(&mut self, level: u16) {
        lock(&self.shared).set_player_level(level)
    }

    /// The player's experience towards its next level.
    pub fn player_xp(&self) -> f32 {
        lock(&self.shared).player_xp()
    }

    /// Gives the player experience towards its level.
    pub fn add_player_xp(&mut self, xp: f32) {
        lock(&self.shared).add_player_xp(xp)
    }

    /// The level meter (1 or more when a level-up waits).
    pub fn level_meter(&self) -> f32 {
        lock(&self.shared).level_meter()
    }

    /// Whether a level-up waits for the player's choice.
    pub fn level_up_ready(&self) -> bool {
        lock(&self.shared).level_up_ready()
    }

    /// The player levels up choosing `attribute` ([`crate::progression`]).
    pub fn level_up(&mut self, attribute: Attribute) -> bool {
        lock(&self.shared).level_up(attribute)
    }

    /// The perk points the player has to spend.
    pub fn perk_points(&self) -> u32 {
        lock(&self.shared).perk_points()
    }

    pub fn set_perk_points(&mut self, n: u32) {
        lock(&self.shared).set_perk_points(n)
    }

    /// The progression game settings.
    pub fn progression_settings(&self) -> ProgressionSettings {
        lock(&self.shared).progression_settings()
    }

    /// The learning values of `skill`.
    pub fn skill_learning(&self, skill: &str) -> Option<SkillLearning> {
        lock(&self.shared).skill_learning(skill)
    }

    /// Experience for the player in `skill`; how many levels it gained.
    pub fn advance_skill(&mut self, actor: GlobalFormId, skill: &str, base_xp: f32) -> u32 {
        lock(&self.shared).advance_skill(actor, skill, base_xp)
    }

    /// Raises `actor`'s `skill` to `level`: a skill book, a trainer, a
    /// script. Each level gained counts towards the player's level, and
    /// the experience towards the next one is kept. Returns the levels
    /// gained.
    pub fn raise_skill_to(&mut self, actor: GlobalFormId, skill: &str, level: f32) -> u32 {
        lock(&self.shared).raise_skill_to(actor, skill, level)
    }

    /// The player's experience towards `skill`'s next level.
    pub fn skill_xp(&self, skill: &str) -> f32 {
        lock(&self.shared).skill_xp(skill)
    }

    /// The player's share of the way to `skill`'s next level.
    pub fn skill_progress(&self, skill: &str) -> f32 {
        lock(&self.shared).skill_progress(skill)
    }

    /// Skills that went up since the last take ("Speech has increased to
    /// 16"), with the level meter for each.
    pub fn take_skill_ups(&mut self) -> Vec<SkillUp> {
        lock(&self.shared).barter.skill_ups.drain(..).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn total(learn: &SkillLearning, from: u32, to: u32) -> f64 {
        (from..to)
            .map(|l| f64::from(skill_cost(learn, l as f32, 1.95)))
            .sum()
    }

    #[test]
    fn skill_costs_add_up_to_uesps_totals() {
        // UESP "Skyrim:Leveling", "Total Skill XP needed for 15 -> 100".
        let one_handed = learn(6.3, 0.0, 2.0, 0.0);
        assert!((total(&one_handed, 15, 100) - 528_804.023).abs() < 1.0);
        let sneak = learn(11.25, 0.0, 0.5, 120.0);
        assert!((total(&sneak, 15, 100) - 142_401.006).abs() < 1.0);
    }

    #[test]
    fn a_use_gives_mult_times_base_plus_offset() {
        // UESP's Lockpicking example: 50 base XP at 45 and 10.
        let lock = learn(45.0, 10.0, 0.25, 300.0);
        assert_eq!(use_xp(&lock, 50.0), 2260.0);
    }

    #[test]
    fn levels_cost_75_plus_25_per_level() {
        let s = ProgressionSettings::default();
        assert_eq!(s.level_cost(1), 100.0);
        assert_eq!(s.level_cost(10), 325.0);
        // UESP: 12.5 N² + 62.5 N − 75 in all to reach level N.
        for n in 2u16..60 {
            let sum: f32 = (1..n).map(|l| s.level_cost(l)).sum();
            let n = f32::from(n);
            assert_eq!(sum, 12.5 * n * n + 62.5 * n - 75.0);
        }
    }

    #[test]
    fn the_skills_are_the_eighteen_in_actor_value_order() {
        for (i, s) in SKILLS.iter().enumerate() {
            assert_eq!(crate::actor_values::NAMES[6 + i], s.av);
        }
        assert_eq!(skill("Illusion").map(|s| s.record), Some("AVMysticism"));
        assert!(skill("health").is_none());
    }
}

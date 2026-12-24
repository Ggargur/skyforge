//! Trainers: what they teach, what a training costs, how many the player
//! may take, and legendary skills.
//!
//! Sources: UESP "Skyrim:Trainers" and "Skyrim:Leveling", the Creation Kit
//! wiki (`Game.ShowTrainingMenu`), the xEdit `CLAS` definition, the game
//! settings (`fTrainingMultCost`, `iTrainingExpertCost`,
//! `iTrainingMasterCost`, `iTrainingNumAllowedPerLevel`, which the engine
//! has and a load order may set, `sCanNotTrainAnymore`,
//! `sCanNotTrainHigher`, `sInsufficientGoldToTrain`,
//! `sLegendaryResetConfirm`).
//!
//! # Trainers
//!
//! A trainer is an actor whose class (`CLAS` `DATA`) names a skill it
//! teaches and the highest level it takes the player to (50 for a
//! journeyman, 75 for an expert, 90 for a master; a class with a maximum
//! of 0 trains nothing). The trainer's dialogue topic is data: its
//! fragment calls `Game.ShowTrainingMenu(trainer)`, which queues the actor
//! for the game ([`Runtime::take_training_requests`]) to open the training
//! menu on.
//!
//! # A training
//!
//! One training raises the player's skill by one level, as a skill book
//! does (`State::raise_skill_to`: the skill's level counts towards the
//! player's level, the experience towards the next skill level is kept).
//! It is refused when:
//!
//! - the skill is already at the trainer's maximum (`sCanNotTrainHigher`),
//!   or at 100;
//! - the player has already trained `iTrainingNumAllowedPerLevel` times
//!   ([`TRAININGS_PER_LEVEL`], 5, without the setting) at this level,
//!   whoever trained it (`sCanNotTrainAnymore`); the count starts again
//!   from 0 at each level-up and is saved;
//! - the player has too little gold (`sInsufficientGoldToTrain`).
//!
//! The cost is `fTrainingMultCost` (10) times the skill's current level,
//! plus 50, times 1 up to level 50, `iTrainingExpertCost` (3) above 50
//! and `iTrainingMasterCost` (5) above 75: 10, 30 or 50 times the level,
//! plus 50 (UESP "Skyrim:Trainers": training from 20 to 50 costs
//! 250 + 260 + ... + 540; Faendal at 15 asks 200). The gold leaves the
//! player, and each training adds one to the misc stat "Training
//! Sessions". The 50 added is a constant here: no setting of the load
//! order names it, and it is in the UESP page's formula.
//!
//! # Legendary skills
//!
//! A skill at 100 may be made legendary from the skills menu: its level
//! goes back to [`LEGENDARY_LEVEL`], the perks the player took in its tree
//! are taken away and each one's perk point is given back, and the skill
//! keeps a count of how many times that was done (the skills menu shows
//! it). The experience towards the next level starts again and the player's
//! own level is untouched. It goes back to 15 (UESP "Skyrim:Skills",
//! Legendary Skills; the load order has no setting for it).

use std::collections::VecDeque;

use sky_loadorder::GlobalFormId;

use crate::natives::lock;
use crate::progression::{self, MAX_PERK_POINTS, MAX_SKILL};
use crate::runtime::Runtime;
use crate::state::State;

/// Trainings the player may take at each level when the load order does
/// not set `iTrainingNumAllowedPerLevel`.
pub const TRAININGS_PER_LEVEL: u8 = 5;
/// The most trainings a level may allow (and a save may hold): a
/// setting past it is held to it.
pub const MAX_TRAININGS_PER_LEVEL: u8 = 100;
/// Gold added to every training's cost.
pub const BASE_COST: u32 = 50;
/// The level a legendary skill goes back to.
pub const LEGENDARY_LEVEL: f32 = 15.0;
/// The most times a skill is kept as made legendary.
pub const MAX_LEGENDARY: u8 = 100;
/// Training requests waiting for the game, at most.
pub const MAX_REQUESTS: usize = 8;
/// Above this level the cost is `iTrainingExpertCost` times more.
const EXPERT_ABOVE: f32 = 50.0;
/// Above this level the cost is `iTrainingMasterCost` times more.
const MASTER_ABOVE: f32 = 75.0;

/// The settings a training cost comes from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrainingSettings {
    /// `fTrainingMultCost`.
    pub mult_cost: f32,
    /// `iTrainingExpertCost`.
    pub expert_cost: u32,
    /// `iTrainingMasterCost`.
    pub master_cost: u32,
    /// `iTrainingNumAllowedPerLevel`.
    pub allowed_per_level: u8,
}

impl Default for TrainingSettings {
    /// The values of `Skyrim.esm`.
    fn default() -> Self {
        TrainingSettings {
            mult_cost: 10.0,
            expert_cost: 3,
            master_cost: 5,
            allowed_per_level: TRAININGS_PER_LEVEL,
        }
    }
}

impl TrainingSettings {
    pub fn from_world(world: &sky_world::World<'_>) -> TrainingSettings {
        let d = TrainingSettings::default();
        let raw = sky_world::settings::raw_settings(
            world,
            &[
                "fTrainingMultCost",
                "iTrainingExpertCost",
                "iTrainingMasterCost",
                "iTrainingNumAllowedPerLevel",
            ],
        );
        let int = |i: usize, d: u32| {
            raw[i]
                .map(i32::from_le_bytes)
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or(d)
        };
        TrainingSettings {
            mult_cost: raw[0]
                .map(f32::from_le_bytes)
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(d.mult_cost),
            expert_cost: int(1, d.expert_cost),
            master_cost: int(2, d.master_cost),
            allowed_per_level: raw[3]
                .map(i32::from_le_bytes)
                .map_or(d.allowed_per_level, |v| {
                    v.clamp(0, i32::from(MAX_TRAININGS_PER_LEVEL)) as u8
                }),
        }
    }

    /// What one training costs at skill level `level` (see the module
    /// docs).
    pub fn cost(&self, level: f32) -> u32 {
        let level = if level.is_finite() {
            level.clamp(0.0, MAX_SKILL).floor()
        } else {
            0.0
        };
        let tier = if level > MASTER_ABOVE {
            self.master_cost
        } else if level > EXPERT_ABOVE {
            self.expert_cost
        } else {
            1
        };
        let gold =
            f64::from(self.mult_cost) * f64::from(level) * f64::from(tier) + f64::from(BASE_COST);
        gold.round().min(f64::from(u32::MAX)) as u32
    }
}

/// What an actor teaches.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Trainer {
    pub actor: GlobalFormId,
    /// The skill's actor value name.
    pub skill: &'static str,
    /// The highest level it takes the player to.
    pub max_level: u8,
}

/// Why a training is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrainingRefusal {
    /// The skill is at the trainer's maximum (or at 100).
    TooHigh,
    /// `iTrainingNumAllowedPerLevel` trainings were taken at this level.
    NoneLeft,
    /// The player has too little gold.
    NoGold,
}

/// What the training menu shows and the next training would do.
#[derive(Debug, Clone, PartialEq)]
pub struct TrainingOffer {
    pub trainer: Trainer,
    /// The player's level in the skill.
    pub level: f32,
    /// Toward the next level, 0 to 1.
    pub progress: f32,
    pub cost: u32,
    /// Trainings taken at this level, and how many there may be.
    pub trained: u8,
    pub allowed: u8,
    /// The player's gold.
    pub gold: u32,
    /// Why the next training is refused, if it is.
    pub refusal: Option<TrainingRefusal>,
}

/// A skill made legendary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Legendary {
    /// How many times the skill was made legendary now.
    pub count: u8,
    /// The perk points given back.
    pub refunded: u32,
}

/// Why a skill cannot be made legendary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegendaryRefusal {
    /// Not an actor value that is a skill.
    NotASkill,
    /// The skill is below 100.
    NotMaxed,
    /// It was made legendary [`MAX_LEGENDARY`] times.
    TooMany,
}

#[derive(Debug, Default)]
pub(crate) struct TrainingData {
    settings: Option<TrainingSettings>,
    /// Trainings taken at this level (saved).
    pub(crate) trained: u8,
    /// Times each skill was made legendary, in
    /// [`progression::SKILLS`] order (saved).
    pub(crate) legendary: [u8; 18],
    /// `ShowTrainingMenu` actors for the game; not saved.
    requests: VecDeque<GlobalFormId>,
}

impl TrainingData {
    pub(crate) fn clear_requests(&mut self) {
        self.requests.clear();
    }
}

impl State {
    /// The training game settings (read once).
    pub fn training_settings(&mut self) -> TrainingSettings {
        if let Some(s) = self.training.settings {
            return s;
        }
        let s = TrainingSettings::from_world(&self.world);
        self.training.settings = Some(s);
        s
    }

    /// What `actor` teaches, if it is a trainer.
    pub fn trainer_of(&mut self, actor: GlobalFormId) -> Option<Trainer> {
        let base = self.actor_base(actor)?;
        let stats = sky_world::actor_stats::base_stats(&*self.world, base, actor.0, 1).ok()?;
        let (skill, max_level) = stats.trains?;
        let skill = progression::SKILLS.get(usize::from(skill))?;
        Some(Trainer {
            actor,
            skill: skill.av,
            max_level,
        })
    }

    /// Trainings the player took at its current level.
    pub fn trained_this_level(&self) -> u8 {
        self.training.trained
    }

    /// What training with `actor` would be now; None for an actor that
    /// is no trainer.
    pub fn training_offer(&mut self, actor: GlobalFormId) -> Option<TrainingOffer> {
        let trainer = self.trainer_of(actor)?;
        let player = self.player;
        let level = self.av_base(player, trainer.skill).unwrap_or(15.0).max(0.0);
        let settings = self.training_settings();
        let cost = settings.cost(level);
        let allowed = settings.allowed_per_level;
        let gold_form = self.gold_form();
        let gold = self.item_count(player, gold_form);
        let trained = self.training.trained;
        let refusal = if level >= f32::from(trainer.max_level) || level >= MAX_SKILL {
            Some(TrainingRefusal::TooHigh)
        } else if trained >= allowed {
            Some(TrainingRefusal::NoneLeft)
        } else if gold < cost {
            Some(TrainingRefusal::NoGold)
        } else {
            None
        };
        Some(TrainingOffer {
            trainer,
            level,
            progress: self.skill_progress(trainer.skill),
            cost,
            trained,
            allowed,
            gold,
            refusal,
        })
    }

    /// The player trains with `actor`: the gold is paid and the skill goes
    /// up a level. Returns the offer as it was (its cost is what was
    /// paid), or why not.
    pub fn train(&mut self, actor: GlobalFormId) -> Result<TrainingOffer, TrainingRefusal> {
        let Some(offer) = self.training_offer(actor) else {
            return Err(TrainingRefusal::TooHigh);
        };
        if let Some(why) = offer.refusal {
            return Err(why);
        }
        let player = self.player;
        let gold = self.gold_form();
        if self.remove_item(player, gold, offer.cost) < offer.cost {
            return Err(TrainingRefusal::NoGold);
        }
        self.training.trained = self.training.trained.saturating_add(1);
        self.increment_stat(crate::stats::TRAINING_SESSIONS, 1);
        let to = offer.level.floor() + 1.0;
        self.raise_skill_to(player, offer.trainer.skill, to);
        Ok(offer)
    }

    /// `Game.ShowTrainingMenu` on `actor`: queued for the game.
    pub(crate) fn request_training(&mut self, actor: GlobalFormId) {
        let q = &mut self.training.requests;
        if q.len() >= MAX_REQUESTS {
            q.pop_front();
        }
        q.push_back(actor);
    }

    /// How many times the player made `skill` legendary.
    pub fn legendary_count(&self, skill: &str) -> u8 {
        progression::SKILLS
            .iter()
            .position(|k| k.av.eq_ignore_ascii_case(skill))
            .map_or(0, |i| self.training.legendary[i])
    }

    /// The player makes `skill` legendary (see the module docs).
    pub fn make_legendary(&mut self, skill: &str) -> Result<Legendary, LegendaryRefusal> {
        let at = progression::SKILLS
            .iter()
            .position(|k| k.av.eq_ignore_ascii_case(skill))
            .ok_or(LegendaryRefusal::NotASkill)?;
        let av = progression::SKILLS[at].av;
        let player = self.player;
        if self.av_base(player, av).unwrap_or(0.0) < MAX_SKILL {
            return Err(LegendaryRefusal::NotMaxed);
        }
        if self.training.legendary[at] >= MAX_LEGENDARY {
            return Err(LegendaryRefusal::TooMany);
        }
        // The perks of its tree, every rank taken.
        let mut refunded = 0u32;
        if let Some(tree) = self.perk_tree(av) {
            let firsts: Vec<GlobalFormId> = tree.perk_nodes().filter_map(|n| n.perk).collect();
            for first in firsts {
                for perk in self.perk_ranks(first) {
                    if self.has_perk(player, perk) && self.remove_perk(player, perk) {
                        refunded += 1;
                    }
                }
            }
        }
        self.av_set_base(player, av, LEGENDARY_LEVEL);
        self.barter.skill_xp.remove(av);
        let points = self.perk_points().saturating_add(refunded);
        self.set_perk_points(points.min(MAX_PERK_POINTS));
        let count = &mut self.training.legendary[at];
        *count += 1;
        Ok(Legendary {
            count: *count,
            refunded,
        })
    }
}

impl Runtime {
    /// The training game settings.
    pub fn training_settings(&self) -> TrainingSettings {
        lock(&self.shared).training_settings()
    }

    /// What `actor` teaches, if it is a trainer.
    pub fn trainer_of(&self, actor: GlobalFormId) -> Option<Trainer> {
        lock(&self.shared).trainer_of(actor)
    }

    /// What training with `actor` is now.
    pub fn training_offer(&self, actor: GlobalFormId) -> Option<TrainingOffer> {
        lock(&self.shared).training_offer(actor)
    }

    /// The player trains with `actor`.
    pub fn train(&mut self, actor: GlobalFormId) -> Result<TrainingOffer, TrainingRefusal> {
        lock(&self.shared).train(actor)
    }

    /// Trainings the player took at its current level.
    pub fn trained_this_level(&self) -> u8 {
        lock(&self.shared).trained_this_level()
    }

    /// How many times the player made `skill` legendary.
    pub fn legendary_count(&self, skill: &str) -> u8 {
        lock(&self.shared).legendary_count(skill)
    }

    /// The player makes a skill at 100 legendary.
    pub fn make_legendary(&mut self, skill: &str) -> Result<Legendary, LegendaryRefusal> {
        lock(&self.shared).make_legendary(skill)
    }

    /// Actors scripts asked to train with (`Game.ShowTrainingMenu`) since
    /// the last take, oldest first.
    pub fn take_training_requests(&mut self) -> Vec<GlobalFormId> {
        lock(&self.shared).training.requests.drain(..).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_training_costs_the_multiplier_times_the_level_plus_fifty() {
        let s = TrainingSettings::default();
        // UESP: Faendal at 15 asks 200.
        assert_eq!(s.cost(15.0), 200);
        assert_eq!(s.cost(15.9), 200);
        assert_eq!(s.cost(49.0), 540);
        // UESP's worked example: 20 to 50 is 250 + 260 + ... + 540.
        assert_eq!((20..50).map(|l| s.cost(l as f32)).sum::<u32>(), 11_850);
        // Level 50 is still the journeyman's rate; the expert's is above.
        assert_eq!(s.cost(50.0), 550);
        assert_eq!(s.cost(51.0), 1_580);
        assert_eq!(s.cost(74.0), 2_270);
        assert_eq!(s.cost(75.0), 2_300);
        // Above 75 a master's: five times.
        assert_eq!(s.cost(76.0), 3_850);
        assert_eq!(s.cost(99.0), 5_000);
        assert_eq!(s.cost(100.0), 5_050);
    }

    #[test]
    fn a_cost_stays_a_number() {
        let s = TrainingSettings::default();
        assert_eq!(s.cost(f32::NAN), 50);
        assert_eq!(s.cost(-4.0), 50);
        assert_eq!(s.cost(1e9), 5_050);
        let huge = TrainingSettings {
            mult_cost: f32::MAX,
            expert_cost: u32::MAX,
            master_cost: u32::MAX,
            allowed_per_level: 5,
        };
        assert_eq!(huge.cost(100.0), u32::MAX);
    }
}

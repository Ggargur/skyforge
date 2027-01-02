//! Pickpocketing: the chance to take (or plant) an item on an actor, what
//! success and failure come to, and the Pickpocket experience.
//!
//! Sources: UESP "Skyrim:Pickpocket" (the formula and its game settings,
//! the perks, the two days a victim remembers), "Skyrim:Crime" (25 gold,
//! planting is a crime too), "Skyrim:Leveling" (one base experience per
//! gold of value); the game settings in the load order; the perk records.
//!
//! # Chance
//!
//! ```text
//! chance = (fPickPocketActorSkillBase + skill) × fPickPocketActorSkillMult
//!        + (fPickPocketTargetSkillBase + victim's skill) × fPickPocketTargetSkillMult
//!        + fPickPocketAmountMult × gold + fPickPocketWeightMult × weight
//!        − fPickPocketDetected (when the victim has detected the player)
//! ```
//!
//! then the player's "Mod Pickpocket Chance" perks (Light Fingers, Night
//! Thief, Cutpurse, Keymaster; the victim on their second tab, the item
//! on the third), held to `fPickPocketMinChance`..`fPickPocketMaxChance`
//! (0 to 90). `gold` is the gold taken (none for other items), `weight`
//! the items' weight. TODO(unverified): that the amount term counts gold
//! only (UESP's formula names the gold amount; Light Fingers' text says
//! "item weight and value" reduce the odds, but UESP's table of single
//! items has the weight alone).
//!
//! # Taking and planting
//!
//! A roll under the chance takes the items (stolen, from the victim) or
//! plants them. Equipped items stay unless "Can Pickpocket Equipped
//! Item" lets them go (Misdirection for weapons, Perfect Touch for the
//! rest of a victim that is not essential) and the victim has not
//! detected the player (UESP). A planted poison with "Should Apply
//! Placed Item" (Poisoned) goes on the victim. TODO(unverified): the
//! original's equip check for actors; the game says what an actor
//! wears.
//!
//! A take gives `value × count` base Pickpocket experience (UESP); a
//! plant gives none. TODO(unverified): UESP says experience comes only
//! from items not pickpocketed before.
//!
//! # Getting caught
//!
//! A failed roll is a `Pickpocket` crime against the victim (who saw it,
//! with the other witnesses): its crime faction's bounty (25 gold). The
//! victim then refuses another try for [`CAUGHT_DAYS`] game days (`"
//! has already caught you"`, `sNoPickPocketAgain`); who caught the player
//! when is saved. When no crime faction takes the crime the victim
//! attacks (the game does that).

use std::collections::BTreeMap;

use sky_loadorder::GlobalFormId;
use sky_world::settings::SkillLearning;

use crate::natives::lock;
use crate::state::State;

/// Game days a victim that caught the player refuses another try.
pub const CAUGHT_DAYS: f64 = 2.0;
/// Victims remembered at most.
pub const MAX_CAUGHT: usize = 4096;
/// The Pickpocket actor value.
pub const PICKPOCKET: &str = "pickpocket";

/// The Pickpocket skill's learning values by default (UESP
/// "Skyrim:Leveling").
pub const PICKPOCKET_LEARNING: SkillLearning = SkillLearning {
    use_mult: 8.1,
    use_offset: 0.0,
    improve_mult: 0.25,
    improve_offset: 250.0,
};

/// The `fPickPocket*` game settings (the vanilla values by default).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PickpocketSettings {
    pub actor_skill_base: f32,
    pub actor_skill_mult: f32,
    pub target_skill_base: f32,
    pub target_skill_mult: f32,
    pub amount_mult: f32,
    pub weight_mult: f32,
    pub min_chance: f32,
    pub max_chance: f32,
    pub detected: f32,
}

impl Default for PickpocketSettings {
    fn default() -> Self {
        PickpocketSettings {
            actor_skill_base: 20.0,
            actor_skill_mult: 1.0,
            target_skill_base: 20.0,
            target_skill_mult: -0.25,
            amount_mult: -0.1,
            weight_mult: -4.0,
            min_chance: 0.0,
            max_chance: 90.0,
            detected: 25.0,
        }
    }
}

impl PickpocketSettings {
    /// The settings of the load order, the defaults where it sets none.
    pub fn from_world(world: &sky_world::World<'_>) -> PickpocketSettings {
        let d = PickpocketSettings::default();
        let raw = sky_world::settings::raw_settings(
            world,
            &[
                "fPickPocketActorSkillBase",
                "fPickPocketActorSkillMult",
                "fPickPocketTargetSkillBase",
                "fPickPocketTargetSkillMult",
                "fPickPocketAmountMult",
                "fPickPocketWeightMult",
                "fPickPocketMinChance",
                "fPickPocketMaxChance",
                "fPickPocketDetected",
            ],
        );
        let f = |i: usize, d: f32| {
            raw[i]
                .map(f32::from_le_bytes)
                .filter(|v| v.is_finite())
                .unwrap_or(d)
        };
        PickpocketSettings {
            actor_skill_base: f(0, d.actor_skill_base),
            actor_skill_mult: f(1, d.actor_skill_mult),
            target_skill_base: f(2, d.target_skill_base),
            target_skill_mult: f(3, d.target_skill_mult),
            amount_mult: f(4, d.amount_mult),
            weight_mult: f(5, d.weight_mult),
            min_chance: f(6, d.min_chance),
            max_chance: f(7, d.max_chance),
            detected: f(8, d.detected),
        }
    }

    /// The chance before perks and limits (see the module docs).
    pub fn base_chance(
        &self,
        skill: f32,
        target_skill: f32,
        gold: u32,
        weight: f32,
        detected: bool,
    ) -> f32 {
        let v = (self.actor_skill_base + skill) * self.actor_skill_mult
            + (self.target_skill_base + target_skill) * self.target_skill_mult
            + self.amount_mult * gold as f32
            + self.weight_mult * weight.max(0.0)
            - if detected { self.detected } else { 0.0 };
        if v.is_finite() { v } else { self.min_chance }
    }

    /// `chance` held to the limits.
    pub fn limit(&self, chance: f32) -> f32 {
        if chance.is_finite() {
            chance.clamp(self.min_chance, self.max_chance.max(self.min_chance))
        } else {
            self.min_chance
        }
    }
}

/// What a pickpocketing try came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pickpocketed {
    /// Taken: `count` items, now stolen.
    Taken { count: u32, skill_ups: u32 },
    /// Planted on the victim.
    Placed { count: u32 },
    /// Caught: the menu closes. The bounty, when a crime faction took it.
    Caught { crime: Option<(GlobalFormId, u32)> },
    /// The victim caught the player lately and will not be tried again.
    Refused,
    /// It is worn, and no perk lets it go; or there is nothing to move.
    NotAllowed,
}

/// Saved pickpocketing state ([`crate::RuntimeSnapshot::pickpocket`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PickpocketSnapshot {
    /// Victims that caught the player and the game day they did, sorted.
    pub caught: Vec<(GlobalFormId, f64)>,
}

#[derive(Debug, Default)]
pub(crate) struct PickpocketData {
    settings: Option<PickpocketSettings>,
    pub(crate) caught: BTreeMap<GlobalFormId, f64>,
}

impl PickpocketSnapshot {
    /// Whether the game day a victim caught the player on may be saved.
    pub fn check_day(day: f64) -> Result<(), String> {
        if !day.is_finite() {
            return Err(format!("caught on day {day}"));
        }
        Ok(())
    }

    /// Whether a save may hold this: what a decoder refuses. A day that
    /// is not a finite number, a victim twice (the list is by victim, in
    /// order) and more than [`MAX_CAUGHT`]. [`crate::Runtime::restore`]
    /// drops what does not pass instead.
    pub fn check(&self) -> Result<(), String> {
        for &(_, day) in &self.caught {
            Self::check_day(day)?;
        }
        if self.caught.len() > MAX_CAUGHT {
            return Err(format!("{} pickpocket victims", self.caught.len()));
        }
        if self.caught.windows(2).any(|w| w[0].0 >= w[1].0) {
            return Err("a pickpocket victim twice".into());
        }
        Ok(())
    }
}

impl PickpocketData {
    pub(crate) fn snapshot(&self) -> PickpocketSnapshot {
        PickpocketSnapshot {
            caught: self.caught.iter().map(|(&a, &d)| (a, d)).collect(),
        }
    }

    pub(crate) fn restore(&mut self, s: &PickpocketSnapshot) {
        self.caught = s
            .caught
            .iter()
            .filter(|(_, d)| PickpocketSnapshot::check_day(*d).is_ok())
            .take(MAX_CAUGHT)
            .copied()
            .collect();
    }
}

/// One pickpocketing try, as the game asks it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PickpocketTry {
    pub victim: GlobalFormId,
    pub form: GlobalFormId,
    pub count: u32,
    /// Planting the player's items, not taking the victim's.
    pub placing: bool,
    /// The victim has detected the player.
    pub detected: bool,
    /// The victim wears it.
    pub equipped: bool,
}

impl State {
    /// The pickpocketing game settings (read once).
    pub fn pickpocket_settings(&mut self) -> PickpocketSettings {
        if let Some(s) = self.pickpocket.settings {
            return s;
        }
        let s = PickpocketSettings::from_world(&self.world);
        self.pickpocket.settings = Some(s);
        s
    }

    /// The chance (percent) of `t` (see the module docs).
    pub fn pickpocket_chance(&mut self, t: &PickpocketTry) -> f32 {
        use sky_records::perk::entry_point as ep;
        let s = self.pickpocket_settings();
        let player = self.player;
        let skill = self.av_get(player, PICKPOCKET).unwrap_or(15.0);
        let target = self.av_get(t.victim, PICKPOCKET).unwrap_or(15.0);
        let gold = if t.form == self.gold_form() {
            t.count
        } else {
            0
        };
        let weight = self
            .item_info(t.form)
            .map_or(0.0, |i| i.weight.max(0.0) * t.count as f32);
        let base = s.base_chance(skill, target, gold, weight, t.detected);
        let tabs = [Some(t.victim), Some(t.form)];
        let with_perks = self.perk_value(player, ep::MOD_PICKPOCKET_CHANCE, base, tabs);
        s.limit(with_perks)
    }

    /// Whether the player's perks let it take `form` that `victim` wears.
    pub fn can_pickpocket_equipped(&mut self, victim: GlobalFormId, form: GlobalFormId) -> bool {
        use sky_records::perk::entry_point as ep;
        let player = self.player;
        let tabs = [Some(victim), Some(form)];
        self.perk_value(player, ep::CAN_PICKPOCKET_EQUIPPED_ITEM, 0.0, tabs) > 0.0
    }

    /// Whether `victim` caught the player within [`CAUGHT_DAYS`].
    pub fn pickpocket_refused(&self, victim: GlobalFormId) -> bool {
        let now = self.clock_game / 24.0;
        self.pickpocket
            .caught
            .get(&victim)
            .is_some_and(|&d| now - d < CAUGHT_DAYS)
    }

    /// The player tries `t`, seen by `witnesses` (see the module docs).
    pub fn pickpocket(&mut self, t: &PickpocketTry, witnesses: &[GlobalFormId]) -> Pickpocketed {
        use sky_records::perk::entry_point as ep;
        if self.pickpocket_refused(t.victim) {
            return Pickpocketed::Refused;
        }
        let player = self.player;
        let from = if t.placing { player } else { t.victim };
        if t.count == 0 || self.item_count(from, t.form) == 0 {
            return Pickpocketed::NotAllowed;
        }
        if !t.placing
            && t.equipped
            && (t.detected || !self.can_pickpocket_equipped(t.victim, t.form))
        {
            return Pickpocketed::NotAllowed;
        }
        let chance = self.pickpocket_chance(t);
        if self.random_fraction() * 100.0 >= chance {
            return self.pickpocket_caught(t.victim, witnesses);
        }
        if t.placing {
            let moved = self.transfer(player, t.victim, t.form, t.count);
            if moved > 0 {
                self.story_moved(player, t.victim, t.form, false);
            }
            let poison = self
                .item_info(t.form)
                .is_some_and(|i| i.kind == sky_world::items::ItemType::Poison);
            let tabs = [Some(t.victim), Some(t.form)];
            if poison
                && moved > 0
                && self.perk_value(player, ep::SHOULD_APPLY_PLACED_ITEM, 0.0, tabs) > 0.0
                && let Some(item) = self.magic_item(t.form)
            {
                self.remove_item(t.victim, t.form, 1);
                self.apply_magic(crate::magic::Cast {
                    item: &item,
                    target: t.victim,
                    caster: Some(player),
                    seconds: None,
                    splash: false,
                });
            }
            return Pickpocketed::Placed { count: moved };
        }
        let moved = self.transfer_stolen(t.victim, player, t.form, t.count);
        if moved > 0 {
            self.story_moved(t.victim, player, t.form, true);
            // TODO(unverified): whether a pocket counts each take or once.
            self.increment_stat("Pockets Picked", 1);
            self.increment_stat("Items Pickpocketed", count_stat(moved));
        }
        let value = self.item_info(t.form).map_or(0, |i| i.value.max(0));
        // TODO(unverified): Skyrim.esm has `fPickpocketSkillUsesCurve`
        // (0.8), likely an exponent on the value; not read until checked
        // against UESP "Leveling" (#150). Linear in the value for now.
        let xp = value as f32 * moved as f32;
        let skill_ups = self.advance_skill(player, PICKPOCKET, xp);
        Pickpocketed::Taken {
            count: moved,
            skill_ups,
        }
    }

    /// `victim` caught the player: the crime, and no more tries for a
    /// while.
    fn pickpocket_caught(
        &mut self,
        victim: GlobalFormId,
        witnesses: &[GlobalFormId],
    ) -> Pickpocketed {
        let now = self.clock_game / 24.0;
        if self.pickpocket.caught.len() < MAX_CAUGHT || self.pickpocket.caught.contains_key(&victim)
        {
            self.pickpocket.caught.insert(victim, now);
        }
        let mut seen: Vec<GlobalFormId> = witnesses.to_vec();
        if !seen.contains(&victim) {
            seen.push(victim);
        }
        let crime = self.commit_crime(crate::crime::CrimeKind::Pickpocket, victim, &seen);
        Pickpocketed::Caught { crime }
    }
}

/// A count as a stat takes it.
fn count_stat(n: u32) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

impl crate::Runtime {
    /// The pickpocketing game settings.
    pub fn pickpocket_settings(&self) -> PickpocketSettings {
        lock(&self.shared).pickpocket_settings()
    }

    /// The chance (percent) of `t`.
    pub fn pickpocket_chance(&self, t: &PickpocketTry) -> f32 {
        lock(&self.shared).pickpocket_chance(t)
    }

    /// Whether the player's perks let it take `form` that `victim` wears.
    pub fn can_pickpocket_equipped(&self, victim: GlobalFormId, form: GlobalFormId) -> bool {
        lock(&self.shared).can_pickpocket_equipped(victim, form)
    }

    /// Whether `victim` caught the player lately.
    pub fn pickpocket_refused(&self, victim: GlobalFormId) -> bool {
        lock(&self.shared).pickpocket_refused(victim)
    }

    /// The player tries `t` (`State::pickpocket`).
    pub fn pickpocket(&mut self, t: &PickpocketTry, witnesses: &[GlobalFormId]) -> Pickpocketed {
        lock(&self.shared).pickpocket(t, witnesses)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// UESP's worked figures: `15 + skill − target / 4` before the rest.
    #[test]
    fn the_base_chance_follows_uesp() {
        let s = PickpocketSettings::default();
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(near(s.base_chance(15.0, 15.0, 0, 0.0, false), 26.25));
        assert!(near(s.base_chance(100.0, 100.0, 0, 0.0, false), 90.0));
        // 4 per unit of weight, a tenth per gold, 25 when detected.
        assert!(near(s.base_chance(50.0, 20.0, 0, 2.5, false), 50.0));
        assert!(near(s.base_chance(50.0, 20.0, 100, 0.0, true), 25.0));
        assert_eq!(s.limit(120.0), 90.0);
        assert_eq!(s.limit(-5.0), 0.0);
        assert_eq!(s.limit(f32::NAN), 0.0);
    }
}

//! The misc stats the journal's General page lists (`Game.QueryStat`,
//! `Game.IncrementStat`), and the kill counters the player's kills add
//! to.
//!
//! # Model (CK wiki `Game.psc` `QueryStat`/`IncrementStat`, UESP
//! "Skyrim:Stats")
//!
//! A stat is a number by name (any case); one never counted reads 0.
//! When the player kills an actor (it is the killer `Kill` names, or the
//! blow's attacker) one kill counter goes up by the actor's type keyword,
//! its own or its race's, the first of [`KILL_STATS`] it has: "Undead
//! Killed", "Daedra Killed", "Automatons Killed", "People Killed",
//! "Animals Killed", "Creatures Killed".
//!
//! The player's progression counts too ([`crate::progression`]): each
//! level a skill of the player's goes up adds one to
//! [`SKILL_INCREASES`], each level-up one to [`LEVEL_INCREASES`].
//!
//! The other stats the port counts itself are added where the event
//! happens, once each (the table in `docs/ui.md`, "General stats").
//! [`DAYS_PASSED`] is read off the clock.
//!
//! TODO(unverified): the order the keywords are tried in (a draugr is
//! both `ActorTypeUndead` and `ActorTypeNPC`; here it is undead; UESP
//! "Skyrim:Statistics" only says that creatures exclude the undead), and
//! that kills by the player's followers or summons do not count (the same
//! page counts theirs for the murders of non-hostile people).

use sky_loadorder::GlobalFormId;
use sky_records::RecordView;
use sky_records::items::Kywd;

use crate::state::State;

/// Actor type keyword (editor id) and the stat a kill of one adds to,
/// in the order they are tried.
pub const KILL_STATS: [(&str, &str); 6] = [
    ("ActorTypeUndead", "Undead Killed"),
    ("ActorTypeDaedra", "Daedra Killed"),
    ("ActorTypeDwarven", "Automatons Killed"),
    ("ActorTypeNPC", "People Killed"),
    ("ActorTypeAnimal", "Animals Killed"),
    ("ActorTypeCreature", "Creatures Killed"),
];

/// The stat each skill level the player gains adds to.
pub const SKILL_INCREASES: &str = "Skill Increases";
/// The stat each training with a trainer adds to.
pub const TRAINING_SESSIONS: &str = "Training Sessions";
/// The stat each level-up of the player's adds to.
pub const LEVEL_INCREASES: &str = "Level Increases";

/// Counted by the game's scripts: `AchievementsScript.IncSideQuests`,
/// which the stage fragments of most side quests call.
const SIDE_QUESTS: &str = "Side Quests Completed";

/// Computed from the clock, not counted.
pub const DAYS_PASSED: &str = "Days Passed";

/// The General Stats page: the lines of its six categories (General,
/// Quest, Combat, Magic, Crafting, Crime, the order `quest_journal.swf`
/// has them in), each in order. The names are those of the game's
/// `interface/translate_english.txt` and of `QueryStat` (the Creation Kit
/// wiki's list, read through papyrus.bellcube.dev). TODO(unverified):
/// where one category ends and the next begins (excerpts of web
/// searches place only some lines).
pub const PAGE: [&[&str]; 6] = [
    &[
        "Locations Discovered",
        "Dungeons Cleared",
        DAYS_PASSED,
        "Hours Slept",
        "Hours Waiting",
        "Standing Stones Found",
        "Gold Found",
        "Most Gold Carried",
        "Chests Looted",
        SKILL_INCREASES,
        "Skill Books Read",
        "Food Eaten",
        TRAINING_SESSIONS,
        "Books Read",
        "Horses Owned",
        "Houses Owned",
        "Stores Invested In",
        "Barters",
        "Persuasions",
        "Bribes",
        "Intimidations",
        "Diseases Contracted",
        "Days as a Vampire",
        "Days as a Werewolf",
        "Necks Bitten",
        "Vampirism Cures",
        "Werewolf Transformations",
        "Mauls",
    ],
    &[
        "Quests Completed",
        "Misc Objectives Completed",
        "Main Quests Completed",
        "Side Quests Completed",
        "The Companions Quests Completed",
        "College of Winterhold Quests Completed",
        "Thieves' Guild Quests Completed",
        "The Dark Brotherhood Quests Completed",
        "Civil War Quests Completed",
        "Daedric Quests Completed",
        "Dawnguard Quests Completed",
        "Dragonborn Quests Completed",
        "Questlines Completed",
    ],
    &[
        "People Killed",
        "Animals Killed",
        "Creatures Killed",
        "Undead Killed",
        "Daedra Killed",
        "Automatons Killed",
        "Favorite Weapon",
        "Critical Strikes",
        "Sneak Attacks",
        "Backstabs",
        "Weapons Disarmed",
        "Brawls Won",
        "Bunnies Slaughtered",
    ],
    &[
        "Spells Learned",
        "Favorite Spell",
        "Favorite School",
        "Dragon Souls Collected",
        "Words Of Power Learned",
        "Words Of Power Unlocked",
        "Shouts Learned",
        "Shouts Unlocked",
        "Shouts Mastered",
        "Times Shouted",
        "Favorite Shout",
    ],
    &[
        "Soul Gems Used",
        "Souls Trapped",
        "Magic Items Made",
        "Weapons Improved",
        "Weapons Made",
        "Armor Improved",
        "Armor Made",
        "Potions Mixed",
        "Potions Used",
        "Poisons Mixed",
        "Poisons Used",
        "Ingredients Harvested",
        "Ingredients Eaten",
        "Nirnroots Found",
        "Wings Plucked",
    ],
    &[
        "Total Lifetime Bounty",
        "Largest Bounty",
        "Locks Picked",
        "Pockets Picked",
        "Items Pickpocketed",
        "Times Jailed",
        "Days Jailed",
        "Fines Paid",
        "Jail Escapes",
        "Items Stolen",
        "Assaults",
        "Murders",
        "Horses Stolen",
        "Trespasses",
        "Eastmarch Bounty",
        "Falkreath Bounty",
        "Haafingar Bounty",
        "Hjaalmarch Bounty",
        "The Pale Bounty",
        "The Reach Bounty",
        "The Rift Bounty",
        "Tribal Orcs Bounty",
        "Whiterun Bounty",
        "Winterhold Bounty",
    ],
];

/// The stat of the quests of a `QUST` type that is completed (UESP's
/// quest record types); none for a type with no line of its own that is
/// certain (none, miscellaneous).
fn quest_stat(kind: u32) -> Option<&'static str> {
    Some(match kind {
        1 => "Main Quests Completed",
        2 => "College of Winterhold Quests Completed",
        3 => "Thieves' Guild Quests Completed",
        4 => "The Dark Brotherhood Quests Completed",
        5 => "The Companions Quests Completed",
        7 => "Daedric Quests Completed",
        8 => SIDE_QUESTS,
        9 => "Civil War Quests Completed",
        10 => "Dawnguard Quests Completed",
        11 => "Dragonborn Quests Completed",
        _ => return None,
    })
}

/// Most stats kept: a script can name any.
pub const MAX_STATS: usize = 512;

/// The stat a kill of an actor with these type keywords (editor ids,
/// any case) adds to.
pub fn kill_stat<'k>(keywords: impl IntoIterator<Item = &'k str> + Clone) -> Option<&'static str> {
    KILL_STATS.iter().find_map(|(k, stat)| {
        keywords
            .clone()
            .into_iter()
            .any(|w| w.eq_ignore_ascii_case(k))
            .then_some(*stat)
    })
}

impl State {
    /// `QueryStat`: 0 for a stat never counted.
    pub fn query_stat(&self, name: &str) -> i32 {
        // TODO(unverified): whole days of `GameDaysPassed`.
        if name.eq_ignore_ascii_case(DAYS_PASSED) {
            return (self.clock_game / 24.0).floor() as i32;
        }
        self.actors
            .stats
            .get(&name.to_ascii_lowercase())
            .copied()
            .unwrap_or(0)
    }

    /// `IncrementStat`: adds `by` (saturating); a new name past
    /// [`MAX_STATS`] is ignored.
    pub fn increment_stat(&mut self, name: &str, by: i32) {
        let key = name.to_ascii_lowercase();
        if !self.actors.stats.contains_key(&key) && self.actors.stats.len() >= MAX_STATS {
            return;
        }
        let v = self.actors.stats.entry(key).or_insert(0);
        *v = v.saturating_add(by);
    }

    /// Completes `quest`, counting it the first time it ever is (UESP
    /// "Companions": a radiant quest done again "counts as 1"): only one with
    /// objectives (the Civil War has two dozen controller quests with
    /// none) and a type with a stat of its own ([`SIDE_QUESTS`] is left
    /// to the scripts). TODO(unverified): what the original counts as a
    /// quest.
    pub(crate) fn complete_quest(&mut self, quest: GlobalFormId) {
        let counted = self.earlier_runs.get(&quest).is_some_and(|r| r.counted);
        let state = self.quest_state(quest);
        if std::mem::replace(&mut state.completed, true) || counted {
            return;
        }
        let kind = self
            .quest_def(quest)
            .filter(|d| !d.objectives.is_empty())
            .and_then(|d| quest_stat(d.data.quest_type));
        if let Some(stat) = kind {
            self.increment_stat("Quests Completed", 1);
            if stat != SIDE_QUESTS {
                self.increment_stat(stat, 1);
            }
        }
    }

    /// The player killed `actor`: its kill counter goes up.
    pub(crate) fn count_kill(&mut self, actor: GlobalFormId) {
        let kinds = self.kill_keywords();
        let mut have: Vec<GlobalFormId> = self.keywords(actor);
        if let Some(race) = self.actor_race(actor) {
            have.extend(self.keywords(race));
        }
        let names: Vec<&str> = kinds
            .iter()
            .filter(|(id, _)| have.contains(id))
            .map(|(_, n)| *n)
            .collect();
        if let Some(stat) = kill_stat(names.iter().copied()) {
            self.increment_stat(stat, 1);
        }
    }

    /// The keywords of [`KILL_STATS`] by id, read once.
    fn kill_keywords(&mut self) -> Vec<(GlobalFormId, &'static str)> {
        if self.actors.kill_keywords.is_none() {
            let world = self.world.clone();
            let mut found = Vec::new();
            for id in world.ids_with_signature(*b"KYWD") {
                let name = world
                    .with_record(id, |info, body| {
                        let k = Kywd::decode(body, info.localized).ok()?;
                        KILL_STATS
                            .iter()
                            .find(|(e, _)| k.edid.eq_ignore_ascii_case(e))
                            .map(|(e, _)| *e)
                    })
                    .and_then(|r| r.ok())
                    .flatten();
                if let Some(n) = name {
                    found.push((id, n));
                }
            }
            self.actors.kill_keywords = Some(found);
        }
        self.actors.kill_keywords.clone().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kill_counts_by_the_first_type_keyword() {
        assert_eq!(kill_stat(["ActorTypeNPC"]), Some("People Killed"));
        // A draugr: undead first.
        assert_eq!(
            kill_stat(["ActorTypeNPC", "ActorTypeUndead"]),
            Some("Undead Killed")
        );
        assert_eq!(kill_stat(["actortypeanimal"]), Some("Animals Killed"));
        assert_eq!(
            kill_stat(["ActorTypeCreature", "ActorTypeDwarven"]),
            Some("Automatons Killed")
        );
        assert_eq!(kill_stat(["ActorTypeDaedra"]), Some("Daedra Killed"));
        assert_eq!(kill_stat(["ActorTypeCreature"]), Some("Creatures Killed"));
        assert_eq!(kill_stat(["ActorTypeGhost"]), None);
        assert_eq!(kill_stat(Vec::<&str>::new()), None);
    }
}

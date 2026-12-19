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
//! TODO(unverified): the order the keywords are tried in (a draugr is
//! both `ActorTypeUndead` and `ActorTypeNPC`; here it is undead), and
//! that kills by the player's followers or summons do not count.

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

//! How one actor regards another, and how many of the player's blows a
//! friend takes.
//!
//! In a fight a relationship (a script's rank, else a `RELA` record)
//! overrides the factions (CK wiki "Relationship",
//! <https://ck.uesp.net/wiki/Relationship>): lover and ally count as a
//! faction's ally, confidant and friend as its friend, acquaintance,
//! rival and foe as neutral, enemy and archnemesis as enemy
//! ([`reaction_of_rank`]). Without one, the factions decide
//! (`State::actor_reaction`). One thing comes before an unfriendly
//! relationship: the truce a quest's alias factions make between the two,
//! so that a personal enmity does not break it. TODO(unverified): no page
//! says how the two weigh.
//!
//! Friendly fire follows the table of the CK wiki's "Friendly Fire"
//! (<https://ck.uesp.net/wiki/Friendly_Fire>): a friend of the player
//! takes `iFriendHitCombatAllowed` blows in a fight and
//! `iFriendHitNonCombatAllowed` outside one, an ally (a teammate too)
//! `iAllyHit...`; a blow is forgotten after `fFriendHitTimer` seconds,
//! one within `fFriendMinimumLastHitTime` of the last is not counted, and
//! 1000 or more allowed is any number. The count never passes 1 there, so
//! a fight's stray blows do not turn an ally on the player after it.
//! `IgnoreFriendlyHits` takes them all. The load order's settings win over
//! the page's values (`Skyrim.esm` sets `iFriendHitCombatAllowed` to 4,
//! and none of the other five). The count is not saved: it lives seconds.
//! TODO(unverified): that being "in combat" is having a combat target
//! other than the player, that the blow counts for the limit of the state
//! the friend is in when it lands, and that the 1 outlasts the fight.

use std::collections::HashMap;

use sky_loadorder::GlobalFormId;
use sky_records::social::{REACTION_ALLY, REACTION_ENEMY, REACTION_FRIEND, REACTION_NEUTRAL};
use sky_world::World;

use crate::natives::lock;
use crate::state::State;

/// From this many allowed blows on, any number is (CK wiki "Friendly
/// Fire"); also the most blows kept of one victim.
const ANY_HITS: u32 = 1000;

/// Whether an actor of `aggression` attacks on sight one it regards with
/// `reaction` (CK wiki "AI Data Tab"
/// <https://ck.uesp.net/wiki/AI_Data_Tab>: 1 aggressive, enemies; 2 very
/// aggressive, enemies and neutrals; 3 frenzied, anyone, friends and
/// allies too, as "Relationship" and "Faction" say).
pub fn attacks_on_sight(aggression: f32, reaction: u32) -> bool {
    match aggression as i32 {
        i32::MIN..=0 => false,
        1 => reaction == REACTION_ENEMY,
        2 => matches!(reaction, REACTION_ENEMY | REACTION_NEUTRAL),
        _ => true,
    }
}

/// The reaction a relationship of `rank` (4 lover to -4 archnemesis)
/// counts as.
pub fn reaction_of_rank(rank: i32) -> u32 {
    match rank {
        3.. => REACTION_ALLY,
        1 | 2 => REACTION_FRIEND,
        -2..=0 => REACTION_NEUTRAL,
        _ => REACTION_ENEMY,
    }
}

/// The friendly fire game settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FriendHitSettings {
    pub timer: f32,
    pub gap: f32,
    /// Blows allowed: (in a fight, outside one).
    pub friend: (u32, u32),
    pub ally: (u32, u32),
}

impl Default for FriendHitSettings {
    /// The CK wiki "Friendly Fire" values, for what the load order lacks.
    fn default() -> Self {
        FriendHitSettings {
            timer: 10.0,
            gap: 0.5,
            friend: (3, 0),
            ally: (1000, 3),
        }
    }
}

impl FriendHitSettings {
    pub fn from_world(world: &World<'_>) -> FriendHitSettings {
        let raw = sky_world::settings::raw_settings(
            world,
            &[
                "fFriendHitTimer",
                "fFriendMinimumLastHitTime",
                "iFriendHitCombatAllowed",
                "iFriendHitNonCombatAllowed",
                "iAllyHitCombatAllowed",
                "iAllyHitNonCombatAllowed",
            ],
        );
        let d = FriendHitSettings::default();
        let float = |i: usize, d: f32| {
            raw[i]
                .map(f32::from_le_bytes)
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(d)
        };
        let int = |i: usize, d: u32| {
            raw[i].map_or(d, |b| {
                i32::from_le_bytes(b).clamp(0, ANY_HITS as i32) as u32
            })
        };
        FriendHitSettings {
            timer: float(0, d.timer),
            gap: float(1, d.gap),
            friend: (int(2, d.friend.0), int(3, d.friend.1)),
            ally: (int(4, d.ally.0), int(5, d.ally.1)),
        }
    }
}

/// The player's recent blows on its friends.
#[derive(Debug, Default)]
pub(crate) struct FriendHits {
    pub settings: FriendHitSettings,
    /// Seconds since each counted blow, by victim, the oldest first.
    hits: HashMap<GlobalFormId, Vec<f32>>,
}

impl FriendHits {
    /// Counts a blow on `victim`: alone where `any` number is allowed.
    fn add(&mut self, victim: GlobalFormId, any: bool) {
        let gap = self.settings.gap;
        let ages = self.hits.entry(victim).or_default();
        if ages.last().is_some_and(|&a| a < gap) {
            return;
        }
        if any {
            ages.clear();
        }
        // Past the largest finite limit another blow says nothing.
        let s = self.settings;
        let most = [s.friend.0, s.friend.1, s.ally.0, s.ally.1]
            .into_iter()
            .filter(|&n| n < ANY_HITS)
            .max()
            .unwrap_or(0);
        if ages.len() > most as usize {
            ages.remove(0);
        }
        ages.push(0.0);
    }

    fn age(&mut self, dt: f32) {
        let timer = self.settings.timer;
        self.hits.retain(|_, ages| {
            ages.iter_mut().for_each(|a| *a += dt);
            ages.retain(|&a| a < timer);
            !ages.is_empty()
        });
    }

    pub(crate) fn clear(&mut self) {
        self.hits.clear();
    }
}

impl State {
    /// How `a` regards `b`: by their relationship if there is one, else
    /// by their factions (see the module docs).
    pub fn regard(&mut self, a: GlobalFormId, b: GlobalFormId) -> u32 {
        let Some(rank) = self.relationship(a, b) else {
            return self.actor_reaction(a, b);
        };
        match reaction_of_rank(rank) {
            r @ (REACTION_ALLY | REACTION_FRIEND) => r,
            r => self.truce(a, b).unwrap_or(r),
        }
    }

    /// The blows `victim` is allowed, (in a fight, outside one), when it
    /// is a friend or an ally of the player.
    fn allowed_hits(&mut self, victim: GlobalFormId) -> Option<(u32, u32)> {
        let s = self.actors.friend_hits.settings;
        if self.is_teammate(victim) {
            return Some(s.ally);
        }
        match self.regard(victim, self.player) {
            REACTION_ALLY => Some(s.ally),
            REACTION_FRIEND => Some(s.friend),
            _ => None,
        }
    }

    /// The blows allowed now: whether `victim` fights someone else than
    /// the player picks which.
    fn allowed_now(&mut self, victim: GlobalFormId) -> Option<u32> {
        let (fighting, calm) = self.allowed_hits(victim)?;
        let in_fight = self.combat_target(victim).is_some_and(|t| t != self.player);
        Some(if in_fight { fighting } else { calm })
    }

    /// A blow of `attacker` landed on `victim`: counted when it is the
    /// player's on a friend or an ally that does not fight it.
    pub(crate) fn count_friend_hit(&mut self, attacker: GlobalFormId, victim: GlobalFormId) {
        if attacker == self.player
            && victim != self.player
            && self.combat_target(victim) != Some(attacker)
            && let Some(allowed) = self.allowed_now(victim)
        {
            self.actors.friend_hits.add(victim, allowed >= ANY_HITS);
        }
    }

    /// `GetFriendHit`: the player's counted blows on `victim`; 1 at most
    /// where any number is allowed.
    pub(crate) fn friend_hit_count(&mut self, victim: GlobalFormId) -> u32 {
        let n = self
            .actors
            .friend_hits
            .hits
            .get(&victim)
            .map_or(0, Vec::len) as u32;
        if n > 1 && self.allowed_now(victim).is_some_and(|a| a >= ANY_HITS) {
            return 1;
        }
        n
    }

    /// Whether `victim` takes the blows `attacker` has dealt it without
    /// turning on it; None when friendly fire is not at stake (not the
    /// player, or neither friend nor ally).
    fn forgives(&mut self, victim: GlobalFormId, attacker: GlobalFormId) -> Option<bool> {
        if attacker != self.player || victim == self.player {
            return None;
        }
        let allowed = self.allowed_now(victim)?;
        let ignores = self
            .reference(victim)
            .is_some_and(|r| r.ignores_friendly_hits);
        Some(ignores || allowed >= ANY_HITS || self.friend_hit_count(victim) <= allowed)
    }
}

impl crate::Runtime {
    /// How `a` regards `b`: the relationship if there is one, else the
    /// factions; 0 neutral, 1 enemy, 2 ally, 3 friend.
    pub fn regard(&self, a: GlobalFormId, b: GlobalFormId) -> u32 {
        lock(&self.shared).regard(a, b)
    }

    /// A blow of `attacker` on `victim` that did not go through
    /// [`crate::Runtime::hit`] (a spell's). One within the gap of the
    /// last is not counted twice.
    pub fn count_friend_hit(&mut self, attacker: GlobalFormId, victim: GlobalFormId) {
        lock(&self.shared).count_friend_hit(attacker, victim);
    }

    /// Whether `victim` takes `attacker`'s counted blows; None when
    /// friendly fire is not at stake.
    pub fn forgives(&self, victim: GlobalFormId, attacker: GlobalFormId) -> Option<bool> {
        lock(&self.shared).forgives(victim, attacker)
    }

    /// `seconds` of play pass for the counted friendly blows.
    pub fn age_friend_hits(&mut self, seconds: f32) {
        lock(&self.shared).actors.friend_hits.age(seconds);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_count_as_their_groups() {
        let got: Vec<u32> = (-4..=4).map(reaction_of_rank).collect();
        let (n, e, a, f) = (
            REACTION_NEUTRAL,
            REACTION_ENEMY,
            REACTION_ALLY,
            REACTION_FRIEND,
        );
        assert_eq!(got, [e, e, n, n, n, f, f, a, a]);
    }

    #[test]
    fn the_blows_kept_stay_bounded_and_expire() {
        let mut h = FriendHits::default();
        let v = GlobalFormId(1);
        for _ in 0..5000 {
            h.add(v, false);
            h.age(0.5);
        }
        assert_eq!(h.hits[&v].len(), 4);
        h.add(v, true);
        assert_eq!(h.hits[&v], [0.0], "one where any number is allowed");
        h.age(100.0);
        assert!(h.hits.is_empty());
    }
}

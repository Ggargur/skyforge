//! The player's teammates (`Actor.SetPlayerTeammate`): followers. Only
//! the flag is here; following is the AI package of the quest alias the
//! actor fills, and the host brings a follower along and has it fight.
//!
//! # Model
//!
//! - `Actor.SetPlayerTeammate(abPlayerTeammate = true, abCanDoFavor =
//!   true)` and `IsPlayerTeammate()` (the vanilla `Actor` script).
//!   Favours are [`crate::favor`]'s, trading with a teammate is
//!   [`crate::followers`]'s.
//! - Condition `GetPlayerTeammate` is 1 for a teammate;
//!   `GetPlayerTeammateCount` counts the teammates alive and enabled.
//!   TODO(unverified): whether the original counts the dead and disabled.
//! - A follower told to wait has the actor value `WaitingForPlayer` set
//!   (the vanilla `DialogueFollowerScript`).
//! - A teammate is the player's ally (CK wiki "SetPlayerTeammate", the
//!   console function) and sneaks with the player (CK wiki
//!   "SetPlayerTeammate - Actor"); the host does both.
//! - A dead one that respawns is a teammate no longer. TODO(unverified).

use std::collections::BTreeSet;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};

use crate::Runtime;
use crate::natives::{boolean, lock, this_ref};
use crate::state::State;

/// Teammates kept at most (vanilla has a follower and an animal, plus
/// quest escorts).
pub const MAX_TEAMMATES: usize = 64;

/// The actor value of a follower told to wait.
pub(crate) const WAITING: &str = "waitingforplayer";

/// Whether a save may hold `list` as the teammates: what a decoder
/// refuses (more than [`MAX_TEAMMATES`], or one twice; it is sorted).
pub fn check(list: &[GlobalFormId]) -> Result<(), String> {
    if list.len() > MAX_TEAMMATES {
        return Err(format!("{} teammates", list.len()));
    }
    if list.windows(2).any(|w| w[0] >= w[1]) {
        return Err("a teammate listed twice".into());
    }
    Ok(())
}

impl State {
    pub(crate) fn set_teammate(&mut self, actor: GlobalFormId, on: bool, favors: bool) {
        // One that takes no orders any more awaits none.
        if !on || !favors {
            self.set_doing_favor(actor, false);
        }
        if on && !favors && self.followers.no_favor.len() < MAX_TEAMMATES {
            self.followers.no_favor.insert(actor);
        } else {
            self.followers.no_favor.remove(&actor);
        }
        if !on {
            // It stops copying the player's sneaking.
            if self.teammates.remove(&actor) {
                self.set_sneaking(actor, false);
            }
        } else if actor != self.player && self.teammates.len() < MAX_TEAMMATES {
            self.teammates.insert(actor);
        }
    }

    pub(crate) fn is_teammate(&self, actor: GlobalFormId) -> bool {
        self.teammates.contains(&actor)
    }

    pub(crate) fn teammate_count(&mut self) -> usize {
        let all: Vec<GlobalFormId> = self.teammates.iter().copied().collect();
        all.into_iter()
            .filter(|&a| self.is_dead(a) != Some(true) && !self.is_disabled(a))
            .count()
    }

    pub(crate) fn restore_teammates(&mut self, list: &[GlobalFormId]) {
        self.teammates = list
            .iter()
            .copied()
            .filter(|&a| a != self.player)
            .take(MAX_TEAMMATES)
            .collect::<BTreeSet<_>>();
    }
}

impl Runtime {
    /// Makes `actor` the player's teammate, or no longer.
    pub fn set_player_teammate(&mut self, actor: GlobalFormId, on: bool) {
        lock(&self.shared).set_teammate(actor, on, true)
    }

    pub fn is_player_teammate(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).is_teammate(actor)
    }

    /// The teammates, sorted; empty nearly always.
    pub fn player_teammates(&self) -> Vec<GlobalFormId> {
        lock(&self.shared).teammates.iter().copied().collect()
    }

    /// Whether `actor` was told to wait (`WaitingForPlayer`).
    pub fn is_waiting_for_player(&self, actor: GlobalFormId) -> bool {
        self.actor_value(actor, WAITING).is_some_and(|v| v != 0.0)
    }

    /// Whether blows of the player are not to count for `actor`
    /// (`ObjectReference.IgnoreFriendlyHits`).
    pub fn ignores_friendly_hits(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared)
            .reference(actor)
            .is_some_and(|r| r.ignores_friendly_hits)
    }
}

/// `Actor.SetPlayerTeammate`.
pub(crate) fn set_player_teammate(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let actor = this_ref(st, c)?;
    let on = boolean(c, 0, true);
    let favors = boolean(c, 1, true);
    st.set_teammate(actor, on, favors);
    Ok(Value::None)
}

/// `Actor.IsPlayerTeammate`.
pub(crate) fn is_player_teammate(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let actor = this_ref(st, c)?;
    Ok(Value::Bool(st.is_teammate(actor)))
}

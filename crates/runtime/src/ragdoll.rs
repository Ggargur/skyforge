//! Living actors thrown to the ground: what a strong push of a spell or a
//! shout does to someone it does not kill (Unrelenting Force knocks its
//! target down, a big stagger too).
//!
//! The runtime keeps who is down, whom it fought when it fell and for how
//! long. The game does the rest: it draws a fallen actor as a ragdoll
//! (like a corpse: [`Runtime::is_fallen`]), stops its AI while it lies
//! there, and once the ragdoll has come to rest has it get up
//! ([`Runtime::end_ragdoll`]) and go back at its foe.
//!
//! Who is down is not saved: a save is made with whoever lies there
//! standing up where it lies (the game writes that place, see
//! `sky_game::saves`). Someone who dies lying there stays a corpse; one
//! who is disabled, deleted or whose cell resets is no longer down.
//!
//! The runtime holds at most [`MAX_RAGDOLLED`] actors down at once; the
//! rest of the pushes only stagger.

use std::collections::BTreeMap;

use sky_loadorder::GlobalFormId;

use crate::natives::lock;
use crate::runtime::Runtime;
use crate::state::State;

/// Actors held down at once.
pub const MAX_RAGDOLLED: usize = 128;

/// Someone lying on the ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Fallen {
    /// Whom it fought when it fell: it goes back at them once up.
    target: Option<GlobalFormId>,
    /// Seconds it has been down.
    seconds: f32,
}

/// Who is down.
#[derive(Default)]
pub(crate) struct RagdollData {
    fallen: BTreeMap<GlobalFormId, Fallen>,
}

impl RagdollData {
    /// Forgets `actor` (deleted, or its cell reset).
    pub(crate) fn forget_actor(&mut self, actor: GlobalFormId) {
        self.fallen.remove(&actor);
    }

    /// Nobody is down (a save was loaded).
    pub(crate) fn clear(&mut self) {
        self.fallen.clear();
    }
}

impl State {
    /// Throws `actor` to the ground, to get up again later. False for the
    /// player, someone who is not a living actor, a corpse, a disabled
    /// actor, one already down (or bleeding out) and when too many are.
    pub fn ragdoll_actor(&mut self, actor: GlobalFormId, target: Option<GlobalFormId>) -> bool {
        if actor == self.player
            || !self.is_actor(actor)
            || self.is_dead(actor).unwrap_or(true)
            || self.is_disabled(actor)
            || self.is_bleeding_out(actor)
            || self.ragdoll.fallen.contains_key(&actor)
            || self.ragdoll.fallen.len() >= MAX_RAGDOLLED
        {
            return false;
        }
        let target = target.filter(|&t| t != actor);
        self.ragdoll.fallen.insert(
            actor,
            Fallen {
                target,
                seconds: 0.0,
            },
        );
        self.note_changed(actor);
        true
    }

    /// Whether `actor` is thrown down and has not got up yet.
    pub fn is_ragdolled(&self, actor: GlobalFormId) -> bool {
        self.ragdoll.fallen.contains_key(&actor)
    }

    /// `actor` gets up: the foe it fought when it fell, if it had one
    /// (None if it was not down).
    pub fn end_ragdoll(&mut self, actor: GlobalFormId) -> Option<Option<GlobalFormId>> {
        let f = self.ragdoll.fallen.remove(&actor)?;
        self.note_changed(actor);
        Some(f.target)
    }

    /// Time passes for those down: the seconds each has been down. Those
    /// who died, were disabled or are no longer actors are not down any
    /// more.
    pub fn tick_ragdolls(&mut self, dt: f32) -> Vec<(GlobalFormId, f32)> {
        if self.ragdoll.fallen.is_empty() {
            return Vec::new();
        }
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        let ids: Vec<GlobalFormId> = self.ragdoll.fallen.keys().copied().collect();
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            let dead = self.is_dead(id).unwrap_or(true);
            if dead || self.is_disabled(id) {
                self.ragdoll.fallen.remove(&id);
                if !dead {
                    // Drawn upright again where it is, once enabled.
                    self.note_changed(id);
                }
                continue;
            }
            if let Some(f) = self.ragdoll.fallen.get_mut(&id) {
                f.seconds += dt;
                out.push((id, f.seconds));
            }
        }
        out
    }

    /// Actors down now, in form order.
    pub fn ragdolled(&self) -> Vec<GlobalFormId> {
        self.ragdoll.fallen.keys().copied().collect()
    }
}

impl Runtime {
    /// Throws `actor` to the ground (see [`State::ragdoll_actor`]):
    /// `target` is whom it goes back at once up.
    pub fn ragdoll_actor(&mut self, actor: GlobalFormId, target: Option<GlobalFormId>) -> bool {
        lock(&self.shared).ragdoll_actor(actor, target)
    }

    /// Whether `actor` is thrown down and has not got up yet.
    pub fn is_ragdolled(&self, actor: GlobalFormId) -> bool {
        lock(&self.shared).is_ragdolled(actor)
    }

    /// Whether `actor` lies on the ground: dead, or thrown down. What the
    /// game draws as a ragdoll.
    pub fn is_fallen(&self, actor: GlobalFormId) -> bool {
        let st = &mut *lock(&self.shared);
        st.is_ragdolled(actor) || st.is_dead(actor).unwrap_or(false)
    }

    /// `actor` gets up (see [`State::end_ragdoll`]).
    pub fn end_ragdoll(&mut self, actor: GlobalFormId) -> Option<Option<GlobalFormId>> {
        lock(&self.shared).end_ragdoll(actor)
    }

    /// Time passes for those thrown down (see [`State::tick_ragdolls`]).
    pub fn tick_ragdolls(&mut self, dt: f32) -> Vec<(GlobalFormId, f32)> {
        lock(&self.shared).tick_ragdolls(dt)
    }

    /// Actors thrown down now, in form order.
    pub fn ragdolled(&self) -> Vec<GlobalFormId> {
        lock(&self.shared).ragdolled()
    }
}

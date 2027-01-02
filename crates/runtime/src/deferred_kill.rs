//! `Actor.StartDeferredKill` and `EndDeferredKill`: an actor that takes
//! damage and cannot die until the second call, when one that ran out of
//! health or was killed in between dies (CK wiki "StartDeferredKill -
//! Actor" and "EndDeferredKill - Actor"). `DLC2KillMiraakEffectScript`
//! ends Miraak's.
//!
//! An essential actor then goes down instead of dying, by `Kill`'s rule.
//!
//! TODO(unverified): that health stays at 0 meanwhile (no regeneration
//! once a death waits), and that the killer of the last death asked for is
//! the one named.

use std::collections::BTreeMap;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};

use crate::natives::{Native, this_ref};
use crate::state::State;

/// Actors held at most.
pub const MAX_DEFERRED: usize = 256;

/// One actor in the state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Deferred {
    pub actor: GlobalFormId,
    /// A death waits for the end.
    pub died: bool,
    /// Who it is by.
    pub killer: Option<GlobalFormId>,
}

/// What a saved list must satisfy.
pub fn check(list: &[Deferred]) -> Result<(), String> {
    let mut seen = std::collections::HashSet::new();
    if list.len() > MAX_DEFERRED || !list.iter().all(|d| seen.insert(d.actor)) {
        return Err("deferred kills no call makes".to_owned());
    }
    Ok(())
}

/// The state's map as a save lists it, by actor.
pub(crate) fn listed(held: &BTreeMap<GlobalFormId, Option<Option<GlobalFormId>>>) -> Vec<Deferred> {
    let all = held.iter().map(|(&actor, d)| Deferred {
        actor,
        died: d.is_some(),
        killer: d.flatten(),
    });
    all.collect()
}

impl State {
    /// A death asked of `actor` by `killer`: true when it waits.
    pub(crate) fn hold_death(&mut self, actor: GlobalFormId, killer: Option<GlobalFormId>) -> bool {
        let Some(held) = self.actors.deferred.get_mut(&actor) else {
            return false;
        };
        *held = Some(killer);
        // It reads as dead by its health, which the scripts ask.
        if let Some(s) = self
            .actor_values(actor)
            .and_then(|v| v.entry(crate::actor_values::HEALTH))
        {
            s.damage = -s.maximum().max(0.0);
        }
        true
    }

    fn start_deferred_kill(&mut self, actor: GlobalFormId) {
        if self.actors.deferred.len() < MAX_DEFERRED && self.is_dead(actor) == Some(false) {
            self.actors.deferred.entry(actor).or_insert(None);
        }
    }

    fn end_deferred_kill(&mut self, actor: GlobalFormId) {
        if let Some(Some(killer)) = self.actors.deferred.remove(&actor) {
            self.script_kill(actor, killer);
        }
    }

    pub(crate) fn restore_deferred_kills(&mut self, list: &[Deferred]) {
        self.actors.deferred = list
            .iter()
            .map(|d| (d.actor, d.died.then_some(d.killer)))
            .collect();
    }
}

fn start(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let actor = this_ref(st, c)?;
    st.start_deferred_kill(actor);
    Ok(Value::None)
}

fn end(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let actor = this_ref(st, c)?;
    st.end_deferred_kill(actor);
    Ok(Value::None)
}

pub(crate) const NATIVES: [(&str, &str); 2] = [
    ("Actor", "StartDeferredKill"),
    ("Actor", "EndDeferredKill"),
];

pub(crate) fn function(class: &str, name: &str) -> Option<Native> {
    Some(match (class, name) {
        ("Actor", "StartDeferredKill") => start,
        ("Actor", "EndDeferredKill") => end,
        _ => return None,
    })
}

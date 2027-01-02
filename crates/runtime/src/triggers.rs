//! Who is inside which trigger volume, as the host's sensing reports it:
//! `OnTriggerEnter`, `OnTrigger`, `OnTriggerLeave` and
//! `GetTriggerObjectCount` (their declarations in `ObjectReference.psc`,
//! which ships with the game).
//!
//! Saved, so that whoever is inside when a save loads does not enter again.
//!
//! `OnTrigger` goes out about twice a second while inside
//! ([`TRIGGER_REPEAT`]; CK wiki "OnTrigger - ObjectReference", the
//! `fTriggerEventDelayMS` INI setting's default of 500).
//! TODO(unverified): that the first goes out on entering.

use std::collections::BTreeSet;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};

use crate::Runtime;
use crate::natives::{lock, this_form};
use crate::state::State;

/// Most (trigger, occupant) pairs kept.
pub const MAX_OCCUPANCIES: usize = 4096;
/// Seconds between `OnTrigger`s for whoever stays inside.
pub const TRIGGER_REPEAT: f32 = 0.5;

#[derive(Debug, Default)]
pub(crate) struct TriggerData {
    inside: BTreeSet<(GlobalFormId, GlobalFormId)>,
    /// Seconds since the last repeat.
    clock: f32,
}

/// The pairs as a save keeps them: (trigger, occupant), in order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TriggerSnapshot {
    pub inside: Vec<(GlobalFormId, GlobalFormId)>,
}

impl TriggerSnapshot {
    /// What a save may hold: no more than [`MAX_OCCUPANCIES`] pairs, in
    /// order, none twice.
    pub fn check(&self) -> Result<(), String> {
        if self.inside.len() > MAX_OCCUPANCIES {
            return Err(format!("{} trigger occupants", self.inside.len()));
        }
        if self.inside.windows(2).any(|w| w[0] >= w[1]) {
            return Err("a trigger occupant twice or out of order".to_owned());
        }
        Ok(())
    }
}

impl TriggerData {
    pub(crate) fn snapshot(&self) -> TriggerSnapshot {
        TriggerSnapshot {
            inside: self.inside.iter().copied().collect(),
        }
    }

    pub(crate) fn restore(&mut self, snap: &TriggerSnapshot) {
        self.inside = snap.inside.iter().take(MAX_OCCUPANCIES).copied().collect();
        self.clock = 0.0;
    }
}

impl Runtime {
    /// An occupant entered (`entered`) or left the trigger volume of
    /// `trigger`: sends `OnTriggerEnter` (and the first `OnTrigger`) or
    /// `OnTriggerLeave` to its scripts (and its aliases', like every event)
    /// with `who` as the argument. One already inside does not enter again
    /// (it was there in the save just loaded), and one not held as inside
    /// (never told it entered, or past [`MAX_OCCUPANCIES`]) does not
    /// leave, nor does anyone but the player enter a box that is the
    /// player's alone ([`sky_world::World::player_only_trigger`]). Returns
    /// how many handlers were queued.
    pub fn send_trigger(
        &mut self,
        trigger: GlobalFormId,
        entered: bool,
        who: Option<GlobalFormId>,
    ) -> usize {
        if let Some(who) = who {
            let mut st = lock(&self.shared);
            if entered && who != st.player {
                let base = st.reference(trigger).and_then(|r| r.base);
                if base.is_some_and(|b| st.world.player_only_trigger(trigger, b)) {
                    return 0;
                }
            }
            let inside = &mut st.triggers.inside;
            let pair = (trigger, who);
            let changed = if !entered {
                inside.remove(&pair)
            } else {
                (inside.len() < MAX_OCCUPANCIES || inside.contains(&pair)) && inside.insert(pair)
            };
            if !changed {
                return 0;
            }
        }
        let arg = self.activator_value(who);
        if !entered {
            return self.send_event(trigger, "OnTriggerLeave", vec![arg]);
        }
        self.send_event(trigger, "OnTriggerEnter", vec![arg.clone()])
            + self.send_event(trigger, "OnTrigger", vec![arg])
    }

    /// `dt` seconds passed: `OnTrigger` again, every [`TRIGGER_REPEAT`],
    /// for whoever is inside a loaded trigger.
    pub fn tick_triggers(&mut self, dt: f32) -> usize {
        let again: Vec<_> = {
            let mut st = lock(&self.shared);
            st.triggers.clock += dt.max(0.0);
            if st.triggers.clock < TRIGGER_REPEAT {
                return 0;
            }
            st.triggers.clock = 0.0;
            st.triggers
                .inside
                .iter()
                .filter(|(t, _)| st.loaded_refs.contains(t))
                .copied()
                .collect()
        };
        again
            .into_iter()
            .map(|(trigger, who)| {
                let arg = self.activator_value(Some(who));
                self.send_event(trigger, "OnTrigger", vec![arg])
            })
            .sum()
    }
}

/// `ObjectReference.GetTriggerObjectCount()`.
pub(crate) fn object_count(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_form(c)?;
    let all = (id, GlobalFormId(0))..=(id, GlobalFormId(u64::MAX));
    let n = st.triggers.inside.range(all).count();
    Ok(Value::Int(i32::try_from(n).unwrap_or(i32::MAX)))
}

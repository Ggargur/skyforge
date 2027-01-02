//! What state the objects that move by a behavior graph were left in (a
//! gate opened, a puzzle pillar turned): the host keeps it here as its
//! graphs change and starts them in it again, so that it outlasts an
//! unload and a save.
//!
//! A cell reset takes it back, since traps and doors start over as they
//! were placed, except for a reference whose "Respawn" flag is off
//! (Creation Kit wiki, "Cell Reset",
//! <https://ck.uesp.net/wiki/Cell_Reset>). The object's scripts start over
//! with it ([`crate::cell_resets`]).

use sky_loadorder::GlobalFormId;

use crate::natives::lock;
use crate::runtime::Runtime;
use crate::state::State;

/// The state each running state machine of a graph is in, by node.
pub type MachineStates = Vec<(u64, i32)>;

/// The most objects kept, and the most machines of one.
pub const MAX_OBJECT_STATES: usize = 1 << 16;
pub const MAX_MACHINES: usize = 256;

/// The reference header flag "No Respawn" (xEdit, `REFR`).
const NO_RESPAWN: u32 = 0x4000_0000;

/// Refuses states no graph is in: too many, or a machine twice.
pub fn check(states: &[(u64, i32)]) -> Result<(), &'static str> {
    let mut machines: Vec<u64> = states.iter().map(|s| s.0).collect();
    machines.sort_unstable();
    machines.dedup();
    if states.len() > MAX_MACHINES || machines.len() != states.len() {
        return Err("an object's state no graph is in");
    }
    Ok(())
}

impl Runtime {
    /// The states `id` was left in; `None` for one as its project starts.
    pub fn object_state(&self, id: GlobalFormId) -> Option<MachineStates> {
        let mut st = lock(&self.shared);
        // A cell assembled since may have reset.
        st.apply_cell_resets();
        st.object_states.get(&id).cloned()
    }

    /// Keeps the states of `id`; none for one back as its project starts.
    pub fn keep_object_state(&mut self, id: GlobalFormId, states: MachineStates) {
        let mut st = lock(&self.shared);
        let room = st.object_states.len() < MAX_OBJECT_STATES;
        if states.is_empty() || check(&states).is_err() {
            st.object_states.remove(&id);
        } else if room || st.object_states.contains_key(&id) {
            st.object_states.insert(id, states);
        }
    }
}

impl State {
    /// Whether the record of `id` lets it reset: no "No Respawn" flag.
    pub(crate) fn respawn_flagged(&self, id: GlobalFormId) -> bool {
        let flags = self.world.with_record(id, |info, _| info.flags);
        flags
            .and_then(Result::ok)
            .is_some_and(|f| f & NO_RESPAWN == 0)
    }

    /// Forgets what a reset of their cells takes back of `ids`: an
    /// object's state, a delayed activation, a plant's harvest.
    pub(crate) fn reset_object_states(&mut self, ids: &[GlobalFormId]) {
        for &id in ids {
            self.delayed.retain(|d| d.child != id);
            if self.harvested.contains(&id) && self.respawn_flagged(id) {
                self.harvested.remove(&id);
                self.note_changed(id);
            }
            if !self.object_states.contains_key(&id) {
                continue;
            }
            if self.respawn_flagged(id) {
                self.object_states.remove(&id);
            }
        }
    }
}

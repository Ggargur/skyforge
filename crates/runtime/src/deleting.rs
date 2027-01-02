//! `ObjectReference.Delete`: a reference made in game goes once nothing
//! holds it (CK wiki "Delete - ObjectReference": no script property, no
//! update or animation event registration, no quest alias; "Persistence
//! (Papyrus)": a running function and a variable hold it too). Only
//! references made in game can be deleted; a placed one is disabled.
//!
//! A deleted one is disabled at once and waits in `State::deleting`, which
//! saves keep. The sweep runs when one joins and then once a second. It
//! takes the reference's script instances, registrations and state; the
//! engine's own [`Runtime::delete_reference`] takes the state at once and
//! leaves the scripts to the sweep, their last events run first.
//!
//! What only holds another deleted reference that nothing holds does not
//! keep it. TODO(unverified): how the original breaks such a circle.

use std::collections::HashSet;

use sky_loadorder::GlobalFormId;

use crate::conditions::CREATED_PLUGIN;
use crate::handle::form_handle;
use crate::natives::lock;
use crate::runtime::Runtime;
use crate::state::State;

/// Most deleted references waiting to go; one more is only disabled.
pub const MAX_DELETING: usize = 4096;

impl State {
    /// Marks `id` deleted, when it was made in game and is not the player.
    pub(crate) fn want_deleted(&mut self, id: GlobalFormId) {
        if id.plugin_index() == CREATED_PLUGIN
            && id != self.player
            && self.deleting.len() < MAX_DELETING
            && self.deleting.insert(id)
        {
            self.sweep_due = true;
        }
    }
}

impl Runtime {
    /// Takes away the deleted references that nothing holds any more.
    pub(crate) fn sweep_deleted(&mut self) {
        let waiting: Vec<GlobalFormId> = {
            let mut st = lock(&self.shared);
            if !std::mem::take(&mut st.sweep_due) {
                return;
            }
            st.deleting.iter().copied().collect()
        };
        let gone: HashSet<_> = waiting.iter().map(|&id| form_handle(id)).collect();
        let mut held = self.vm.held_of(&gone);
        {
            let st = lock(&self.shared);
            held.extend(
                st.forms
                    .registrations
                    .iter()
                    .map(|r| r.0)
                    .chain(st.timers.iter().map(|t| t.handle))
                    .chain(st.sight.owners())
                    .filter(|h| gone.contains(h)),
            );
            held.extend(st.anim.held_of(&gone));
            for &id in &waiting {
                if !st.alias_table.holding(id).is_empty() {
                    held.insert(form_handle(id));
                }
            }
        }
        let mut swept = false;
        for id in waiting {
            let h = form_handle(id);
            if held.contains(&h) {
                continue;
            }
            self.vm.remove_object(h);
            self.attached.remove(&h);
            self.scriptless.remove(&id);
            lock(&self.shared).forget_reference(id);
            swept = true;
        }
        if swept {
            self.vm.compact();
        }
    }

    /// The deleted references something still holds, or that wait for the
    /// next sweep.
    pub fn deleted_waiting(&self) -> usize {
        lock(&self.shared).deleting.len()
    }
}

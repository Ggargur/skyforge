//! Scripts on an item's base for a copy that never lay in the world:
//! crafted, bought, taken from a chest, given by a script.
//!
//! Such a copy is given a reference of its own as it enters an inventory,
//! kept there as a picked-up one is ([`crate::inventory`]), so that
//! `OnInit`, `OnContainerChanged`, `OnEquipped` and `OnRead` run on it
//! (the CK wiki's "OnContainerChanged - ObjectReference": the event comes
//! as the object enters a container, the old one None when it comes from
//! nowhere). It is one per holder and form: the same page says a stack
//! does not always tell. It goes along when the last of the form moves or
//! is dropped, and goes out of the game when the last is destroyed (the
//! page: a destroyed object runs no `OnContainerChanged`). Forms without
//! a script cost nothing.
//!
//! TODO(unverified): whether the original sends the event for a second
//! copy added to a stack (here not), and when it lets the instance go.

use sky_esp::Subrecords;
use sky_loadorder::GlobalFormId;

use crate::conditions::CREATED_PLUGIN;
use crate::inventory::{InventoryEvent, MAX_HELD};
use crate::state::State;

impl State {
    /// Whether the record of `form` has scripts (read once).
    pub(crate) fn has_item_script(&mut self, form: GlobalFormId) -> bool {
        if let Some(&has) = self.item_scripts.get(&form) {
            return has;
        }
        let has = self
            .world
            .with_record(form, |_, body| {
                Subrecords::new(body.data())
                    .map_while(Result::ok)
                    .any(|s| &s.signature.0 == b"VMAD")
            })
            .and_then(Result::ok)
            .unwrap_or(false);
        self.item_scripts.insert(form, has);
        has
    }

    /// The reference to make for `added` of `form` that `holder` just got
    /// from `from`, none of them a reference the caller named. None for a
    /// form without scripts, and where a reference is there already or
    /// about to follow.
    pub(crate) fn script_copy(
        &mut self,
        holder: GlobalFormId,
        form: GlobalFormId,
        added: u32,
        from: Option<GlobalFormId>,
    ) -> Option<GlobalFormId> {
        if !self.has_item_script(form) || self.inventories.held.len() >= MAX_HELD {
            return None;
        }
        // The last one of `from` went: its reference moves with it.
        if from.is_some_and(|o| self.item_count(o, form) == 0 && self.held_ref(o, form).is_some()) {
            return None;
        }
        if self.item_count(holder, form) > added {
            if self.held_ref(holder, form).is_some() {
                return None;
            }
        } else {
            // One left from items that went some other way.
            self.destroy_script_copies(holder, form);
        }
        let r = self.create_ref(form, None);
        self.inventories.held.insert(r, holder);
        Some(r)
    }

    /// `holder` has no more of `form`, by destroying it: the references
    /// made at play that stood for it go, unless a quest alias holds one.
    pub(crate) fn destroy_script_copies(&mut self, holder: GlobalFormId, form: GlobalFormId) {
        if !self.has_item_script(form) {
            return;
        }
        let gone: Vec<GlobalFormId> = (self.inventories.held.iter())
            .filter(|&(&r, &h)| {
                h == holder
                    && r.plugin_index() == CREATED_PLUGIN
                    && self.alias_table.holding(r).is_empty()
            })
            .map(|(&r, _)| r)
            .filter(|r| {
                let state = self.refs.get(r).and_then(|s| s.as_ref());
                state.is_some_and(|s| s.base == Some(form))
            })
            .collect();
        for r in gone {
            self.inventories.held.remove(&r);
            self.queue_inventory_event(InventoryEvent::Gone { item_ref: r });
        }
    }
}

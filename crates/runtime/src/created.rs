//! References made at play that go again: deleted ones, and temporary
//! ones that saves leave out.
//!
//! A reference made at play (`PlaceAtMe`, a drop) is saved like any
//! changed one. The game also makes references that belong to the moment
//! only: it places them with [`Runtime::place_temporary`], a save leaves
//! them out with everything kept for them, and
//! [`Runtime::delete_reference`] takes them (or any other reference made
//! at play) out of the game for good. A summoned creature is not one of
//! these: it is saved with its summon (`SUMN`) and comes back with it.
//!
//! Ids are never given again: the counter of made references is saved
//! as it is, temporary ones counted, so that a deleted or unsaved id never
//! names a reference of a later game.

use std::collections::HashSet;

use sky_loadorder::GlobalFormId;
use sky_world::CellSpace;

use crate::conditions::CREATED_PLUGIN;
use crate::handle::form_handle;
use crate::natives::lock;
use crate::runtime::Runtime;
use crate::snapshot::RuntimeSnapshot;
use crate::state::State;

impl Runtime {
    /// A new reference to `form` at `at`, like [`Runtime::place_at`]
    /// (one of it), that saves leave out.
    pub fn place_temporary(
        &mut self,
        form: GlobalFormId,
        at: GlobalFormId,
    ) -> Option<GlobalFormId> {
        let mut st = lock(&self.shared);
        let id = st.place_at(form, at, 1, false)?;
        st.temporary.insert(id);
        Some(id)
    }

    /// Whether `id` is a temporary reference ([`Runtime::place_temporary`]).
    pub fn is_temporary(&self, id: GlobalFormId) -> bool {
        lock(&self.shared).temporary.contains(&id)
    }

    /// Takes the reference `id`, made at play, out of the game: its
    /// scripts are told it unloaded, and it and what was kept for it (its
    /// inventory, actor values, effects, timers) go. False for a
    /// reference of the load order or the player, which stay.
    pub fn delete_reference(&mut self, id: GlobalFormId) -> bool {
        {
            let st = lock(&self.shared);
            if id.plugin_index() != CREATED_PLUGIN || id == st.player || !st.refs.contains_key(&id)
            {
                return false;
            }
        }
        self.reference_unloaded(id);
        lock(&self.shared).set_teammate(id, false, true);
        // Effects end as they would, their scripts told.
        lock(&self.shared).dispel_where(id, |_| true);
        let h = form_handle(id);
        self.attached.remove(&h);
        lock(&self.shared).forget_reference(id);
        true
    }
}

/// An item lying in the world that no cell's records list where it is:
/// dropped, or made at play ([`Runtime::loose_item`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LooseItem {
    pub id: GlobalFormId,
    pub base: GlobalFormId,
    /// The cell it lies in: outdoors, the grid cell under its position.
    pub cell: GlobalFormId,
}

impl Runtime {
    /// The item `id` as one lying loose: dropped by someone (a picked-up
    /// reference put back included) or made at play, and not held again.
    pub fn loose_item(&self, id: GlobalFormId) -> Option<LooseItem> {
        lock(&self.shared).loose_item(id)
    }

    /// Every [`Runtime::loose_item`], in id order. Walks the references
    /// touched so far: for a cell change or a load, not a frame.
    pub fn loose_items(&self) -> Vec<LooseItem> {
        let mut st = lock(&self.shared);
        let made = st
            .refs
            .keys()
            .filter(|id| id.plugin_index() == CREATED_PLUGIN);
        let mut ids: Vec<GlobalFormId> =
            made.chain(st.inventories.stacks.keys()).copied().collect();
        ids.sort_unstable();
        ids.dedup();
        ids.into_iter().filter_map(|id| st.loose_item(id)).collect()
    }
}

impl State {
    fn loose_item(&mut self, id: GlobalFormId) -> Option<LooseItem> {
        let made = id.plugin_index() == CREATED_PLUGIN;
        let stacked = self.inventories.stacks.contains_key(&id);
        // Asked of every reference of a loading cell: the records' own
        // are not read for it.
        if !(made || stacked) || self.is_held(id) || self.temporary.contains(&id) {
            return None;
        }
        let r = self.reference(id)?;
        let at = r.position;
        let base = r.base.filter(|_| r.signature == *b"REFR")?;
        if !stacked && self.item_info(base).is_none() {
            return None;
        }
        let mut cell = self.parent_cell(id)?;
        if let Some(CellSpace::Exterior { world, .. }) = self.world.cell_space(cell) {
            let (x, y) = sky_world::grid_of(at[0], at[1]);
            cell = self.world.exterior_id(world, x, y).unwrap_or(cell);
        }
        Some(LooseItem { id, base, cell })
    }

    /// Drops everything kept for the reference `id`.
    fn forget_reference(&mut self, id: GlobalFormId) {
        let h = form_handle(id);
        self.refs.remove(&id);
        self.ref_baseline.remove(&id);
        self.types.remove(&id);
        self.temporary.remove(&id);
        self.loaded_refs.remove(&id);
        self.cell_load_due.remove(&id);
        self.three_d.remove(&id);
        self.paused.remove(&h);
        self.enable_flipped.remove(&id);
        self.timers.retain(|t| t.handle != h);
        self.forms.registrations.retain(|r| r.0 != h);
        self.forms.inventory_filters.retain(|k, _| k.0 != h);
        let a = &mut self.actors;
        a.states.remove(&id);
        a.looked_states.remove(&id);
        a.looked_values.remove(&id);
        a.traits.remove(&id);
        a.reactions.remove(&id);
        for r in a.reactions.values_mut() {
            r.remove(&id);
        }
        a.essential.remove(&id);
        a.packages.remove(&id);
        a.evaluate.retain(|&x| x != id);
        a.values.remove(&id);
        a.combat.targets.retain(|&k, &mut v| k != id && v != id);
        let inv = &mut self.inventories;
        inv.by_holder.remove(&id);
        inv.filled.remove(&id);
        inv.held.retain(|&r, &mut h| r != id && h != id);
        inv.stacks.remove(&id);
        inv.dropped.remove(&id);
        inv.gear_hands.remove(&id);
        self.forget_item_state(id);
        self.magic.forget_actor(id);
        self.ragdoll.forget_actor(id);
        self.shouts.equipped.remove(&id);
        self.shouts.recovery.remove(&id);
        self.crime.resisting.remove(&id);
        self.crime.assaulted.remove(&id);
        self.speech.forget(id);
        self.controls.restrained.remove(&id);
        self.followers.dressed.remove(&id);
        self.forget_level(id);
    }
}

impl RuntimeSnapshot {
    /// Leaves out the references `gone` and what is kept for them.
    pub(crate) fn leave_out(&mut self, gone: &HashSet<GlobalFormId>) {
        if gone.is_empty() {
            return;
        }
        let out = |id: &GlobalFormId| gone.contains(id);
        let handles: HashSet<_> = gone.iter().map(|&id| form_handle(id)).collect();
        self.attached.retain(|(h, _)| !handles.contains(h));
        self.refs.retain(|r| !out(&r.id));
        self.owners.refs.retain(|r| !out(&r.id));
        self.timers.retain(|t| !handles.contains(&t.handle));
        self.actors.retain(|a| !out(&a.id));
        self.actor_values.retain(|a| !out(&a.id));
        self.combat_targets.retain(|(a, b)| !out(a) && !out(b));
        self.reactions.retain(|(a, b, _)| !out(a) && !out(b));
        self.essential.retain(|(a, _)| !out(a));
        self.packages.retain(|(a, _)| !out(a));
        self.evaluate.retain(|a| !out(a));
        self.registrations.retain(|(h, _, _)| !handles.contains(h));
        self.inventory_filters
            .retain(|(h, _, _)| !handles.contains(h));
        self.loaded.retain(|a| !out(a));
        self.paused.retain(|h| !handles.contains(h));
        self.inventories.retain(|i| !out(&i.holder));
        self.items.filled.retain(|a| !out(a));
        self.items.held.retain(|(r, h)| !out(r) && !out(h));
        self.items.stacks.retain(|(r, _, _)| !out(r));
        self.items.dropped.retain(|(r, _)| !out(r));
        self.magic.leave_out(gone);
        self.crafting.copies.retain(|(h, _, _)| !out(h));
        self.crafting.tempered.retain(|(h, _, _)| !out(h));
        self.shouts.equipped.retain(|(a, _)| !out(a));
        self.shouts.recovery.retain(|(a, _)| !out(a));
        self.crime.resisting.retain(|a| !out(a));
        self.crime.assaulted.retain(|a| !out(a));
        self.speech.bribed.retain(|a| !out(a));
        self.speech.intimidated.retain(|a| !out(a));
        self.controls.restrained.retain(|a| !out(a));
        self.followers.dressed.retain(|a| !out(a));
        // Only references: an encounter zone is a base record, never a
        // temporary reference, so its kept level stays.
        self.progression.locks.references.retain(|r, _| !out(r));
    }
}

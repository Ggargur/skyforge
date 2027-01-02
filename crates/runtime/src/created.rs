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

use std::collections::{HashMap, HashSet, VecDeque};

use sky_loadorder::GlobalFormId;
use sky_world::CellSpace;

use crate::conditions::CREATED_PLUGIN;
use crate::handle::form_handle;
use crate::natives::lock;
use crate::runtime::Runtime;
use crate::snapshot::RuntimeSnapshot;
use crate::state::State;

/// Explosion references kept: the oldest goes when one more is made.
/// The port's bound: a trap or a spell may make one at every turn.
pub(crate) const MAX_BLASTS: usize = 64;

/// The explosions a script placed (`PlaceAtMe` of an `EXPL`), oldest
/// first, and whether each went off; the hazards placed (`PlaceAtMe` of
/// a `HAZD`) are among them. Temporary references: not saved.
pub(crate) type Blasts = VecDeque<(GlobalFormId, bool)>;

/// An explosion going off where a script placed it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Blast {
    /// The `EXPL`.
    pub base: GlobalFormId,
    pub position: [f32; 3],
    /// The cell it goes off in.
    pub cell: GlobalFormId,
    /// Who is to blame (`SetActorCause` of what set it off).
    pub cause: Option<GlobalFormId>,
    /// The reference a script placed; `base` may be a `HAZD` then
    /// ([`Runtime::hazard`]).
    pub placed: Option<GlobalFormId>,
}

impl Runtime {
    /// Whether the reference `id` that was placed is still there: not
    /// disabled, deleted or forgotten.
    pub fn still_placed(&self, id: GlobalFormId) -> bool {
        let mut st = lock(&self.shared);
        st.refs.contains_key(&id) && !st.is_disabled(id)
    }

    /// The explosions placed since the last call that are enabled: each
    /// goes off once. One placed disabled waits for its `Enable`.
    pub fn take_blasts(&mut self) -> Vec<Blast> {
        let mut st = lock(&self.shared);
        let waiting: Vec<_> = (st.blasts.iter().filter(|b| !b.1)).map(|b| b.0).collect();
        let mut out = Vec::new();
        for id in waiting {
            if st.is_disabled(id) {
                continue;
            }
            if let Some(b) = st.blasts.iter_mut().find(|b| b.0 == id) {
                b.1 = true;
            }
            let Some((base, position)) =
                (st.reference(id)).and_then(|r| Some((r.base?, r.position)))
            else {
                continue;
            };
            if let Some(cell) = st.standing_in(id, position) {
                out.push(Blast {
                    base,
                    position,
                    cell,
                    cause: None,
                    placed: Some(id),
                });
            }
        }
        out.append(&mut st.destruction.blasts);
        out
    }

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
        self.scriptless.remove(&id);
        // Its scripts go once what they were just told has run.
        if self.vm.has_scripts(h) {
            lock(&self.shared).want_deleted(id);
        } else {
            self.vm.remove_object(h);
        }
        true
    }
}

/// Something lying in the world that no cell's records list where it is:
/// an item dropped, anything but an actor made at play, or a trigger box a
/// script moved ([`Runtime::loose_item`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LooseItem {
    pub id: GlobalFormId,
    pub base: GlobalFormId,
    /// The cell it lies in: outdoors, the grid cell under its position.
    pub cell: GlobalFormId,
}

impl Runtime {
    /// `id` as one lying loose: an item dropped by someone (a picked-up
    /// reference put back included), or anything but an actor made at
    /// play, and not held.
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
        let mut ids: Vec<GlobalFormId> = made
            .chain(st.inventories.stacks.keys())
            .chain(&st.moved_boxes)
            .copied()
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids.into_iter().filter_map(|id| st.loose_item(id)).collect()
    }
}

impl State {
    /// Whether `r`, a placed object, stands elsewhere than its record says.
    fn displaced(&self, id: GlobalFormId) -> bool {
        let now = self.refs.get(&id).and_then(Option::as_deref);
        now.zip(self.ref_baseline.get(&id))
            .is_some_and(|(r, was)| r.signature == *b"REFR" && r.position != was.position)
    }

    /// Notes `id` as a moved trigger box when it is one.
    pub(crate) fn note_box(&mut self, id: GlobalFormId) {
        if !self.moved_boxes.contains(&id)
            && self.displaced(id)
            && self.world.primitive_of(id).is_some()
        {
            self.moved_boxes.insert(id);
        }
    }

    fn loose_item(&mut self, id: GlobalFormId) -> Option<LooseItem> {
        let made = id.plugin_index() == CREATED_PLUGIN;
        let stacked = self.inventories.stacks.contains_key(&id);
        // Asked of every reference of a loading cell: the records' own
        // are not read for it.
        // A trigger box a script moved (`MoveTo`, as Survival Mode's to a
        // fire) is in the world where it stands now: nothing else shows it
        // in a cell its records do not list it in. One put back where its
        // record has it too: the cell it was taken to lets it go by this.
        let trigger = self.moved_boxes.contains(&id);
        if !(made || stacked || trigger) || self.is_held(id) || self.temporary.contains(&id) {
            return None;
        }
        let r = self.reference(id)?;
        let at = r.position;
        let base = r.base.filter(|_| r.signature == *b"REFR")?;
        let cell = self.standing_in(id, at)?;
        Some(LooseItem { id, base, cell })
    }

    /// The cell `id`, standing at `at`, is in: outdoors, the grid cell
    /// under it.
    pub(crate) fn standing_in(&mut self, id: GlobalFormId, at: [f32; 3]) -> Option<GlobalFormId> {
        let cell = self.parent_cell(id)?;
        Some(self.grid_cell(cell, at))
    }

    /// `cell`, but in a worldspace the grid cell under `at`, when a plugin
    /// defines that one.
    pub(crate) fn grid_cell(&self, cell: GlobalFormId, at: [f32; 3]) -> GlobalFormId {
        let Some(CellSpace::Exterior { world, .. }) = self.world.cell_space(cell) else {
            return cell;
        };
        let (x, y) = sky_world::grid_of(at[0], at[1]);
        self.world.exterior_id(world, x, y).unwrap_or(cell)
    }

    /// Notes the explosion just placed at `id`: temporary, and only the
    /// newest [`MAX_BLASTS`] are kept.
    pub(crate) fn add_blast(&mut self, id: GlobalFormId) {
        self.temporary.insert(id);
        self.blasts.push_back((id, false));
        while self.blasts.len() > MAX_BLASTS {
            if let Some((old, _)) = self.blasts.pop_front() {
                self.forget_reference(old);
                self.want_deleted(old);
            }
        }
    }

    /// What a stopping quest's aliases made and nobody can have seen goes
    /// with it: a reference made at play that is disabled, in no inventory
    /// and in no other alias (a bounty letter not yet asked for). Without
    /// it a quest that starts again and again leaves one each time.
    /// TODO(unverified): when the original deletes what an alias made.
    pub(crate) fn unmake_unseen(&mut self, ids: &[GlobalFormId]) {
        for &id in ids {
            let unseen = id.plugin_index() == CREATED_PLUGIN
                && self
                    .refs
                    .get(&id)
                    .is_some_and(|r| r.as_ref().is_some_and(|r| r.disabled))
                && !self.inventories.held.contains_key(&id)
                && self.aliases_holding(id).is_empty();
            if unseen {
                self.forget_reference(id);
                self.want_deleted(id);
            }
        }
    }

    /// Drops everything kept for the reference `id`.
    pub(crate) fn forget_reference(&mut self, id: GlobalFormId) {
        let h = form_handle(id);
        self.put_down_quest_items(id);
        // Only a counted one costs a new count: old explosions come
        // through here all through a fight.
        self.translations.remove(&id);
        self.uneat(id);
        self.actors.deferred.remove(&id);
        let gone = self.refs.remove(&id).flatten();
        if gone.is_some_and(|r| r.counts_as_dead()) {
            self.lookups.dead = None;
        }
        self.ref_baseline.remove(&id);
        self.in_flight.remove(&id);
        self.types.remove(&id);
        self.temporary.remove(&id);
        self.deleting.remove(&id);
        self.scales.remove(&id);
        self.blasts.retain(|b| b.0 != id);
        self.loaded_refs.remove(&id);
        self.cell_load_due.remove(&id);
        self.three_d.remove(&id);
        self.paused.remove(&h);
        self.enable_flipped.remove(&id);
        self.timers.retain(|t| t.handle != h);
        self.forms.registrations.retain(|r| r.0 != h);
        self.sight.forget(id);
        self.anim.drop_owner(h);
        // No event can come from it any more.
        self.anim.forget_sender(id);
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
        a.ghosts.remove(&id);
        a.pc_dialogue.remove(&id);
        a.off_stealth_meter.remove(&id);
        a.flying.remove(&id);
        a.forced_landing.retain(|&a, &mut m| a != id && m != id);
        a.leveled_asked.retain(|_, r| *r != id);
        a.packages.remove(&id);
        a.evaluate.retain(|&x| x != id);
        a.values.remove(&id);
        a.combat.targets.retain(|&k, &mut v| k != id && v != id);
        let inv = &mut self.inventories;
        inv.by_holder.remove(&id);
        inv.filled.remove(&id);
        inv.taken.remove(&id);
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
        self.followers.outfits.remove(&id);
        crate::script_effects::leave_out(&mut self.script_effects, |&x| x == id);
        self.forget_body_reference(id);
        self.forget_wreck(id);
        self.forget_level(id);
    }
}

impl State {
    /// What quest aliases hold of `holder`'s items lies where it stood:
    /// nothing a quest needs goes with it.
    fn put_down_quest_items(&mut self, holder: GlobalFormId) {
        let kept: Vec<_> = (self.inventories.held.iter())
            .filter(|&(&r, &h)| {
                h == holder && r != holder && !self.alias_table.holding(r).is_empty()
            })
            .map(|(&r, _)| r)
            .collect();
        if kept.is_empty() {
            return;
        }
        let at = self.reference(holder).map(|s| s.position);
        let cell = self.parent_cell(holder);
        // How many of each form are left to lie: one a reference.
        let mut left = HashMap::new();
        for r in kept {
            self.inventories.held.remove(&r);
            // A spent one is gone for good, not lying there again.
            let form = self.reference(r).and_then(|s| s.base);
            let spent = form.is_none_or(|f| {
                let n = left.entry(f).or_insert_with(|| self.item_count(holder, f));
                let spent = *n == 0;
                *n = n.saturating_sub(1);
                spent
            });
            if let Some(s) = self.reference(r) {
                s.disabled |= spent;
                s.position = at.unwrap_or(s.position);
                s.cell = cell.or(s.cell);
            }
            self.note_enable_flip(r);
        }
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
        self.deleting.retain(|a| !out(a));
        self.scales.retain(|(a, _)| !out(a));
        self.refs.retain(|r| !out(&r.id));
        self.translations.retain(|t| !out(&t.0));
        self.wrecks.retain(|w| !out(&w.0));
        self.causes.retain(|(a, b)| !out(a) && !out(b));
        self.owners.refs.retain(|r| !out(&r.id));
        self.timers.retain(|t| !handles.contains(&t.handle));
        self.actors.retain(|a| !out(&a.id));
        self.actor_values.retain(|a| !out(&a.id));
        self.combat_targets.retain(|(a, b)| !out(a) && !out(b));
        self.reactions.retain(|(a, b, _)| !out(a) && !out(b));
        self.essential.retain(|(a, _)| !out(a));
        self.ghosts.retain(|(a, _)| !out(a));
        self.pc_dialogue.retain(|(a, _)| !out(a));
        self.off_stealth_meter.retain(|a| !out(a));
        self.flying.retain(|(a, _)| !out(a));
        self.forced_landing.retain(|(a, m)| !out(a) && !out(m));
        self.packages.retain(|(a, _)| !out(a));
        self.evaluate.retain(|a| !out(a));
        self.registrations.retain(|(h, _, _)| !handles.contains(h));
        self.sight
            .registrations
            .retain(|r| !(out(&r.viewer) || out(&r.target) || handles.contains(&r.owner)));
        self.inventory_filters
            .retain(|(h, _, _)| !handles.contains(h));
        self.loaded.retain(|a| !out(a));
        self.paused.retain(|h| !handles.contains(h));
        self.inventories.retain(|i| !out(&i.holder));
        self.items.filled.retain(|a| !out(a));
        self.items.taken.retain(|(a, _)| !out(a));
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
        self.followers.outfits.retain(|o| !out(&o.actor));
        crate::script_effects::leave_out(&mut self.script_effects, out);
        // A pile whose actor is not saved is taken away.
        let piles = crate::actor_bodies::leave_out(&mut self.bodies, out);
        for r in &mut self.refs {
            r.disabled |= piles.contains_key(&r.id);
        }
        // Only references: an encounter zone is a base record, never a
        // temporary reference, so its kept level stays.
        self.progression.locks.references.retain(|r, _| !out(r));
    }
}

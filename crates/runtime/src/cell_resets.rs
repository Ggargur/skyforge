//! Cells resetting: what the runtime adds to [`sky_world::leveling`]'s
//! timers.
//!
//! The world keeps when the player left each cell and resets a cell that
//! is assembled after the respawn hours (see its module docs). The
//! runtime
//!
//! * sets the world's clock from the game clock every frame,
//! * tells the world when the game shows or hides a cell
//!   ([`Runtime::cell_shown`], [`Runtime::cell_hidden`]); a cell hidden
//!   is *cleared* when it had hostile actors and all of them were dead
//!   (hostile: it would attack the player on sight, by its aggression and
//!   how it regards the player, as the game's combat has it;
//!   TODO(unverified): the original flags the location as cleared by its
//!   own rules). A cell whose location `Location.SetCleared` marked is
//!   cleared too, and stays marked when it resets (TODO(unverified):
//!   whether the original takes the mark off then),
//! * drops what it worked out from the old level of a reference that
//!   levels anew: the actor values, the actor's spells, factions and
//!   perks (read again from its record at the new level) and the effects
//!   on it, so it comes back as new, and
//! * saves the timers ([`ResetSnapshot`], the `RSET` section). Cells
//!   shown at a save count as left at the save, so a cell the player
//!   saves in and comes back to resets as if the save was the leaving.
//!
//!
//! # What comes back
//!
//! A reset brings back, for the references of the cell the runtime has
//! seen (what it never loaded was never changed; the persistent
//! references standing in the cell are among them, see
//! [`sky_world::World::cell_residents`]):
//!
//! * a dead actor whose base has the Respawn flag and is neither unique
//!   nor essential (`State::respawns`; CK "Actor Data", UESP "Mod File
//!   Format/NPC_"): it stands alive again where its record placed it,
//!   with its values, effects and inventory as new. One that starts dead,
//!   is disabled or whose own encounter zone never resets stays;
//! * a living actor that levels anew (its kept level dropped) and that
//!   would respawn were it dead (the same flags) and is still in its
//!   record's cell: its inventory is rolled again at the new level
//!   (TODO(unverified): that the original rolls the carried items of the
//!   living again too). A unique or essential actor, one without the
//!   flag and one moved to another cell (a follower away from home)
//!   keeps what it carries, with what it was given (an actor the AI
//!   walked out and back, or a persistent one moved to the grid cell it
//!   stands in, is not moved: only the cell its record places it in
//!   counts);
//! * a container with the respawn flag (`CONT` `DATA`, UESP "Respawn")
//!   that was filled: it empties and rolls its contents anew at the
//!   player's level, with a new seed. A container without the flag keeps
//!   what the player left in it.
//!
//! A living actor keeps what scripts did to its body
//! ([`crate::actor_bodies`]; TODO(unverified)), whatever its flags:
//! `dunHalldirBossBattle2` hides its boss once, at a quest stage, and his
//! base data, a leveled draugr's, has the Respawn flag.
//!
//! Scripts start over too (CK wiki "Cell Reset": "Scripts reset to their
//! initial state, clear all of their variables, and re-initialize"; see
//! `docs/progression.md` for which references and why): variables and
//! properties as the plugin gives them, the old run's waits, latent calls
//! and queued events ended, registrations gone, `OnInit` queued, and
//! `OnReset` after the reference's next `OnCellAttach` (CK wiki "OnReset -
//! ObjectReference"). A reference whose "Respawn" flag is off keeps
//! everything, an actor too.
//!
//! Scripts ask for one reference's reset with `ObjectReference.Reset`
//! ([`crate::reset_natives`]).
//!
//! A follower away from home stays the player's teammate, and one told to
//! wait still waits; a dead one that respawns is a teammate no longer
//! ([`crate::teammates`]).
//!
//! The actors and containers are the saved state they are changed in
//! (`RUNT`, `INVT`), the scripts in the VM's; the timer that decides when a
//! cell resets and the references still to be told `OnReset` are
//! [`ResetSnapshot`].
//!
//! The host asks the runtime to follow a reset as it shows the cell
//! ([`Runtime::cell_shown`]) and as the AI reads who is alive in it
//! ([`Runtime::follow_cell_resets`]), so a revived actor is never first
//! seen dead.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use sky_esp::Subrecords;
use sky_loadorder::GlobalFormId;
use sky_papyrus::Handle;
use sky_world::leveling::{CellLeft, MAX_LOCKS};

use crate::conditions::CREATED_PLUGIN;
use crate::handle::form_handle;
use crate::natives::lock;
use crate::regard::attacks_on_sight;
use crate::runtime::Runtime;
use crate::state::State;
use crate::teammates::WAITING;

/// The record flag of a persistent reference (xEdit, `REFR` record flags).
const PERSISTENT: u32 = 0x400;

/// The most references kept that wait for their `OnReset`.
pub const MAX_RESET_EVENTS: usize = 1 << 16;

/// Saved cell timers ([`crate::RuntimeSnapshot::resets`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ResetSnapshot {
    /// The cells the player left: the game hour and whether the cell
    /// was cleared, by cell.
    pub left: Vec<(GlobalFormId, f64, bool)>,
    /// References a reset started over that were not loaded since: they
    /// get `OnReset` when they are.
    pub events: Vec<GlobalFormId>,
    /// Cells `Cell.Reset` flagged, and whether the player was in each.
    pub flagged: Vec<(GlobalFormId, bool)>,
}

impl ResetSnapshot {
    /// Whether the game hour a cell was left at may be saved: a finite,
    /// non-negative number.
    pub fn check_hours(hours: f64) -> Result<(), String> {
        if !hours.is_finite() || hours < 0.0 {
            return Err(format!("a cell left at hour {hours}"));
        }
        Ok(())
    }

    /// Whether a save may hold this: what a decoder refuses. Hours that
    /// are not finite non-negative numbers, a cell listed twice (the list
    /// is by cell, in order) and more cells than [`MAX_LOCKS`].
    /// [`crate::Runtime::restore`] drops what does not pass instead.
    pub fn check(&self) -> Result<(), String> {
        for &(_, hours, _) in &self.left {
            Self::check_hours(hours)?;
        }
        if self.left.len() > MAX_LOCKS {
            return Err(format!("{} cells left", self.left.len()));
        }
        if self.left.windows(2).any(|w| w[0].0 >= w[1].0) {
            return Err("a cell left twice".into());
        }
        if self.events.len() > MAX_RESET_EVENTS || self.events.windows(2).any(|w| w[0] >= w[1]) {
            return Err("references waiting for OnReset that no game keeps".into());
        }
        if self.flagged.len() > MAX_LOCKS || self.flagged.windows(2).any(|w| w[0].0 >= w[1].0) {
            return Err("cells flagged for a reset that no game keeps".into());
        }
        Ok(())
    }
}

impl State {
    /// Whether `cell` is cleared: its location is marked so, or `refs` (the
    /// ones the runtime knows) hold hostile actors, all dead (see the
    /// module docs).
    pub(crate) fn cell_cleared(&mut self, cell: GlobalFormId, refs: &[GlobalFormId]) -> bool {
        if let Some(location) = self.world.cell_location(cell)
            && self.location_cleared(location)
        {
            return true;
        }
        let player = self.player;
        let mut hostile = false;
        for &r in refs {
            // Only references the runtime has seen: an actor that was
            // never loaded cannot have been killed.
            let alive = match self.refs.get(&r) {
                Some(Some(s)) if s.signature == *b"ACHR" && r != player && !s.disabled => !s.dead,
                _ => continue,
            };
            let aggression = self.av_base(r, "aggression").unwrap_or(0.0);
            if !attacks_on_sight(aggression, self.regard(r, player)) {
                continue;
            }
            if alive {
                return false;
            }
            hostile = true;
        }
        hostile
    }

    /// The cell timers for a save: at most [`MAX_LOCKS`] cells, the most
    /// recently left kept (the shown cells count as left now).
    pub(crate) fn resets_snapshot(&mut self) -> ResetSnapshot {
        let now = self.clock_game;
        let mut left: BTreeMap<GlobalFormId, (f64, bool)> = self
            .cells_left()
            .into_iter()
            .map(|(c, l)| (c, (l.hours, l.cleared)))
            .collect();
        let world = self.world.clone();
        for cell in self.cells_shown() {
            let refs = world.cell_residents(cell);
            let cleared = self.cell_cleared(cell, &refs);
            left.insert(cell, (now, cleared));
        }
        let mut left: Vec<(GlobalFormId, f64, bool)> =
            left.into_iter().map(|(c, (h, k))| (c, h, k)).collect();
        if left.len() > MAX_LOCKS {
            // Over the cap the cells left most recently are kept; the ones
            // dropped have no timer after the load, so they never reset
            // (a cap a game does not reach: MAX_LOCKS cells).
            left.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            left.truncate(MAX_LOCKS);
            left.sort_by_key(|c| c.0);
        }
        let events = self.reset_events.iter().copied().collect();
        let flagged = self.flagged_cells().into_iter().collect();
        ResetSnapshot {
            left,
            events,
            flagged,
        }
    }

    /// Takes the timers of a save (what does not pass
    /// [`ResetSnapshot::check`] is dropped). They are held until this game
    /// attaches to the world ([`crate::level_hold`]); nothing is shown yet.
    pub(crate) fn restore_resets(&mut self, s: &ResetSnapshot) {
        let left = s
            .left
            .iter()
            .filter(|(_, h, _)| ResetSnapshot::check_hours(*h).is_ok())
            .take(MAX_LOCKS)
            .map(|&(c, hours, cleared)| (c, CellLeft { hours, cleared }))
            .collect();
        let flagged = s.flagged.iter().take(MAX_LOCKS).copied().collect();
        self.hold_cells(left, flagged);
        self.reset_events = s.events.iter().take(MAX_RESET_EVENTS).copied().collect();
    }

    /// Drops what was worked out from the old level of the references
    /// the world levelled anew since the last call.
    pub(crate) fn apply_cell_resets(&mut self) {
        if !self.level_hold_attached() {
            return;
        }
        let resets = self.world.leveling().take_resets();
        for &id in &resets.references {
            // A follower told to wait elsewhere still waits; a dead one
            // that respawns below does not.
            let waits = self
                .is_teammate(id)
                .then(|| self.av_get(id, WAITING))
                .flatten()
                .filter(|&v| v != 0.0);
            self.forget_derived(id);
            if let Some(v) = waits {
                self.av_set_base(id, WAITING, v);
            }
        }
        if resets.contents.is_empty() {
            return;
        }
        // The runtime, which has the VM, starts their scripts over.
        self.script_resets.extend_from_slice(&resets.contents);
        self.reset_object_states(&resets.contents);
        let releveled: BTreeSet<GlobalFormId> = resets.references.into_iter().collect();
        if !self.script_effects.is_empty() {
            // What comes back comes back without what scripts played on it.
            let reset: BTreeSet<GlobalFormId> = resets.contents.iter().copied().collect();
            self.script_effects.retain(|e| !reset.contains(&e.target));
        }
        for id in resets.contents {
            self.reset_placed(id);
            self.reset_reference(id, releveled.contains(&id));
        }
    }

    /// Whether a reset of its cell starts the scripts of `id` over, and
    /// sends it `OnReset` (see the module docs).
    fn scripts_start_over(&mut self, id: GlobalFormId) -> bool {
        // What was taken or dropped is where the player put it; what is
        // loaded is not in the cell that reset (that one is not shown yet).
        if id == self.player
            || self.loaded_refs.contains(&id)
            || self.is_held(id)
            || self.inventories.stacks.contains_key(&id)
            || !self.respawn_flagged(id)
        {
            return false;
        }
        match self.reference(id).map(|s| (s.signature, s.cell)) {
            // An actor that stays as it is keeps what its scripts know of it.
            // TODO(unverified): an actor moved out of its record's cell
            // keeps its scripts (it keeps what it carries), another object
            // a script moved away does not.
            Some((signature, cell)) if signature == *b"ACHR" => {
                !self.is_teammate(id) && !self.moved_from_record(id, cell) && self.respawns(id)
            }
            Some(_) => true,
            None => false,
        }
    }

    /// Ends the update, animation event, line of sight and other
    /// registrations the scripts of `handles` made.
    fn forget_registrations(&mut self, handles: &HashSet<Handle>) {
        self.timers.retain(|t| !handles.contains(&t.handle));
        self.forms.registrations.retain(|r| !handles.contains(&r.0));
        self.forms
            .inventory_filters
            .retain(|k, _| !handles.contains(&k.0));
        self.anim.forget_owners(handles);
        self.sight.forget_owners(handles);
    }

    /// Drops what was worked out from the old level of `id`.
    fn forget_derived(&mut self, id: GlobalFormId) {
        // Its effects end as any do, so that their scripts hear of it;
        // before the values go, as an effect that ends makes them.
        self.dispel_where(id, |_| true);
        self.actors.states.remove(&id);
        self.actors.values.remove(&id);
        self.actors.looked_states.remove(&id);
        self.actors.looked_values.remove(&id);
        self.magic.forget_actor(id);
        self.ragdoll.forget_actor(id);
    }

    /// `id` is in a cell that reset: what comes back (see the module
    /// docs). `releveled`: its kept level was dropped.
    fn reset_reference(&mut self, id: GlobalFormId, releveled: bool) {
        // Only what the runtime has seen can have changed: a dead actor,
        // or one that levels anew; and what holds an inventory (a loaded
        // save holds that without the reference). The rest, most of a
        // cell, is not looked at.
        let actor_to_reset = match self.refs.get(&id) {
            Some(Some(s)) => s.signature == *b"ACHR" && (s.dead || releveled),
            _ => false,
        };
        if id == self.player
            || !(actor_to_reset || self.holds_inventory(id))
            || !self.respawn_flagged(id)
        {
            return;
        }
        let Some((signature, base, dead, starts_dead, disabled, cell)) =
            self.reference(id).map(|s| {
                (
                    s.signature,
                    s.base,
                    s.dead,
                    s.starts_dead,
                    s.disabled,
                    s.cell,
                )
            })
        else {
            return;
        };
        if signature == *b"ACHR" {
            if disabled {
                return;
            }
            if dead {
                if !starts_dead && self.respawns(id) {
                    self.respawn(id);
                }
            } else if releveled
                && !self.is_teammate(id)
                && !self.moved_from_record(id, cell)
                && self.respawns(id)
            {
                // The rule of the dead: an actor that stays (unique,
                // essential, one a script or the AI moved out of its
                // cell) keeps what it carries, with what it was given.
                self.forget_inventory(id);
            }
        } else if let Some(base) = base
            && self.holds_inventory(id)
            && self.world.container_info(base).is_some_and(|c| c.respawns)
        {
            self.refill(id);
        }
    }

    /// Whether no reset takes `id` from where the player left it: its
    /// "No Respawn" flag, or a quest alias holds it (CK wiki "Cell
    /// Reset"). A persistent item stays too, so that no second one of a
    /// quest's lies there: TODO(unverified), that page exempts none.
    /// Persistent doors and containers reset like the others.
    pub(crate) fn stays_where_put(&mut self, id: GlobalFormId) -> bool {
        if !self.respawn_flagged(id) || !self.alias_table.holding(id).is_empty() {
            return true;
        }
        let flags = self.world.with_record(id, |info, _| info.flags);
        let persistent = flags
            .and_then(Result::ok)
            .is_none_or(|f| f & PERSISTENT != 0);
        let base = self.reference(id).and_then(|s| s.base);
        persistent && base.is_some_and(|b| self.world.item_info(b).is_some())
    }

    /// Whether the record of `id` or of its base names scripts.
    pub(crate) fn scripted_record(&mut self, id: GlobalFormId) -> bool {
        let base = self.reference(id).and_then(|s| s.base);
        [Some(id), base].into_iter().flatten().any(|of| {
            let vmad = self.world.with_record(of, |_, body| {
                Subrecords::new(body.data())
                    .flatten()
                    .any(|s| &s.signature.0 == b"VMAD")
            });
            vmad.and_then(Result::ok).unwrap_or(false)
        })
    }

    /// A placed object of a reset cell: a taken item lies there again
    /// (what was taken stays in the inventory), a moved item goes back, a
    /// lock is locked again and a leveled item is what it rolls now.
    /// What the player dropped stays, as does what
    /// [`State::stays_where_put`] names.
    fn reset_placed(&mut self, id: GlobalFormId) {
        let seen = match self.refs.get(&id) {
            Some(Some(s)) => s.signature == *b"REFR",
            _ => self.is_held(id) || self.world.leveling().roll(id).is_some(),
        };
        if !seen || id.plugin_index() == CREATED_PLUGIN || self.stays_where_put(id) {
            return;
        }
        if self.inventories.stacks.contains_key(&id) {
            return;
        }
        // A scripted one stays the inventory's: its scripts are the
        // item's there (TODO(unverified): the original's new copy).
        if self.is_held(id) && self.scripted_record(id) {
            return;
        }
        if self.inventories.held.remove(&id).is_some() {
            self.inventories.dropped.remove(&id);
            self.note_enable_flip(id);
        }
        // A pin left by an alias that has let go.
        self.world.leveling().pin_roll(id, false);
        let roll = self
            .world
            .leveling()
            .roll(id)
            .and_then(|_| self.world.placed_roll(id));
        if let (Some(roll), Some(base)) = (roll, self.ref_baseline.get_mut(&id)) {
            base.base = roll.item;
            base.item_count = Some(roll.count);
        }
        let Some(home) = self.ref_baseline.get(&id).cloned() else {
            return;
        };
        // Only an item goes back: what else moved puts itself back by its
        // script, as the swinging walls do on `OnReset`.
        let item = home.base.is_some_and(|b| self.world.item_info(b).is_some());
        if let Some(Some(s)) = self.refs.get_mut(&id) {
            let before = s.clone();
            if item {
                s.base = home.base;
                s.item_count = home.item_count;
                s.position = home.position;
                s.angle = home.angle;
                s.cell = home.cell;
            }
            s.locked = home.locked;
            s.lock_level = home.lock_level;
            s.open_state = home.open_state;
            if *s != before {
                self.note_changed(id);
            }
        }
    }

    /// Whether an actor now in `cell` (None: where its record placed it)
    /// is out of the cell its record places it in: a follower away from
    /// home. One the AI walked out and back, or that was moved to the cell
    /// it stands in anyway, is not.
    fn moved_from_record(&self, id: GlobalFormId, cell: Option<GlobalFormId>) -> bool {
        let Some(cell) = cell else { return false };
        // A persistent reference's record cell is the worldspace's
        // persistent cell; it stands in a grid cell of it.
        self.world.reference_cell(id) != Some(cell)
            && self.world.reference_home_cell(id) != Some(cell)
    }

    /// Whether `holder` has an inventory to reset.
    pub(crate) fn holds_inventory(&self, holder: GlobalFormId) -> bool {
        self.inventories.filled.contains(&holder)
            || self.inventories.by_holder.contains_key(&holder)
            || self.inventories.taken.contains_key(&holder)
    }

    /// Empties `holder`'s inventory; it is filled from its record again
    /// the next time anything asks what it holds.
    pub(crate) fn forget_inventory(&mut self, holder: GlobalFormId) {
        // What a quest alias holds or gave stays with it (CK wiki "Cell
        // Reset").
        let given = self.kept_alias_items(holder);
        let held: Vec<(GlobalFormId, u32)> = self
            .inventories
            .held
            .iter()
            .filter(|&(r, &h)| h == holder && !self.alias_table.holding(*r).is_empty())
            .map(|(&r, _)| r)
            .collect::<Vec<_>>()
            .into_iter()
            .filter_map(|r| {
                let form = self.reference(r)?.base?;
                Some((form, self.stack_size(r)))
            })
            .collect();
        // Held and given together, never more of a form than is there:
        // not what was taken out of it since.
        let mut kept: std::collections::BTreeMap<GlobalFormId, u32> = Default::default();
        for (form, count) in held.into_iter().chain(given) {
            let n = kept.entry(form).or_insert(0);
            *n = n.saturating_add(count).min(self.item_count(holder, form));
        }
        self.forget_item_state(holder);
        self.followers.dressed.remove(&holder);
        self.inventories.by_holder.remove(&holder);
        self.inventories.filled.remove(&holder);
        self.inventories.taken.remove(&holder);
        for (form, count) in kept {
            self.give_quietly(holder, form, count, 0);
        }
        // A script's outfit comes back with what comes back.
        if self.outfit_pieces(holder).is_some() {
            self.fill_inventory(holder);
            self.wear_outfit(holder);
        }
        self.inventories.revision = crate::inventory::next_revision();
    }

    /// A dead actor comes back: alive, where its record placed it, with
    /// nothing of what it went through.
    fn respawn(&mut self, id: GlobalFormId) {
        self.set_dead(id, false);
        self.uneat(id);
        self.forget_derived(id);
        self.forget_inventory(id);
        self.set_teammate(id, false, true);
        self.end_ordeal(id);
        let home = self.ref_baseline.get(&id).map(|b| (b.position, b.angle));
        if let (Some((position, angle)), Some(Some(s))) = (home, self.refs.get_mut(&id)) {
            s.position = position;
            s.angle = angle;
            s.cell = None;
        }
        self.note_changed(id);
    }

    /// What a fight and the scripts put an actor in ends with a reset.
    pub(crate) fn end_ordeal(&mut self, id: GlobalFormId) {
        self.set_combat_target(id, None);
        self.controls.restrained.remove(&id);
        self.actors.ghosts.remove(&id);
        self.actors.pc_dialogue.remove(&id);
        // TODO(unverified): that a reset puts the actor back on the meter.
        self.actors.off_stealth_meter.remove(&id);
        self.actors.flying.remove(&id);
        self.actors.forced_landing.remove(&id);
        // A reset parts a cart and its horse.
        self.tethers.retain(|&cart, t| cart != id && t.horse != id);
        self.riders.retain(|&r, v| r != id && *v != id);
        let riders = &self.riders;
        self.cart_idles.retain(|r, _| riders.contains_key(r));
        self.cart_replay.retain(|r| riders.contains_key(r));
    }

    /// A container that respawns empties and rolls its contents anew (a
    /// new seed from the game clock; a roll at the player's level, as the
    /// reference levels anew).
    pub(crate) fn refill(&mut self, id: GlobalFormId) {
        let was_filled = self.inventories.filled.contains(&id);
        self.forget_inventory(id);
        if was_filled {
            // Never 0: the seed of the first fill.
            let salt = crate::items::hash(self.clock_game.to_bits()) | 1;
            self.fill_inventory_salted(id, salt);
        }
    }
}

impl Runtime {
    /// Starts over the scripts of what a cell reset brought back: what
    /// their old run was doing ends, their variables and properties are
    /// as the plugin gives them, `OnInit` is queued, their registrations
    /// are gone, and `OnReset` waits for the reference's next
    /// `OnCellAttach`.
    pub(crate) fn reset_scripts(&mut self) {
        let ids: Vec<(GlobalFormId, bool)> = {
            let mut st = lock(&self.shared);
            let ids = std::mem::take(&mut st.script_resets);
            // A new leveled pick may bring scripts where there were none.
            for id in &ids {
                self.scriptless.remove(id);
            }
            ids.into_iter()
                .filter_map(|id| {
                    let own = self.attached.contains_key(&form_handle(id));
                    // With no script of its own, only an alias hears of it.
                    ((own || !st.aliases_holding(id).is_empty()) && st.scripts_start_over(id))
                        .then_some((id, own))
                })
                .collect()
        };
        if ids.is_empty() {
            return;
        }
        let handles: HashSet<Handle> = ids
            .iter()
            .filter(|i| i.1)
            .map(|i| form_handle(i.0))
            .collect();
        self.vm.end_runs(&handles);
        lock(&self.shared).forget_registrations(&handles);
        for (id, own) in ids {
            if own {
                let class = lock(&self.shared).form_type(id);
                let scripts = self.form_scripts(id);
                self.attach_scripts(form_handle(id), Some(class), &scripts, true);
            }
            let mut st = lock(&self.shared);
            if st.reset_events.len() < MAX_RESET_EVENTS {
                st.reset_events.insert(id);
            }
        }
    }

    /// Follows the cell resets the world has queued (what comes back, see
    /// the module docs) now rather than at the next frame: the host calls
    /// it before it reads who is alive in a cell it just assembled.
    pub fn follow_cell_resets(&self) {
        lock(&self.shared).apply_cell_resets();
    }

    /// The game shows `cell` to the player (its references load): its
    /// timer stops.
    pub fn cell_shown(&self, cell: GlobalFormId) {
        let mut st = lock(&self.shared);
        st.shown_cells.insert(cell);
        st.attach_leveling();
        // A game that gave the world back tells it nothing.
        if st.level_hold_attached() {
            st.world.cell_shown(cell);
        }
        // The cell was assembled (and so reset, when it was due) before
        // it is shown: what came back is back before its references load.
        st.apply_cell_resets();
    }

    /// The game hides `cell` (the player left it; `refs` are its
    /// references): its timer starts.
    pub fn cell_hidden(&self, cell: GlobalFormId, refs: &[GlobalFormId]) {
        let mut st = lock(&self.shared);
        st.shown_cells.remove(&cell);
        st.attach_leveling();
        if st.level_hold_attached() {
            let cleared = st.cell_cleared(cell, refs);
            st.world.cell_hidden(cell, cleared);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_records::social::{REACTION_ALLY, REACTION_ENEMY, REACTION_FRIEND, REACTION_NEUTRAL};

    #[test]
    fn hostile_is_what_attacks_the_player_on_sight() {
        // Unaggressive: never. Aggressive: enemies. Very aggressive:
        // enemies and neutrals. Frenzied: anyone.
        assert!(!attacks_on_sight(0.0, REACTION_ENEMY));
        assert!(attacks_on_sight(1.0, REACTION_ENEMY));
        assert!(!attacks_on_sight(1.0, REACTION_NEUTRAL));
        assert!(attacks_on_sight(2.0, REACTION_NEUTRAL));
        assert!(!attacks_on_sight(2.0, REACTION_FRIEND));
        assert!(attacks_on_sight(3.0, REACTION_NEUTRAL));
        assert!(attacks_on_sight(3.0, REACTION_ALLY));
    }

    #[test]
    fn a_save_holds_each_cell_once_with_a_real_hour() {
        let ok = ResetSnapshot {
            left: vec![
                (GlobalFormId(1), 0.0, false),
                (GlobalFormId(2), 1.0e6, true),
            ],
            events: vec![GlobalFormId(3), GlobalFormId(4)],
            flagged: vec![(GlobalFormId(5), true), (GlobalFormId(6), false)],
        };
        assert_eq!(ok.check(), Ok(()));
        let twice = ResetSnapshot {
            left: vec![(GlobalFormId(1), 0.0, false), (GlobalFormId(1), 1.0, true)],
            ..Default::default()
        };
        assert!(twice.check().is_err());
        let waits_twice = ResetSnapshot {
            events: vec![GlobalFormId(3), GlobalFormId(3)],
            ..Default::default()
        };
        assert!(waits_twice.check().is_err());
        for hours in [f64::NAN, f64::INFINITY, -0.5] {
            let bad = ResetSnapshot {
                left: vec![(GlobalFormId(1), hours, false)],
                ..Default::default()
            };
            assert!(bad.check().is_err(), "{hours}");
        }
    }
}

//! `ObjectReference.Reset`, with the pieces of a cell's reset
//! ([`crate::cell_resets`]), and `Cell.Reset`.
//!
//! CK wiki "Reset - ObjectReference",
//! <https://ck.uesp.net/wiki/Reset_-_ObjectReference>: back to its
//! original place, its inventory reset, an actor resurrected, factions
//! and relationships kept. With a target, a reference that is loaded goes
//! there instead; one that is not goes to its editor place.
//!
//! * An actor loses what it went through (values, effects, combat, a cut
//!   head); its factions, spells and perks stay, and its abilities are put
//!   on it again. One that starts dead is dead again (TODO(unverified)). A
//!   dead teammate brought back is a teammate no longer
//!   (TODO(unverified)).
//! * A door or container takes its record's lock and open state back (CK
//!   wiki "Cell Reset": "Doors reset their open state and lock setting"),
//!   and the saved animation state is dropped.
//! * The enable state stays (CK wiki "Cell Reset"), so a disabled
//!   reference stays disabled. So does "destroyed": the shipped scripts
//!   that want it off set it off after the call (TODO(unverified)).
//! * Its scripts do **not** start over and it gets no `OnReset`: many
//!   shipped `OnReset` handlers call `Reset` on themselves and go on, which
//!   would go round for ever otherwise. The CK wiki's "ResetReference"
//!   says the console command does not clear script variables either.
//!   TODO(unverified) for the native.
//! * A reference made at play has no editor place: it is resurrected and
//!   its inventory reset where it is, or at the target.
//! * One picked up into an inventory is left there, and the player is left
//!   as he is (TODO(unverified)).
//! * The function is latent in the original; here it returns at once
//!   (TODO(unverified): how long it takes).

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};

use crate::natives::{form_arg, this_form, this_ref};
use crate::state::State;
use crate::teammates::WAITING;

type Res = Result<Value, String>;

fn reset_reference(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    st.reset_to_original(id, form_arg(c, 0));
    Ok(Value::None)
}

impl State {
    /// `ObjectReference.Reset` (see the module docs).
    fn reset_to_original(&mut self, id: GlobalFormId, target: Option<GlobalFormId>) {
        if id == self.player || self.is_held(id) {
            return;
        }
        // Asked before anything moves it.
        let loaded = self.loaded_refs.contains(&id) || self.has_3d(id);
        let Some((signature, dead, starts_dead)) = self
            .reference(id)
            .map(|r| (r.signature, r.dead, r.starts_dead))
        else {
            return;
        };
        if self.holds_inventory(id) {
            if signature == *b"ACHR" {
                self.forget_inventory(id);
            } else {
                self.refill(id);
            }
        }
        if signature == *b"ACHR" {
            self.reset_actor(id, dead, starts_dead);
        }
        self.delayed.retain(|d| d.child != id);
        self.object_states.remove(&id);
        if self.harvested.remove(&id) {
            self.note_changed(id);
        }
        self.script_effects.retain(|e| e.target != id);

        let home = self.load_ref(id);
        if let Some(home) = &home
            && signature != *b"ACHR"
        {
            let mut opened = false;
            if let Some(r) = self.reference(id) {
                r.locked = home.locked;
                r.lock_level = home.lock_level;
                opened = r.open_state != home.open_state;
                r.open_state = home.open_state;
            }
            if opened {
                self.note_open_changed(id);
            }
        }
        if let Some(t) = target.filter(|_| loaded)
            && let Some(angle) = self.reference(t).map(|r| r.angle)
        {
            let at = self.reference(t).map(|r| r.position).unwrap_or_default();
            let cell = self.parent_cell(t);
            self.put(id, at, angle, cell, cell.unwrap_or(t));
        } else if let Some(home) = home {
            let record_cell = self.world.reference_cell(id);
            let mut moved = false;
            if let Some(r) = self.reference(id) {
                moved = (r.position, r.angle) != (home.position, home.angle)
                    || r.cell.is_some_and(|c| Some(c) != record_cell);
                r.position = home.position;
                r.angle = home.angle;
                r.cell = None;
            }
            if moved {
                self.note_changed(id);
            }
        }
    }

    /// The actor part of `Reset`: alive (or dead, as its record starts
    /// it), with nothing of what it went through.
    fn reset_actor(&mut self, id: GlobalFormId, dead: bool, starts_dead: bool) {
        // A follower told to wait still waits.
        let waits = self.av_get(id, WAITING).filter(|&v| v != 0.0);
        // Its effects end as any do, so that their scripts hear of it.
        // Before the values go: an effect that ends makes them.
        let abilities = self.magic.abilities.contains(&id);
        self.dispel_where(id, |_| true);
        self.forget_body(id);
        self.uneat(id);
        self.actors.deferred.remove(&id);
        self.set_dead(id, starts_dead);
        self.actors.values.remove(&id);
        self.actors.looked_values.remove(&id);
        self.magic.forget_actor(id);
        self.ragdoll.forget_actor(id);
        self.end_ordeal(id);
        if dead {
            self.set_teammate(id, false, true);
        } else if let Some(v) = waits
            && self.is_teammate(id)
        {
            self.av_set_base(id, WAITING, v);
        }
        // The spells stay, so what its abilities (an alias's too) put on
        // it comes back, as with `Resurrect`.
        if abilities {
            self.ensure_abilities(id);
        }
        self.put_worn_again(id);
    }
}

/// `Cell.Reset()`: flags the cell for a reset the next time the player
/// enters it, also one of a zone that never resets; an exterior cell is
/// not flagged (CK wiki "Reset - Cell",
/// <https://ck.uesp.net/wiki/Reset_-_Cell>, and "Cell Reset"). The
/// shipped callers flag a dungeon as their quest is taken up, to find its
/// boss alive and its chests full. TODO(unverified): that the items the
/// player dropped there are cleaned up too, which "Cell Reset" says, is
/// not done.
fn reset_cell(st: &mut State, c: &NativeCall<'_>) -> Res {
    let cell = this_form(c)?;
    st.attach_leveling();
    // A game that gave the world back flags nothing.
    if st.level_hold_attached() {
        st.world.flag_cell_reset(cell);
    }
    Ok(Value::None)
}

pub(crate) const NATIVES: &[(&str, &str)] = &[("Cell", "Reset"), ("ObjectReference", "Reset")];

pub(crate) fn function(class: &str, name: &str) -> Option<fn(&mut State, &NativeCall<'_>) -> Res> {
    Some(match (class, name) {
        ("Cell", "Reset") => reset_cell,
        ("ObjectReference", "Reset") => reset_reference,
        _ => return None,
    })
}

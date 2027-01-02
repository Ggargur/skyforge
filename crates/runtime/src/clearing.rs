//! Locations cleared: a location is cleared when all of its bosses, the
//! special references of type `Boss` in its `LCSR`/`ACSR` lists, are
//! dead (CK wiki "Cell Reset", "When are Locations Cleared?"), or when a
//! script says so (`Location.SetCleared`). Its cells then wait the longer
//! respawn time, `IsCleared` and `GetLocationCleared` answer yes, and the
//! maps say so. It stays cleared after it respawns (UESP
//! "Skyrim:Dungeons", "Clearing"). A disabled boss is not waited for
//! (TODO(unverified)).
//!
//! The "Dungeons Cleared" statistic counts those with the keyword
//! `LocTypeClearable` (TODO(unverified): that this is the original's
//! mark; the masters have 214 such with a boss and 216 places without,
//! farms and houses among them).

use sky_loadorder::GlobalFormId;
use sky_records::{FormRef, Lctn, RecordView};

use crate::state::State;

/// The location ref type `Boss` (`Skyrim.esm`).
const BOSS: GlobalFormId = GlobalFormId(0x0001_30F7);
/// The keyword `LocTypeClearable` (`Skyrim.esm`).
const CLEARABLE: GlobalFormId = GlobalFormId(0x000F_5E80);
/// Parent locations followed at most.
const MAX_PARENTS: usize = 16;

impl State {
    /// `Location.SetCleared`: the mark, and the cells of the location
    /// left so far wait the time of a cleared cell, or the usual one.
    pub(crate) fn mark_cleared(&mut self, location: GlobalFormId, on: bool) {
        self.actors.cleared.insert(location, on);
        self.attach_leveling();
        if self.level_hold_attached() {
            self.world.cells_of_location_cleared(location, on);
        }
    }

    /// `actor` died: the location whose boss it was is cleared if no
    /// other boss of it lives.
    pub(crate) fn note_boss_death(&mut self, actor: GlobalFormId) {
        let Some(r) = self.reference(actor) else {
            return;
        };
        if !r.ref_types.contains(&BOSS) {
            return;
        }
        // The location it persists in or was placed in, or one above,
        // lists it.
        let from = [r.persist_location, r.editor_location];
        for start in from.into_iter().flatten() {
            let mut at = Some(start);
            for _ in 0..MAX_PARENTS {
                let Some(location) = at else { break };
                let listed = (self.location_lists(location))
                    .is_some_and(|l| l.special.contains(&(BOSS, actor)));
                if listed {
                    if !self.location_cleared(location) && self.ref_type_alive(location, BOSS) == 0
                    {
                        self.mark_cleared(location, true);
                        if self.has_keyword(location, CLEARABLE) {
                            self.increment_stat("Dungeons Cleared", 1);
                        }
                    }
                    return;
                }
                at = self.parent_location(location);
            }
        }
    }

    /// The map markers (`LCTN` `MNAM`) of the cleared locations.
    pub(crate) fn cleared_markers(&self) -> Vec<GlobalFormId> {
        let order = self.world.load_order();
        let cleared = self.actors.cleared.iter().filter(|(_, on)| **on);
        cleared
            .filter_map(|(&location, _)| {
                self.world
                    .with_record(location, |info, body| {
                        let l = Lctn::decode(body, info.localized).ok()?;
                        let marker: Option<FormRef> = l.marker;
                        marker?.resolve(order, info.plugin).ok()
                    })?
                    .ok()
                    .flatten()
            })
            .collect()
    }
}

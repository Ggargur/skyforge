//! Whose leveling state the world holds.
//!
//! [`sky_world::leveling::Leveling`] (the player's level, the kept
//! levels, the cell timers and the clock) lives in the [`sky_world::World`],
//! which a game being loaded shares with the game still running. So a
//! runtime keeps its own copy of what it restored and puts it into the
//! world only when it *attaches*: when the host hands it over
//! ([`Runtime::attach_leveling`]), or at the first thing a running game
//! does (a frame, a cell shown or hidden, a reference loaded). The
//! runtime it replaces
//! detaches first ([`Runtime::detach_leveling`]) and takes back what the
//! world holds, so nothing the old game does after the swap touches the
//! new one's timers, and its own save is still whole.
//!
//! While attached the world is the store; a restore then writes through.

use std::collections::BTreeMap;

use sky_loadorder::GlobalFormId;
use sky_world::leveling::{CellLeft, LevelLocks};
use sky_world::placed_rolls::PlacedRoll;

use crate::natives::lock;
use crate::runtime::Runtime;
use crate::state::State;

/// What a runtime holds of the world's leveling while it is not attached.
#[derive(Debug, Default)]
pub(crate) struct LevelHold {
    attached: bool,
    /// Gave the world back to a game that replaced it: it never attaches
    /// again, so a frame or a cell event of a game on its way out cannot
    /// clobber the one swapped in.
    detached: bool,
    locks: LevelLocks,
    /// Leveled references read with no roll kept before this game got the
    /// world: at the level of the game then there, read again on attach.
    guessed: Vec<GlobalFormId>,
    left: BTreeMap<GlobalFormId, CellLeft>,
    flagged: BTreeMap<GlobalFormId, bool>,
}

impl State {
    /// Puts this game's leveling state into the world (once; see the
    /// module docs). The clock and the player's level are the state's own.
    pub(crate) fn attach_leveling(&mut self) {
        if self.level_hold.attached || self.level_hold.detached {
            return;
        }
        let held = std::mem::take(&mut self.level_hold);
        self.level_hold.attached = true;
        let lv = self.world.leveling();
        lv.set_player_level(self.progression.level);
        lv.restore(held.locks);
        lv.restore_cells(held.left, held.flagged);
        lv.set_clock(self.clock_game);
        for id in held.guessed {
            let roll = self.world.placed_roll(id);
            if let (Some(Some(r)), Some(roll)) = (self.refs.get_mut(&id), roll) {
                r.base = roll.item;
                r.item_count = Some(roll.count);
                // What the record gives, too: not a change to save.
                if let Some(base) = self.ref_baseline.get_mut(&id) {
                    base.base = roll.item;
                    base.item_count = Some(roll.count);
                }
            }
        }
        // Read by a load at the levels of the game it replaces: again
        // where this one's differ, not at its first change of location.
        if self.lookups.persistent_actors.is_some() {
            self.warm_actor_factions();
        }
    }

    pub(crate) fn level_hold_attached(&self) -> bool {
        self.level_hold.attached
    }

    /// Takes back what the world holds, so that another game may attach.
    pub(crate) fn detach_leveling(&mut self) {
        if !self.level_hold.attached {
            // Never attached: it keeps what it holds, and never attaches.
            self.level_hold.detached = true;
            return;
        }
        let lv = self.world.leveling();
        self.level_hold = LevelHold {
            attached: false,
            detached: true,
            locks: lv.locks(),
            left: lv.cells(),
            flagged: lv.flagged_cells(),
            guessed: Vec::new(),
        };
    }

    /// The kept levels, for a save.
    pub(crate) fn level_locks(&self) -> LevelLocks {
        if self.level_hold.attached {
            self.world.leveling().locks()
        } else {
            self.level_hold.locks.clone()
        }
    }

    /// The cells left, for a save.
    pub(crate) fn cells_left(&self) -> BTreeMap<GlobalFormId, CellLeft> {
        if self.level_hold.attached {
            self.world.leveling().cells()
        } else {
            self.level_hold.left.clone()
        }
    }

    /// The cells flagged for a reset, for a save.
    pub(crate) fn flagged_cells(&self) -> BTreeMap<GlobalFormId, bool> {
        if self.level_hold.attached {
            self.world.leveling().flagged_cells()
        } else {
            self.level_hold.flagged.clone()
        }
    }

    /// The cells shown now: none before this game attaches.
    pub(crate) fn cells_shown(&self) -> Vec<GlobalFormId> {
        if self.level_hold.attached {
            self.world.leveling().shown_cells()
        } else {
            Vec::new()
        }
    }

    /// Notes `id` as rolled before the world was this game's.
    pub(crate) fn guessed_roll(&mut self, id: GlobalFormId) {
        self.level_hold.guessed.push(id);
    }

    /// The roll kept for `id` by a game not attached.
    pub(crate) fn held_roll(&self, id: GlobalFormId) -> Option<PlacedRoll> {
        self.level_hold.locks.rolls.get(&id).copied()
    }

    pub(crate) fn hold_level_locks(&mut self, locks: LevelLocks) {
        if self.level_hold.attached {
            self.world.leveling().restore(locks);
        } else {
            self.level_hold.locks = locks;
        }
    }

    pub(crate) fn hold_cells(
        &mut self,
        left: BTreeMap<GlobalFormId, CellLeft>,
        flagged: BTreeMap<GlobalFormId, bool>,
    ) {
        if self.level_hold.attached {
            let lv = self.world.leveling();
            lv.restore_cells(left, flagged);
            // The cells' timers count on the clock the world holds: a
            // cell assembled before the next frame must not read a stale
            // one.
            lv.set_clock(self.clock_game);
        } else {
            self.level_hold.left = left;
            self.level_hold.flagged = flagged;
        }
    }

    /// The level kept for `reference` is no more (see
    /// [`sky_world::leveling::Leveling::forget`]).
    pub(crate) fn forget_level(&mut self, reference: GlobalFormId) {
        if self.level_hold.attached {
            self.world.leveling().forget(reference);
        } else {
            self.level_hold.locks.references.remove(&reference);
        }
    }
}

impl Runtime {
    /// This game becomes the one the world's leveling follows: its kept
    /// levels, cell timers, clock and the player's level go into the
    /// world. The host calls it when it takes the runtime over; a runtime
    /// used without a host attaches at its first frame.
    pub fn attach_leveling(&self) {
        lock(&self.shared).attach_leveling();
    }

    /// This game stops being the one the world's leveling follows (a
    /// runtime is replacing it): it takes back what the world holds, and
    /// attaches no more (its frames and cell events leave the world's
    /// state alone).
    pub fn detach_leveling(&self) {
        lock(&self.shared).detach_leveling();
    }
}

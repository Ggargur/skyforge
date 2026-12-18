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
//!   its factions' reaction as the game's combat has it;
//!   TODO(unverified): the original flags the location as cleared by its
//!   own rules),
//! * drops what it worked out from the old level of a reference that
//!   levels anew: the actor values, the actor's spells, factions and
//!   perks (read again from its record at the new level) and the effects
//!   on it, so it comes back as new, and
//! * saves the timers ([`ResetSnapshot`], the `RSET` section). Cells
//!   shown at a save count as left at the save, so a cell the player
//!   saves in and comes back to resets as if the save was the leaving.
//!
//! TODO: a reset does not yet bring dead actors back, refill containers
//! that respawn or roll an actor's inventory again (#200).

use std::collections::BTreeMap;

use sky_loadorder::GlobalFormId;
use sky_records::social::{REACTION_ALLY, REACTION_ENEMY, REACTION_FRIEND, REACTION_NEUTRAL};
use sky_world::leveling::{CellLeft, MAX_LOCKS};

use crate::natives::lock;
use crate::runtime::Runtime;
use crate::state::State;

/// Saved cell timers ([`crate::RuntimeSnapshot::resets`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ResetSnapshot {
    /// The cells the player left: the game hour and whether the cell
    /// was cleared, by cell.
    pub left: Vec<(GlobalFormId, f64, bool)>,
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
        Ok(())
    }
}

/// Whether an actor of `aggression` attacks on sight one it regards with
/// `reaction` (CK: 1 aggressive, enemies; 2 very aggressive, enemies and
/// neutrals; 3 frenzied, anyone but allies and friends): the rule the
/// game's combat follows.
fn attacks_on_sight(aggression: f32, reaction: u32) -> bool {
    match aggression as i32 {
        i32::MIN..=0 => false,
        1 => reaction == REACTION_ENEMY,
        2 => matches!(reaction, REACTION_ENEMY | REACTION_NEUTRAL),
        _ => !matches!(reaction, REACTION_ALLY | REACTION_FRIEND),
    }
}

impl State {
    /// Whether the cell's `refs` (the ones the runtime knows) hold hostile
    /// actors, all dead (see the module docs).
    pub(crate) fn cell_cleared(&mut self, refs: &[GlobalFormId]) -> bool {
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
            if !attacks_on_sight(aggression, self.actor_reaction(r, player)) {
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
            let refs = world.cell_refs(cell).unwrap_or_default();
            let cleared = self.cell_cleared(&refs);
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
        ResetSnapshot { left }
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
        self.hold_cells_left(left);
    }

    /// Drops what was worked out from the old level of the references
    /// the world levelled anew since the last call.
    pub(crate) fn apply_cell_resets(&mut self) {
        if !self.level_hold_attached() {
            return;
        }
        let resets = self.world.leveling().take_resets();
        for id in resets.references {
            self.actors.states.remove(&id);
            self.actors.values.remove(&id);
            self.magic.forget_actor(id);
        }
    }
}

impl Runtime {
    /// The game shows `cell` to the player (its references load): its
    /// timer stops.
    pub fn cell_shown(&self, cell: GlobalFormId) {
        let mut st = lock(&self.shared);
        st.attach_leveling();
        // A game that gave the world back tells it nothing.
        if st.level_hold_attached() {
            st.world.cell_shown(cell);
        }
    }

    /// The game hides `cell` (the player left it; `refs` are its
    /// references): its timer starts.
    pub fn cell_hidden(&self, cell: GlobalFormId, refs: &[GlobalFormId]) {
        let mut st = lock(&self.shared);
        st.attach_leveling();
        if st.level_hold_attached() {
            let cleared = st.cell_cleared(refs);
            st.world.cell_hidden(cell, cleared);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_is_what_attacks_the_player_on_sight() {
        // Unaggressive: never. Aggressive: enemies. Very aggressive:
        // enemies and neutrals. Frenzied: anyone but allies and friends.
        assert!(!attacks_on_sight(0.0, REACTION_ENEMY));
        assert!(attacks_on_sight(1.0, REACTION_ENEMY));
        assert!(!attacks_on_sight(1.0, REACTION_NEUTRAL));
        assert!(attacks_on_sight(2.0, REACTION_NEUTRAL));
        assert!(!attacks_on_sight(2.0, REACTION_FRIEND));
        assert!(attacks_on_sight(3.0, REACTION_NEUTRAL));
        assert!(!attacks_on_sight(3.0, REACTION_ALLY));
    }

    #[test]
    fn a_save_holds_each_cell_once_with_a_real_hour() {
        let ok = ResetSnapshot {
            left: vec![
                (GlobalFormId(1), 0.0, false),
                (GlobalFormId(2), 1.0e6, true),
            ],
        };
        assert_eq!(ok.check(), Ok(()));
        let twice = ResetSnapshot {
            left: vec![(GlobalFormId(1), 0.0, false), (GlobalFormId(1), 1.0, true)],
        };
        assert!(twice.check().is_err());
        for hours in [f64::NAN, f64::INFINITY, -0.5] {
            let bad = ResetSnapshot {
                left: vec![(GlobalFormId(1), hours, false)],
            };
            assert!(bad.check().is_err(), "{hours}");
        }
    }
}

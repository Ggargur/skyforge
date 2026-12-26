//! `OnAttachedToCell()` and `OnDetachedFromCell()`: a reference has moved
//! from a detached cell to an attached one, or back (CK wiki
//! "OnAttachedToCell - ObjectReference", "OnDetachedFromCell -
//! ObjectReference"). An attached cell is one the host shows
//! ([`crate::Runtime::cell_shown`]) or the player is in. A cell that
//! attaches or detaches with the reference in it sends neither: that is
//! `OnCellAttach` and `OnCellDetach`.
//!
//! A move is one the host reports of an actor it walks, or a script's
//! `MoveTo` or `SetPosition`; a placing (a load, a reset, the first place
//! of an actor) is none. The player gets neither ("OnCellAttach -
//! ObjectReference": they never fire on the player's alias). It goes to
//! the reference's scripts, the aliases holding it, then the scripts of
//! the magic effects on it.
//!
//! An event not yet sent goes with the save, as a hit of the same frame
//! does.

use sky_loadorder::GlobalFormId;

use crate::Runtime;
use crate::state::{Command, State};

impl State {
    /// Whether `id` is in an attached cell, before a move; None for the
    /// player, who hears nothing of it.
    pub(crate) fn attached_before(&mut self, id: GlobalFormId) -> Option<bool> {
        (id != self.player).then(|| self.in_attached_cell(id))
    }

    /// After the move: queues the event when that has changed.
    pub(crate) fn attached_after(&mut self, id: GlobalFormId, before: Option<bool>) {
        let Some(before) = before else {
            return;
        };
        let attached = self.in_attached_cell(id);
        if attached != before {
            self.commands.push_back(Command::CellMoved {
                reference: id,
                attached,
            });
        }
    }

    fn in_attached_cell(&mut self, id: GlobalFormId) -> bool {
        let Some(cell) = self.standing_cell(id) else {
            return false;
        };
        // A script moves the player before the host has shown where to:
        // what it then moves to him is attached.
        self.shown_cells.contains(&cell) || self.players_cell() == Some(cell)
    }

    /// The cell the player's state has him in. Only read: asking must not
    /// make a state of its own, which a save would then carry.
    fn players_cell(&self) -> Option<GlobalFormId> {
        let me = self.refs.get(&self.player)?.as_ref()?;
        Some(self.grid_cell(me.cell?, me.position))
    }
}

impl Runtime {
    pub(crate) fn send_cell_moved(&mut self, reference: GlobalFormId, attached: bool) {
        let name = if attached {
            "OnAttachedToCell"
        } else {
            "OnDetachedFromCell"
        };
        self.send_to_actor(reference, name, Vec::new());
    }
}

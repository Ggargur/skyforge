//! The `RSET` section: when the player left each cell, then the
//! references a reset started over that still wait for `OnReset`, then
//! the cells `Cell.Reset` flagged.

use sky_runtime::cell_resets::ResetSnapshot;

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `RSET` section: for each cell the player left, its form, the game
/// hour it was left at and whether it was cleared (they reset after the
/// respawn hours; the encounter zones' locked levels are in `PROG`).
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(&save.runtime.resets.left, |w, &(cell, hours, cleared)| {
        w.form(cell);
        w.f64(hours);
        w.bool(cleared);
    });
    w.records(&save.runtime.resets.events, |w, &id| w.form(id));
    w.records(&save.runtime.resets.flagged, |w, &(cell, inside)| {
        w.form(cell);
        w.bool(inside);
    });
}

/// Reads `RSET` into `save` (a save without it has every cell as the
/// player never left it: none resets until the player leaves it). A cell
/// whose plugin is gone is dropped. What [`ResetSnapshot::check`] refuses
/// is refused (an hour that is not a finite non-negative number, a cell
/// listed twice, more cells than there can be).
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let mut left = r.records_some(|r| {
        let cell = r.form()?;
        let hours = r.f64()?;
        ResetSnapshot::check_hours(hours).map_err(Error::Corrupt)?;
        let cleared = r.bool()?;
        Ok(cell.map(|c| (c, hours, cleared)))
    })?;
    left.sort_by_key(|c| c.0);
    // A save from before has nothing here.
    let mut events = if r.at_end() {
        Vec::new()
    } else {
        r.records_some(|r| r.form())?
    };
    events.sort_unstable();
    let mut flagged = if r.at_end() {
        Vec::new()
    } else {
        r.records_some(|r| {
            let cell = r.form()?;
            let inside = r.bool()?;
            Ok(cell.map(|c| (c, inside)))
        })?
    };
    flagged.sort_by_key(|c| c.0);
    let resets = ResetSnapshot {
        left,
        events,
        flagged,
    };
    resets.check().map_err(Error::Corrupt)?;
    save.runtime.resets = resets;
    Ok(())
}

#[cfg(test)]
mod tests {
    use sky_loadorder::GlobalFormId;

    use super::*;
    use crate::codec::{Slot, Strings};

    #[test]
    fn a_save_from_before_the_waiting_references_has_none() {
        let mut save = SaveGame::default();
        let id = GlobalFormId::new(0, 0x900);
        save.runtime.resets.left = vec![(id, 2.5, true)];
        let mut strings = Strings::default();
        let mut w = Writer::new(&mut strings);
        write(&mut w, &save);
        // The section ended with the cells: without the two empty lists.
        let mut bytes = w.buf;
        assert_eq!(bytes.pop(), Some(0));
        assert_eq!(bytes.pop(), Some(0));
        let plugins = [Some(Slot {
            index: 0,
            max_local: 0xFF_FFFF,
        })];
        let mut out = SaveGame::default();
        read(&mut Reader::new(&bytes, &[], &plugins), &mut out).expect("reads");
        assert_eq!(out.runtime.resets, save.runtime.resets);
    }
}

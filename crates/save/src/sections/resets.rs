//! The `RSET` section: when the player left each cell.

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
    let resets = ResetSnapshot { left };
    resets.check().map_err(Error::Corrupt)?;
    save.runtime.resets = resets;
    Ok(())
}

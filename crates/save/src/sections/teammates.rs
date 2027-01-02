//! The `TEAM` section: the player's teammates.

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `TEAM` section: each teammate.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(&save.runtime.teammates, |w, &id| w.form(id));
}

/// Reads `TEAM` into `save` (a save without it has no teammate). One
/// whose plugin is gone is dropped; one twice, or too many, is refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let mut list = r.records_some(|r| r.form())?;
    list.sort_unstable();
    sky_runtime::teammates::check(&list).map_err(Error::Corrupt)?;
    save.runtime.teammates = list;
    Ok(())
}

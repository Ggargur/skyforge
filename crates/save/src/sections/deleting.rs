//! The `DELE` section: the references `Delete` was called on that
//! something still holds.

use sky_runtime::MAX_DELETING;

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(&save.runtime.deleting, |w, &id| w.form(id));
}

/// Reads `DELE` into `save` (a save without it has none). A reference of a
/// plugin that is gone is left out; one twice and more than the game keeps
/// are refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let mut ids = r.records_some(|r| r.form())?;
    ids.sort_unstable();
    if ids.len() > MAX_DELETING || ids.windows(2).any(|w| w[0] == w[1]) {
        return Err(Error::Corrupt("deleted references no game keeps".into()));
    }
    save.runtime.deleting = ids;
    Ok(())
}

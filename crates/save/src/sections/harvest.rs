//! The `HARV` section: the plants harvested since their cell last reset.

use sky_runtime::harvest::MAX_HARVESTED;

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(&save.runtime.harvested, |w, &id| w.form(id));
}

/// Reads `HARV` into `save` (a save without it has nothing harvested).
/// What a plugin that is gone placed is dropped; a plant listed twice and
/// more than the game keeps are refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let mut plants = r.records_some(|r| r.form())?;
    plants.sort_unstable();
    if plants.len() > MAX_HARVESTED || plants.windows(2).any(|w| w[0] == w[1]) {
        return Err(Error::Corrupt("plants no game harvested".into()));
    }
    save.runtime.harvested = plants;
    Ok(())
}

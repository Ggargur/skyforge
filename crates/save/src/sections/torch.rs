//! The `TRCH` section: the seconds the player's torch has burned.

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.f32(save.runtime.torch);
}

/// Reads `TRCH` into `save` (a save without it has a fresh torch). A time
/// no torch burns is refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let burned = r.f32()?;
    sky_runtime::torch::check(burned).map_err(Error::Corrupt)?;
    save.runtime.torch = burned;
    Ok(())
}

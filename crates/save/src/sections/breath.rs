//! The `BRTH` section: the seconds the player has held its breath.

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.f32(save.runtime.breath);
}

/// Reads `BRTH` into `save` (a save without it has a whole breath). A
/// time no player holds is refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let held = r.f32()?;
    sky_runtime::breath::check(held).map_err(Error::Corrupt)?;
    save.runtime.breath = held;
    Ok(())
}

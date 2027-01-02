//! The `DELE` section: the references `Delete` was called on that
//! something still holds, and the scales `SetScale` gave references made
//! in game.

use sky_runtime::{MAX_DELETING, check_scale};

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(&save.runtime.deleting, |w, &id| w.form(id));
    w.records(&save.runtime.scales, |w, &(id, scale)| {
        w.form(id);
        w.f32(scale);
    });
}

/// Reads `DELE` into `save` (a save without it has neither). A reference of
/// a plugin that is gone is left out; one twice, more than the game keeps
/// and a scale it does not keep are refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let corrupt = || Error::Corrupt("deleted or scaled references no game keeps".into());
    let mut ids = r.records_some(|r| r.form())?;
    ids.sort_unstable();
    if ids.len() > MAX_DELETING || ids.windows(2).any(|w| w[0] == w[1]) {
        return Err(corrupt());
    }
    let mut scales = r.records_some(|r| {
        let id = r.form()?;
        let scale = r.f32()?;
        Ok(id.map(|id| (id, scale)))
    })?;
    scales.sort_unstable_by_key(|s| s.0);
    if scales.len() > MAX_DELETING
        || scales.windows(2).any(|w| w[0].0 == w[1].0)
        || !scales.iter().all(|s| check_scale(s.1))
    {
        return Err(corrupt());
    }
    save.runtime.deleting = ids;
    save.runtime.scales = scales;
    Ok(())
}

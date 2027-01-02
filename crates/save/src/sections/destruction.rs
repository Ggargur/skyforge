//! The `DSTR` section: what is left of damaged objects, and who is to blame
//! for what an object does.

use sky_runtime::destruction::{MAX_WRECKS, Wreck};

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(&save.runtime.wrecks, |w, (id, wreck)| {
        w.form(*id);
        w.f32(wreck.health);
        w.u8(wreck.reached);
    });
    w.records(&save.runtime.causes, |w, &(id, actor)| {
        w.form(id);
        w.form(actor);
    });
}

/// Reads `DSTR` into `save` (a save without it has everything whole). What
/// a plugin that is gone placed is dropped; a health that is none, a
/// reference listed twice and more than the game keeps are refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let mut wrecks = r.records_some(|r| {
        let (id, health, reached) = (r.form()?, r.f32()?, r.u8()?);
        if !(health.is_finite() && health >= 0.0) {
            return Err(Error::Corrupt("an object's health".into()));
        }
        Ok(id.map(|id| (id, Wreck { health, reached })))
    })?;
    let mut causes = r.records_some(|r| {
        let (id, actor) = (r.form()?, r.form()?);
        Ok(id.zip(actor))
    })?;
    wrecks.sort_by_key(|w| w.0);
    causes.sort_by_key(|c| c.0);
    let twice =
        wrecks.windows(2).any(|w| w[0].0 == w[1].0) || causes.windows(2).any(|w| w[0].0 == w[1].0);
    if twice || wrecks.len() > MAX_WRECKS || causes.len() > MAX_WRECKS {
        return Err(Error::Corrupt("objects no game keeps".into()));
    }
    save.runtime.wrecks = wrecks;
    save.runtime.causes = causes;
    Ok(())
}

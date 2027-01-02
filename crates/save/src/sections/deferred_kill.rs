//! The `DKIL` section: the actors whose death is held back.

use sky_runtime::deferred_kill::{Deferred, check};

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `DKIL` section: each actor, whether a death waits and by whom.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(&save.runtime.deferred_kills, |w, d| {
        w.form(d.actor);
        w.bool(d.died);
        w.opt_form(d.killer);
    });
}

/// Reads `DKIL` into `save` (a save without it holds nobody). An actor
/// whose plugin is gone is dropped; one twice, or too many, is refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let list: Vec<Deferred> = r.records_some(|r| {
        let actor = r.form()?;
        let died = r.bool()?;
        let killer = r.opt_form()?;
        Ok(actor.map(|actor| Deferred {
            actor,
            died,
            killer,
        }))
    })?;
    check(&list).map_err(Error::Corrupt)?;
    save.runtime.deferred_kills = list;
    Ok(())
}

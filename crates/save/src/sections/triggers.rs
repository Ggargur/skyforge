//! The `TRIG` section: who is inside which trigger volume.

use sky_runtime::triggers::TriggerSnapshot;

use super::common::both;
use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `TRIG` section: each trigger and one inside it.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(&save.runtime.triggers.inside, |w, &(trigger, who)| {
        w.form(trigger);
        w.form(who);
    });
}

/// Reads `TRIG` into `save` (a save without it has nobody inside). A pair
/// whose plugin is gone is dropped; what [`TriggerSnapshot::check`]
/// refuses (a pair twice, too many) is refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let mut inside = r.records_some(|r| {
        let trigger = r.form()?;
        let who = r.form()?;
        Ok(both(trigger, who))
    })?;
    // The load order may have changed the order of the plugins.
    inside.sort_unstable();
    let triggers = TriggerSnapshot { inside };
    triggers.check().map_err(Error::Corrupt)?;
    save.runtime.triggers = triggers;
    Ok(())
}

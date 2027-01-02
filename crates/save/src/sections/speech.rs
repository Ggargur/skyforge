//! The `SPCH` section: who the player bribed or intimidated.

use sky_runtime::speech::SpeechSnapshot;

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `SPCH` section: the actors marked as bribed, then the actors
/// marked as intimidated, by the player.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let s = &save.runtime.speech;
    w.records(&s.bribed, |w, &a| w.form(a));
    w.records(&s.intimidated, |w, &a| w.form(a));
}

/// Reads `SPCH` into `save` (a save without it has marked no one).
/// Actors whose plugin is gone are dropped. What
/// [`SpeechSnapshot::check`] refuses is refused (an actor twice in a
/// list, more than there can be).
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let mut bribed = r.records_some(|r| r.form())?;
    let mut intimidated = r.records_some(|r| r.form())?;
    // Written sorted; a list that came back out of order is read as is
    // and refused by the check when an actor is in it twice.
    bribed.sort_unstable();
    intimidated.sort_unstable();
    let speech = SpeechSnapshot {
        bribed,
        intimidated,
    };
    speech.check().map_err(Error::Corrupt)?;
    save.runtime.speech = speech;
    Ok(())
}

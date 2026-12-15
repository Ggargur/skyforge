//! The `DLOG` section: dialogue.

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `DLOG` section: the dialogue responses said (with the game hour
/// of the last time, for say-once and its reset), the topics scripts
/// added to the player's list and the actors the player talked with.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let s = &save.runtime;
    w.list(&s.dialogue_said, |w, &(info, at)| {
        w.form(info);
        w.f64(at);
    });
    w.list(&s.dialogue_added, |w, &t| w.form(t));
    w.list(&s.dialogue_talked, |w, &a| w.form(a));
}

/// Reads `DLOG` into `s` (a save without it leaves them empty: nothing
/// was said yet).
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let s = &mut save.runtime;
    s.dialogue_said = r.list_some(|r| {
        let info = r.form()?;
        let at = r.f64()?;
        if !at.is_finite() {
            return Err(Error::Corrupt(format!("dialogue hour {at}")));
        }
        Ok(info.map(|i| (i, at)))
    })?;
    s.dialogue_added = r.list_some(|r| r.form())?;
    s.dialogue_talked = r.list_some(|r| r.form())?;
    Ok(())
}

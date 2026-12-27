//! The `DLOG` section: dialogue.

use sky_runtime::said_by::MAX_SAID_BY;

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `DLOG` section: the dialogue responses said (with the game hour
/// of the last time), the topics scripts added to the player's list, the
/// actors the player talked with and, appended later, who may not say
/// which response again and the exclusive branch speakers are in.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let s = &save.runtime;
    w.list(&s.dialogue_said, |w, &(info, at)| {
        w.form(info);
        w.f64(at);
    });
    w.list(&s.dialogue_added, |w, &t| w.form(t));
    w.list(&s.dialogue_talked, |w, &a| w.form(a));
    w.list(&s.dialogue_said_by, |w, &(info, speaker, until)| {
        w.form(info);
        w.form(speaker);
        w.f64(until);
    });
    w.list(&s.dialogue_said_by_all, |w, &i| w.form(i));
    w.list(&s.dialogue_entered, |w, &(speaker, branch)| {
        w.form(speaker);
        w.form(branch);
    });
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
    // A save from before speakers were kept ends here: what it said once
    // stays said for everybody.
    if r.at_end() {
        s.dialogue_said_by_all = s.dialogue_said.iter().map(|&(i, _)| i).collect();
        return Ok(());
    }
    s.dialogue_said_by = r.list_some(|r| {
        let (info, speaker, until) = (r.form()?, r.form()?, r.f64()?);
        if !until.is_finite() {
            return Err(Error::Corrupt(format!("dialogue reset hour {until}")));
        }
        Ok(info.zip(speaker).map(|(i, s)| (i, s, until)))
    })?;
    s.dialogue_said_by_all = r.list_some(|r| r.form())?;
    s.dialogue_entered = r.list_some(|r| {
        let (speaker, branch) = (r.form()?, r.form()?);
        Ok(speaker.zip(branch))
    })?;
    let mut inside: Vec<_> = s.dialogue_entered.iter().map(|e| e.0).collect();
    inside.sort_unstable();
    let mut by: Vec<_> = s.dialogue_said_by.iter().map(|e| (e.0, e.1)).collect();
    by.sort_unstable();
    let mut all = s.dialogue_said_by_all.clone();
    all.sort_unstable();
    if by.len() > MAX_SAID_BY
        || by.windows(2).any(|w| w[0] == w[1])
        || all.windows(2).any(|w| w[0] == w[1])
        || inside.windows(2).any(|w| w[0] == w[1])
    {
        return Err(Error::Corrupt("dialogue no game said".into()));
    }
    Ok(())
}

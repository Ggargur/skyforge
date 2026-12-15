//! The `SOND` section: what each sound a `PlayAndWait` waits on plays.

use sky_runtime::SoundPlay;

use super::common::*;
use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::Result;

/// The `SOND` section: what each sound a `PlayAndWait` waits on plays.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let s = &save.runtime;
    w.records(&s.sound_plays, |w, p| {
        w.i32(p.instance);
        w.form(p.sound);
        w.opt_form(p.source);
    });
}

/// Reads `SOND` into `s` (a save without it has each wait return at
/// once). A play whose sound is gone is dropped (its wait returns); one
/// whose source is gone plays unpositioned.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let s = &mut save.runtime;
    let mut plays: Vec<SoundPlay> = r.records_some(|r| {
        let instance = r.i32()?;
        let sound = r.form()?;
        let source = r.opt_form()?;
        Ok(sound.map(|sound| SoundPlay {
            instance,
            sound,
            source,
        }))
    })?;
    plays.sort_by_key(|p| p.instance);
    if plays.windows(2).any(|p| p[0].instance == p[1].instance) {
        return Err(corrupt("a sound instance saved twice"));
    }
    s.sound_plays = plays;
    Ok(())
}

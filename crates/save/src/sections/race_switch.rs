//! The `RCSW` section: the player's switched race, beast form and the
//! bodies fed on.

use sky_runtime::race_switch::RaceSwitch;

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `RCSW` section: the race, the things worn before it, beast form
/// and the bodies eaten.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let s = &save.runtime.race_switch;
    w.opt(&s.race, |w, &r| w.form(r));
    w.records(&s.worn, |w, &f| w.form(f));
    w.bool(s.beast);
    w.records(&s.eaten, |w, &f| w.form(f));
}

/// Reads `RCSW` into `save` (a save without it has no switch). What is of
/// a plugin gone is dropped; a thing twice or too many are refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let switch = RaceSwitch {
        race: r.opt(Reader::form)?.flatten(),
        worn: r.records_some(|r| r.form())?,
        beast: r.bool()?,
        eaten: r.records_some(|r| r.form())?,
    };
    switch.check().map_err(Error::Corrupt)?;
    save.runtime.race_switch = switch;
    Ok(())
}

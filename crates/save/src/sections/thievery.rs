//! The `THIF` section: thievery.

use sky_runtime::lockpicking::LockpickSnapshot;
use sky_runtime::pickpocket::PickpocketSnapshot;

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `THIF` section: what is left of the lockpick in hand, the locks
/// the player picked (each gives its experience once) and who caught it
/// pickpocketing, with the game day.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let s = &save.runtime;
    w.f32(s.lockpicking.health);
    w.records(&s.lockpicking.picked, |w, &r| w.form(r));
    w.records(&s.pickpocket.caught, |w, &(actor, day)| {
        w.form(actor);
        w.f64(day);
    });
}

/// Reads `THIF` into `save` (a save without it has a new pick, no lock
/// picked and no one wary). References whose plugin is gone are
/// dropped. What [`LockpickSnapshot::check`] and
/// [`PickpocketSnapshot::check`] refuse is refused (a health outside
/// 0..=1, a day that is not a finite number, an entry listed twice, more
/// than there can be).
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let health = r.f32()?;
    let mut picked = r.records_some(|r| r.form())?;
    picked.sort_unstable();
    let mut caught = r.records_some(|r| {
        let actor = r.form()?;
        let day = r.f64()?;
        PickpocketSnapshot::check_day(day).map_err(Error::Corrupt)?;
        Ok(actor.map(|a| (a, day)))
    })?;
    caught.sort_by_key(|c| c.0);
    let lockpicking = LockpickSnapshot { health, picked };
    let pickpocket = PickpocketSnapshot { caught };
    lockpicking.check().map_err(Error::Corrupt)?;
    pickpocket.check().map_err(Error::Corrupt)?;
    save.runtime.lockpicking = lockpicking;
    save.runtime.pickpocket = pickpocket;
    Ok(())
}

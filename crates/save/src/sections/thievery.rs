//! The `THIF` section: thievery.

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

/// Reads `THIF` into `s` (a save without it has a new pick, no lock
/// picked and no one wary). References whose plugin is gone are
/// dropped. A health outside 0..=1, a day that is not a finite number,
/// an entry listed twice, and more than there can be are refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let s = &mut save.runtime;
    use sky_runtime::lockpicking::{LockpickSnapshot, MAX_PICKED};
    use sky_runtime::pickpocket::{MAX_CAUGHT, PickpocketSnapshot};
    let health = r.f32()?;
    if !health.is_finite() || !(0.0..=1.0).contains(&health) {
        return Err(Error::Corrupt(format!("a lockpick at {health}")));
    }
    let mut picked = r.records_some(|r| r.form())?;
    if picked.len() > MAX_PICKED {
        return Err(Error::Corrupt(format!("{} locks picked", picked.len())));
    }
    picked.sort_unstable();
    if picked.windows(2).any(|w| w[0] == w[1]) {
        return Err(Error::Corrupt("a lock picked twice".into()));
    }
    let mut caught = r.records_some(|r| {
        let actor = r.form()?;
        let day = r.f64()?;
        if !day.is_finite() {
            return Err(Error::Corrupt(format!("caught on day {day}")));
        }
        Ok(actor.map(|a| (a, day)))
    })?;
    if caught.len() > MAX_CAUGHT {
        return Err(Error::Corrupt(format!(
            "{} pickpocket victims",
            caught.len()
        )));
    }
    caught.sort_by_key(|c| c.0);
    if caught.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(Error::Corrupt("a pickpocket victim twice".into()));
    }
    s.lockpicking = LockpickSnapshot { health, picked };
    s.pickpocket = PickpocketSnapshot { caught };
    Ok(())
}

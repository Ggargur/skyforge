//! The `PWRS` section: greater powers used.

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The powers the player used, each with the game hour of the use.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(&save.runtime.powers_used, |w, &(power, at)| {
        w.form(power);
        w.f64(at);
    });
}

/// Reads `PWRS` (a save without it: every power ready). More than there
/// can be, a power listed twice and an hour that is not finite or negative
/// are refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let mut used = r.records_some(|r| {
        let power = r.form()?;
        let at = r.f64()?;
        if !(at.is_finite() && at >= 0.0) {
            return Err(Error::Corrupt(format!("a power used at hour {at}")));
        }
        Ok(power.map(|p| (p, at)))
    })?;
    if used.len() > sky_runtime::shouts::MAX_SHOUT_ENTRIES {
        return Err(Error::Corrupt(format!("{} powers used", used.len())));
    }
    used.sort_by_key(|u| u.0);
    if used.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(Error::Corrupt("a power used twice".into()));
    }
    save.runtime.powers_used = used;
    Ok(())
}

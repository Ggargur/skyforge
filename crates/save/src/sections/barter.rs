//! The `BRTR` section: barter.

use sky_runtime::barter::BarterSnapshot;

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `BRTR` section: the game day each vendor chest was last filled
/// (its restock counts from it) and the player's experience towards
/// each skill's next level.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let s = &save.runtime;
    let b = &s.barter;
    w.records(&b.restocked, |w, &(chest, day)| {
        w.form(chest);
        w.f64(day);
    });
    w.records(&b.skill_xp, |w, (skill, xp)| {
        w.str(skill);
        w.f32(*xp);
    });
}

/// Reads `BRTR` into `save` (a save without it has every vendor chest to
/// fill and no skill experience). A chest whose plugin is gone is
/// dropped. What [`BarterSnapshot::check`] refuses is refused (a day or
/// experience that is not a finite number or is negative, a chest or
/// skill listed twice, more of them than there can be).
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let mut restocked = r.records_some(|r| {
        let chest = r.form()?;
        let day = r.f64()?;
        BarterSnapshot::check_day(day).map_err(Error::Corrupt)?;
        Ok(chest.map(|c| (c, day)))
    })?;
    restocked.sort_by_key(|c| c.0);
    let mut skill_xp = r.records_some(|r| {
        let skill = r.string()?;
        let xp = r.f32()?;
        BarterSnapshot::check_xp(xp).map_err(Error::Corrupt)?;
        Ok(Some((skill, xp)))
    })?;
    skill_xp.sort_by(|a, b| a.0.cmp(&b.0));
    let barter = BarterSnapshot {
        restocked,
        skill_xp,
    };
    barter.check().map_err(Error::Corrupt)?;
    save.runtime.barter = barter;
    Ok(())
}

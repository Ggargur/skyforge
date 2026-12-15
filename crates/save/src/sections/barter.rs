//! The `BRTR` section: barter.

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The most skills whose experience a save keeps.
const MAX_SKILLS: usize = 64;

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

/// Reads `BRTR` into `s` (a save without it has every vendor chest to
/// fill and no skill experience). A chest whose plugin is gone is
/// dropped. A day or experience that is not a finite number (or is
/// negative), a chest or skill listed twice, and more of them than
/// there can be are refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let s = &mut save.runtime;
    use sky_runtime::barter::{BarterSnapshot, MAX_RESTOCKS};
    let mut restocked = r.records_some(|r| {
        let chest = r.form()?;
        let day = r.f64()?;
        if !day.is_finite() || day < 0.0 {
            return Err(Error::Corrupt(format!("a chest restocked on day {day}")));
        }
        Ok(chest.map(|c| (c, day)))
    })?;
    if restocked.len() > MAX_RESTOCKS {
        return Err(Error::Corrupt(format!("{} chests", restocked.len())));
    }
    restocked.sort_by_key(|c| c.0);
    if restocked.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(Error::Corrupt("a chest restocked twice".into()));
    }
    let mut skill_xp = r.records_some(|r| {
        let skill = r.string()?;
        let xp = r.f32()?;
        if !xp.is_finite() || xp < 0.0 {
            return Err(Error::Corrupt(format!("{xp} experience")));
        }
        Ok(Some((skill, xp)))
    })?;
    if skill_xp.len() > MAX_SKILLS {
        return Err(Error::Corrupt(format!("{} skills", skill_xp.len())));
    }
    skill_xp.sort_by(|a, b| a.0.cmp(&b.0));
    if skill_xp.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(Error::Corrupt("a skill's experience twice".into()));
    }
    s.barter = BarterSnapshot {
        restocked,
        skill_xp,
    };
    Ok(())
}

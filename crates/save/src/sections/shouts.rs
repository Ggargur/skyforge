//! The `SHOU` section: shouts.

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `SHOU` section: the words of power learned and unlocked, the
/// shouts in voice slots and the voices recovering.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let s = &save.runtime;
    let s = &s.shouts;
    w.list(&s.known, |w, &x| w.form(x));
    w.list(&s.unlocked, |w, &x| w.form(x));
    w.records(&s.equipped, |w, &(actor, shout)| {
        w.form(actor);
        w.form(shout);
    });
    w.records(&s.recovery, |w, &(actor, t)| {
        w.form(actor);
        w.f32(t);
    });
}

/// Reads `SHOU` into `s` (a save without it: no words, no shouts in
/// voice slots, every voice ready). More than there can be, an actor
/// listed twice and a time that is not finite or negative are refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let s = &mut save.runtime;
    use sky_runtime::shouts::MAX_SHOUT_ENTRIES;
    let words = |r: &mut Reader<'_>, what: &str| {
        let mut v = r.list_some(|r| r.form())?;
        if v.len() > MAX_SHOUT_ENTRIES {
            return Err(Error::Corrupt(format!("{} words {what}", v.len())));
        }
        v.sort_unstable();
        v.dedup();
        Ok(v)
    };
    let known = words(r, "learned")?;
    let unlocked = words(r, "unlocked")?;
    let mut equipped = r.records_some(|r| Ok(r.form()?.zip(r.form()?)))?;
    let mut recovery = r.records_some(|r| {
        let actor = r.form()?;
        let t = r.f32()?;
        if !(t.is_finite() && t >= 0.0) {
            return Err(Error::Corrupt(format!("voice recovery {t}")));
        }
        Ok(actor.map(|a| (a, t)))
    })?;
    if equipped.len() > MAX_SHOUT_ENTRIES || recovery.len() > MAX_SHOUT_ENTRIES {
        return Err(Error::Corrupt("too many voices".into()));
    }
    equipped.sort_by_key(|e| e.0);
    recovery.sort_by_key(|e| e.0);
    if equipped.windows(2).any(|w| w[0].0 == w[1].0)
        || recovery.windows(2).any(|w| w[0].0 == w[1].0)
    {
        return Err(Error::Corrupt("an actor with two voices".into()));
    }
    s.shouts = sky_runtime::shouts::ShoutSnapshot {
        known,
        unlocked,
        equipped,
        recovery,
    };
    Ok(())
}

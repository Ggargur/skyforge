//! The `PROG` section: progression.

use sky_loadorder::GlobalFormId;

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `PROG` section: the player's level, experience and perk points,
/// then the encounter zones' and the leveled references' kept levels.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let s = &save.runtime;
    let p = &s.progression;
    w.u32(u32::from(p.level));
    w.f32(p.xp);
    w.u32(p.perk_points);
    let zones: Vec<_> = p.locks.zones.iter().collect();
    w.records(&zones, |w, (z, l)| {
        w.form(**z);
        w.u32(u32::from(**l));
    });
    let refs: Vec<_> = p.locks.references.iter().collect();
    w.records(&refs, |w, (r, l)| {
        w.form(**r);
        w.u32(u32::from(**l));
    });
}

/// One kept level: the form (None when its plugin is gone) and level.
fn kept_level(r: &mut Reader<'_>) -> Result<Option<(GlobalFormId, u16)>> {
    let id = r.form()?;
    let l = r.u32()?;
    if l == 0 || l > u32::from(sky_runtime::progression::MAX_LEVEL) {
        return Err(Error::Corrupt(format!("kept level {l}")));
    }
    Ok(id.map(|id| (id, l as u16)))
}

/// Reads `PROG` into `s` (a save without it is at level 1 with nothing
/// leveled). Entries whose plugin is gone are dropped; a level of 0 or
/// past [`MAX_LEVEL`](sky_runtime::progression::MAX_LEVEL), experience
/// that is not a finite amount, and more kept levels than there can be
/// are refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let s = &mut save.runtime;
    use sky_runtime::progression::{
        LevelLocks, MAX_LEVEL, MAX_LOCKS, MAX_PERK_POINTS, ProgressionSnapshot,
    };
    let level = r.u32()?;
    if level == 0 || level > u32::from(MAX_LEVEL) {
        return Err(Error::Corrupt(format!("player level {level}")));
    }
    let xp = r.f32()?;
    if !xp.is_finite() || xp < 0.0 {
        return Err(Error::Corrupt(format!("level experience {xp}")));
    }
    let perk_points = r.u32()?;
    if perk_points > MAX_PERK_POINTS {
        return Err(Error::Corrupt(format!("{perk_points} perk points")));
    }
    let zones = r.records_some(kept_level)?;
    let references = r.records_some(kept_level)?;
    if zones.len() > MAX_LOCKS || references.len() > MAX_LOCKS {
        return Err(Error::Corrupt("too many kept levels".into()));
    }
    s.progression = ProgressionSnapshot {
        level: level as u16,
        xp,
        perk_points,
        locks: LevelLocks {
            zones: zones.into_iter().collect(),
            references: references.into_iter().collect(),
        },
    };
    Ok(())
}

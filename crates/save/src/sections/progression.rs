//! The `PROG` section: progression.

use sky_loadorder::GlobalFormId;

use sky_runtime::progression::{LevelLocks, ProgressionSnapshot};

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
    let l = ProgressionSnapshot::saved_level("kept level", r.u32()?).map_err(Error::Corrupt)?;
    Ok(id.map(|id| (id, l)))
}

/// Reads `PROG` into `s` (a save without it is at level 1 with nothing
/// leveled). Entries whose plugin is gone are dropped; what
/// [`ProgressionSnapshot::check`] refuses is refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let level =
        ProgressionSnapshot::saved_level("player level", r.u32()?).map_err(Error::Corrupt)?;
    let xp = r.f32()?;
    let perk_points = r.u32()?;
    let zones = r.records_some(kept_level)?;
    let references = r.records_some(kept_level)?;
    // Before the lists are collapsed into maps: the file's own counts.
    ProgressionSnapshot::check_counts(zones.len(), references.len()).map_err(Error::Corrupt)?;
    let progression = ProgressionSnapshot {
        level,
        xp,
        perk_points,
        locks: LevelLocks {
            zones: zones.into_iter().collect(),
            references: references.into_iter().collect(),
        },
    };
    progression.check().map_err(Error::Corrupt)?;
    save.runtime.progression = progression;
    Ok(())
}

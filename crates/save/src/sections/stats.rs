//! The `STAT` section: misc stats.

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `STAT` section: the misc stats counted (`Game.QueryStat`), by
/// lowercase name.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let s = &save.runtime;
    w.list(&s.stats, |w, (name, v)| {
        w.str(name);
        w.i32(*v);
    });
}

/// Reads `STAT` into `s` (a save without it has counted nothing). More
/// than a game keeps, or a name twice, is refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let s = &mut save.runtime;
    let mut stats = r.list(|r| Ok((r.string()?.to_ascii_lowercase(), r.i32()?)))?;
    if stats.len() > sky_runtime::stats::MAX_STATS {
        return Err(Error::Corrupt(format!("{} stats", stats.len())));
    }
    stats.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    if stats.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(Error::Corrupt("a stat twice".into()));
    }
    s.stats = stats;
    Ok(())
}

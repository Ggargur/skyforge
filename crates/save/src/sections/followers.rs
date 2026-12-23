//! The `FLWR` section: relationship ranks scripts set and the actors a
//! trade dressed.

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `FLWR` section: the ranks (two bases and a rank), then the dressed.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let f = &save.runtime.followers;
    w.records(&f.ranks, |w, &(a, b, rank)| {
        w.form(a);
        w.form(b);
        w.u8(rank as u8);
    });
    w.records(&f.dressed, |w, &id| w.form(id));
    // Appended: a build before it skips it.
    w.records(&f.no_favor, |w, &id| w.form(id));
}

/// Reads `FLWR` into `save` (a save without it has the records' ranks).
/// What names a plugin that is gone is dropped.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let mut ranks = r.records_some(|r| {
        let (a, b) = (r.form()?, r.form()?);
        let rank = r.u8()? as i8;
        Ok(a.zip(b).map(|(a, b)| (a.min(b), a.max(b), rank)))
    })?;
    ranks.sort_unstable();
    let mut dressed = r.records_some(|r| r.form())?;
    dressed.sort_unstable();
    let mut no_favor = Vec::new();
    if !r.at_end() {
        no_favor = r.records_some(|r| r.form())?;
        no_favor.sort_unstable();
    }
    let followers = sky_runtime::followers::FollowersSnapshot {
        ranks,
        dressed,
        no_favor,
    };
    followers.check().map_err(Error::Corrupt)?;
    save.runtime.followers = followers;
    Ok(())
}

//! The `FLWR` section: relationship ranks and outfits scripts set, and
//! the actors a trade dressed.

use sky_runtime::outfits::OutfitSnapshot;

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `FLWR` section: the ranks (two bases and a rank), the dressed, the
/// teammates without favours and the outfits.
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
    w.records(&f.outfits, |w, o| {
        w.form(o.actor);
        w.opt_form(o.outfit);
        w.opt_form(o.sleep);
        w.records(&o.pieces, |w, &(form, n)| {
            w.form(form);
            w.u32(n);
        });
    });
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
    let mut outfits = Vec::new();
    if !r.at_end() {
        outfits = r.records_some(|r| {
            let actor = r.form()?;
            // What a plugin that is gone had is as if never set.
            let outfit = r.opt_form()?;
            let sleep = r.opt_form()?;
            let mut pieces = r.records_some(|r| {
                let form = r.form()?;
                let n = r.u32()?;
                Ok(form.map(|f| (f, n)))
            })?;
            pieces.sort_unstable();
            if outfit.is_none() {
                pieces.clear();
            }
            Ok(actor
                .filter(|_| outfit.is_some() || sleep.is_some())
                .map(|actor| OutfitSnapshot {
                    actor,
                    outfit,
                    sleep,
                    pieces,
                }))
        })?;
        outfits.sort_unstable_by_key(|o| o.actor);
    }
    let followers = sky_runtime::followers::FollowersSnapshot {
        ranks,
        dressed,
        no_favor,
        outfits,
    };
    followers.check().map_err(Error::Corrupt)?;
    save.runtime.followers = followers;
    Ok(())
}

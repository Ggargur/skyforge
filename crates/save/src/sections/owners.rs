//! The `OWNR` section: the owners scripts gave references.

use sky_runtime::owners::{OwnerSnapshot, RefOwner};

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `OWNR` section: for each reference a script gave an owner
/// (`SetActorOwner`, `SetFactionOwner`: the bed a player rented), the
/// owner (or none, for what was made free) and the faction rank.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(&save.runtime.owners.refs, |w, o| {
        w.form(o.id);
        w.bool(o.owner.is_some());
        if let Some(owner) = o.owner {
            w.form(owner);
        }
        w.opt(&o.rank, |w, &v| w.i32(v));
    });
}

/// Reads `OWNR` into `save` (a save without it has only the owners the
/// records give). An entry whose reference or owner is of a plugin that
/// is gone is dropped (the record's owner stands). What
/// [`OwnerSnapshot::check`] refuses is refused (a reference listed twice,
/// more entries than there can be).
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let mut refs = r.records_some(|r| {
        let id = r.form()?;
        let owner = if r.bool()? { Some(r.form()?) } else { None };
        let rank = r.opt(|r| r.i32())?;
        Ok(match (id, owner) {
            (Some(id), None) => Some(RefOwner {
                id,
                owner: None,
                rank,
            }),
            (Some(id), Some(Some(owner))) => Some(RefOwner {
                id,
                owner: Some(owner),
                rank,
            }),
            _ => None,
        })
    })?;
    refs.sort_by_key(|o| o.id);
    let owners = OwnerSnapshot { refs };
    owners.check().map_err(Error::Corrupt)?;
    save.runtime.owners = owners;
    Ok(())
}

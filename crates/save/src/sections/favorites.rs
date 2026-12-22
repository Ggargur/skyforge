//! The `FAVS` section: the player's favourites and their hotkeys.

use sky_runtime::favorites::{Favorite, FavoritesSnapshot};

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The hotkey written for a favourite without one.
const NO_KEY: u8 = u8::MAX;

/// The `FAVS` section: each favourite's form and hotkey.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(&save.runtime.favorites.entries, |w, e| {
        w.form(e.form);
        w.u8(e.hotkey.unwrap_or(NO_KEY));
    });
}

/// Reads `FAVS` into `save` (a save without it has no favourites). One
/// whose plugin is gone is dropped, with its key; what
/// [`FavoritesSnapshot::check`] refuses (a form or a key twice, a key
/// past the last) is refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let mut entries = r.records_some(|r| {
        let form = r.form()?;
        let key = r.u8()?;
        Ok(form.map(|form| Favorite {
            form,
            hotkey: (key != NO_KEY).then_some(key),
        }))
    })?;
    entries.sort_unstable_by_key(|e| e.form);
    let favorites = FavoritesSnapshot { entries };
    favorites.check().map_err(Error::Corrupt)?;
    save.runtime.favorites = favorites;
    Ok(())
}

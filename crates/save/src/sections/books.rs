//! The `BOOK` section: books read.

use sky_runtime::books::BooksSnapshot;

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `BOOK` section: the books the player has read (a skill book
/// read raises its skill once).
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let s = &save.runtime;
    w.records(&s.books.read, |w, &b| w.form(b));
}

/// Reads `BOOK` into `save` (a save without it has read nothing). Books
/// whose plugin is gone are dropped; what [`BooksSnapshot::check`]
/// refuses (a book listed twice, more than there can be) is refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let mut read = r.records_some(|r| r.form())?;
    read.sort_unstable();
    let books = BooksSnapshot { read };
    books.check().map_err(Error::Corrupt)?;
    save.runtime.books = books;
    Ok(())
}

//! The `BOOK` section: books read.

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `BOOK` section: the books the player has read (a skill book
/// read raises its skill once).
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let s = &save.runtime;
    w.records(&s.books.read, |w, &b| w.form(b));
}

/// Reads `BOOK` into `s` (a save without it has read nothing). Books
/// whose plugin is gone are dropped; one listed twice, and more than
/// there can be, are refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let s = &mut save.runtime;
    use sky_runtime::books::{BooksSnapshot, MAX_READ};
    let mut read = r.records_some(|r| r.form())?;
    if read.len() > MAX_READ {
        return Err(Error::Corrupt(format!("{} books read", read.len())));
    }
    read.sort_unstable();
    if read.windows(2).any(|w| w[0] == w[1]) {
        return Err(Error::Corrupt("a book read twice".into()));
    }
    s.books = BooksSnapshot { read };
    Ok(())
}

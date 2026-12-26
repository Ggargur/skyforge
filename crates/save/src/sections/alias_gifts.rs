//! The `ALGV` section: the quest aliases whose reference had their items.

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The most aliases listed: far above what any load order has that give
/// something (the masters: 157).
const MAX_GIVEN: usize = 65_536;

/// Each alias by its quest and id.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let given = &save.runtime.aliases_gave;
    let given = &given[..given.len().min(MAX_GIVEN)];
    w.list(given, |w, &(quest, id)| {
        w.form(quest);
        w.u32(id);
    });
}

/// Reads `ALGV` into `save` (a save without it says none). A quest whose
/// plugin is gone is dropped; an alias listed twice and more than
/// [`MAX_GIVEN`] are refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let listed = r.list(|r| Ok((r.form()?, r.u32()?)))?;
    if listed.len() > MAX_GIVEN {
        return Err(Error::Corrupt(format!("{} aliases", listed.len())));
    }
    let mut given: Vec<_> = listed
        .into_iter()
        .filter_map(|(quest, id)| Some((quest?, id)))
        .collect();
    given.sort_unstable();
    if given.windows(2).any(|w| w[0] == w[1]) {
        return Err(Error::Corrupt("an alias listed twice".into()));
    }
    save.runtime.aliases_gave = given;
    Ok(())
}

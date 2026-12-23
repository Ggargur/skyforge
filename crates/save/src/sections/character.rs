//! The `CHAR` section: what the player chose in character creation.

use sky_runtime::character::{Character, Look};

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `CHAR` section: the name, then whether a race and sex were chosen
/// and, if so, the race and whether female.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let c = &save.runtime.character;
    w.str(&c.name);
    w.opt(&c.look, |w, l| {
        w.form(l.race);
        w.bool(l.female);
    });
}

/// Reads `CHAR` into `save` (a save without it has the records' player).
/// A race whose plugin is gone leaves the records' race; what
/// [`Character::check`] refuses is refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let name = r.string()?;
    let look = r.opt(|r| Ok((r.form()?, r.bool()?)))?;
    let character = Character {
        name,
        look: look.and_then(|(race, female)| race.map(|race| Look { race, female })),
    };
    character.check().map_err(|e| Error::Corrupt(e.into()))?;
    save.runtime.character = character;
    Ok(())
}

//! The `NATV` section: what scripts set on an actor, a base or a location
//! that nothing else holds.

use sky_loadorder::GlobalFormId;

use super::common::*;
use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::Result;

/// Ghosts (by reference), invulnerable bases, who may or may not talk to
/// the player (by reference), cleared locations and who may fly (by
/// reference), each a form and what was last said of it.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let s = &save.runtime;
    for list in [
        &s.ghosts,
        &s.invulnerable,
        &s.pc_dialogue,
        &s.cleared,
        &s.flying,
    ] {
        w.list(list, |w, &(id, on)| {
            w.form(id);
            w.bool(on);
        });
    }
}

/// Reads `NATV` into `save` (a save without it has none). A form listed
/// twice is refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let s = &mut save.runtime;
    for list in [
        &mut s.ghosts,
        &mut s.invulnerable,
        &mut s.pc_dialogue,
        &mut s.cleared,
        &mut s.flying,
    ] {
        *list = r.list_some(|r| {
            let id = r.form()?;
            let on = r.bool()?;
            Ok(id.map(|id| (id, on)))
        })?;
        let mut ids: Vec<GlobalFormId> = list.iter().map(|x| x.0).collect();
        ids.sort_unstable();
        if ids.windows(2).any(|w| w[0] == w[1]) {
            return Err(corrupt("a form twice in NATV"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{Slot, Strings};

    #[test]
    fn a_form_listed_twice_is_refused() {
        let plugins = [Some(Slot {
            index: 0,
            max_local: 0xFF_FFFF,
        })];
        let id = GlobalFormId::new(0, 0x900);
        for (ghosts, ok) in [(vec![(id, true)], true), (vec![(id, true); 2], false)] {
            let mut strings = Strings::default();
            let mut w = Writer::new(&mut strings);
            let mut save = SaveGame::default();
            save.runtime.ghosts = ghosts;
            write(&mut w, &save);
            let bytes = w.buf;
            let mut save = SaveGame::default();
            let got = read(&mut Reader::new(&bytes, &[], &plugins), &mut save);
            assert_eq!(got.is_ok(), ok);
        }
    }
}

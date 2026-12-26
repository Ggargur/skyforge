//! The `NATV` section: what scripts set on an actor, a base or a location
//! that nothing else holds.

use sky_loadorder::GlobalFormId;
use sky_runtime::MAX_FORCED_LANDINGS;

use super::common::*;
use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::Result;

/// Ghosts (by reference), invulnerable bases, who may or may not talk to
/// the player (by reference), cleared locations and who may fly (by
/// reference), each a form and what was last said of it; then those
/// `SetNotShowOnStealthMeter` keeps off the stealth meter.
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
    // Appended, and only when there is one: a build before it skips it.
    // The forced landing markers come after, so the list before them is
    // then written empty or not.
    if !s.off_stealth_meter.is_empty() || !s.forced_landing.is_empty() {
        w.list(&s.off_stealth_meter, |w, &id| w.form(id));
    }
    if !s.forced_landing.is_empty() {
        w.list(&s.forced_landing, |w, &(actor, marker)| {
            w.form(actor);
            w.form(marker);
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
    if !r.at_end() {
        let list = &mut s.off_stealth_meter;
        *list = r.list_some(|r| r.form())?;
        list.sort_unstable();
        if list.windows(2).any(|w| w[0] == w[1]) {
            return Err(corrupt("a form twice in NATV"));
        }
    }
    if !r.at_end() {
        // One whose actor or marker is of a plugin that is gone is dropped.
        let list = &mut s.forced_landing;
        *list = r.list_some(|r| {
            let actor = r.form()?;
            let marker = r.form()?;
            Ok(actor.zip(marker))
        })?;
        list.sort_unstable();
        if list.len() > MAX_FORCED_LANDINGS || list.windows(2).any(|w| w[0].0 == w[1].0) {
            return Err(corrupt("bad forced landings in NATV"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{Slot, Strings};

    #[test]
    fn the_actors_off_the_stealth_meter_come_back_and_older_saves_load() {
        let plugins = [Some(Slot {
            index: 0,
            max_local: 0xFF_FFFF,
        })];
        let id = GlobalFormId::new(0, 0x900);
        let bytes = |off: Vec<GlobalFormId>| {
            let mut strings = Strings::default();
            let mut w = Writer::new(&mut strings);
            let mut save = SaveGame::default();
            save.runtime.off_stealth_meter = off;
            write(&mut w, &save);
            w.buf
        };
        let load = |bytes: &[u8]| {
            let mut save = SaveGame::default();
            read(&mut Reader::new(bytes, &[], &plugins), &mut save)
                .map(|()| save.runtime.off_stealth_meter)
        };
        assert_eq!(load(&bytes(vec![id])).expect("reads"), [id]);
        assert!(load(&bytes(vec![id, id])).is_err());
        // With none it is the five lists an older build wrote.
        let old = bytes(Vec::new());
        // Five empty lists, a byte each.
        assert_eq!(old.len(), 5);
        assert_eq!(load(&old).expect("reads"), []);
    }

    #[test]
    fn the_forced_landing_markers_come_back_and_one_actor_twice_is_refused() {
        let plugins = [Some(Slot {
            index: 0,
            max_local: 0xFF_FFFF,
        })];
        let id = |n| GlobalFormId::new(0, n);
        let load = |pairs: Vec<(GlobalFormId, GlobalFormId)>| {
            let mut strings = Strings::default();
            let mut w = Writer::new(&mut strings);
            let mut save = SaveGame::default();
            save.runtime.forced_landing = pairs;
            write(&mut w, &save);
            let mut save = SaveGame::default();
            read(&mut Reader::new(&w.buf, &[], &plugins), &mut save)
                .map(|()| save.runtime.forced_landing)
        };
        let kept = vec![(id(1), id(9)), (id(2), id(9))];
        assert_eq!(load(kept.clone()).expect("reads"), kept);
        assert!(load(vec![(id(1), id(8)), (id(1), id(9))]).is_err());
        let many = (0..=MAX_FORCED_LANDINGS as u32).map(|n| (id(n + 1), id(9)));
        assert!(load(many.collect()).is_err());
    }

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

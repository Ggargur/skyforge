//! The `PIDL` section: parts in idles played together
//! ([`sky_runtime::scene_idles`]).

use std::collections::HashSet;

use sky_runtime::scene_idles::{HeldIdle, MAX_HELD_IDLES, MAX_IDLE_EVENT};

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(&save.runtime.held_idles, |w, h| {
        w.form(h.actor);
        w.form(h.leader);
        w.str(&h.event);
    });
}

/// Reads `PIDL` into `save`. An actor or leader of a plugin that is gone
/// drops the part.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let all = r.records_some(|r| {
        let (actor, leader) = (r.form()?, r.form()?);
        let event = r.string()?;
        Ok(match (actor, leader) {
            (Some(actor), Some(leader)) => Some(HeldIdle {
                actor,
                leader,
                event,
            }),
            _ => None,
        })
    })?;
    let mut actors = HashSet::new();
    if all.len() > MAX_HELD_IDLES
        || all
            .iter()
            .any(|h| !actors.insert(h.actor) || h.event.len() > MAX_IDLE_EVENT)
    {
        return Err(Error::Corrupt("too many idles held, or one twice".into()));
    }
    save.runtime.held_idles = all;
    Ok(())
}

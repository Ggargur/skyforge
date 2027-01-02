//! The `BODY` section: what scripts did to actors' bodies.

use sky_runtime::actor_bodies::Body;

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `BODY` section: each body.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(&save.runtime.bodies, |w, b| {
        w.form(b.actor);
        w.f32(b.alpha);
        w.f32(b.target);
        w.u8(b.stage);
        w.opt_form(b.pile);
    });
}

/// Reads `BODY` into `save` (a save without it has every body whole). One
/// whose actor is gone is dropped; a bad alpha or stage, one twice or too
/// many are refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let list: Vec<Body> = r.records_some(|r| {
        let actor = r.form()?;
        let (alpha, target, stage) = (r.f32()?, r.f32()?, r.u8()?);
        let pile = r.opt_form()?;
        Ok(actor.map(|actor| Body {
            actor,
            alpha,
            target,
            stage,
            pile,
        }))
    })?;
    sky_runtime::actor_bodies::check(&list).map_err(Error::Corrupt)?;
    save.runtime.bodies = list;
    Ok(())
}

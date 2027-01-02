//! The `SCFX` section: the effects scripts play on references.

use sky_runtime::script_effects::ScriptEffect;

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `SCFX` section: each effect.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(&save.runtime.script_effects, |w, e| {
        w.form(e.target);
        w.form(e.form);
        w.opt_form(e.facing);
        w.f32(e.elapsed);
        w.opt(&e.duration, |w, &d| w.f32(d));
    });
}

/// Reads `SCFX` into `save` (a save without it plays none). One whose
/// target or effect is gone is dropped; bad seconds, one twice or too
/// many are refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let list: Vec<ScriptEffect> = r.records_some(|r| {
        let (target, form) = (r.form()?, r.form()?);
        let facing = r.opt_form()?;
        let elapsed = r.f32()?;
        let duration = r.opt(|r| r.f32())?;
        Ok(target.zip(form).map(|(target, form)| ScriptEffect {
            target,
            form,
            facing,
            elapsed,
            duration,
        }))
    })?;
    sky_runtime::script_effects::check(&list).map_err(Error::Corrupt)?;
    save.runtime.script_effects = list;
    Ok(())
}

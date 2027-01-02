//! The `RUNE` section: the runes laid and not yet gone off.

use sky_loadorder::GlobalFormId;

use super::common::*;
use crate::codec::{Reader, Writer};
use crate::error::Result;
use crate::{MAX_RUNES, RuneState, SaveGame};

pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(&save.world.runes, |w, r| {
        w.form(r.caster);
        w.form(r.spell);
        w.bool(r.dual);
        for v in r.at.iter().chain(&r.normal) {
            w.f32(*v);
        }
    });
}

/// Reads `RUNE` into `save` (a save without it has no runes). A rune
/// whose caster or spell is of a plugin that is gone is left out. A place
/// that is not finite, more than [`MAX_RUNES`] runes and two runes of one
/// caster are refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let read = r.records(|r| {
        let (caster, spell) = (r.form()?, r.form()?);
        let dual = r.bool()?;
        let mut v = [0.0; 6];
        for x in &mut v {
            *x = f32_ok(r)?;
        }
        if v.iter().any(|x| !x.is_finite()) {
            return Err(corrupt("a rune that lies nowhere"));
        }
        Ok((caster, spell, dual, v))
    })?;
    if read.len() > MAX_RUNES {
        return Err(corrupt(&format!("{} runes", read.len())));
    }
    let mut runes: Vec<RuneState> = read
        .into_iter()
        .filter_map(|(caster, spell, dual, v)| {
            Some(RuneState {
                caster: caster.filter(|&c| c != GlobalFormId::NULL)?,
                spell: spell?,
                dual,
                at: [v[0], v[1], v[2]],
                normal: [v[3], v[4], v[5]],
            })
        })
        .collect();
    let mut casters: Vec<_> = runes.iter().map(|r| r.caster).collect();
    casters.sort_unstable();
    if casters.windows(2).any(|p| p[0] == p[1]) {
        return Err(corrupt("two runes of one caster"));
    }
    runes.shrink_to_fit();
    save.world.runes = runes;
    Ok(())
}

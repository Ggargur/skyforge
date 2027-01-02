//! The `TRAN` section: the references scripts are translating
//! (`TranslateTo`) and how far each has gone.

use sky_runtime::{MAX_TRANSLATIONS, Translation};

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(&save.runtime.translations, |w, &(id, t)| {
        w.form(id);
        for point in [t.from, t.from_angle, t.to, t.to_angle] {
            for v in point {
                w.f32(v);
            }
        }
        for v in [t.tangent, t.speed, t.max_turn] {
            w.f32(v);
        }
        w.f64(t.elapsed);
        w.bool(t.almost);
    });
}

/// Reads `TRAN` into `save` (a save without it has nothing on its way). A
/// reference of a plugin that is gone is left out; one twice, more than the
/// game keeps and a translation it would not run are refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let mut list = r.records_some(|r| {
        let id = r.form()?;
        let mut points = [[0.0; 3]; 4];
        for v in points.iter_mut().flatten() {
            *v = r.f32()?;
        }
        let [from, from_angle, to, to_angle] = points;
        let t = Translation {
            from,
            from_angle,
            to,
            to_angle,
            tangent: r.f32()?,
            speed: r.f32()?,
            max_turn: r.f32()?,
            elapsed: r.f64()?,
            almost: r.bool()?,
        };
        Ok(id.map(|id| (id, t)))
    })?;
    list.sort_unstable_by_key(|t| t.0);
    if list.len() > MAX_TRANSLATIONS
        || list.windows(2).any(|w| w[0].0 == w[1].0)
        || !list.iter().all(|t| t.1.is_sound())
    {
        return Err(Error::Corrupt("translations no game runs".into()));
    }
    save.runtime.translations = list;
    Ok(())
}

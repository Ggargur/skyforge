//! The `CHAR` section: what the player chose in character creation.

use sky_runtime::character::{Character, FaceChoice, Features, Look, TintChoice};

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `CHAR` section: the name, then whether a race and sex were chosen
/// and, if so, the race and whether female; then, only when something of
/// the body or head was chosen, the weight, hair colour, complexion and
/// head parts, and after those the tint layers when one was chosen: each
/// layer's index, colour and percent; and after those the face sliders
/// moved, when any: each one's number and value (the tint layers are then
/// written even if there is none); and last the preset head, when one was
/// taken (both lists before it are then written).
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let c = &save.runtime.character;
    w.str(&c.name);
    w.opt(&c.look, |w, l| {
        w.form(l.race);
        w.bool(l.female);
    });
    let f = &c.features;
    if *f != Features::default() {
        w.opt(&f.weight, |w, &v| w.u8(v));
        w.opt(&f.hair_color, |w, &c| w.form(c));
        w.opt(&f.face_texture, |w, &t| w.form(t));
        w.records(&f.head_parts, |w, &p| w.form(p));
        let preset = f.preset.is_some();
        if !f.tints.is_empty() || !f.face.is_empty() || preset {
            w.records(&f.tints, |w, t| {
                w.u32(u32::from(t.layer));
                w.form(t.color);
                w.u8(t.value);
            });
        }
        if !f.face.is_empty() || preset {
            w.records(&f.face, |w, f| {
                w.u8(f.slider);
                w.u8(f.value as u8);
            });
        }
        if let Some(p) = f.preset {
            w.form(p);
        }
    }
}

/// Reads `CHAR` into `save` (a save without it has the records' player).
/// A race whose plugin is gone leaves the records' race; what
/// [`Character::check`] refuses is refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let name = r.string()?;
    let look = r.opt(|r| Ok((r.form()?, r.bool()?)))?;
    // A save from before the body and head could be chosen ends here.
    let mut features = Features::default();
    if !r.at_end() {
        features.weight = r.opt(Reader::u8)?;
        features.hair_color = r.opt(Reader::form)?.flatten();
        features.face_texture = r.opt(Reader::form)?.flatten();
        features.head_parts = r.records_some(Reader::form)?;
    }
    // A colour whose plugin is gone leaves the race's own.
    if !r.at_end() {
        features.tints = r.records_some(|r| {
            let (layer, color, value) = (r.u32()?, r.form()?, r.u8()?);
            let layer = u16::try_from(layer)
                .map_err(|_| Error::Corrupt("a tint layer no race has".into()))?;
            Ok(color.map(|color| TintChoice {
                layer,
                color,
                value,
            }))
        })?;
    }
    if !r.at_end() {
        features.face = r.records_some(|r| {
            let (slider, value) = (r.u8()?, r.u8()? as i8);
            Ok(Some(FaceChoice { slider, value }))
        })?;
    }
    // A preset whose plugin is gone leaves the record's head.
    if !r.at_end() {
        features.preset = r.form()?;
    }
    // A race that is gone takes what was chosen for its face with it.
    if matches!(look, Some((None, _))) {
        features.tints.clear();
        features.face.clear();
        features.preset = None;
    }
    let character = Character {
        features,
        name,
        look: look.and_then(|(race, female)| race.map(|race| Look { race, female })),
    };
    character.check().map_err(|e| Error::Corrupt(e.into()))?;
    save.runtime.character = character;
    Ok(())
}

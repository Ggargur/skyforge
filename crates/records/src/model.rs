//! World-model path accessor for placeable base records.
//!
//! Most base types store their mesh in the first `MODL` subrecord. `ARMO`
//! is different: its `MODL` entries are armature FormIDs and the world
//! (ground) model lives in `MOD2` (male) / `MOD4` (female). Each model
//! subrecord may be followed by its alternate textures (`MODS` for `MODL`,
//! `MO2S` for `MOD2`, ...; UESP "Mod File Format/MODS Field"), read by
//! [`world_model_alternates`]. These are pure read helpers; they do not
//! touch the typed views, so their byte-exact round trip is unaffected.

use std::borrow::Cow;

use sky_esp::Subrecords;

use crate::armature::{AlternateTexture, alternate_textures};
use crate::error::{DecodeError, Result};
use crate::field::{RecordBody, text};

/// Record types that carry a world model path, and the subrecords to try in
/// order.
fn model_subrecords(sig: &[u8; 4]) -> Option<&'static [&'static [u8; 4]]> {
    Some(match sig {
        b"ARMO" => &[b"MOD2", b"MOD4"],
        b"STAT" | b"MSTT" | b"FURN" | b"DOOR" | b"CONT" | b"LIGH" | b"ACTI" | b"FLOR" | b"TREE"
        | b"MISC" | b"WEAP" | b"ALCH" | b"BOOK" | b"INGR" | b"AMMO" | b"KEYM" | b"SCRL"
        | b"SLGM" | b"APPA" | b"ADDN" | b"HAZD" | b"IDLM" | b"TACT" | b"ANIO" => &[b"MODL"],
        _ => return None,
    })
}

/// The raw (unnormalised) model path of a placeable base record: the first
/// non-empty candidate subrecord. `Ok(None)` for record types without a
/// world model or when no model subrecord is present.
pub fn world_model<'a>(body: &'a RecordBody<'_>) -> Result<Option<Cow<'a, str>>> {
    Ok(scan(body)?.map(|(path, _)| path))
}

/// The alternate textures of the model [`world_model`] returns: the
/// `MODS`-style subrecord that goes with its model subrecord (`MODS` with
/// `MODL`, `MO2S` with `MOD2`, `MO4S` with `MOD4`). Each names a shape of
/// the model (its NIF name, and its index among the model's shapes) and
/// the texture set (`TXST`) it draws with instead of its own. Empty when
/// the model has none.
pub fn world_model_alternates<'a>(body: &'a RecordBody<'_>) -> Result<Vec<AlternateTexture<'a>>> {
    let Some((_, Some(sub))) = scan(body)? else {
        return Ok(Vec::new());
    };
    alternate_textures(sub.data).map_err(|kind| DecodeError {
        record: body.signature,
        form_id: body.form_id,
        subrecord: Some(sub.signature),
        kind,
    })
}

/// The alternate-texture subrecord of each model subrecord.
fn alternates_of(model: &[u8; 4]) -> Option<[u8; 4]> {
    Some(match model {
        b"MODL" => *b"MODS",
        b"MOD2" => *b"MO2S",
        b"MOD3" => *b"MO3S",
        b"MOD4" => *b"MO4S",
        b"MOD5" => *b"MO5S",
        _ => return None,
    })
}

/// The winning model path and its alternate-texture subrecord, if any.
type Found<'a> = (Cow<'a, str>, Option<sky_esp::Subrecord<'a>>);

fn scan<'a>(body: &'a RecordBody<'_>) -> Result<Option<Found<'a>>> {
    let Some(wanted) = model_subrecords(&body.signature.0) else {
        return Ok(None);
    };
    let alt: Vec<Option<[u8; 4]>> = wanted.iter().map(|w| alternates_of(w)).collect();
    let mut found: [Option<Found<'a>>; 2] = [None, None];
    for sub in Subrecords::new(body.data()) {
        let sub = sub.map_err(|e| DecodeError {
            record: body.signature,
            form_id: body.form_id,
            subrecord: None,
            kind: e.into(),
        })?;
        if let Some(i) = wanted.iter().position(|w| **w == sub.signature.0) {
            let t = text(sub.data);
            if !t.is_empty() && found[i].is_none() {
                found[i] = Some((t, None));
            }
        } else if let Some(i) = alt.iter().position(|a| *a == Some(sub.signature.0))
            && let Some((_, slot @ None)) = &mut found[i]
        {
            *slot = Some(sub);
        }
    }
    Ok(found.into_iter().flatten().next())
}

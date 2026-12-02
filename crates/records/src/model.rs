//! World-model path accessor for placeable base records.
//!
//! Most base types store their mesh in the first `MODL` subrecord. `ARMO`
//! is different: its `MODL` entries are armature FormIDs and the world
//! (ground) model lives in `MOD2` (male) / `MOD4` (female). This is a pure
//! read helper; it does not touch the typed views, so their byte-exact round
//! trip is unaffected.

use std::borrow::Cow;

use sky_esp::Subrecords;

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
    let Some(wanted) = model_subrecords(&body.signature.0) else {
        return Ok(None);
    };
    let mut found: [Option<Cow<'a, str>>; 2] = [None, None];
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
                found[i] = Some(t);
            }
        }
    }
    Ok(found.into_iter().flatten().next())
}

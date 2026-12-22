//! Typed view for loading screens (`LSCR`).
//!
//! Layout from the public UESP page (`Skyrim Mod:Mod File Format/LSCR`),
//! checked against every `LSCR` of the game's files
//! (`sky-runtime`'s `load_screens_real`): `EDID`, `DESC` (the text, in the
//! `.strings` table when localized), the `CTDA` conditions, `NNAM`
//! (the model shown, a static), `SNAM` (its scale), `RNAM` (its rotation
//! as it starts, three `i16` degrees), `ONAM` (the lowest and highest the
//! player may turn it, two `i16` degrees), `XNAM` (its offset) and `MOD2`
//! (the camera path's file).

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::RecordBody;
use crate::condition::{Condition, condition_field};
use crate::error::Result;
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};
use crate::strings::{LString, StringTable};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Lscr<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub description: Option<LString<'a>>,
    /// When the screen may be shown.
    pub conditions: Vec<Condition<'a>>,
    pub model: Option<FormRef>,
    pub scale: Option<f32>,
    pub rotation: Option<[i16; 3]>,
    /// Degrees, lowest then highest.
    pub rotation_limits: Option<[i16; 2]>,
    pub offset: Option<[f32; 3]>,
    pub camera_path: Option<Cow<'a, str>>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Lscr<'a> {
    const SIGNATURE: [u8; 4] = *b"LSCR";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Lscr, b"LSCR", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"DESC" => v.description = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"NNAM" => v.model = Some(parse(d, |c| c.form())?),
                b"SNAM" => v.scale = Some(parse(d, |c| c.f32())?),
                b"RNAM" => {
                    v.rotation = Some(parse(d, |c| Ok([c.i16()?, c.i16()?, c.i16()?]))?);
                }
                b"ONAM" => v.rotation_limits = Some(parse(d, |c| Ok([c.i16()?, c.i16()?]))?),
                b"XNAM" => v.offset = Some(parse(d, |c| c.f32x3())?),
                b"MOD2" => v.camera_path = Some(text(d)),
                _ => return condition_field(&mut v.conditions, sig, d),
            }
            Ok(true)
        })
    }
}

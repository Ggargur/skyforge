//! Typed views for form lists (`FLST`) and leveled item lists (`LVLI`).

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::error::Result;
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};

/// `FLST`: the forms of the list, one `LNAM` each, in order (duplicates
/// are kept).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Flst<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub forms: Vec<FormRef>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Flst<'a> {
    const SIGNATURE: [u8; 4] = *b"FLST";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Flst, b"FLST", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"LNAM" => v.forms.push(parse(d, |c| c.form())?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// One `LVLO` (12 bytes): level, 2 unused bytes, the form, the count and
/// 2 more bytes that stay in the raw subrecord.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeveledEntry {
    pub level: u16,
    pub form: FormRef,
    pub count: u16,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Lvli<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `LVLD`: chance of no item, percent.
    pub chance_none: Option<u8>,
    /// `LVLF` flags.
    pub flags: Option<u8>,
    pub entries: Vec<LeveledEntry>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Lvli<'a> {
    const SIGNATURE: [u8; 4] = *b"LVLI";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Lvli, b"LVLI", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"LVLD" => v.chance_none = Some(parse(d, |c| c.u8())?),
                b"LVLF" => v.flags = Some(parse(d, |c| c.u8())?),
                b"LVLO" => {
                    check_size(d, &[12])?;
                    v.entries.push(parse(d, |c| {
                        let level = c.u16()?;
                        c.skip(2)?;
                        let form = c.form()?;
                        let count = c.u16()?;
                        c.skip(2)?;
                        Ok(LeveledEntry { level, form, count })
                    })?);
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

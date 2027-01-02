//! Typed views for form lists (`FLST`) and leveled item and actor lists
//! (`LVLI`, `LVLN`).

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
    /// `LVLG`: a `GLOB` whose value (a percent) stands for the chance of
    /// no item (the Master Trader perk's extra vendor gold uses it).
    pub chance_none_global: Option<FormRef>,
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
                b"LVLG" => v.chance_none_global = Some(parse(d, |c| c.form())?),
                b"LVLF" => v.flags = Some(parse(d, |c| c.u8())?),
                b"LVLO" => v.entries.push(leveled_entry(d)?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// `LVLF` flag: pick from all levels up to the player's, not only the
/// highest one at or below it (UESP "Calculate from all levels <= PC's
/// level").
pub const LVL_FROM_ALL_LEVELS: u8 = 0x01;

/// `LVLF` flag: every entry is given, not one picked (UESP "Use All").
pub const LVL_USE_ALL: u8 = 0x04;

/// `LVLN`: a leveled actor list (same entry layout as [`Lvli`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Lvln<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `LVLD`: chance of no actor, percent.
    pub chance_none: Option<u8>,
    /// `LVLF` flags.
    pub flags: Option<u8>,
    /// `LVLO`: `NPC_` or nested `LVLN` entries, in file order.
    pub entries: Vec<LeveledEntry>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Lvln<'a> {
    const SIGNATURE: [u8; 4] = *b"LVLN";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Lvln, b"LVLN", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"LVLD" => v.chance_none = Some(parse(d, |c| c.u8())?),
                b"LVLF" => v.flags = Some(parse(d, |c| c.u8())?),
                b"LVLO" => v.entries.push(leveled_entry(d)?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// `LVSP`: a leveled spell list (same entry layout as [`Lvli`]; UESP "Mod
/// File Format/LVSP"). An `NPC_` spell list entry (`SPLO`) may name one.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Lvsp<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `LVLD`: chance of no spell, percent.
    pub chance_none: Option<u8>,
    /// `LVLF` flags.
    pub flags: Option<u8>,
    /// `LVLO`: `SPEL` or nested `LVSP` entries, in file order.
    pub entries: Vec<LeveledEntry>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Lvsp<'a> {
    const SIGNATURE: [u8; 4] = *b"LVSP";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Lvsp, b"LVSP", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"LVLD" => v.chance_none = Some(parse(d, |c| c.u8())?),
                b"LVLF" => v.flags = Some(parse(d, |c| c.u8())?),
                b"LVLO" => v.entries.push(leveled_entry(d)?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// One 12-byte `LVLO`.
fn leveled_entry(d: &[u8]) -> std::result::Result<LeveledEntry, crate::error::ErrorKind> {
    check_size(d, &[12])?;
    parse(d, |c| {
        let level = c.u16()?;
        c.skip(2)?;
        let form = c.form()?;
        let count = c.u16()?;
        c.skip(2)?;
        Ok(LeveledEntry { level, form, count })
    })
}

/// `DOBJ`: the default objects, a table of (`DNAM` key, form): `BTMS`
/// the combat music, `DLMT` the default land material, and so on.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Dobj<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub objects: Vec<([u8; 4], FormRef)>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl Dobj<'_> {
    /// The form of `key` (a null form is not set).
    pub fn get(&self, key: &[u8; 4]) -> Option<FormRef> {
        self.objects
            .iter()
            .find(|(k, f)| k == key && !f.is_null())
            .map(|(_, f)| *f)
    }
}

impl<'a> RecordView<'a> for Dobj<'a> {
    const SIGNATURE: [u8; 4] = *b"DOBJ";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Dobj, b"DOBJ", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"DNAM" => {
                    v.objects = parse(d, |c| {
                        let mut out = Vec::new();
                        while c.remaining() > 0 {
                            let k = c.u32()?.to_le_bytes();
                            out.push((k, c.form()?));
                        }
                        Ok(out)
                    })?
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

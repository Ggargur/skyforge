//! Typed views for armor addons (`ARMA`) and outfits (`OTFT`).
//!
//! Layouts follow UESP's "Skyrim Mod:Mod File Format/ARMA" and "/OTFT"
//! pages and xEdit's definitions.

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::error::{ErrorKind, Result};
use crate::field::*;
use crate::items::{ArmorBody, RecordView, decode_with, view_accessors};

/// `ARMA` `DNAM` weight slider flag: the model has `_0`/`_1` weight
/// variants (xEdit: "Weight slider - Male/Female", bit 1 "Enabled").
pub const WEIGHT_SLIDER_ENABLED: u8 = 0x02;

/// `ARMA` `DNAM` (12 bytes): the bytes this view does not name (unknown
/// bytes, detection sound value, weapon adjust) stay in the raw subrecord.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ArmaData {
    /// Priority among addons covering the same slot, male then female.
    pub priority: [u8; 2],
    /// Weight slider flags, male then female (see
    /// [`WEIGHT_SLIDER_ENABLED`]).
    pub weight_slider: [u8; 2],
}

/// One entry of a model's alternate textures (`MO2S`...; UESP "Mod File
/// Format/MODS Field"): the shape named `name` (the `index`th of that
/// name) draws with texture set `texture_set`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlternateTexture<'a> {
    pub name: Cow<'a, str>,
    pub texture_set: FormRef,
    pub index: u32,
}

/// Reads a `MO*S` field: a count, then each entry's name (sized), `TXST`
/// and 3D index.
pub fn alternate_textures(d: &[u8]) -> std::result::Result<Vec<AlternateTexture<'_>>, ErrorKind> {
    let mut c = Cursor::new(d);
    let n = c.u32()? as usize;
    let mut out = Vec::with_capacity(n.min(c.remaining() / 12));
    for _ in 0..n {
        let len = c.u32()? as usize;
        let name = text(c.bytes(len)?);
        out.push(AlternateTexture {
            name,
            texture_set: c.form()?,
            index: c.u32()?,
        });
    }
    c.done()?;
    Ok(out)
}

/// `ARMA`: one armor addon, the per-race meshes of an `ARMO`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Arma<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `BOD2` (or the older `BODT`'s slots): biped slots and armor type.
    pub body: Option<ArmorBody>,
    /// `RNAM`: the race this addon is made for.
    pub race: Option<FormRef>,
    pub data: Option<ArmaData>,
    /// Third-person models (`MOD2` male, `MOD3` female), as stored.
    pub models: [Option<Cow<'a, str>>; 2],
    /// First-person models (`MOD4` male, `MOD5` female), as stored.
    pub first_person: [Option<Cow<'a, str>>; 2],
    /// Texture sets replacing those of named shapes of the third-person
    /// models (`MO2S` male, `MO3S` female).
    pub alternate_textures: [Vec<AlternateTexture<'a>>; 2],
    /// Skin textures (`NAM0` male, `NAM1` female; `TXST`).
    pub skin_textures: [Option<FormRef>; 2],
    /// `MODL`: further races the addon fits.
    pub additional_races: Vec<FormRef>,
    /// `SNDD`: footstep set (`FSTS`).
    pub footstep_set: Option<FormRef>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl Arma<'_> {
    /// Whether the addon fits `race` (its own race or an additional one).
    pub fn fits(&self, race: FormRef) -> bool {
        self.race == Some(race) || self.additional_races.contains(&race)
    }

    /// Third-person model for the sex; a female without her own model
    /// uses the male one.
    pub fn model(&self, female: bool) -> Option<&str> {
        let [m, f] = &self.models;
        if female {
            f.as_deref().or(m.as_deref())
        } else {
            m.as_deref()
        }
        .filter(|p| !p.is_empty())
    }

    /// Whether the model of the sex has `_0`/`_1` weight variants.
    pub fn weight_slider(&self, female: bool) -> bool {
        self.data
            .is_some_and(|d| d.weight_slider[usize::from(female)] & WEIGHT_SLIDER_ENABLED != 0)
    }

    /// Priority of the sex (0 without `DNAM`).
    pub fn priority(&self, female: bool) -> u8 {
        self.data.map_or(0, |d| d.priority[usize::from(female)])
    }
}

impl<'a> RecordView<'a> for Arma<'a> {
    const SIGNATURE: [u8; 4] = *b"ARMA";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Arma, b"ARMA", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"BOD2" => {
                    v.body = Some(parse(d, |c| {
                        Ok(ArmorBody {
                            slots: c.u32()?,
                            armor_type: c.u32()?,
                        })
                    })?)
                }
                b"RNAM" => v.race = Some(parse(d, |c| c.form())?),
                b"SNDD" => v.footstep_set = Some(parse(d, |c| c.form())?),
                b"DNAM" => {
                    check_size(d, &[12])?;
                    let mut c = Cursor::new(d);
                    v.data = Some(ArmaData {
                        priority: [c.u8()?, c.u8()?],
                        weight_slider: [c.u8()?, c.u8()?],
                    });
                }
                b"MOD2" => v.models[0] = Some(text(d)),
                b"MOD3" => v.models[1] = Some(text(d)),
                b"MO2S" => v.alternate_textures[0] = alternate_textures(d)?,
                b"MO3S" => v.alternate_textures[1] = alternate_textures(d)?,
                b"MOD4" => v.first_person[0] = Some(text(d)),
                b"MOD5" => v.first_person[1] = Some(text(d)),
                b"NAM0" => v.skin_textures[0] = Some(parse(d, |c| c.form())?),
                b"NAM1" => v.skin_textures[1] = Some(parse(d, |c| c.form())?),
                b"MODL" => v.additional_races.push(parse(d, |c| c.form())?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// `OTFT`: the items of an outfit (`ARMO` or leveled item lists).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Otft<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `INAM`: one array of FormIDs, in file order.
    pub items: Vec<FormRef>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Otft<'a> {
    const SIGNATURE: [u8; 4] = *b"OTFT";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Otft, b"OTFT", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"INAM" => {
                    v.items = parse(d, |c| {
                        let mut out = Vec::with_capacity(c.remaining() / 4);
                        while c.remaining() > 0 {
                            out.push(c.form()?);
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

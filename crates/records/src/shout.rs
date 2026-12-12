//! Typed views of the shout records: `SHOU` (a shout, its three words
//! with the spell each casts and the time the voice then needs) and
//! `WOOP` (a word of power), and of the art magic shows: `ARTO` (an art
//! object, a model put on a caster's hands or on a target) and `EFSH`
//! (an effect shader, the glow drawn over a target).
//!
//! Layouts follow the xEdit definitions (`wbDefinitionsTES5`) and UESP
//! ("Skyrim Mod:Mod File Format/SHOU", "/WOOP", "/ARTO", "/EFSH"),
//! checked against every record of the five masters
//! (`tests/magic_data.rs`).

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::error::{ErrorKind, Result};
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};
use crate::strings::{LString, StringTable};

/// One word of a shout (`SNAM`, 12 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ShoutWord {
    /// The `WOOP`.
    pub word: FormRef,
    /// The `SPEL` shouting up to this word casts.
    pub spell: FormRef,
    /// Seconds the voice needs after it (before `ShoutRecoveryMult`).
    pub recovery: f32,
}

/// A shout: up to three words, the first first.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shou<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub full: Option<LString<'a>>,
    /// `MDOB`: the menu display object.
    pub menu_object: Option<FormRef>,
    pub description: Option<LString<'a>>,
    pub words: Vec<ShoutWord>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Shou<'a> {
    const SIGNATURE: [u8; 4] = *b"SHOU";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Shou, b"SHOU", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"MDOB" => v.menu_object = Some(parse(d, |c| c.form())?),
                b"DESC" => v.description = Some(decode_lstring(d, loc, StringTable::DlStrings)?),
                b"SNAM" => {
                    check_size(d, &[12])?;
                    let mut c = Cursor::new(d);
                    v.words.push(ShoutWord {
                        word: c.form()?,
                        spell: c.form()?,
                        recovery: c.f32()?,
                    });
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// A word of power: its name in the dragon tongue and its translation.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Woop<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub full: Option<LString<'a>>,
    /// `TNAM`: the translation.
    pub translation: Option<LString<'a>>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Woop<'a> {
    const SIGNATURE: [u8; 4] = *b"WOOP";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Woop, b"WOOP", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"TNAM" => v.translation = Some(decode_lstring(d, loc, StringTable::Strings)?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// `ARTO` `DNAM`: what an art object is for.
pub mod art_type {
    pub const MAGIC_CASTING: u32 = 0;
    pub const MAGIC_HIT_EFFECT: u32 = 1;
    pub const ENCHANTMENT_EFFECT: u32 = 2;
}

/// An art object: a model shown for an effect.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Arto<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub bounds: Option<Bounds>,
    pub model: Option<Cow<'a, str>>,
    /// See [`art_type`].
    pub art_type: Option<u32>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Arto<'a> {
    const SIGNATURE: [u8; 4] = *b"ARTO";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _loc: bool) -> Result<Self> {
        decode_with!(Arto, b"ARTO", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"OBND" => v.bounds = Some(decode_bounds(d)?),
                b"MODL" => v.model = Some(text(d)),
                // The model's texture hashes: kept in the subrecords.
                b"MODT" => {}
                b"DNAM" => v.art_type = Some(parse(d, |c| c.u32())?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// The leading fields of an `EFSH` `DATA` (400 bytes in Skyrim; older
/// files are shorter and stop where they end). The particle fields after
/// them stay in the raw payload.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EffectShaderData {
    /// Membrane shader blend: source mode, operation, z test (D3D
    /// enumerations).
    pub source_blend: u32,
    pub blend_operation: u32,
    pub z_test: u32,
    /// Fill colour key 1, RGB.
    pub fill_color: [u8; 3],
    /// Seconds the fill fades in, stays full and fades out.
    pub fill_fade_in: f32,
    pub fill_full: f32,
    pub fill_fade_out: f32,
    /// Share of the alpha the fill keeps while the effect lasts.
    pub fill_persistent: f32,
    pub fill_pulse_amplitude: f32,
    pub fill_pulse_frequency: f32,
    /// Texture scroll of the fill, per second.
    pub fill_scroll: [f32; 2],
    /// The edge (rim) effect's falloff and colour, RGB.
    pub edge_falloff: f32,
    pub edge_color: [u8; 3],
}

/// An effect shader.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Efsh<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `ICON`: the fill texture.
    pub fill_texture: Option<Cow<'a, str>>,
    /// `ICO2`: the particle texture.
    pub particle_texture: Option<Cow<'a, str>>,
    /// `NAM7`: the holes texture.
    pub holes_texture: Option<Cow<'a, str>>,
    /// `NAM8`: the membrane palette.
    pub membrane_palette: Option<Cow<'a, str>>,
    /// `NAM9`: the particle palette.
    pub particle_palette: Option<Cow<'a, str>>,
    pub data: Option<EffectShaderData>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

/// A texture path, None when empty (`NAM7` is often a lone NUL).
fn texture(d: &[u8]) -> Option<Cow<'_, str>> {
    Some(text(d)).filter(|t| !t.is_empty())
}

fn rgb(c: &mut Cursor<'_>) -> std::result::Result<[u8; 3], ErrorKind> {
    let b = c.bytes(4)?;
    Ok([b[0], b[1], b[2]])
}

impl EffectShaderData {
    fn decode(d: &[u8]) -> std::result::Result<EffectShaderData, ErrorKind> {
        if d.len() < 60 {
            return Err(ErrorKind::BadSize {
                allowed: &[400],
                actual: d.len(),
            });
        }
        let mut c = Cursor::new(d);
        c.skip(4)?;
        let (source_blend, blend_operation, z_test) = (c.u32()?, c.u32()?, c.u32()?);
        let fill_color = rgb(&mut c)?;
        let (fill_fade_in, fill_full, fill_fade_out) = (c.f32()?, c.f32()?, c.f32()?);
        let fill_persistent = c.f32()?;
        let (fill_pulse_amplitude, fill_pulse_frequency) = (c.f32()?, c.f32()?);
        let fill_scroll = [c.f32()?, c.f32()?];
        let edge_falloff = c.f32()?;
        let edge_color = rgb(&mut c)?;
        Ok(EffectShaderData {
            source_blend,
            blend_operation,
            z_test,
            fill_color,
            fill_fade_in,
            fill_full,
            fill_fade_out,
            fill_persistent,
            fill_pulse_amplitude,
            fill_pulse_frequency,
            fill_scroll,
            edge_falloff,
            edge_color,
        })
    }
}

impl<'a> RecordView<'a> for Efsh<'a> {
    const SIGNATURE: [u8; 4] = *b"EFSH";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _loc: bool) -> Result<Self> {
        decode_with!(Efsh, b"EFSH", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"ICON" => v.fill_texture = texture(d),
                b"ICO2" => v.particle_texture = texture(d),
                b"NAM7" => v.holes_texture = texture(d),
                b"NAM8" => v.membrane_palette = texture(d),
                b"NAM9" => v.particle_palette = texture(d),
                b"DATA" => v.data = Some(EffectShaderData::decode(d)?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

//! Typed view for water types (`WATR`).
//!
//! Layout from the public UESP page (`Skyrim Mod:Mod File Format/WATR`) and
//! xEdit's definitions, checked against the vanilla masters (all 90 records
//! of the five masters round-trip byte for byte; see `tests/real_data.rs`).
//! `DNAM` is 228 bytes in most records and 232 in a few (a trailing `u32`
//! flag word); only those two sizes exist in the vanilla data.
//!
//! What is verified against data: the colour block (offset 40) and the noise
//! wind direction (degrees) and speed triples decode to sensible values in
//! every record. Names of the other floats are best guesses from the CK
//! dialog and from how the values vary between water types; they are marked
//! "guess" (unverified: offset 28 reads 0 everywhere while offset 16 reads
//! 1000..2700, so the fog near/far names may be misassigned; xEdit's order
//! could not be checked offline) and kept in [`WaterVisual::tail`] as raw floats where unnamed.

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::error::Result;
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};
use crate::strings::{LString, StringTable};

/// `WATR` `DNAM` (228 or 232 bytes).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WaterVisual {
    /// Offset 0 (0.1 in every vanilla record).
    pub unknown0: f32,
    /// Offset 4 (90 in every vanilla record); guess: sun specular power.
    pub sun_specular_power: f32,
    /// Offset 8 (0.5 in every vanilla record); guess: reflectivity amount.
    pub reflectivity: f32,
    /// Offset 12 (1.0 in every vanilla record).
    pub unknown12: f32,
    /// Offset 16, 1000..2700 in the vanilla data; guess: above-water fog far
    /// distance, which also reads as the depth over which shallow turns deep.
    pub fog_far: f32,
    /// Offset 20, 0.5..1; guess: above-water fog amount.
    pub fog_amount: f32,
    /// Offset 24, 0.05..1; guess: fresnel amount.
    pub fresnel_amount: f32,
    /// Offset 28 (0 in vanilla); guess: above-water fog near.
    pub fog_near: f32,
    /// Offsets 32 and 36; guess: under-water fog near and far.
    pub under_fog: [f32; 2],
    /// Offsets 40, 44, 48: RGBA bytes (alpha unused, 0 in vanilla).
    pub shallow_color: [u8; 4],
    pub deep_color: [u8; 4],
    pub reflection_color: [u8; 4],
    /// Offsets 56..76: rain simulator (force, velocity, falloff, dampener,
    /// starting size); guess.
    pub rain: [f32; 5],
    /// Offsets 76..96: displacement simulator (force, velocity, falloff,
    /// dampener, starting size); guess.
    pub displacement: [f32; 5],
    /// Offset 96; guess: noise falloff.
    pub noise_falloff: f32,
    /// Offsets 100, 104, 108: noise layer wind direction in degrees.
    pub wind_direction: [f32; 3],
    /// Offsets 112, 116, 120: noise layer wind speed.
    pub wind_speed: [f32; 3],
    /// Offsets 124.. as raw floats (the remaining depth, amplitude and UV
    /// scale values, whose layout is not verified).
    pub tail: Vec<f32>,
    /// The 232-byte variant's trailing flag word.
    pub flags: Option<u32>,
}

impl WaterVisual {
    /// Tail float at byte offset `off` of the DNAM, if present.
    pub fn at(&self, off: usize) -> Option<f32> {
        off.checked_sub(124)
            .and_then(|o| self.tail.get(o / 4))
            .copied()
    }
    /// Per-layer normal amplitude scale (offsets 184, 188, 192); guess.
    pub fn amplitude_scale(&self, layer: usize) -> f32 {
        self.at(184 + 4 * layer.min(2)).unwrap_or(1.0)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Watr<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub full: Option<LString<'a>>,
    /// `ANAM`: opacity (0..=255), 0 in some old records.
    pub opacity: Option<u8>,
    /// `FNAM` flags (bit 0: causes damage).
    pub flags: Option<u8>,
    /// `SNAM`: open sound.
    pub sound: Option<FormRef>,
    /// `INAM`: underwater image space.
    pub image_space: Option<FormRef>,
    /// Noise layer textures: three `NNAM` (Skyrim.esm) or `NAM2..NAM4`
    /// (Update.esm and later), in order, as stored (`Data\Textures\...`).
    pub noise_textures: Vec<Cow<'a, str>>,
    /// `NAM0`: linear velocity.
    pub linear_velocity: Option<[f32; 3]>,
    /// `NAM1`: angular velocity.
    pub angular_velocity: Option<[f32; 3]>,
    /// `GNAM`: related waters (daytime, nighttime, underwater).
    pub related: Option<[FormRef; 3]>,
    pub visual: Option<WaterVisual>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

fn visual(d: &[u8]) -> Result<WaterVisual, crate::error::ErrorKind> {
    check_size(d, &[228, 232])?;
    let mut c = Cursor::new(d);
    let f5 = |c: &mut Cursor| -> Result<[f32; 5], crate::error::ErrorKind> {
        Ok([c.f32()?, c.f32()?, c.f32()?, c.f32()?, c.f32()?])
    };
    let mut v = WaterVisual {
        unknown0: c.f32()?,
        sun_specular_power: c.f32()?,
        reflectivity: c.f32()?,
        unknown12: c.f32()?,
        fog_far: c.f32()?,
        fog_amount: c.f32()?,
        fresnel_amount: c.f32()?,
        fog_near: c.f32()?,
        under_fog: [c.f32()?, c.f32()?],
        ..Default::default()
    };
    let col = |c: &mut Cursor| -> Result<[u8; 4], crate::error::ErrorKind> {
        Ok([c.u8()?, c.u8()?, c.u8()?, c.u8()?])
    };
    v.shallow_color = col(&mut c)?;
    v.deep_color = col(&mut c)?;
    v.reflection_color = col(&mut c)?;
    c.skip(4)?;
    v.rain = f5(&mut c)?;
    v.displacement = f5(&mut c)?;
    v.noise_falloff = c.f32()?;
    v.wind_direction = [c.f32()?, c.f32()?, c.f32()?];
    v.wind_speed = [c.f32()?, c.f32()?, c.f32()?];
    for _ in 0..26 {
        v.tail.push(c.f32()?);
    }
    if c.remaining() == 4 {
        v.flags = Some(c.u32()?);
    }
    Ok(v)
}

impl<'a> RecordView<'a> for Watr<'a> {
    const SIGNATURE: [u8; 4] = *b"WATR";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        decode_with!(Watr, b"WATR", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"ANAM" => v.opacity = Some(parse(d, |c| c.u8())?),
                b"FNAM" => v.flags = Some(parse(d, |c| c.u8())?),
                b"SNAM" => v.sound = Some(parse(d, |c| c.form())?),
                b"INAM" => v.image_space = Some(parse(d, |c| c.form())?),
                b"NNAM" | b"NAM2" | b"NAM3" | b"NAM4" => v.noise_textures.push(text(d)),
                b"NAM0" => v.linear_velocity = Some(parse(d, |c| c.f32x3())?),
                b"NAM1" => v.angular_velocity = Some(parse(d, |c| c.f32x3())?),
                b"GNAM" => v.related = Some(parse(d, |c| Ok([c.form()?, c.form()?, c.form()?]))?),
                b"DNAM" => v.visual = Some(visual(d)?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

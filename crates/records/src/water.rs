//! Typed view for water types (`WATR`).
//!
//! Layout from the public UESP page (`Skyrim Mod:Mod File Format/WATR`) and
//! xEdit's definitions, checked against the vanilla masters (all 90 records
//! of the five masters round-trip byte for byte; see `tests/it/real_data.rs`).
//! `DNAM` is 228 bytes in most records and 232 in a few (a trailing `u32`
//! flag word); only those two sizes exist in the vanilla data.
//!
//! Field names and order follow xEdit's TES5 definition of `DNAM`
//! (`wbDefinitionsTES5.pas`, record `WATR`). The first four floats are
//! unused leftovers (wind velocity/direction, wave amplitude/frequency); the
//! 232-byte SSE variant appends the flowmap scale. The colour block and the
//! noise wind triples decode to sensible values in every vanilla record.

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::error::Result;
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};
use crate::strings::{LString, StringTable};

/// `WATR` `DNAM` (228 or 232 bytes), named after xEdit.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WaterVisual {
    /// Offsets 0..16: unused wind velocity, wind direction, wave amplitude
    /// and wave frequency (0.1, 90, 0.5, 1 in every vanilla record).
    pub unused: [f32; 4],
    /// Offset 16: specular properties, sun specular power.
    pub sun_specular_power: f32,
    /// Offset 20: water properties, reflectivity amount.
    pub reflectivity: f32,
    /// Offset 24: water properties, fresnel amount.
    pub fresnel_amount: f32,
    /// Offset 28: unnamed.
    pub unknown28: f32,
    /// Offsets 32, 36: above-water fog distance, near and far plane.
    pub fog_near: f32,
    pub fog_far: f32,
    /// Offsets 40, 44, 48: RGBA bytes (alpha unused, 0 in vanilla).
    pub shallow_color: [u8; 4],
    pub deep_color: [u8; 4],
    pub reflection_color: [u8; 4],
    /// Offset 52 (then 3 unused bytes).
    pub texture_blend: u8,
    /// Offsets 56..72: unused rain simulator.
    pub rain: [f32; 4],
    /// Offsets 72..92: displacement simulator (starting size, force,
    /// velocity, falloff, dampener).
    pub displacement: [f32; 5],
    /// Offset 92: unnamed.
    pub unknown92: f32,
    /// Offset 96: noise falloff.
    pub noise_falloff: f32,
    /// Offsets 100, 104, 108: noise layer wind direction in degrees.
    pub wind_direction: [f32; 3],
    /// Offsets 112, 116, 120: noise layer wind speed.
    pub wind_speed: [f32; 3],
    /// Offsets 124..228 as raw floats; read them through the named
    /// accessors below.
    pub tail: Vec<f32>,
    /// Offset 228 of the 232-byte (SSE) variant: noise flowmap scale.
    pub flowmap_scale: Option<f32>,
}

impl WaterVisual {
    /// Tail float at byte offset `off` of the DNAM, if present.
    pub fn at(&self, off: usize) -> Option<f32> {
        off.checked_sub(124)
            .and_then(|o| self.tail.get(o / 4))
            .copied()
    }
    /// Offset 132: above-water fog amount.
    pub fn fog_amount(&self) -> f32 {
        self.at(132).unwrap_or(1.0)
    }
    /// Offsets 140, 144, 148: under-water fog amount, near and far plane
    /// (xEdit defaults 1, 0, 1000 when the `DNAM` is short).
    pub fn under_fog(&self) -> [f32; 3] {
        [(140, 1.0), (144, 0.0), (148, 1000.0)].map(|(o, d)| self.at(o).unwrap_or(d))
    }
    /// Offset 152: refraction magnitude.
    pub fn refraction_magnitude(&self) -> f32 {
        self.at(152).unwrap_or(0.0)
    }
    /// Offset 156: specular power.
    pub fn specular_power(&self) -> f32 {
        self.at(156).unwrap_or(100.0)
    }
    /// Offset 164: specular radius.
    pub fn specular_radius(&self) -> f32 {
        self.at(164).unwrap_or(10000.0)
    }
    /// Offset 168: specular brightness.
    pub fn specular_brightness(&self) -> f32 {
        self.at(168).unwrap_or(1.0)
    }
    /// Per-layer noise UV scale (offsets 172, 176, 180).
    pub fn uv_scale(&self, layer: usize) -> f32 {
        self.at(172 + 4 * layer.min(2)).unwrap_or(100.0)
    }
    /// Per-layer noise amplitude scale (offsets 184, 188, 192).
    pub fn amplitude_scale(&self, layer: usize) -> f32 {
        self.at(184 + 4 * layer.min(2)).unwrap_or(1.0)
    }
    /// Offset 196: reflection magnitude.
    pub fn reflection_magnitude(&self) -> f32 {
        self.at(196).unwrap_or(1.0)
    }
    /// Offset 200: sun sparkle magnitude.
    pub fn sun_sparkle_magnitude(&self) -> f32 {
        self.at(200).unwrap_or(1.0)
    }
    /// Offset 204: sun specular magnitude.
    pub fn sun_specular_magnitude(&self) -> f32 {
        self.at(204).unwrap_or(1.0)
    }
    /// Offsets 208..220: depth properties (reflections, refraction,
    /// normals, specular lighting).
    pub fn depth_properties(&self) -> [f32; 4] {
        [208, 212, 216, 220].map(|o| self.at(o).unwrap_or(1.0))
    }
    /// Offset 224: sun sparkle power.
    pub fn sun_sparkle_power(&self) -> f32 {
        self.at(224).unwrap_or(1.0)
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
        unused: [c.f32()?, c.f32()?, c.f32()?, c.f32()?],
        sun_specular_power: c.f32()?,
        reflectivity: c.f32()?,
        fresnel_amount: c.f32()?,
        unknown28: c.f32()?,
        fog_near: c.f32()?,
        fog_far: c.f32()?,
        ..Default::default()
    };
    let col = |c: &mut Cursor| -> Result<[u8; 4], crate::error::ErrorKind> {
        Ok([c.u8()?, c.u8()?, c.u8()?, c.u8()?])
    };
    v.shallow_color = col(&mut c)?;
    v.deep_color = col(&mut c)?;
    v.reflection_color = col(&mut c)?;
    v.texture_blend = c.u8()?;
    c.skip(3)?;
    v.rain = [c.f32()?, c.f32()?, c.f32()?, c.f32()?];
    v.displacement = f5(&mut c)?;
    v.unknown92 = c.f32()?;
    v.noise_falloff = c.f32()?;
    v.wind_direction = [c.f32()?, c.f32()?, c.f32()?];
    v.wind_speed = [c.f32()?, c.f32()?, c.f32()?];
    for _ in 0..26 {
        v.tail.push(c.f32()?);
    }
    if c.remaining() == 4 {
        v.flowmap_scale = Some(c.f32()?);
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

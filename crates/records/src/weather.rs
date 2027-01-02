//! Typed views for climates (`CLMT`), weathers (`WTHR`) and precipitation
//! (`SPGD`).
//!
//! Layouts follow the public UESP pages (`Skyrim Mod:Mod File Format/CLMT`
//! and `/WTHR`) and xEdit's definitions; the sizes handled are the ones the
//! five vanilla masters contain (checked by `tests/it/real_data.rs`). Like every
//! view, they keep all subrecords raw for a byte-exact round trip.

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::error::{ErrorKind, Result};
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};

/// The four times of day every weather colour is authored for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimeOfDay {
    Sunrise = 0,
    Day = 1,
    Sunset = 2,
    Night = 3,
}

impl TimeOfDay {
    pub const ALL: [TimeOfDay; 4] = [
        TimeOfDay::Sunrise,
        TimeOfDay::Day,
        TimeOfDay::Sunset,
        TimeOfDay::Night,
    ];
}

/// An RGBA colour as stored (alpha is unused, 0 in the vanilla data).
pub type Rgba = [u8; 4];

/// One colour per time of day (sunrise, day, sunset, night).
pub type TodColors = [Rgba; 4];

/// One `WLST` entry: a weather the climate can pick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WeatherChance {
    pub weather: FormRef,
    /// Relative chance (the CK's "Chance" column; a percentage-like weight).
    pub chance: i32,
    /// Optional `GLOB` gating the weather (0 for none).
    pub global: FormRef,
}

/// `CLMT` `TNAM`: when the sun rises and sets, in units of 10 minutes of
/// game time (33 = 05:30), plus volatility and the moon phase byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ClimateTiming {
    pub sunrise_begin: u8,
    pub sunrise_end: u8,
    pub sunset_begin: u8,
    pub sunset_end: u8,
    pub volatility: u8,
    /// Bits 0..=5 phase length (days), bit 6 Masser, bit 7 Secunda.
    pub moons: u8,
}

impl ClimateTiming {
    pub fn phase_length(&self) -> u8 {
        self.moons & 0x3F
    }
    pub fn has_masser(&self) -> bool {
        self.moons & 0x40 != 0
    }
    pub fn has_secunda(&self) -> bool {
        self.moons & 0x80 != 0
    }
    /// A time in 10-minute units as hours.
    pub fn hours(units: u8) -> f32 {
        f32::from(units) / 6.0
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Clmt<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `WLST`: the weather list.
    pub weathers: Vec<WeatherChance>,
    /// `FNAM`: sun texture path.
    pub sun_texture: Option<Cow<'a, str>>,
    /// `GNAM`: sun glare texture path.
    pub glare_texture: Option<Cow<'a, str>>,
    /// `MODL`: sky model (stars).
    pub model: Option<Cow<'a, str>>,
    pub timing: Option<ClimateTiming>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Clmt<'a> {
    const SIGNATURE: [u8; 4] = *b"CLMT";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Clmt, b"CLMT", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"WLST" => {
                    if d.len() % 12 != 0 {
                        return Err(ErrorKind::NotMultiple {
                            unit: 12,
                            actual: d.len(),
                        });
                    }
                    let mut c = Cursor::new(d);
                    while c.remaining() > 0 {
                        v.weathers.push(WeatherChance {
                            weather: c.form()?,
                            chance: c.i32()?,
                            global: c.form()?,
                        });
                    }
                }
                b"FNAM" => v.sun_texture = Some(text(d)),
                b"GNAM" => v.glare_texture = Some(text(d)),
                b"MODL" => v.model = Some(text(d)),
                b"TNAM" => {
                    v.timing = Some(parse(d, |c| {
                        Ok(ClimateTiming {
                            sunrise_begin: c.u8()?,
                            sunrise_end: c.u8()?,
                            sunset_begin: c.u8()?,
                            sunset_end: c.u8()?,
                            volatility: c.u8()?,
                            moons: c.u8()?,
                        })
                    })?);
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// The colour slots of `WTHR` `NAM0`, in file order (xEdit's
/// `wbWeatherColors`). Older files have only the first 13 or 14.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WeatherColor {
    SkyUpper = 0,
    FogNear = 1,
    Unknown = 2,
    Ambient = 3,
    Sunlight = 4,
    Sun = 5,
    Stars = 6,
    SkyLower = 7,
    Horizon = 8,
    EffectLighting = 9,
    CloudLodDiffuse = 10,
    CloudLodAmbient = 11,
    FogFar = 12,
    SkyStatics = 13,
    WaterMultiplier = 14,
    SunGlare = 15,
    MoonGlare = 16,
}

/// `WTHR` `FNAM`: fog distances, day and night.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WeatherFog {
    pub day_near: f32,
    pub day_far: f32,
    pub night_near: f32,
    pub night_far: f32,
    pub day_power: f32,
    pub night_power: f32,
    pub day_max: f32,
    pub night_max: f32,
}

/// `WTHR` `DATA` (19 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WeatherData {
    pub wind_speed: u8,
    pub cloud_speed_lower: u8,
    pub cloud_speed_upper: u8,
    pub trans_delta: u8,
    pub sun_glare: u8,
    pub sun_damage: u8,
    pub precip_begin_fade_in: u8,
    pub precip_end_fade_out: u8,
    pub thunder_begin_fade_in: u8,
    pub thunder_end_fade_out: u8,
    pub thunder_frequency: u8,
    /// Pleasant 0x01, cloudy 0x02, rainy 0x04, snow 0x08, ...
    pub flags: u8,
    pub lightning_color: [u8; 3],
    pub visual_effect_begin: u8,
    pub visual_effect_end: u8,
    pub wind_direction: u8,
    pub wind_direction_range: u8,
}

pub const WEATHER_PLEASANT: u8 = 0x01;
pub const WEATHER_CLOUDY: u8 = 0x02;
pub const WEATHER_RAINY: u8 = 0x04;
pub const WEATHER_SNOW: u8 = 0x08;

/// `WTHR` `DALC`: directional ambient light for one time of day. The cube
/// is +X, -X, +Y, -Y, +Z, -Z (xEdit's order), each named for the way its
/// light travels; the 32-byte form adds specular and fresnel.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DirectionalAmbient {
    pub cube: [Rgba; 6],
    pub specular: Option<Rgba>,
    pub fresnel_power: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Wthr<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `00TX`.. `?0TX`: cloud layer texture paths as `(layer, path)`; the
    /// layer index is the subrecord's first character minus `'0'`.
    pub cloud_textures: Vec<(u8, Cow<'a, str>)>,
    /// `QNAM`: per-layer cloud speed X (127 is still).
    pub cloud_speed_x: Vec<u8>,
    /// `RNAM`: per-layer cloud speed Y (127 is still).
    pub cloud_speed_y: Vec<u8>,
    /// `PNAM`: per-layer cloud colours by time of day.
    pub cloud_colors: Vec<TodColors>,
    /// `JNAM`: per-layer cloud alpha by time of day.
    pub cloud_alphas: Vec<[f32; 4]>,
    /// `NAM0`: colours, one [`TodColors`] per [`WeatherColor`].
    pub colors: Vec<TodColors>,
    pub fog: Option<WeatherFog>,
    pub data: Option<WeatherData>,
    /// `DALC`: sunrise, day, sunset, night.
    pub directional_ambient: Vec<DirectionalAmbient>,
    /// `MODL`: sky model.
    pub model: Option<Cow<'a, str>>,
    /// `TNAM`: sky static references.
    pub sky_statics: Vec<FormRef>,
    /// `IMSP`: image spaces by time of day.
    pub image_spaces: Option<[FormRef; 4]>,
    /// `HNAM`: volumetric lighting by time of day.
    pub volumetric_lighting: Option<[FormRef; 4]>,
    /// `MNAM`: precipitation (`SPGD`).
    pub precipitation: Option<FormRef>,
    /// `NNAM`: visual effect (`RFCT`).
    pub visual_effect: Option<FormRef>,
    /// `LNAM`: cloud layer count.
    pub max_cloud_layers: Option<u32>,
    /// `NAM1`: bit mask of disabled cloud layers.
    pub disabled_cloud_layers: Option<u32>,
    /// `SNAM`: (sound, type).
    pub sounds: Vec<(FormRef, u32)>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl Wthr<'_> {
    /// The colour of `slot` at `tod`, if the file has that slot.
    pub fn color(&self, slot: WeatherColor, tod: TimeOfDay) -> Option<Rgba> {
        self.colors.get(slot as usize).map(|c| c[tod as usize])
    }
}

fn tod_colors(c: &mut Cursor<'_>) -> Result<TodColors, ErrorKind> {
    let mut out = [[0u8; 4]; 4];
    for x in &mut out {
        for b in x.iter_mut() {
            *b = c.u8()?;
        }
    }
    Ok(out)
}

fn tod_forms(d: &[u8]) -> Result<[FormRef; 4], ErrorKind> {
    parse(d, |c| Ok([c.form()?, c.form()?, c.form()?, c.form()?]))
}

fn decode_dalc(d: &[u8]) -> Result<DirectionalAmbient, ErrorKind> {
    check_size(d, &[24, 32])?;
    let mut c = Cursor::new(d);
    let mut v = DirectionalAmbient::default();
    for x in &mut v.cube {
        for b in x.iter_mut() {
            *b = c.u8()?;
        }
    }
    if c.remaining() > 0 {
        let mut s = [0u8; 4];
        for b in &mut s {
            *b = c.u8()?;
        }
        v.specular = Some(s);
        v.fresnel_power = Some(c.f32()?);
    }
    c.done()?;
    Ok(v)
}

/// Whether `sig` is a cloud texture subrecord (`?0TX`).
fn cloud_layer(sig: &[u8; 4]) -> Option<u8> {
    (sig[1..] == *b"0TX" && sig[0] >= b'0').then(|| sig[0] - b'0')
}

impl<'a> RecordView<'a> for Wthr<'a> {
    const SIGNATURE: [u8; 4] = *b"WTHR";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Wthr, b"WTHR", body, v, |sig, d| {
            if let Some(layer) = cloud_layer(sig) {
                v.cloud_textures.push((layer, text(d)));
                return Ok(true);
            }
            match sig {
                b"EDID" => v.edid = text(d),
                b"QNAM" => v.cloud_speed_x = d.to_vec(),
                b"RNAM" => v.cloud_speed_y = d.to_vec(),
                b"PNAM" => {
                    if d.len() % 16 != 0 {
                        return Err(ErrorKind::NotMultiple {
                            unit: 16,
                            actual: d.len(),
                        });
                    }
                    let mut c = Cursor::new(d);
                    while c.remaining() > 0 {
                        v.cloud_colors.push(tod_colors(&mut c)?);
                    }
                }
                b"JNAM" => {
                    if d.len() % 16 != 0 {
                        return Err(ErrorKind::NotMultiple {
                            unit: 16,
                            actual: d.len(),
                        });
                    }
                    let mut c = Cursor::new(d);
                    while c.remaining() > 0 {
                        v.cloud_alphas
                            .push([c.f32()?, c.f32()?, c.f32()?, c.f32()?]);
                    }
                }
                b"NAM0" => {
                    check_size(d, &[208, 224, 272])?;
                    let mut c = Cursor::new(d);
                    while c.remaining() > 0 {
                        v.colors.push(tod_colors(&mut c)?);
                    }
                }
                b"FNAM" => {
                    v.fog = Some(parse(d, |c| {
                        Ok(WeatherFog {
                            day_near: c.f32()?,
                            day_far: c.f32()?,
                            night_near: c.f32()?,
                            night_far: c.f32()?,
                            day_power: c.f32()?,
                            night_power: c.f32()?,
                            day_max: c.f32()?,
                            night_max: c.f32()?,
                        })
                    })?);
                }
                b"DATA" => {
                    v.data = Some(parse(d, |c| {
                        Ok(WeatherData {
                            wind_speed: c.u8()?,
                            cloud_speed_lower: c.u8()?,
                            cloud_speed_upper: c.u8()?,
                            trans_delta: c.u8()?,
                            sun_glare: c.u8()?,
                            sun_damage: c.u8()?,
                            precip_begin_fade_in: c.u8()?,
                            precip_end_fade_out: c.u8()?,
                            thunder_begin_fade_in: c.u8()?,
                            thunder_end_fade_out: c.u8()?,
                            thunder_frequency: c.u8()?,
                            flags: c.u8()?,
                            lightning_color: [c.u8()?, c.u8()?, c.u8()?],
                            visual_effect_begin: c.u8()?,
                            visual_effect_end: c.u8()?,
                            wind_direction: c.u8()?,
                            wind_direction_range: c.u8()?,
                        })
                    })?);
                }
                b"DALC" => v.directional_ambient.push(decode_dalc(d)?),
                b"MODL" => v.model = Some(text(d)),
                b"TNAM" => v.sky_statics.push(parse(d, |c| c.form())?),
                b"IMSP" => v.image_spaces = Some(tod_forms(d)?),
                b"HNAM" => v.volumetric_lighting = Some(tod_forms(d)?),
                b"MNAM" => v.precipitation = Some(parse(d, |c| c.form())?),
                b"NNAM" => v.visual_effect = Some(parse(d, |c| c.form())?),
                b"LNAM" => v.max_cloud_layers = Some(parse(d, |c| c.u32())?),
                b"NAM1" => v.disabled_cloud_layers = Some(parse(d, |c| c.u32())?),
                b"SNAM" => v.sounds.push(parse(d, |c| Ok((c.form()?, c.u32()?)))?),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// `SPGD` `DATA` type: rain (streaks falling straight) or snow (flakes
/// that drift and spin).
pub const PRECIPITATION_RAIN: u32 = 0;
pub const PRECIPITATION_SNOW: u32 = 1;

/// `SPGD` `DATA` (xEdit's "Shader Particle Geometry"): 40 bytes in the
/// oldest records, 48 with the box size and density.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ParticleData {
    /// Fall speed, units per second.
    pub gravity_velocity: f32,
    pub rotation_velocity: f32,
    pub particle_size: [f32; 2],
    pub center_offset_min: f32,
    pub center_offset_max: f32,
    /// Degrees.
    pub initial_rotation_range: f32,
    /// Sub-images of the texture, across and down.
    pub subtextures: [u32; 2],
    /// [`PRECIPITATION_RAIN`] or [`PRECIPITATION_SNOW`].
    pub kind: u32,
    /// Side of the box around the camera the particles fill.
    pub box_size: Option<u32>,
    pub particle_density: Option<f32>,
}

/// `SPGD`: the particles of a weather's precipitation (`WTHR` `MNAM`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Spgd<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub data: Option<ParticleData>,
    /// `ICON`: the particle texture.
    pub texture: Option<Cow<'a, str>>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Spgd<'a> {
    const SIGNATURE: [u8; 4] = *b"SPGD";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _: bool) -> Result<Self> {
        decode_with!(Spgd, b"SPGD", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"ICON" => v.texture = Some(text(d)),
                b"DATA" => {
                    check_size(d, &[40, 48])?;
                    v.data = Some(parse(d, |c| {
                        let mut p = ParticleData {
                            gravity_velocity: c.f32()?,
                            rotation_velocity: c.f32()?,
                            particle_size: [c.f32()?, c.f32()?],
                            center_offset_min: c.f32()?,
                            center_offset_max: c.f32()?,
                            initial_rotation_range: c.f32()?,
                            subtextures: [c.u32()?, c.u32()?],
                            kind: c.u32()?,
                            ..ParticleData::default()
                        };
                        if c.remaining() > 0 {
                            p.box_size = Some(c.u32()?);
                            p.particle_density = Some(c.f32()?);
                        }
                        Ok(p)
                    })?);
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

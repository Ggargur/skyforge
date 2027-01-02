//! Typed views of the shout records: `SHOU` (a shout, its three words
//! with the spell each casts and the time the voice then needs) and
//! `WOOP` (a word of power), and of the art magic shows: `ARTO` (an art
//! object, a model put on a caster's hands or on a target) and `EFSH`
//! (an effect shader, the glow drawn over a target).
//!
//! Layouts follow the xEdit definitions (`wbDefinitionsTES5`) and UESP
//! ("Skyrim Mod:Mod File Format/SHOU", "/WOOP", "/ARTO", "/EFSH"),
//! checked against every record of the five masters
//! (`tests/it/magic_data.rs`).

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

/// Flags of a visual effect ([`Rfct::flags`]).
pub mod rfct_flags {
    /// The art turns to face the object the script names.
    pub const ROTATE_TO_FACE_TARGET: u32 = 1;
    /// The art is at the camera and follows it.
    pub const ATTACH_TO_CAMERA: u32 = 2;
    /// An art at the camera turns with the view.
    pub const INHERIT_ROTATION: u32 = 4;
}

/// A visual effect (`RFCT`, a script's `VisualEffect`): an art object and
/// an effect shader, either may be none. `DATA` is the art (`ARTO`), the
/// shader (`EFSH`) and the flags, four bytes each (UESP, "Mod File
/// Format/RFCT", read as a web search's excerpt; all 168 in the five masters
/// have a `DATA` of 12 bytes).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Rfct<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub art: u32,
    pub shader: u32,
    /// See [`rfct_flags`].
    pub flags: u32,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Rfct<'a> {
    const SIGNATURE: [u8; 4] = *b"RFCT";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _loc: bool) -> Result<Self> {
        decode_with!(Rfct, b"RFCT", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"DATA" => {
                    (v.art, v.shader, v.flags) = parse(d, |c| Ok((c.u32()?, c.u32()?, c.u32()?)))?;
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// An alpha (or particle birth) curve of an effect shader: it ramps up
/// from 0 to `full_ratio` in `fade_in` seconds, stays there `full`
/// seconds, falls to `persistent_ratio` in `fade_out` seconds and stays
/// there while the effect lasts; a pulse of `pulse_amplitude` at
/// `pulse_frequency` Hz rides on it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AlphaCurve {
    pub fade_in: f32,
    pub full: f32,
    pub fade_out: f32,
    pub persistent_ratio: f32,
    pub pulse_amplitude: f32,
    pub pulse_frequency: f32,
    pub full_ratio: f32,
}

/// The particle shader of an `EFSH`: particles born over the target's
/// surface.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ParticleShaderData {
    pub source_blend: u32,
    pub blend_operation: u32,
    pub z_test: u32,
    pub dest_blend: u32,
    /// The birth rate's curve: `fade_in` is the ramp up, `full` the full
    /// birth time, `fade_out` the ramp down, `full_ratio` the full birth
    /// ratio and `persistent_ratio` the persistent particle count (the
    /// pulse fields are unused).
    pub birth: AlphaCurve,
    pub lifetime: f32,
    pub lifetime_variation: f32,
    pub speed_along_normal: f32,
    pub speed_along_normal_variation: f32,
    pub acceleration_along_normal: f32,
    pub velocity: [f32; 3],
    pub acceleration: [f32; 3],
    /// Scale keys 1 and 2, and the times (0..=1 of the life) they hold.
    pub scale_keys: [f32; 2],
    pub scale_times: [f32; 2],
    /// Colour keys: RGB, alpha and time (0..=1 of the life).
    pub color_keys: [[u8; 3]; 3],
    pub color_alphas: [f32; 3],
    pub color_times: [f32; 3],
    /// Initial rotation and rotation speed, degrees, with variations.
    pub rotation: f32,
    pub rotation_variation: f32,
    pub rotation_speed: f32,
    pub rotation_speed_variation: f32,
    /// Sub-texture cells across and down of the particle texture.
    pub texture_count: [u32; 2],
    pub birth_offset: f32,
    pub birth_offset_variation: f32,
    /// Start frame, its variation, end frame, loop start frame, its
    /// variation, frame count, its variation (the "Particle Animated"
    /// flag).
    pub animation: [u32; 7],
}

/// `EFSH` `DATA` (400 bytes in Skyrim; a shorter one stops where it ends
/// and the rest stays at zero). Blend modes, operations and z tests are
/// the D3D enumerations ([`efsh_blend`]).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EffectShaderData {
    /// Membrane shader blend: source mode, operation, z test, dest mode.
    pub source_blend: u32,
    pub blend_operation: u32,
    pub z_test: u32,
    pub dest_blend: u32,
    /// Fill colour keys 1 to 3, RGB.
    pub fill_color: [u8; 3],
    pub fill_colors: [[u8; 3]; 3],
    /// Fill colour key scales and times (seconds into the effect).
    pub fill_color_scales: [f32; 3],
    pub fill_color_times: [f32; 3],
    /// The fill's alpha over time.
    pub fill_alpha: AlphaCurve,
    /// Seconds the fill fades in, stays full and fades out (copies of
    /// `fill_alpha`'s).
    pub fill_fade_in: f32,
    pub fill_full: f32,
    pub fill_fade_out: f32,
    /// Share of the alpha the fill keeps while the effect lasts.
    pub fill_persistent: f32,
    pub fill_pulse_amplitude: f32,
    pub fill_pulse_frequency: f32,
    /// Texture scroll of the fill, per second.
    pub fill_scroll: [f32; 2],
    /// Texture scale of the fill (U, V).
    pub fill_scale: [f32; 2],
    /// The edge (rim) effect's falloff and colour, RGB.
    pub edge_falloff: f32,
    pub edge_color: [u8; 3],
    /// The edge's alpha over time.
    pub edge_alpha: AlphaCurve,
    pub particle: ParticleShaderData,
    /// `DEBR` addon models, and their fade and scale times.
    pub addon_models: FormRef,
    pub addon_fade_in: f32,
    pub addon_fade_out: f32,
    pub addon_scale_start: f32,
    pub addon_scale_end: f32,
    pub addon_scale_in: f32,
    pub addon_scale_out: f32,
    /// Holes: the holes texture's threshold goes from `holes_values[0]`
    /// to `[1]` between `holes_times[0]` and `[1]` seconds.
    pub holes_times: [f32; 2],
    pub holes_values: [f32; 2],
    pub edge_width: f32,
    /// The colour of the holes' edge.
    pub holes_edge_color: [u8; 3],
    pub explosion_wind_speed: f32,
    pub ambient_sound: FormRef,
    /// Multiplies every colour key.
    pub color_scale: f32,
    /// [`efsh_flags`].
    pub flags: u32,
}

/// `EFSH` `DATA` flags (xEdit `wbDefinitionsTES5`).
pub mod efsh_flags {
    pub const NO_MEMBRANE_SHADER: u32 = 1 << 0;
    pub const MEMBRANE_GREYSCALE_COLOR: u32 = 1 << 1;
    pub const MEMBRANE_GREYSCALE_ALPHA: u32 = 1 << 2;
    pub const NO_PARTICLE_SHADER: u32 = 1 << 3;
    pub const EDGE_EFFECT_INVERSE: u32 = 1 << 4;
    pub const AFFECT_SKIN_ONLY: u32 = 1 << 5;
    pub const IGNORE_ALPHA: u32 = 1 << 6;
    pub const PROJECT_UVS: u32 = 1 << 7;
    pub const IGNORE_BASE_GEOMETRY_ALPHA: u32 = 1 << 8;
    pub const LIGHTING: u32 = 1 << 9;
    pub const NO_WEAPONS: u32 = 1 << 10;
    pub const PARTICLE_ANIMATED: u32 = 1 << 15;
    pub const PARTICLE_GREYSCALE_COLOR: u32 = 1 << 16;
    pub const PARTICLE_GREYSCALE_ALPHA: u32 = 1 << 17;
    pub const USE_BLOOD_GEOMETRY: u32 = 1 << 24;
}

/// The D3D enumerations of `EFSH` blends (xEdit `wbBlendModeEnum`,
/// `wbBlendOpEnum`, `wbZTestFuncEnum`).
pub mod efsh_blend {
    pub const ZERO: u32 = 1;
    pub const ONE: u32 = 2;
    pub const SOURCE_COLOR: u32 = 3;
    pub const SOURCE_INVERSE_COLOR: u32 = 4;
    pub const SOURCE_ALPHA: u32 = 5;
    pub const SOURCE_INVERTED_ALPHA: u32 = 6;
    pub const DEST_ALPHA: u32 = 7;
    pub const DEST_INVERTED_ALPHA: u32 = 8;
    pub const DEST_COLOR: u32 = 9;
    pub const DEST_INVERSE_COLOR: u32 = 10;
    pub const SOURCE_ALPHA_SAT: u32 = 11;
    /// Blend operations.
    pub const OP_ADD: u32 = 1;
    pub const OP_SUBTRACT: u32 = 2;
    pub const OP_REVERSE_SUBTRACT: u32 = 3;
    pub const OP_MINIMUM: u32 = 4;
    pub const OP_MAXIMUM: u32 = 5;
    /// Z tests.
    pub const Z_EQUAL: u32 = 3;
    pub const Z_NORMAL: u32 = 4;
    pub const Z_GREATER: u32 = 5;
    pub const Z_GREATER_EQUAL: u32 = 7;
    pub const Z_ALWAYS: u32 = 8;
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

/// Reads `DATA` field by field; past its end every field reads 0.
struct Fields<'a>(Cursor<'a>);

impl Fields<'_> {
    fn f32(&mut self) -> f32 {
        self.0.f32().unwrap_or(0.0)
    }
    fn u32(&mut self) -> u32 {
        self.0.u32().unwrap_or(0)
    }
    fn rgb(&mut self) -> [u8; 3] {
        rgb(&mut self.0).unwrap_or([0; 3])
    }
    fn form(&mut self) -> FormRef {
        self.0.form().unwrap_or(FormRef(0))
    }
    fn curve(&mut self) -> AlphaCurve {
        AlphaCurve {
            fade_in: self.f32(),
            full: self.f32(),
            fade_out: self.f32(),
            persistent_ratio: self.f32(),
            pulse_amplitude: self.f32(),
            pulse_frequency: self.f32(),
            full_ratio: 0.0,
        }
    }
}

impl EffectShaderData {
    fn decode(d: &[u8]) -> std::result::Result<EffectShaderData, ErrorKind> {
        if d.len() < 60 {
            return Err(ErrorKind::BadSize {
                allowed: &[400],
                actual: d.len(),
            });
        }
        let mut c = Fields(Cursor::new(d));
        c.u32();
        let (source_blend, blend_operation, z_test) = (c.u32(), c.u32(), c.u32());
        let fill_color = c.rgb();
        let mut fill_alpha = c.curve();
        let fill_scroll = [c.f32(), c.f32()];
        let edge_falloff = c.f32();
        let edge_color = c.rgb();
        let mut edge_alpha = c.curve();
        fill_alpha.full_ratio = c.f32();
        edge_alpha.full_ratio = c.f32();
        let dest_blend = c.u32();
        let mut p = ParticleShaderData {
            source_blend: c.u32(),
            blend_operation: c.u32(),
            z_test: c.u32(),
            dest_blend: c.u32(),
            ..ParticleShaderData::default()
        };
        p.birth = AlphaCurve {
            fade_in: c.f32(),
            full: c.f32(),
            fade_out: c.f32(),
            full_ratio: c.f32(),
            persistent_ratio: c.f32(),
            ..AlphaCurve::default()
        };
        p.lifetime = c.f32();
        p.lifetime_variation = c.f32();
        p.speed_along_normal = c.f32();
        p.acceleration_along_normal = c.f32();
        p.velocity = [c.f32(), c.f32(), c.f32()];
        p.acceleration = [c.f32(), c.f32(), c.f32()];
        p.scale_keys = [c.f32(), c.f32()];
        p.scale_times = [c.f32(), c.f32()];
        p.color_keys = [c.rgb(), c.rgb(), c.rgb()];
        p.color_alphas = [c.f32(), c.f32(), c.f32()];
        p.color_times = [c.f32(), c.f32(), c.f32()];
        p.speed_along_normal_variation = c.f32();
        p.rotation = c.f32();
        p.rotation_variation = c.f32();
        p.rotation_speed = c.f32();
        p.rotation_speed_variation = c.f32();
        let addon_models = c.form();
        let holes_times = [c.f32(), c.f32()];
        let holes_values = [c.f32(), c.f32()];
        let edge_width = c.f32();
        let holes_edge_color = c.rgb();
        let explosion_wind_speed = c.f32();
        p.texture_count = [c.u32(), c.u32()];
        let (addon_fade_in, addon_fade_out) = (c.f32(), c.f32());
        let (addon_scale_start, addon_scale_end) = (c.f32(), c.f32());
        let (addon_scale_in, addon_scale_out) = (c.f32(), c.f32());
        let ambient_sound = c.form();
        let fill_colors = [fill_color, c.rgb(), c.rgb()];
        let fill_color_scales = [c.f32(), c.f32(), c.f32()];
        let fill_color_times = [c.f32(), c.f32(), c.f32()];
        let color_scale = c.f32();
        p.birth_offset = c.f32();
        p.birth_offset_variation = c.f32();
        for f in &mut p.animation {
            *f = c.u32();
        }
        let flags = c.u32();
        let fill_scale = [c.f32(), c.f32()];
        Ok(EffectShaderData {
            source_blend,
            blend_operation,
            z_test,
            dest_blend,
            fill_color,
            fill_colors,
            fill_color_scales,
            fill_color_times,
            fill_alpha,
            fill_fade_in: fill_alpha.fade_in,
            fill_full: fill_alpha.full,
            fill_fade_out: fill_alpha.fade_out,
            fill_persistent: fill_alpha.persistent_ratio,
            fill_pulse_amplitude: fill_alpha.pulse_amplitude,
            fill_pulse_frequency: fill_alpha.pulse_frequency,
            fill_scroll,
            fill_scale,
            edge_falloff,
            edge_color,
            edge_alpha,
            particle: p,
            addon_models,
            addon_fade_in,
            addon_fade_out,
            addon_scale_start,
            addon_scale_end,
            addon_scale_in,
            addon_scale_out,
            holes_times,
            holes_values,
            edge_width,
            holes_edge_color,
            explosion_wind_speed,
            ambient_sound,
            color_scale,
            flags,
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

/// `EXPL` `DATA` flags (xEdit `wbDefinitionsTES5`).
pub mod expl_flags {
    pub const KNOCK_DOWN_ALWAYS: u32 = 0x4;
    pub const IGNORE_LOS: u32 = 0x10;
}

/// An explosion (`EXPL`): the model shown where a spell or projectile
/// goes off, and what it does there (CK wiki, "Explosion").
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Expl<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub model: Option<Cow<'a, str>>,
    /// `EITM`: what it puts on those it reaches.
    pub enchantment: FormRef,
    /// `MNAM`: the `IMAD` seen within `is_radius`.
    pub image_space: FormRef,
    /// `DATA`, the layout of xEdit `wbDefinitionsTES5`: the `LIGH`, two
    /// `SNDR`, the impact data set (`IPDS`), an object left behind, a
    /// projectile chained on, force, damage, radius (units), the image
    /// space radius, a vertical offset multiplier and the flags.
    pub light: FormRef,
    pub sounds: [FormRef; 2],
    pub impact_data: FormRef,
    pub placed: FormRef,
    pub spawn: FormRef,
    pub force: f32,
    pub damage: f32,
    pub radius: f32,
    pub is_radius: f32,
    pub vertical_offset: f32,
    pub flags: u32,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Expl<'a> {
    const SIGNATURE: [u8; 4] = *b"EXPL";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _loc: bool) -> Result<Self> {
        decode_with!(Expl, b"EXPL", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"MODL" => v.model = Some(text(d)).filter(|m| !m.is_empty()),
                b"EITM" => v.enchantment = Fields(Cursor::new(d)).form(),
                b"MNAM" => v.image_space = Fields(Cursor::new(d)).form(),
                b"DATA" => {
                    let mut c = Fields(Cursor::new(d));
                    v.light = c.form();
                    v.sounds = [c.form(), c.form()];
                    v.impact_data = c.form();
                    v.placed = c.form();
                    // Those of 48 bytes (form version 30) have none:
                    // the numbers follow the placed object.
                    if d.len() != 48 {
                        v.spawn = c.form();
                    }
                    v.force = c.f32();
                    v.damage = c.f32();
                    v.radius = c.f32();
                    v.is_radius = c.f32();
                    v.vertical_offset = c.f32();
                    v.flags = c.u32();
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// `DUAL` `DATA` flags (xEdit "Inherit Scale"): what takes the magic
/// effect's dual casting scale ([`crate::magic::MagicEffectData::dual_casting_scale`]).
pub mod dual_inherit {
    pub const HIT_ART: u32 = 0x1;
    pub const PROJECTILE: u32 = 0x2;
    pub const EXPLOSION: u32 = 0x4;
}

/// Dual cast data (`DUAL`): what a spell shows when it is cast with both
/// hands at once, instead of what its magic effect names. A null form
/// leaves the effect's own.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Dual<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    /// `DATA`: the `PROJ`, the `EXPL`, the `EFSH`, the hit `ARTO`, the
    /// `IPDS` and the [`dual_inherit`] flags (xEdit `wbDefinitionsTES5`;
    /// the flag of the projectile checked against Frost Storm's).
    pub projectile: FormRef,
    pub explosion: FormRef,
    pub effect_shader: FormRef,
    pub hit_art: FormRef,
    pub impact_data: FormRef,
    pub inherit_scale: u32,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Dual<'a> {
    const SIGNATURE: [u8; 4] = *b"DUAL";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _loc: bool) -> Result<Self> {
        decode_with!(Dual, b"DUAL", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                // The object bounds.
                b"OBND" => {}
                b"DATA" => {
                    if d.len() != 24 {
                        return Err(ErrorKind::BadSize {
                            allowed: &[24],
                            actual: d.len(),
                        });
                    }
                    let mut c = Fields(Cursor::new(d));
                    v.projectile = c.form();
                    v.explosion = c.form();
                    v.effect_shader = c.form();
                    v.hit_art = c.form();
                    v.impact_data = c.form();
                    v.inherit_scale = c.u32();
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// An addon node (`ADDN`): the model played at the `BSValueNode`s
/// (`AddOnNode##`) of other models whose value is its node index
/// (torch and candle flames, spell impacts).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Addn<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub model: Option<Cow<'a, str>>,
    /// `DATA`: the node index.
    pub node_index: Option<i32>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Addn<'a> {
    const SIGNATURE: [u8; 4] = *b"ADDN";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _loc: bool) -> Result<Self> {
        decode_with!(Addn, b"ADDN", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"MODL" => v.model = Some(text(d)).filter(|m| !m.is_empty()),
                b"DATA" => v.node_index = Some(Fields(Cursor::new(d)).u32() as i32),
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

/// Models a `DEBR` keeps at most (hostile data).
pub const MAX_DEBRIS_MODELS: usize = 64;

/// One model of a `DEBR` (`DATA`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DebrisModel<'a> {
    /// Share of the debris (0 to 100) that uses it.
    pub percentage: u8,
    pub model: Cow<'a, str>,
    /// Bit 0: the model has collision data.
    pub flags: u8,
}

/// A debris record (`DEBR`): the models an effect shader's addon models
/// (`EFSH` `DATA`) name. Layout of `DATA` after xEdit: percentage (u8),
/// model path (NUL ended), flags (u8); one `DATA` per model.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Debr<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub models: Vec<DebrisModel<'a>>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

impl<'a> RecordView<'a> for Debr<'a> {
    const SIGNATURE: [u8; 4] = *b"DEBR";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, _loc: bool) -> Result<Self> {
        decode_with!(Debr, b"DEBR", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                // The texture hashes of each model.
                b"MODT" => {}
                b"DATA" => {
                    if d.len() < 2 {
                        return Err(ErrorKind::Truncated {
                            offset: 0,
                            needed: 2,
                            available: d.len(),
                        });
                    }
                    let rest = &d[1..];
                    let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
                    let model = text(&rest[..end]);
                    let flags = rest.get(end + 1).copied().unwrap_or(0);
                    if v.models.len() < MAX_DEBRIS_MODELS && !model.is_empty() {
                        v.models.push(DebrisModel {
                            percentage: d[0],
                            model,
                            flags,
                        });
                    }
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
    }
}

//! Shader and render properties (Skyrim layout, BS stream < 130).

use super::Ctx;
use super::object::ObjectNet;
use crate::error::Result;
use crate::math::Vec3;
use crate::reader::{Reader, Ref};

/// Fields that only exist for particular `BSLightingShaderProperty` shader types.
#[derive(Debug, Clone, PartialEq)]
pub enum ShaderTypeData {
    None,
    /// Type 1.
    EnvironmentMap {
        scale: f32,
    },
    /// Type 5.
    SkinTint {
        color: Vec3,
    },
    /// Type 6.
    HairTint {
        color: Vec3,
    },
    /// Type 7.
    ParallaxOcclusion {
        max_passes: f32,
        scale: f32,
    },
    /// Type 11.
    MultiLayerParallax {
        inner_layer_thickness: f32,
        refraction_scale: f32,
        inner_layer_texture_scale: [f32; 2],
        envmap_strength: f32,
    },
    /// Type 14.
    SparkleSnow {
        parameters: [f32; 4],
    },
    /// Type 16.
    EyeEnvmap {
        cubemap_scale: f32,
        left_reflection_center: Vec3,
        right_reflection_center: Vec3,
    },
}

/// The standard lit material of Skyrim meshes.
#[derive(Debug, Clone, PartialEq)]
pub struct BSLightingShaderProperty {
    /// `BSLightingShaderType` (0 default, 1 envmap, 5 skin tint, ...).
    pub shader_type: u32,
    pub net: ObjectNet,
    pub shader_flags1: u32,
    pub shader_flags2: u32,
    pub uv_offset: [f32; 2],
    pub uv_scale: [f32; 2],
    pub texture_set: Ref,
    pub emissive_color: Vec3,
    pub emissive_multiple: f32,
    pub texture_clamp_mode: u32,
    pub alpha: f32,
    pub refraction_strength: f32,
    pub glossiness: f32,
    pub specular_color: Vec3,
    pub specular_strength: f32,
    pub lighting_effect1: f32,
    pub lighting_effect2: f32,
    pub type_data: ShaderTypeData,
}

/// Unlit / effect material (glow, fire, UI-like surfaces).
#[derive(Debug, Clone, PartialEq)]
pub struct BSEffectShaderProperty {
    pub net: ObjectNet,
    pub shader_flags1: u32,
    pub shader_flags2: u32,
    pub uv_offset: [f32; 2],
    pub uv_scale: [f32; 2],
    pub source_texture: String,
    pub texture_clamp_mode: u8,
    pub lighting_influence: u8,
    pub env_map_min_lod: u8,
    pub falloff_start_angle: f32,
    pub falloff_stop_angle: f32,
    pub falloff_start_opacity: f32,
    pub falloff_stop_opacity: f32,
    pub emissive_color: [f32; 4],
    pub emissive_multiple: f32,
    pub soft_falloff_depth: f32,
    pub greyscale_texture: String,
}

/// `BSSkyShaderProperty`: sky dome, clouds, stars and the like.
#[derive(Debug, Clone, PartialEq)]
pub struct BSSkyShaderProperty {
    pub net: ObjectNet,
    pub shader_flags1: u32,
    pub shader_flags2: u32,
    pub uv_offset: [f32; 2],
    pub uv_scale: [f32; 2],
    pub source_texture: String,
    /// 0 texture, 1 sun glare, 2 atmosphere, 3 clouds, 4 sky quad, 5 stars,
    /// 6 moon/stars mask (nif.xml `SkyObjectType`).
    pub sky_object_type: u32,
}

/// `BSWaterShaderProperty`: water surface; the water parameters live in the
/// `WATR` record.
#[derive(Debug, Clone, PartialEq)]
pub struct BSWaterShaderProperty {
    pub net: ObjectNet,
    pub shader_flags1: u32,
    pub shader_flags2: u32,
    pub uv_offset: [f32; 2],
    pub uv_scale: [f32; 2],
    /// `SkyrimWaterShaderFlags` (bit 0 displacement, 1 LOD, 2 depth, 3 actor
    /// in water, 4 actor in water is moving, 5 underwater, 6 reflections,
    /// 7 refractions).
    pub water_flags: u8,
    pub water_direction: u8,
    pub unknown: u16,
}

/// Texture paths, indexed by slot (diffuse, normal, glow, ...).
#[derive(Debug, Clone, PartialEq)]
pub struct BSShaderTextureSet {
    pub textures: Vec<String>,
}

/// Alpha blending / testing state.
#[derive(Debug, Clone, PartialEq)]
pub struct NiAlphaProperty {
    pub net: ObjectNet,
    pub flags: u16,
    pub threshold: u8,
}

impl NiAlphaProperty {
    /// Alpha blending enabled (bit 0).
    pub fn blend(&self) -> bool {
        self.flags & 1 != 0
    }
    /// Alpha testing enabled (bit 9).
    pub fn test(&self) -> bool {
        self.flags & 0x200 != 0
    }
}

pub(crate) fn parse_lighting(r: &mut Reader, ctx: &Ctx) -> Result<BSLightingShaderProperty> {
    // In Skyrim streams the shader type precedes the NiObjectNET fields.
    let shader_type = r.u32("shader type")?;
    let net = ObjectNet::parse(r, ctx)?;
    let shader_flags1 = r.u32("shader flags 1")?;
    let shader_flags2 = r.u32("shader flags 2")?;
    let uv_offset = r.vec2("uv offset")?;
    let uv_scale = r.vec2("uv scale")?;
    let texture_set = r.block_ref("texture set")?;
    let emissive_color = r.vec3("emissive color")?;
    let emissive_multiple = r.f32("emissive multiple")?;
    let texture_clamp_mode = r.u32("texture clamp mode")?;
    let alpha = r.f32("alpha")?;
    let refraction_strength = r.f32("refraction strength")?;
    let glossiness = r.f32("glossiness")?;
    let specular_color = r.vec3("specular color")?;
    let specular_strength = r.f32("specular strength")?;
    let lighting_effect1 = r.f32("lighting effect 1")?;
    let lighting_effect2 = r.f32("lighting effect 2")?;
    let type_data = match shader_type {
        1 => ShaderTypeData::EnvironmentMap {
            scale: r.f32("environment map scale")?,
        },
        5 => ShaderTypeData::SkinTint {
            color: r.vec3("skin tint color")?,
        },
        6 => ShaderTypeData::HairTint {
            color: r.vec3("hair tint color")?,
        },
        7 => ShaderTypeData::ParallaxOcclusion {
            max_passes: r.f32("max passes")?,
            scale: r.f32("parallax scale")?,
        },
        11 => ShaderTypeData::MultiLayerParallax {
            inner_layer_thickness: r.f32("inner layer thickness")?,
            refraction_scale: r.f32("refraction scale")?,
            inner_layer_texture_scale: r.vec2("inner layer texture scale")?,
            envmap_strength: r.f32("envmap strength")?,
        },
        14 => ShaderTypeData::SparkleSnow {
            parameters: r.vec4("sparkle parameters")?,
        },
        16 => ShaderTypeData::EyeEnvmap {
            cubemap_scale: r.f32("eye cubemap scale")?,
            left_reflection_center: r.vec3("left eye reflection center")?,
            right_reflection_center: r.vec3("right eye reflection center")?,
        },
        _ => ShaderTypeData::None,
    };
    Ok(BSLightingShaderProperty {
        shader_type,
        net,
        shader_flags1,
        shader_flags2,
        uv_offset,
        uv_scale,
        texture_set,
        emissive_color,
        emissive_multiple,
        texture_clamp_mode,
        alpha,
        refraction_strength,
        glossiness,
        specular_color,
        specular_strength,
        lighting_effect1,
        lighting_effect2,
        type_data,
    })
}

pub(crate) fn parse_effect(r: &mut Reader, ctx: &Ctx) -> Result<BSEffectShaderProperty> {
    let net = ObjectNet::parse(r, ctx)?;
    let shader_flags1 = r.u32("shader flags 1")?;
    let shader_flags2 = r.u32("shader flags 2")?;
    let uv_offset = r.vec2("uv offset")?;
    let uv_scale = r.vec2("uv scale")?;
    let source_texture = r.sized_string("source texture")?;
    let texture_clamp_mode = r.u8("texture clamp mode")?;
    let lighting_influence = r.u8("lighting influence")?;
    let env_map_min_lod = r.u8("env map min lod")?;
    r.u8("unused")?;
    Ok(BSEffectShaderProperty {
        net,
        shader_flags1,
        shader_flags2,
        uv_offset,
        uv_scale,
        source_texture,
        texture_clamp_mode,
        lighting_influence,
        env_map_min_lod,
        falloff_start_angle: r.f32("falloff start angle")?,
        falloff_stop_angle: r.f32("falloff stop angle")?,
        falloff_start_opacity: r.f32("falloff start opacity")?,
        falloff_stop_opacity: r.f32("falloff stop opacity")?,
        emissive_color: r.vec4("emissive color")?,
        emissive_multiple: r.f32("emissive multiple")?,
        soft_falloff_depth: r.f32("soft falloff depth")?,
        greyscale_texture: r.sized_string("greyscale texture")?,
    })
}

pub(crate) fn parse_texture_set(r: &mut Reader) -> Result<BSShaderTextureSet> {
    let n = r.u32("num textures")?;
    let n = r.count(n, 4, "textures")?;
    Ok(BSShaderTextureSet {
        textures: (0..n)
            .map(|_| r.sized_string("texture"))
            .collect::<Result<_>>()?,
    })
}

pub(crate) fn parse_alpha(r: &mut Reader, ctx: &Ctx) -> Result<NiAlphaProperty> {
    Ok(NiAlphaProperty {
        net: ObjectNet::parse(r, ctx)?,
        flags: r.u16("alpha flags")?,
        threshold: r.u8("alpha threshold")?,
    })
}

pub(crate) fn parse_sky(r: &mut Reader, ctx: &Ctx) -> Result<BSSkyShaderProperty> {
    Ok(BSSkyShaderProperty {
        net: ObjectNet::parse(r, ctx)?,
        shader_flags1: r.u32("shader flags 1")?,
        shader_flags2: r.u32("shader flags 2")?,
        uv_offset: r.vec2("uv offset")?,
        uv_scale: r.vec2("uv scale")?,
        source_texture: r.sized_string("source texture")?,
        sky_object_type: r.u32("sky object type")?,
    })
}

pub(crate) fn parse_water(r: &mut Reader, ctx: &Ctx) -> Result<BSWaterShaderProperty> {
    Ok(BSWaterShaderProperty {
        net: ObjectNet::parse(r, ctx)?,
        shader_flags1: r.u32("shader flags 1")?,
        shader_flags2: r.u32("shader flags 2")?,
        uv_offset: r.vec2("uv offset")?,
        uv_scale: r.vec2("uv scale")?,
        water_flags: r.u8("water flags")?,
        water_direction: r.u8("water direction")?,
        unknown: r.u16("water unknown")?,
    })
}

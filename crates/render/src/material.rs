//! `BSLightingShaderProperty` / `BSEffectShaderProperty` + texture set +
//! `NiAlphaProperty` → a renderer [`Material`].
//!
//! Flag bits, texture slots and the `NiAlphaProperty` bitfield follow the
//! public niftools `nif.xml` (`SkyrimShaderPropertyFlags1/2`, `AlphaFlags`,
//! `AlphaFunction`, `TestFunction`, `BSShaderTextureSet`).

use bytemuck::{Pod, Zeroable};
use sky_nif::{
    BSEffectShaderProperty, BSLightingShaderProperty, BSShaderTextureSet, Mesh, NiAlphaProperty,
    Nif, ShaderTypeData,
};
use sky_vfs::normalize_path;

/// `SkyrimShaderPropertyFlags1` bits used by the renderer.
pub mod slsf1 {
    pub const SPECULAR: u32 = 1 << 0;
    pub const VERTEX_ALPHA: u32 = 1 << 3;
    pub const ENVIRONMENT_MAPPING: u32 = 1 << 7;
    pub const CAST_SHADOWS: u32 = 1 << 9;
    pub const PARALLAX: u32 = 1 << 11;
    pub const MODEL_SPACE_NORMALS: u32 = 1 << 12;
    /// Screen-space refraction (heat shimmer, glass): needs a distortion
    /// pass; the "diffuse" is a normal map, never a colour.
    pub const REFRACTION: u32 = 1 << 15;
    pub const FIRE_REFRACTION: u32 = 1 << 16;
    pub const OWN_EMIT: u32 = 1 << 22;
    pub const DECAL: u32 = 1 << 26;
    pub const DYNAMIC_DECAL: u32 = 1 << 27;
    /// The emissive colour comes from the placing reference's emittance
    /// (`XEMI`: a light, or a region's weather by time of day).
    pub const EXTERNAL_EMITTANCE: u32 = 1 << 29;
    pub const ZBUFFER_TEST: u32 = 1 << 31;
}

/// `SkyrimShaderPropertyFlags2` bits used by the renderer.
pub mod slsf2 {
    pub const ZBUFFER_WRITE: u32 = 1 << 0;
    pub const DOUBLE_SIDED: u32 = 1 << 4;
    pub const VERTEX_COLORS: u32 = 1 << 5;
    pub const GLOW_MAP: u32 = 1 << 6;
    pub const BACK_LIGHTING: u32 = 1 << 27;
    pub const TREE_ANIM: u32 = 1 << 29;
}

/// `AlphaFunction` (blend factor) from `nif.xml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlendFactor {
    One,
    Zero,
    SrcColor,
    OneMinusSrcColor,
    DstColor,
    OneMinusDstColor,
    SrcAlpha,
    OneMinusSrcAlpha,
    DstAlpha,
    OneMinusDstAlpha,
    SrcAlphaSaturated,
}

impl BlendFactor {
    /// Decodes a 4-bit `AlphaFunction`; values past 10 fall back to `One`.
    pub fn from_nif(v: u16) -> BlendFactor {
        use BlendFactor::*;
        match v {
            1 => Zero,
            2 => SrcColor,
            3 => OneMinusSrcColor,
            4 => DstColor,
            5 => OneMinusDstColor,
            6 => SrcAlpha,
            7 => OneMinusSrcAlpha,
            8 => DstAlpha,
            9 => OneMinusDstAlpha,
            10 => SrcAlphaSaturated,
            _ => One,
        }
    }

    pub fn to_wgpu(self) -> wgpu::BlendFactor {
        use wgpu::BlendFactor as W;
        match self {
            BlendFactor::One => W::One,
            BlendFactor::Zero => W::Zero,
            BlendFactor::SrcColor => W::Src,
            BlendFactor::OneMinusSrcColor => W::OneMinusSrc,
            BlendFactor::DstColor => W::Dst,
            BlendFactor::OneMinusDstColor => W::OneMinusDst,
            BlendFactor::SrcAlpha => W::SrcAlpha,
            BlendFactor::OneMinusSrcAlpha => W::OneMinusSrcAlpha,
            BlendFactor::DstAlpha => W::DstAlpha,
            BlendFactor::OneMinusDstAlpha => W::OneMinusDstAlpha,
            BlendFactor::SrcAlphaSaturated => W::SrcAlphaSaturated,
        }
    }
}

/// `TestFunction`: the fragment passes when `alpha FUNC threshold`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlphaCompare {
    Always = 0,
    Less = 1,
    Equal = 2,
    LessEqual = 3,
    Greater = 4,
    NotEqual = 5,
    GreaterEqual = 6,
    Never = 7,
}

impl AlphaCompare {
    pub fn from_nif(v: u16) -> AlphaCompare {
        use AlphaCompare::*;
        match v & 7 {
            1 => Less,
            2 => Equal,
            3 => LessEqual,
            4 => Greater,
            5 => NotEqual,
            6 => GreaterEqual,
            7 => Never,
            _ => Always,
        }
    }

    /// Reference semantics of the comparison, as the shader evaluates it.
    pub fn passes(self, alpha: f32, threshold: f32) -> bool {
        use AlphaCompare::*;
        match self {
            Always => true,
            Less => alpha < threshold,
            Equal => alpha == threshold,
            LessEqual => alpha <= threshold,
            Greater => alpha > threshold,
            NotEqual => alpha != threshold,
            GreaterEqual => alpha >= threshold,
            Never => false,
        }
    }
}

/// Alpha test: discard fragments failing `alpha FUNC threshold`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AlphaTest {
    pub func: AlphaCompare,
    /// `0.0..=1.0` (the NIF byte divided by 255).
    pub threshold: f32,
}

/// Alpha blending with the NIF's source/destination factors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AlphaBlend {
    pub src: BlendFactor,
    pub dst: BlendFactor,
}

impl AlphaBlend {
    /// The result is a product with what is behind: lowering the alpha
    /// does not make the surface vanish (its colour has to go to the
    /// pair's neutral one, white for Zero/SrcColor).
    pub fn multiplies(self) -> bool {
        use BlendFactor::*;
        matches!(self.src, DstColor | OneMinusDstColor) || self.dst == SrcColor
    }
}

/// Decoded `NiAlphaProperty` flags.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AlphaState {
    pub blend: Option<AlphaBlend>,
    pub test: Option<AlphaTest>,
    /// "No Sorter": blended geometry drawn in submission order.
    pub no_sort: bool,
}

impl AlphaState {
    pub fn from_nif(a: &NiAlphaProperty) -> AlphaState {
        let f = a.flags;
        AlphaState {
            blend: (f & 0x0001 != 0).then(|| AlphaBlend {
                src: BlendFactor::from_nif((f >> 1) & 0xF),
                dst: BlendFactor::from_nif((f >> 5) & 0xF),
            }),
            test: (f & 0x0200 != 0).then(|| AlphaTest {
                func: AlphaCompare::from_nif((f >> 10) & 7),
                threshold: f32::from(a.threshold) / 255.0,
            }),
            no_sort: f & 0x2000 != 0,
        }
    }
}

/// Texture paths by role, normalised (`textures/...`, lowercase, `/`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextureSlots {
    pub diffuse: Option<String>,
    /// Tangent-space (or model-space) normal, gloss in alpha.
    pub normal: Option<String>,
    /// Glow / skin tint / hair / rim mask (slot 2).
    pub glow: Option<String>,
    pub height: Option<String>,
    pub envmap: Option<String>,
    pub env_mask: Option<String>,
    /// Multilayer parallax inner layer / subsurface (slot 6).
    pub inner: Option<String>,
    /// Back lighting map (slot 7).
    pub backlight: Option<String>,
}

impl TextureSlots {
    /// Replaces slot `i` (0..=7); other indices are ignored.
    pub fn set_slot(&mut self, i: u8, path: String) {
        let slot = match i {
            0 => &mut self.diffuse,
            1 => &mut self.normal,
            2 => &mut self.glow,
            3 => &mut self.height,
            4 => &mut self.envmap,
            5 => &mut self.env_mask,
            6 => &mut self.inner,
            7 => &mut self.backlight,
            _ => return,
        };
        *slot = Some(path);
    }
}

impl TextureSlots {
    pub fn from_set(set: &BSShaderTextureSet) -> TextureSlots {
        let at = |i: usize| set.textures.get(i).and_then(|s| texture_path(s));
        TextureSlots {
            diffuse: at(0),
            normal: at(1),
            glow: at(2),
            height: at(3),
            envmap: at(4),
            env_mask: at(5),
            inner: at(6),
            backlight: at(7),
        }
    }

    /// Every referenced texture path.
    pub fn iter(&self) -> impl Iterator<Item = &str> {
        [
            &self.diffuse,
            &self.normal,
            &self.glow,
            &self.height,
            &self.envmap,
            &self.env_mask,
            &self.inner,
            &self.backlight,
        ]
        .into_iter()
        .filter_map(|s| s.as_deref())
    }
}

/// Normalises a texture reference to a VFS key under `textures/`;
/// `None` for an empty slot. Some vanilla meshes store absolute build
/// paths (`skyrimhd\build\pc\data\textures\plants\...`); those are
/// cut at their `data\textures\` folder (case-insensitive, either
/// separator). Other relative paths, even ones with a `textures` folder
/// inside (`clutter/textures/x.dds`), are kept under `textures/`.
/// Strings with control characters are not paths: `None`.
pub fn texture_path(s: &str) -> Option<String> {
    // Some vanilla meshes carry garbage ("\x08ERR"): C0 controls only; C1
    // code points are legitimate cp1252 text (0x92 is a right quote).
    if s.chars().any(|c| c < ' ') {
        return None;
    }
    let p = normalize_path(s.trim());
    if p.is_empty() {
        None
    } else if p.starts_with("textures/") {
        Some(p)
    } else if let Some(i) = p
        .find("data/textures/")
        .filter(|&i| i == 0 || p[..i].ends_with('/'))
    {
        Some(p[i + "data/".len()..].to_owned())
    } else {
        Some(format!("textures/{p}"))
    }
}

/// Lit (`BSLightingShaderProperty`) or unlit effect surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Shading {
    #[default]
    Lit,
    Effect,
    /// `BSWaterShaderProperty`: drawn by the water pass.
    Water,
}

/// Everything the renderer needs to draw one shape's surface.
#[derive(Debug, Clone, PartialEq)]
pub struct Material {
    pub shading: Shading,
    /// `BSLightingShaderType` (0 default, 1 envmap, ...); 0 for effects.
    pub shader_type: u32,
    pub textures: TextureSlots,
    pub uv_offset: [f32; 2],
    pub uv_scale: [f32; 2],
    /// Address modes (u, v) from `TexClampMode`.
    pub clamp: [wgpu::AddressMode; 2],
    pub vertex_colors: bool,
    /// Vertex alpha multiplies opacity (`Vertex_Alpha`, unless the shape
    /// is a tree, whose vertex alpha holds wind weights).
    pub vertex_alpha: bool,
    /// `Tree_Anim`: wind-animated tree geometry.
    pub tree_anim: bool,
    pub two_sided: bool,
    pub model_space_normals: bool,
    pub specular: bool,
    pub glow_map: bool,
    pub own_emit: bool,
    /// `External_Emittance`: the emissive colour is multiplied by the
    /// placing reference's emittance colour (see [`crate::Instance`]).
    pub external_emittance: bool,
    pub decal: bool,
    /// `Cast_Shadows`.
    pub casts_shadows: bool,
    /// `Refraction` / `Fire_Refraction`: a distortion surface (heat shimmer
    /// over fires), not drawn as colour.
    pub refraction: bool,
    pub z_test: bool,
    pub z_write: bool,
    pub alpha: AlphaState,
    /// Material opacity multiplier.
    pub opacity: f32,
    /// An opaque surface blended only to fade it: its texture and vertex
    /// alpha are no opacity, so the material's opacity alone is written.
    pub cover: bool,
    pub emissive_color: [f32; 3],
    pub emissive_multiple: f32,
    pub glossiness: f32,
    pub specular_color: [f32; 3],
    pub specular_strength: f32,
    /// Environment map strength: the `EnvironmentMap` type's scale, or
    /// the `EyeEnvmap` type's cube map scale.
    pub envmap_scale: f32,
    /// `ParallaxOcc` type data: maximum passes and height scale.
    pub parallax_occlusion: Option<[f32; 2]>,
    /// The file's `SkyrimShaderPropertyFlags1` and `2`, as read (the
    /// decoded booleans above are what the renderer uses).
    pub shader_flags: [u32; 2],
    /// Hair tint (`BSLightingShaderProperty` type 6 colour) multiplying
    /// the diffuse colour; unverified beyond a plain multiply.
    pub tint: Option<[f32; 3]>,
    /// Effect shaders: the view-angle falloff of the opacity
    /// (`Use_Falloff`).
    pub falloff: Option<crate::effect::Falloff>,
    /// Effect shaders: the greyscale palette (`greyscale texture`) and
    /// whether it gives the colour and the alpha.
    pub palette: Option<String>,
    pub palette_color: bool,
    pub palette_alpha: bool,
    /// An effect shader drawn over an actor (`EFSH` membrane).
    pub membrane: Option<Membrane>,
    /// Soft effects (`Soft_Effect`, `BSEffectShaderProperty`'s "Soft
    /// Falloff Depth"): the distance, in units, over which a particle
    /// fades out as it nears the geometry behind it. 0 for a hard edge.
    /// Applied to particles ([`crate::Renderer`]'s soft pass).
    pub soft_depth: f32,
}

/// The per-frame state of a membrane shader drawn over an actor: the
/// fill texture's colour and alpha, the edge (rim) colour, alpha and
/// falloff, and the holes threshold. The textures are the material's
/// diffuse (fill), palette and height (holes) slots.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Membrane {
    pub fill_color: [f32; 3],
    pub fill_alpha: f32,
    pub edge_color: [f32; 3],
    pub edge_alpha: f32,
    /// Exponent of `1 - |n·v|` for the rim.
    pub edge_falloff: f32,
    /// Texels of the holes texture under this are cut (0: none).
    pub holes: f32,
    /// The rim is brightest face on instead of edge on.
    pub edge_inverse: bool,
}

impl Default for Material {
    /// Plain lit, opaque, depth-tested white surface.
    fn default() -> Self {
        Material {
            shading: Shading::Lit,
            shader_type: 0,
            textures: TextureSlots::default(),
            uv_offset: [0.0, 0.0],
            uv_scale: [1.0, 1.0],
            clamp: [wgpu::AddressMode::Repeat; 2],
            vertex_colors: false,
            vertex_alpha: false,
            tree_anim: false,
            two_sided: false,
            model_space_normals: false,
            specular: false,
            glow_map: false,
            own_emit: false,
            external_emittance: false,
            decal: false,
            casts_shadows: true,
            refraction: false,
            z_test: true,
            z_write: true,
            alpha: AlphaState::default(),
            opacity: 1.0,
            cover: false,
            emissive_color: [0.0; 3],
            emissive_multiple: 0.0,
            glossiness: 1.0,
            specular_color: [1.0; 3],
            specular_strength: 0.0,
            envmap_scale: 0.0,
            parallax_occlusion: None,
            shader_flags: [0, 0],
            tint: None,
            falloff: None,
            palette: None,
            palette_color: false,
            palette_alpha: false,
            membrane: None,
            soft_depth: 0.0,
        }
    }
}

/// The soft falloff of an effect shader: its "Soft Falloff Depth" when
/// the `Soft_Effect` flag is set (nif.xml `SkyrimShaderPropertyFlags1`
/// bit 30, `BSEffectShaderProperty`), else 0 (a hard edge). A depth that
/// is not a positive number is none.
pub fn soft_depth(flags1: u32, depth: f32) -> f32 {
    if flags1 & crate::effect::effect_flags::SOFT_EFFECT != 0 && depth.is_finite() && depth > 0.0 {
        depth
    } else {
        0.0
    }
}

fn clamp_modes(mode: u32) -> [wgpu::AddressMode; 2] {
    use wgpu::AddressMode::{ClampToEdge as C, Repeat as R};
    match mode & 3 {
        0 => [C, C],
        1 => [C, R],
        2 => [R, C],
        _ => [R, R],
    }
}

impl Material {
    fn apply_flags(&mut self, f1: u32, f2: u32) {
        self.shader_flags = [f1, f2];
        self.tree_anim = f2 & slsf2::TREE_ANIM != 0;
        self.vertex_alpha = f1 & slsf1::VERTEX_ALPHA != 0 && !self.tree_anim;
        self.vertex_colors = f2 & slsf2::VERTEX_COLORS != 0;
        self.two_sided = f2 & slsf2::DOUBLE_SIDED != 0;
        self.model_space_normals = f1 & slsf1::MODEL_SPACE_NORMALS != 0;
        self.specular = f1 & slsf1::SPECULAR != 0;
        self.glow_map = f2 & slsf2::GLOW_MAP != 0;
        self.own_emit = f1 & slsf1::OWN_EMIT != 0;
        self.external_emittance = f1 & slsf1::EXTERNAL_EMITTANCE != 0;
        self.decal = f1 & (slsf1::DECAL | slsf1::DYNAMIC_DECAL) != 0;
        self.casts_shadows = f1 & slsf1::CAST_SHADOWS != 0;
        self.refraction = f1 & (slsf1::REFRACTION | slsf1::FIRE_REFRACTION) != 0;
        self.z_test = f1 & slsf1::ZBUFFER_TEST != 0;
        self.z_write = f2 & slsf2::ZBUFFER_WRITE != 0;
    }

    /// Translates a lit material. Missing parts fall back to defaults.
    pub fn from_lighting(
        shader: &BSLightingShaderProperty,
        set: Option<&BSShaderTextureSet>,
        alpha: Option<&NiAlphaProperty>,
    ) -> Material {
        let mut m = Material {
            shader_type: shader.shader_type,
            textures: set.map(TextureSlots::from_set).unwrap_or_default(),
            uv_offset: shader.uv_offset,
            uv_scale: shader.uv_scale,
            clamp: clamp_modes(shader.texture_clamp_mode),
            alpha: alpha.map(AlphaState::from_nif).unwrap_or_default(),
            opacity: shader.alpha,
            emissive_color: shader.emissive_color,
            emissive_multiple: shader.emissive_multiple,
            glossiness: shader.glossiness,
            specular_color: shader.specular_color,
            specular_strength: shader.specular_strength,
            envmap_scale: match shader.type_data {
                ShaderTypeData::EnvironmentMap { scale } => scale,
                ShaderTypeData::EyeEnvmap { cubemap_scale, .. } => cubemap_scale,
                _ => 0.0,
            },
            parallax_occlusion: match shader.type_data {
                ShaderTypeData::ParallaxOcclusion { max_passes, scale } => {
                    Some([max_passes, scale])
                }
                _ => None,
            },
            tint: match shader.type_data {
                ShaderTypeData::HairTint { color } => Some(color),
                _ => None,
            },
            ..Material::default()
        };
        m.apply_flags(shader.shader_flags1, shader.shader_flags2);
        m
    }

    /// Translates an unlit effect material (`source texture` as diffuse,
    /// RGBA emissive colour × multiple as the tint).
    pub fn from_effect(
        shader: &BSEffectShaderProperty,
        alpha: Option<&NiAlphaProperty>,
    ) -> Material {
        let [r, g, b, a] = shader.emissive_color;
        let mut m = Material {
            shading: Shading::Effect,
            textures: TextureSlots {
                diffuse: texture_path(&shader.source_texture),
                ..TextureSlots::default()
            },
            uv_offset: shader.uv_offset,
            uv_scale: shader.uv_scale,
            clamp: clamp_modes(u32::from(shader.texture_clamp_mode)),
            alpha: alpha.map(AlphaState::from_nif).unwrap_or_default(),
            opacity: a,
            emissive_color: [r, g, b],
            emissive_multiple: shader.emissive_multiple,
            palette: texture_path(&shader.greyscale_texture),
            ..Material::default()
        };
        m.apply_flags(shader.shader_flags1, shader.shader_flags2);
        use crate::effect::effect_flags as ef;
        let f1 = shader.shader_flags1;
        m.palette_color = m.palette.is_some() && f1 & ef::GREYSCALE_TO_PALETTE_COLOR != 0;
        m.palette_alpha = m.palette.is_some() && f1 & ef::GREYSCALE_TO_PALETTE_ALPHA != 0;
        if !m.palette_color && !m.palette_alpha {
            m.palette = None;
        }
        m.falloff =
            (f1 & ef::USE_FALLOFF != 0).then(|| crate::effect::Falloff::from_effect(shader));
        m.soft_depth = soft_depth(f1, shader.soft_falloff_depth);
        // Effect shaders have no specular or glow: the flags' bits mean
        // other things there.
        m.specular = false;
        m.glow_map = false;
        m.own_emit = false;
        m.model_space_normals = false;
        m
    }

    /// A membrane shader drawn over an actor's skin (an `EFSH`): the fill
    /// texture (`fill`, normalised path) and `palette`, `holes`, blended
    /// as `blend`, not writing depth. The caller moves its
    /// [`Membrane`] values and `uv_offset` (the fill's scroll) each frame.
    pub fn membrane(
        fill: Option<String>,
        palette: Option<String>,
        holes: Option<String>,
        blend: AlphaBlend,
        params: Membrane,
    ) -> Material {
        let palette_color = palette.is_some();
        Material {
            shading: Shading::Effect,
            textures: TextureSlots {
                diffuse: fill,
                height: holes,
                ..TextureSlots::default()
            },
            alpha: AlphaState {
                blend: Some(blend),
                test: None,
                no_sort: false,
            },
            z_write: false,
            palette,
            palette_color,
            membrane: Some(params),
            ..Material::default()
        }
    }

    /// A water-shader surface: the water pass supplies all shading.
    pub fn water() -> Material {
        Material {
            shading: Shading::Water,
            two_sided: true,
            z_write: false,
            ..Material::default()
        }
    }

    /// Material of a decoded shape, resolving its property references.
    pub fn for_mesh(nif: &Nif, mesh: &Mesh) -> Material {
        let alpha = nif.get_ref::<NiAlphaProperty>(mesh.alpha_property);
        if let Some(s) = nif.get_ref::<BSLightingShaderProperty>(mesh.shader_property) {
            let set = nif.get_ref::<BSShaderTextureSet>(s.texture_set);
            Material::from_lighting(s, set, alpha)
        } else if let Some(e) = nif.get_ref::<BSEffectShaderProperty>(mesh.shader_property) {
            Material::from_effect(e, alpha)
        } else {
            Material {
                alpha: alpha.map(AlphaState::from_nif).unwrap_or_default(),
                ..Material::default()
            }
        }
    }

    /// A refraction shape whose texture contributes no colour: no diffuse,
    /// a normal map or distortion tile (`..._n`, `normal`, `vaportile*`) or
    /// plain black. The original draws these as screen-space warping only,
    /// so without a distortion pass they must not draw. Refraction shapes
    /// with a real colour map are not pure distortion.
    pub fn is_pure_distortion(&self) -> bool {
        if !self.refraction {
            return false;
        }
        let Some(d) = self.textures.diffuse.as_deref() else {
            return true;
        };
        let stem = d.rsplit('/').next().unwrap_or(d);
        let stem = stem.strip_suffix(".dds").unwrap_or(stem);
        stem.ends_with("_n")
            || stem.ends_with("_nrm")
            || stem.contains("normal")
            || stem.starts_with("vaportile")
            || d == "textures/black.dds"
    }

    /// Drawn in the sorted transparent pass.
    pub fn is_blended(&self) -> bool {
        self.alpha.blend.is_some()
    }

    /// Fixed-function state that selects a render pipeline.
    pub fn pipeline_key(&self) -> PipelineKey {
        PipelineKey {
            blend: self.alpha.blend,
            two_sided: self.two_sided,
            depth_write: self.z_write,
            depth_test: self.z_test,
            decal: self.decal,
        }
    }

    /// Whether binding 3 carries a specular mask (see [`mask_texture`]).
    ///
    /// [`mask_texture`]: Self::mask_texture
    fn spec_map(&self) -> bool {
        !self.glow_map && self.model_space_normals
    }

    /// The texture bound next to diffuse and normal: the glow map when the
    /// shader uses one, else, for model-space normal maps (whose alpha
    /// holds no specular), the specular map in slot 7 (`_s.dds` on skin).
    /// Unverified: slot 7 as the model-space specular map follows NifSkope's
    /// slot naming; the mask is read from the red channel.
    ///
    /// A model-space material without a slot 7 texture has no specular
    /// source at all: its mask is 0 (the binding falls back to black;
    /// unverified, chosen because a full mask is visibly wrong). The
    /// vanilla female hands (`femalehands_*.nif`, gloss 80, strength 1) are
    /// such shapes; a full mask there drew the bright golden specks on
    /// fingertips and hands (#66, #70).
    pub fn mask_texture(&self) -> Option<&str> {
        if self.shading == Shading::Effect {
            self.palette.as_deref()
        } else if self.glow_map {
            self.textures.glow.as_deref()
        } else if self.spec_map() {
            self.textures.backlight.as_deref()
        } else {
            None
        }
    }

    /// The face tint map the face shader type (`BSLightingShaderProperty`
    /// type 4) takes from texture slot 6; the FaceGen heads' tint is baked
    /// per NPC.
    pub fn face_tint_texture(&self) -> Option<&str> {
        if self.shader_type == SHADER_FACE_TINT {
            self.textures.inner.as_deref()
        } else {
            None
        }
    }

    /// The face detail map of the face shader type (texture slot 3, from
    /// TXST `TX04`): vanilla ships `BlankDetailmap.dds`, a constant
    /// (66, 65, 66)/255, and age maps varying around it, so the shader
    /// scales the diffuse colour by `detail / blank` (neutral for the
    /// blank map).
    pub fn face_detail_texture(&self) -> Option<&str> {
        if self.shader_type == SHADER_FACE_TINT {
            self.textures.height.as_deref()
        } else {
            None
        }
    }

    /// The cube map and its mask when the surface reflects one: the
    /// `EnvironmentMap` (1) and `EyeEnvmap` (16) shader types, as the
    /// original picks the technique by shader type, with a texture in slot
    /// 4. The mask (slot 5) may be absent; the shader then masks by the
    /// normal map's alpha (the specular mask), as NifSkope does
    /// (unverified against the original).
    pub fn env_map(&self) -> Option<(&str, Option<&str>)> {
        let typed = matches!(self.shader_type, SHADER_ENVMAP | SHADER_EYE_ENVMAP);
        let cube = self.textures.envmap.as_deref().filter(|_| typed)?;
        (self.shading == Shading::Lit).then_some((cube, self.textures.env_mask.as_deref()))
    }

    /// How the surface's texture coordinates follow its height map (slot
    /// 3): the `Parallax` (3) and `ParallaxOcc` (7) shader types with a
    /// height map.
    pub fn parallax(&self) -> Option<Parallax> {
        if self.shading != Shading::Lit || self.textures.height.is_none() {
            return None;
        }
        match self.shader_type {
            SHADER_PARALLAX => Some(Parallax::Offset),
            SHADER_PARALLAX_OCC => {
                let [max_passes, scale] = self.parallax_occlusion.unwrap_or([0.0, 1.0]);
                Some(Parallax::Occlusion { max_passes, scale })
            }
            _ => None,
        }
    }

    /// The height map bound for [`parallax`](Self::parallax).
    pub fn height_texture(&self) -> Option<&str> {
        if self.membrane.is_some() {
            return self.textures.height.as_deref();
        }
        self.parallax().and(self.textures.height.as_deref())
    }

    /// Whether the actor's skin tone applies: skin tint shapes (type 5) and
    /// face shapes without a tint map of their own (type 4, head parts).
    fn takes_skin_tone(&self) -> bool {
        self.shader_type == SHADER_SKIN_TINT
            || (self.shader_type == SHADER_FACE_TINT && self.face_tint_texture().is_none())
    }

    /// Shader parameters; colours are converted for `space`.
    pub fn uniform(&self, space: crate::lights::ShadingSpace) -> MaterialUniform {
        let mut flags = 0u32;
        let mut set = |on: bool, bit: u32| {
            if on {
                flags |= bit;
            }
        };
        set(self.vertex_colors, material_flags::VERTEX_COLORS);
        set(self.vertex_alpha, material_flags::VERTEX_ALPHA);
        set(
            self.model_space_normals,
            material_flags::MODEL_SPACE_NORMALS,
        );
        set(self.specular, material_flags::SPECULAR);
        set(
            self.glow_map && self.textures.glow.is_some(),
            material_flags::GLOW_MAP,
        );
        set(self.own_emit, material_flags::OWN_EMIT);
        set(self.external_emittance, material_flags::EXTERNAL_EMITTANCE);
        set(self.shading == Shading::Effect, material_flags::UNLIT);
        set(self.textures.normal.is_some(), material_flags::NORMAL_MAP);
        set(self.two_sided, material_flags::TWO_SIDED);
        set(
            self.alpha.blend.is_some_and(|b| b.dst == BlendFactor::One),
            material_flags::FOG_TO_BLACK,
        );
        set(
            self.alpha.blend.is_some_and(|b| b.multiplies()),
            material_flags::MODULATE,
        );
        set(self.tint.is_some(), material_flags::TINT);
        set(self.spec_map(), material_flags::SPEC_MAP);
        set(
            self.face_tint_texture().is_some(),
            material_flags::FACE_TINT,
        );
        set(self.takes_skin_tone(), material_flags::SKIN_TINT);
        set(
            self.face_detail_texture().is_some(),
            material_flags::FACE_DETAIL,
        );
        set(self.is_blended(), material_flags::BLENDED);
        set(self.cover, material_flags::COVER);
        set(self.decal, material_flags::DECAL);
        set(self.palette_color, material_flags::PALETTE_COLOR);
        set(self.palette_alpha, material_flags::PALETTE_ALPHA);
        set(self.falloff.is_some(), material_flags::FALLOFF);
        set(self.membrane.is_some(), material_flags::MEMBRANE);
        set(
            self.membrane.is_some_and(|m| m.edge_inverse),
            material_flags::EDGE_INVERSE,
        );
        set(
            self.membrane.is_some() && self.textures.height.is_some(),
            material_flags::HOLES,
        );
        let env = self.env_map();
        set(env.is_some(), material_flags::ENV_MAP);
        set(
            env.is_some_and(|(_, mask)| mask.is_some()),
            material_flags::ENV_MASK,
        );
        let parallax = self.parallax();
        set(parallax.is_some(), material_flags::PARALLAX);
        let (passes, height_scale) = match parallax {
            Some(Parallax::Occlusion { max_passes, scale }) => {
                set(true, material_flags::PARALLAX_OCCLUSION);
                (max_passes, scale)
            }
            _ => (0.0, 1.0),
        };
        let (func, threshold) = match self.alpha.test {
            Some(t) => (t.func as u32, t.threshold),
            None => (AlphaCompare::Always as u32, 0.0),
        };
        // NIF colours are gamma-encoded: kept as-is for gamma shading.
        let lin = |c: [f32; 3]| space.color(glam::Vec3::from(c)).to_array();
        let [er, eg, eb] = lin(self.emissive_color);
        let [sr, sg, sb] = lin(self.specular_color);
        let falloff = self.falloff.map_or([1.0, 1.0, 1.0, 1.0], |f| f.as_array());
        let (fill, edge) = match self.membrane {
            Some(m) => {
                let [r, g, b] = lin(m.fill_color);
                let [er, eg, eb] = lin(m.edge_color);
                ([r, g, b, m.fill_alpha], [er, eg, eb, m.edge_alpha])
            }
            None => ([0.0; 4], [0.0; 4]),
        };
        let membrane = self
            .membrane
            .map_or([0.0; 4], |m| [m.edge_falloff, m.holes, 0.0, 0.0]);
        let tint = self.tint.map_or(0, |c| {
            let b = lin(c).map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8);
            u32::from_le_bytes([b[0], b[1], b[2], 255])
        });
        MaterialUniform {
            uv: [
                self.uv_offset[0],
                self.uv_offset[1],
                self.uv_scale[0],
                self.uv_scale[1],
            ],
            emissive: [er, eg, eb, self.emissive_multiple],
            specular: [sr, sg, sb, self.specular_strength],
            params: [self.glossiness, self.opacity, threshold, self.envmap_scale],
            flags: [flags, func, tint, 0],
            parallax: [
                height_scale,
                passes,
                self.soft_depth.max(0.0),
                // Additive blends read the colour, not the alpha: the soft
                // fade scales the colour too.
                f32::from(
                    self.alpha
                        .blend
                        .is_some_and(|b| b.src != BlendFactor::SrcAlpha),
                ),
            ],
            falloff,
            fill,
            edge,
            membrane,
        }
    }
}

/// Bits of [`MaterialUniform::flags`]`[0]`, mirrored in `shader.wgsl`.
pub mod material_flags {
    pub const VERTEX_COLORS: u32 = 1;
    pub const VERTEX_ALPHA: u32 = 2;
    pub const MODEL_SPACE_NORMALS: u32 = 4;
    pub const SPECULAR: u32 = 8;
    pub const GLOW_MAP: u32 = 16;
    pub const OWN_EMIT: u32 = 32;
    pub const UNLIT: u32 = 64;
    pub const NORMAL_MAP: u32 = 128;
    pub const TWO_SIDED: u32 = 256;
    /// Additive blend (destination factor One): fog fades to black.
    pub const FOG_TO_BLACK: u32 = 512;
    /// `flags[2]` holds an RGBA8 tint multiplying the diffuse colour.
    pub const TINT: u32 = 1024;
    /// The third texture is a specular mask (red), not a glow map.
    pub const SPEC_MAP: u32 = 2048;
    /// Binding 5 is the face tint map, blended over the diffuse colour.
    pub const FACE_TINT: u32 = 4096;
    /// The actor's skin tone (instance data) is blended over the diffuse
    /// colour.
    pub const SKIN_TINT: u32 = 8192;
    /// Binding 6 is the face detail map, scaling the diffuse colour.
    pub const FACE_DETAIL: u32 = 16384;
    /// Drawn blended: the fragment's alpha is the opacity. Without it the
    /// alpha only feeds the alpha test, and the shader writes 1.
    pub const BLENDED: u32 = 32768;
    /// The emissive colour is multiplied by the instance's emittance
    /// colour, when the instance has one.
    pub const EXTERNAL_EMITTANCE: u32 = 65536;
    /// Binding 7 is a cube map reflected by the surface, scaled by
    /// `params.w` and masked.
    pub const ENV_MAP: u32 = 131072;
    /// Binding 8 is the environment mask (red); without it the normal
    /// map's alpha masks the reflection.
    pub const ENV_MASK: u32 = 262144;
    /// Binding 9 is a height map offsetting the texture coordinates.
    pub const PARALLAX: u32 = 524288;
    /// The height map is ray-marched (`ParallaxOcc`), `parallax.y` steps
    /// at most.
    pub const PARALLAX_OCCLUSION: u32 = 1048576;
    /// A decal (`Decal` or `Dynamic_Decal`): its alpha is a mask laid over
    /// the surface under it, tested as the file has it at every distance
    /// (no [`ALPHA_MIP_SCALE`](super::ALPHA_MIP_SCALE) raise).
    pub const DECAL: u32 = 2097152;
    /// Effect shading: the palette (binding 3) gives the colour, read
    /// at the texture's green.
    pub const PALETTE_COLOR: u32 = 4194304;
    /// Effect shading: the palette gives the alpha, read at the
    /// texture's alpha.
    pub const PALETTE_ALPHA: u32 = 8388608;
    /// Effect shading: the opacity falls off with the view angle
    /// (`MaterialUniform::falloff`).
    pub const FALLOFF: u32 = 16777216;
    /// A membrane shader over an actor: fill and rim colours
    /// (`MaterialUniform::fill`, `edge`, `membrane`).
    pub const MEMBRANE: u32 = 33554432;
    /// The membrane's rim is brightest face on.
    pub const EDGE_INVERSE: u32 = 67108864;
    /// The membrane's holes texture (binding 9) cuts texels under the
    /// threshold.
    pub const HOLES: u32 = 134217728;
    /// A multiplying blend ([`AlphaBlend::multiplies`](super::AlphaBlend::multiplies)).
    pub const MODULATE: u32 = 268435456;
    /// [`super::Material::cover`].
    pub const COVER: u32 = 536870912;
}

/// How a surface's height map moves its texture coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Parallax {
    /// `Parallax` (type 3): one height sample shifts the coordinates
    /// along the view direction.
    Offset,
    /// `ParallaxOcc` (type 7): the height field is marched in up to
    /// `max_passes` steps, its depth scaled by `scale`.
    Occlusion { max_passes: f32, scale: f32 },
}

/// One-sample parallax (`Parallax`, type 3): texture coordinates move
/// along the tangent-space view direction by `height * PARALLAX_SCALE +
/// PARALLAX_BIAS`, so mid grey stays put. The classic offset-limited
/// parallax; the constants are unverified against the original. Twins of
/// the constants in `shader.wgsl`.
pub const PARALLAX_SCALE: f32 = 0.08;
/// See [`PARALLAX_SCALE`].
pub const PARALLAX_BIAS: f32 = -0.04;

/// Alpha-tested coverage at distance: mips average the alpha of foliage
/// cards toward the test threshold, so trees and plants thin out and
/// vanish far away. The shader raises the alpha of a minified texture by
/// `1 + lod * ALPHA_MIP_SCALE` before the test (see [`alpha_mip_scale`]).
/// Unverified against the original, whose distant foliage keeps its
/// coverage. Twin of the constant in `shader.wgsl`.
pub const ALPHA_MIP_SCALE: f32 = 0.25;

/// The factor the alpha of an alpha-tested surface is multiplied by when
/// sampled at mip level `lod` of a texture with `levels` mips (the shader
/// computes `lod` from the screen derivatives).
pub fn alpha_mip_scale(lod: f32, levels: u32) -> f32 {
    let top = levels.saturating_sub(1) as f32;
    1.0 + lod.clamp(0.0, top) * ALPHA_MIP_SCALE
}

/// The constant value of the shipped `BlankDetailmap.dds`: face detail
/// maps scale the diffuse colour relative to it (`BLANK_DETAIL` in
/// `shader.wgsl`).
pub const BLANK_DETAIL: [u8; 3] = [66, 65, 66];

/// `BSLightingShaderProperty` type 1: environment map.
pub const SHADER_ENVMAP: u32 = 1;
/// `BSLightingShaderProperty` type 3: parallax (height map offset).
pub const SHADER_PARALLAX: u32 = 3;
/// `BSLightingShaderProperty` type 7: parallax occlusion.
pub const SHADER_PARALLAX_OCC: u32 = 7;
/// `BSLightingShaderProperty` type 16: eye environment map.
pub const SHADER_EYE_ENVMAP: u32 = 16;
/// `BSLightingShaderProperty` type 4: face tint (FaceGen heads and head
/// parts).
pub const SHADER_FACE_TINT: u32 = 4;
/// `BSLightingShaderProperty` type 5: skin tint (bodies, hands, feet).
pub const SHADER_SKIN_TINT: u32 = 5;

/// How skin tints combine with the diffuse colour: the overlay blend,
/// per channel (`2ab` below 0.5, `1 - 2(1-a)(1-b)` above), on gamma-space
/// values. Twin of `overlay` in `shader.wgsl`.
///
/// Why overlay: vanilla skin diffuse maps are dark and neutral (the male
/// head averages 0.30, the hands 0.30/0.25/0.23, never above 0.43) and the
/// tint colours (`QNAM`, the baked face tint maps) are mid-dark too (0.44
/// 0.34 0.27 for a Redguard woman). A plain multiply would make skin darker
/// than either; overlay doubles the product in this range, which gives body
/// and head the same brightness at the neck. Unverified against the
/// original, which is not documented.
pub fn overlay(base: [f32; 3], tint: [f32; 3]) -> [f32; 3] {
    let f = |a: f32, b: f32| {
        if a < 0.5 {
            2.0 * a * b
        } else {
            1.0 - 2.0 * (1.0 - a) * (1.0 - b)
        }
    };
    [
        f(base[0], tint[0]),
        f(base[1], tint[1]),
        f(base[2], tint[2]),
    ]
}

/// Per-material uniform block (96 bytes, `vec4` aligned).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct MaterialUniform {
    /// Offset xy, scale zw.
    pub uv: [f32; 4],
    /// RGB, multiple.
    pub emissive: [f32; 4],
    /// RGB, strength.
    pub specular: [f32; 4],
    /// Glossiness, opacity, alpha-test threshold, envmap scale.
    pub params: [f32; 4],
    /// Flag bits, alpha-test function, unused, unused.
    pub flags: [u32; 4],
    /// Parallax height scale, parallax occlusion passes, soft falloff
    /// depth, 1 when a soft fade scales the colour as well as the alpha.
    pub parallax: [f32; 4],
    /// Effect falloff: start and stop (cosines), start and stop opacity.
    pub falloff: [f32; 4],
    /// Membrane fill colour and alpha, edge colour and alpha.
    pub fill: [f32; 4],
    pub edge: [f32; 4],
    /// Membrane edge falloff exponent, holes threshold, unused, unused.
    pub membrane: [f32; 4],
}

/// Fixed-function state of a draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PipelineKey {
    pub blend: Option<AlphaBlend>,
    pub two_sided: bool,
    pub depth_write: bool,
    pub depth_test: bool,
    pub decal: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_nif::ObjectNet;

    const G: crate::lights::ShadingSpace = crate::lights::ShadingSpace::Gamma;

    fn alpha(flags: u16, threshold: u8) -> NiAlphaProperty {
        NiAlphaProperty {
            net: ObjectNet::default(),
            flags,
            threshold,
        }
    }

    fn lighting(f1: u32, f2: u32) -> BSLightingShaderProperty {
        BSLightingShaderProperty {
            shader_type: 0,
            net: ObjectNet::default(),
            shader_flags1: f1,
            shader_flags2: f2,
            uv_offset: [0.25, 0.5],
            uv_scale: [2.0, 3.0],
            texture_set: Some(1),
            emissive_color: [0.1, 0.2, 0.3],
            emissive_multiple: 4.0,
            texture_clamp_mode: 3,
            alpha: 0.75,
            refraction_strength: 0.0,
            glossiness: 80.0,
            specular_color: [1.0, 0.9, 0.8],
            specular_strength: 2.5,
            lighting_effect1: 0.3,
            lighting_effect2: 2.0,
            type_data: ShaderTypeData::None,
        }
    }

    fn set(paths: &[&str]) -> BSShaderTextureSet {
        BSShaderTextureSet {
            textures: paths.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn texture_paths_get_textures_prefix() {
        assert_eq!(
            texture_path("Textures\\Clutter\\Barrel01.dds").as_deref(),
            Some("textures/clutter/barrel01.dds")
        );
        assert_eq!(
            texture_path("clutter\\barrel01_n.dds").as_deref(),
            Some("textures/clutter/barrel01_n.dds")
        );
        assert_eq!(texture_path(""), None);
        assert_eq!(
            texture_path("skyrimhd\\build\\pc\\data\\textures\\plants\\thistle01.dds").as_deref(),
            Some("textures/plants/thistle01.dds")
        );
        assert_eq!(
            texture_path("C:/Build/PC/Data/Textures/Plants/A.dds").as_deref(),
            Some("textures/plants/a.dds")
        );
        // A `textures` folder that is not `data/textures` stays relative.
        assert_eq!(
            texture_path("clutter/textures/x.dds").as_deref(),
            Some("textures/clutter/textures/x.dds")
        );
        assert_eq!(
            texture_path("mydata/textures/x.dds").as_deref(),
            Some("textures/mydata/textures/x.dds")
        );
    }

    #[test]
    fn texture_slots_follow_nif_xml_order() {
        let s = TextureSlots::from_set(&set(&[
            "d.dds", "n.dds", "g.dds", "h.dds", "e.dds", "m.dds", "", "b.dds",
        ]));
        assert_eq!(s.diffuse.as_deref(), Some("textures/d.dds"));
        assert_eq!(s.normal.as_deref(), Some("textures/n.dds"));
        assert_eq!(s.glow.as_deref(), Some("textures/g.dds"));
        assert_eq!(s.height.as_deref(), Some("textures/h.dds"));
        assert_eq!(s.envmap.as_deref(), Some("textures/e.dds"));
        assert_eq!(s.env_mask.as_deref(), Some("textures/m.dds"));
        assert_eq!(s.inner, None);
        assert_eq!(s.backlight.as_deref(), Some("textures/b.dds"));
        assert_eq!(s.iter().count(), 7);
    }

    #[test]
    fn short_texture_set_leaves_slots_empty() {
        let s = TextureSlots::from_set(&set(&["d.dds"]));
        assert!(s.normal.is_none() && s.backlight.is_none());
    }

    #[test]
    fn common_alpha_test_flags() {
        // 4844 = 0x12EC: test on, GREATER, src/dst = SRC_ALPHA/INV_SRC_ALPHA, no blend.
        let a = AlphaState::from_nif(&alpha(4844, 128));
        assert_eq!(a.blend, None);
        let t = a.test.unwrap();
        assert_eq!(t.func, AlphaCompare::Greater);
        assert!((t.threshold - 128.0 / 255.0).abs() < 1e-6);
    }

    #[test]
    fn common_alpha_blend_flags() {
        // 4845 = 0x12ED: blend SRC_ALPHA / INV_SRC_ALPHA plus test.
        let a = AlphaState::from_nif(&alpha(4845, 0));
        assert_eq!(
            a.blend,
            Some(AlphaBlend {
                src: BlendFactor::SrcAlpha,
                dst: BlendFactor::OneMinusSrcAlpha
            })
        );
        assert!(a.test.is_some());
    }

    #[test]
    fn additive_blend_and_no_sorter() {
        // blend, src ONE (0), dst ONE (0), no sorter.
        let a = AlphaState::from_nif(&alpha(0x2001, 0));
        let b = a.blend.unwrap();
        assert_eq!((b.src, b.dst), (BlendFactor::One, BlendFactor::One));
        assert!(a.no_sort);
        assert_eq!(b.src.to_wgpu(), wgpu::BlendFactor::One);
    }

    #[test]
    fn additive_materials_fog_to_black() {
        let mk = |flags| {
            let mut m = Material::from_lighting(&lighting(0, 0), None, Some(&alpha(flags, 0)));
            m.alpha = AlphaState::from_nif(&alpha(flags, 0));
            m.uniform(G).flags[0] & material_flags::FOG_TO_BLACK != 0
        };
        assert!(mk(0x2001));
        assert!(!mk(0x12ED));
    }

    #[test]
    fn every_blend_factor_decodes() {
        let all: Vec<_> = (0..11).map(BlendFactor::from_nif).collect();
        assert_eq!(all[2], BlendFactor::SrcColor);
        assert_eq!(all[9], BlendFactor::OneMinusDstAlpha);
        assert_eq!(all[10], BlendFactor::SrcAlphaSaturated);
        assert_eq!(BlendFactor::from_nif(15), BlendFactor::One);
    }

    #[test]
    fn alpha_compare_semantics() {
        assert!(AlphaCompare::Greater.passes(0.6, 0.5));
        assert!(!AlphaCompare::Greater.passes(0.5, 0.5));
        assert!(AlphaCompare::GreaterEqual.passes(0.5, 0.5));
        assert!(AlphaCompare::Less.passes(0.1, 0.5));
        assert!(!AlphaCompare::Never.passes(1.0, 0.0));
        assert_eq!(AlphaCompare::from_nif(6), AlphaCompare::GreaterEqual);
    }

    #[test]
    fn lighting_flags_translate() {
        let f1 = slsf1::SPECULAR
            | slsf1::VERTEX_ALPHA
            | slsf1::MODEL_SPACE_NORMALS
            | slsf1::OWN_EMIT
            | slsf1::ZBUFFER_TEST;
        let f2 = slsf2::DOUBLE_SIDED | slsf2::VERTEX_COLORS | slsf2::GLOW_MAP;
        let m = Material::from_lighting(&lighting(f1, f2), None, None);
        assert!(m.specular && m.vertex_alpha && m.model_space_normals && m.own_emit);
        assert!(m.two_sided && m.vertex_colors && m.glow_map);
        assert!(m.z_test && !m.z_write && !m.decal);
        assert_eq!(m.shading, Shading::Lit);
        assert!(!m.external_emittance);
    }

    /// `External_Emittance` (SLSF1 bit 29): the glow takes its colour from
    /// the placing reference's emittance (#178: Whiterun windows).
    #[test]
    fn external_emittance_flag_is_read_and_reaches_the_shader() {
        let f1 = slsf1::OWN_EMIT | slsf1::EXTERNAL_EMITTANCE | slsf1::ZBUFFER_TEST;
        let m = Material::from_lighting(&lighting(f1, slsf2::GLOW_MAP), None, None);
        assert!(m.external_emittance);
        let u = m.uniform(crate::lights::ShadingSpace::Gamma);
        assert_ne!(u.flags[0] & material_flags::EXTERNAL_EMITTANCE, 0);
        let plain = Material::from_lighting(&lighting(slsf1::OWN_EMIT, 0), None, None);
        assert_eq!(
            plain.uniform(crate::lights::ShadingSpace::Gamma).flags[0]
                & material_flags::EXTERNAL_EMITTANCE,
            0
        );
    }

    #[test]
    fn refraction_flags_mark_heat_shimmer_shapes() {
        // `fxfirewithembers01.nif` `L2_Plane03:0`: the heat-distortion plane
        // above fires, whose "diffuse" is a normal map.
        let m = Material::from_lighting(&lighting(0x8241_8309, 0x8031), None, None);
        assert!(m.refraction);
        let f = Material::from_lighting(&lighting(slsf1::FIRE_REFRACTION, 0), None, None);
        assert!(f.refraction);
        let plain = Material::from_lighting(&lighting(0x8240_0300, 0x8021), None, None);
        assert!(!plain.refraction);
    }

    #[test]
    fn control_characters_make_a_texture_path_invalid() {
        // Vanilla `leveranimatingmetal.nif` stores "\x08ERR" / "\x08NOR".
        assert_eq!(texture_path("\u{8}ERR"), None);
        assert_eq!(texture_path("textures\\a\u{1}b.dds"), None);
        assert_eq!(texture_path("a.dds").as_deref(), Some("textures/a.dds"));
    }

    #[test]
    fn cp1252_characters_are_legitimate_in_paths() {
        // Latin-1 decoding turns cp1252 0x92 (right quote) into U+0092.
        assert_eq!(
            texture_path("clothes\\caf\u{e9}\\bob\u{92}s \u{fc}ber.dds").as_deref(),
            Some("textures/clothes/caf\u{e9}/bob\u{92}s \u{fc}ber.dds")
        );
        assert_eq!(
            texture_path("a\u{80}b.dds").as_deref(),
            Some("textures/a\u{80}b.dds")
        );
    }

    #[test]
    fn tree_anim_vertex_alpha_is_not_opacity() {
        // Tree shapes keep wind weights in vertex alpha.
        let m = Material::from_lighting(
            &lighting(slsf1::VERTEX_ALPHA, slsf2::TREE_ANIM | slsf2::VERTEX_COLORS),
            None,
            None,
        );
        assert!(!m.vertex_alpha && m.vertex_colors && m.tree_anim);
    }

    #[test]
    fn decal_flag_sets_pipeline_key() {
        let m = Material::from_lighting(&lighting(slsf1::DECAL, slsf2::ZBUFFER_WRITE), None, None);
        let k = m.pipeline_key();
        assert!(k.decal && k.depth_write && !k.depth_test);
    }

    #[test]
    fn lighting_scalars_translate() {
        let s = lighting(0, 0);
        let m = Material::from_lighting(&s, Some(&set(&["a.dds", "a_n.dds"])), None);
        assert_eq!(m.uv_offset, [0.25, 0.5]);
        assert_eq!(m.uv_scale, [2.0, 3.0]);
        assert_eq!(m.emissive_color, [0.1, 0.2, 0.3]);
        assert_eq!(m.emissive_multiple, 4.0);
        assert_eq!(m.glossiness, 80.0);
        assert_eq!(m.specular_color, [1.0, 0.9, 0.8]);
        assert_eq!(m.specular_strength, 2.5);
        assert_eq!(m.opacity, 0.75);
        assert_eq!(m.clamp, [wgpu::AddressMode::Repeat; 2]);
        assert_eq!(m.textures.normal.as_deref(), Some("textures/a_n.dds"));
    }

    #[test]
    fn clamp_modes_map_s_then_t() {
        use wgpu::AddressMode::{ClampToEdge as C, Repeat as R};
        assert_eq!(clamp_modes(0), [C, C]);
        assert_eq!(clamp_modes(1), [C, R]);
        assert_eq!(clamp_modes(2), [R, C]);
    }

    #[test]
    fn envmap_scale_from_type_data() {
        let mut s = lighting(slsf1::ENVIRONMENT_MAPPING, 0);
        s.shader_type = 1;
        s.type_data = ShaderTypeData::EnvironmentMap { scale: 0.6 };
        assert_eq!(Material::from_lighting(&s, None, None).envmap_scale, 0.6);
    }

    fn typed(shader_type: u32, data: ShaderTypeData, paths: &[&str]) -> Material {
        let mut s = lighting(0, 0);
        s.shader_type = shader_type;
        s.type_data = data;
        Material::from_lighting(&s, Some(&set(paths)), None)
    }

    #[test]
    fn environment_map_types_reflect_the_slot_4_cube_masked_by_slot_5() {
        let paths = ["d.dds", "d_n.dds", "", "", "cubemaps/shiny.dds", "d_m.dds"];
        let m = typed(1, ShaderTypeData::EnvironmentMap { scale: 0.6 }, &paths);
        assert_eq!(
            m.env_map(),
            Some(("textures/cubemaps/shiny.dds", Some("textures/d_m.dds")))
        );
        let u = m.uniform(G);
        assert_ne!(u.flags[0] & material_flags::ENV_MAP, 0);
        assert_ne!(u.flags[0] & material_flags::ENV_MASK, 0);
        assert_eq!(u.params[3], 0.6);

        // No mask: the normal map's alpha masks instead.
        let m = typed(
            1,
            ShaderTypeData::EnvironmentMap { scale: 1.0 },
            &paths[..5],
        );
        assert_eq!(m.env_map(), Some(("textures/cubemaps/shiny.dds", None)));
        assert_eq!(m.uniform(G).flags[0] & material_flags::ENV_MASK, 0);

        // Eyes reflect too, by the eye cube map scale.
        let eye = ShaderTypeData::EyeEnvmap {
            cubemap_scale: 0.35,
            left_reflection_center: [0.0; 3],
            right_reflection_center: [0.0; 3],
        };
        let m = typed(16, eye, &paths);
        assert!(m.env_map().is_some());
        assert_eq!(m.uniform(G).params[3], 0.35);
    }

    #[test]
    fn other_types_and_empty_slots_reflect_nothing() {
        let paths = [
            "d.dds",
            "d_n.dds",
            "",
            "h.dds",
            "cubemaps/shiny.dds",
            "d_m.dds",
        ];
        // The Environment_Mapping flag alone does not pick the technique.
        let mut s = lighting(slsf1::ENVIRONMENT_MAPPING | slsf1::PARALLAX, 0);
        s.texture_set = Some(1);
        let m = Material::from_lighting(&s, Some(&set(&paths)), None);
        assert_eq!(m.env_map(), None);
        assert_eq!(m.parallax(), None);
        assert_eq!(m.uniform(G).flags[0] & material_flags::ENV_MAP, 0);
        let m = typed(
            1,
            ShaderTypeData::EnvironmentMap { scale: 1.0 },
            &paths[..4],
        );
        assert_eq!(m.env_map(), None, "no cube map");
        // Multilayer parallax keeps its own (unsupported) technique.
        let mlp = ShaderTypeData::MultiLayerParallax {
            inner_layer_thickness: 0.0,
            refraction_scale: 0.0,
            inner_layer_texture_scale: [1.0; 2],
            envmap_strength: 1.0,
        };
        assert_eq!(typed(11, mlp, &paths).env_map(), None);
    }

    #[test]
    fn parallax_types_offset_by_the_slot_3_height_map() {
        let paths = ["w.dds", "w_n.dds", "", "w_p.dds"];
        let m = typed(3, ShaderTypeData::None, &paths);
        assert_eq!(m.parallax(), Some(Parallax::Offset));
        assert_eq!(m.height_texture(), Some("textures/w_p.dds"));
        let u = m.uniform(G);
        assert_ne!(u.flags[0] & material_flags::PARALLAX, 0);
        assert_eq!(u.flags[0] & material_flags::PARALLAX_OCCLUSION, 0);
        assert_eq!(u.parallax[0], 1.0);

        let pom = ShaderTypeData::ParallaxOcclusion {
            max_passes: 8.0,
            scale: 0.5,
        };
        let m = typed(7, pom, &paths);
        assert_eq!(
            m.parallax(),
            Some(Parallax::Occlusion {
                max_passes: 8.0,
                scale: 0.5
            })
        );
        let u = m.uniform(G);
        assert_ne!(u.flags[0] & material_flags::PARALLAX_OCCLUSION, 0);
        assert_eq!(u.parallax[..2], [0.5, 8.0]);

        // Without a height map nothing moves; the face type's slot 3 is
        // its detail map, not a height map.
        assert_eq!(typed(3, ShaderTypeData::None, &paths[..2]).parallax(), None);
        assert_eq!(
            typed(4, ShaderTypeData::None, &paths).height_texture(),
            None
        );
    }

    #[test]
    fn alpha_is_raised_on_minified_mips_only() {
        assert_eq!(alpha_mip_scale(-1.0, 10), 1.0, "magnified");
        assert_eq!(alpha_mip_scale(0.0, 10), 1.0);
        assert_eq!(alpha_mip_scale(4.0, 10), 2.0);
        // Never past the last level the texture has.
        assert_eq!(alpha_mip_scale(20.0, 5), alpha_mip_scale(4.0, 5));
        assert_eq!(alpha_mip_scale(3.0, 1), 1.0);
        // A typical foliage edge (alpha 0.4 after a few mips) passes a
        // 0.5 test again from mip 1 on.
        assert!(0.4 * alpha_mip_scale(1.0, 10) >= 0.5);
    }

    #[test]
    fn blended_material_uses_alpha_factors() {
        let m = Material::from_lighting(&lighting(0, 0), None, Some(&alpha(4845, 10)));
        assert!(m.is_blended());
        let k = m.pipeline_key();
        assert_eq!(k.blend.unwrap().dst, BlendFactor::OneMinusSrcAlpha);
    }

    #[test]
    fn effect_material_is_unlit_with_source_texture() {
        let e = BSEffectShaderProperty {
            net: ObjectNet::default(),
            shader_flags1: 0,
            shader_flags2: slsf2::VERTEX_COLORS,
            uv_offset: [0.0, 0.0],
            uv_scale: [1.0, 1.0],
            source_texture: "effects\\fxglow.dds".into(),
            texture_clamp_mode: 3,
            lighting_influence: 0,
            env_map_min_lod: 0,
            falloff_start_angle: 1.0,
            falloff_stop_angle: 1.0,
            falloff_start_opacity: 1.0,
            falloff_stop_opacity: 1.0,
            emissive_color: [1.0, 0.5, 0.25, 0.8],
            emissive_multiple: 2.0,
            soft_falloff_depth: 0.0,
            greyscale_texture: String::new(),
        };
        let m = Material::from_effect(&e, None);
        assert_eq!(m.shading, Shading::Effect);
        assert_eq!(
            m.textures.diffuse.as_deref(),
            Some("textures/effects/fxglow.dds")
        );
        assert_eq!(m.emissive_color, [1.0, 0.5, 0.25]);
        assert_eq!(m.opacity, 0.8);
        assert!(m.vertex_colors);
        assert_ne!(m.uniform(G).flags[0] & material_flags::UNLIT, 0);
    }

    #[test]
    fn a_soft_effect_carries_its_falloff_depth_to_the_shader() {
        use crate::effect::effect_flags::SOFT_EFFECT;
        let mut e = BSEffectShaderProperty {
            net: ObjectNet::default(),
            shader_flags1: SOFT_EFFECT,
            shader_flags2: 0,
            uv_offset: [0.0, 0.0],
            uv_scale: [1.0, 1.0],
            source_texture: String::new(),
            texture_clamp_mode: 3,
            lighting_influence: 0,
            env_map_min_lod: 0,
            falloff_start_angle: 1.0,
            falloff_stop_angle: 1.0,
            falloff_start_opacity: 1.0,
            falloff_stop_opacity: 1.0,
            emissive_color: [1.0; 4],
            emissive_multiple: 1.0,
            soft_falloff_depth: 48.0,
            greyscale_texture: String::new(),
        };
        let soft = Material::from_effect(&e, None);
        assert_eq!(soft.soft_depth, 48.0);
        assert_eq!(soft.uniform(G).parallax[2], 48.0);
        // The depth means nothing without the flag.
        e.shader_flags1 = 0;
        assert_eq!(Material::from_effect(&e, None).soft_depth, 0.0);
        // A depth that is not a positive number is a hard edge.
        for bad in [0.0, -3.0, f32::NAN, f32::INFINITY] {
            assert_eq!(soft_depth(SOFT_EFFECT, bad), 0.0, "{bad}");
        }
    }

    #[test]
    fn a_soft_fade_scales_the_colour_only_where_the_blend_ignores_the_alpha() {
        let mut m = Material {
            soft_depth: 10.0,
            ..Material::default()
        };
        m.alpha.blend = Some(AlphaBlend {
            src: BlendFactor::SrcAlpha,
            dst: BlendFactor::One,
        });
        assert_eq!(m.uniform(G).parallax[3], 0.0, "src alpha reads the alpha");
        m.alpha.blend = Some(AlphaBlend {
            src: BlendFactor::One,
            dst: BlendFactor::One,
        });
        assert_eq!(m.uniform(G).parallax[3], 1.0, "additive reads the colour");
    }

    #[test]
    fn hair_tint_is_packed_as_rgba8() {
        let mut s = lighting(0, 0);
        s.shader_type = 6;
        s.type_data = ShaderTypeData::HairTint {
            color: [1.0, 0.5, 0.0],
        };
        let m = Material::from_lighting(&s, None, None);
        assert_eq!(m.tint, Some([1.0, 0.5, 0.0]));
        let u = m.uniform(G);
        assert_ne!(u.flags[0] & material_flags::TINT, 0);
        assert_eq!(u.flags[2].to_le_bytes(), [255, 128, 0, 255]);
        let plain = Material::from_lighting(&lighting(0, 0), None, None).uniform(G);
        assert_eq!(plain.flags[0] & material_flags::TINT, 0);
    }

    #[test]
    fn model_space_normals_take_specular_from_slot_seven() {
        let msn = Material::from_lighting(
            &lighting(slsf1::SPECULAR | slsf1::MODEL_SPACE_NORMALS, 0),
            Some(&set(&["d.dds", "n_msn.dds", "", "", "", "", "", "s.dds"])),
            None,
        );
        assert_eq!(msn.mask_texture(), Some("textures/s.dds"));
        assert_ne!(msn.uniform(G).flags[0] & material_flags::SPEC_MAP, 0);
        // Tangent-space maps keep specular in the normal map's alpha.
        let ts = Material::from_lighting(
            &lighting(slsf1::SPECULAR, 0),
            Some(&set(&["d.dds", "n.dds", "", "", "", "", "", "s.dds"])),
            None,
        );
        assert_eq!(ts.mask_texture(), None);
        assert_eq!(ts.uniform(G).flags[0] & material_flags::SPEC_MAP, 0);
        // A glow map wins binding 3.
        let glow = Material::from_lighting(
            &lighting(slsf1::MODEL_SPACE_NORMALS, slsf2::GLOW_MAP),
            Some(&set(&["d.dds", "n.dds", "g.dds", "", "", "", "", "s.dds"])),
            None,
        );
        assert_eq!(glow.mask_texture(), Some("textures/g.dds"));
        assert_eq!(glow.uniform(G).flags[0] & material_flags::SPEC_MAP, 0);
    }

    #[test]
    fn face_tint_map_and_skin_tone_follow_the_shader_type() {
        let tex = set(&["d.dds", "n.dds", "", "", "", "", "tint.dds", "s.dds"]);
        let mk = |t: u32, set: Option<&BSShaderTextureSet>| {
            let mut l = lighting(0, 0);
            l.shader_type = t;
            Material::from_lighting(&l, set, None)
        };
        let flags = |m: &Material| m.uniform(G).flags[0];
        // Type 4 with slot 6: the tint map, not the actor's skin tone.
        let face = mk(4, Some(&tex));
        assert_eq!(face.face_tint_texture(), Some("textures/tint.dds"));
        assert_ne!(flags(&face) & material_flags::FACE_TINT, 0);
        assert_eq!(flags(&face) & material_flags::SKIN_TINT, 0);
        // Type 4 without one (a head part): skin tone.
        let part = mk(4, Some(&set(&["d.dds", "n.dds"])));
        assert_eq!(part.face_tint_texture(), None);
        assert_eq!(flags(&part) & material_flags::FACE_TINT, 0);
        assert_ne!(flags(&part) & material_flags::SKIN_TINT, 0);
        // Skin tint shapes take the skin tone.
        assert_ne!(flags(&mk(5, Some(&tex))) & material_flags::SKIN_TINT, 0);
        // Slot 6 of other types is not a face tint (multilayer parallax).
        for t in [0, 1, 6, 11] {
            let m = mk(t, Some(&tex));
            assert_eq!(m.face_tint_texture(), None, "type {t}");
            assert_eq!(
                flags(&m) & (material_flags::FACE_TINT | material_flags::SKIN_TINT),
                0,
                "type {t}"
            );
        }
    }

    /// Landscape skirts (`rockcliff08.nif` `Dirt02` layer, f1 0x82400309,
    /// f2 0x8021): `Vertex_Alpha` without an `NiAlphaProperty` is drawn
    /// opaque, untested, and writes alpha 1. Vertex alpha only takes effect
    /// through an alpha property: the skirt decals next to them (0x12EC,
    /// `Decal | Dynamic_Decal | Vertex_Alpha`) are alpha tested on texture
    /// alpha times vertex alpha.
    #[test]
    fn vertex_alpha_needs_an_alpha_property() {
        let skirt = Material::from_lighting(&lighting(0x8240_0309, 0x8021), None, None);
        assert!(skirt.vertex_alpha && skirt.vertex_colors);
        assert!(!skirt.is_blended() && skirt.alpha.test.is_none());
        let u = skirt.uniform(G);
        assert_eq!(u.flags[0] & material_flags::BLENDED, 0);
        assert_eq!(u.flags[1], AlphaCompare::Always as u32);

        let decal = Material::from_lighting(
            &lighting(0x8e40_0309, 0x8028),
            None,
            Some(&alpha(0x12ec, 35)),
        );
        assert!(decal.decal && decal.vertex_alpha && !decal.is_blended());
        assert_eq!(decal.uniform(G).flags[1], AlphaCompare::Greater as u32);

        let blended = Material::from_lighting(&lighting(0, 0), None, Some(&alpha(0x12ed, 0)));
        assert_ne!(blended.uniform(G).flags[0] & material_flags::BLENDED, 0);
    }

    /// How the landscape shapes around a vanilla tundra rock pile and
    /// stream bend draw (#107, #111), by their flags and alpha property:
    ///
    /// - skirt layers (`RockPileM01Tundra:2` `FieldGrass01`,
    ///   `TundraStreamBend01:0` `Dirt02`; f1 0x82400309, f2 0x8021, no
    ///   alpha property): opaque, no depth bias, the alpha ignored;
    /// - roads (`RoadStraight02:0` `Road01`; f1 0x82400101): opaque;
    /// - skirt decals (`TundraRockDecal`, `DirtDecal`, `RocksDecal`; f1
    ///   0x8e400309, f2 0x8028, alpha 0x12EC): alpha tested on texture
    ///   alpha times vertex alpha against their threshold, depth biased,
    ///   and the mask is not raised at distance;
    /// - a decal set up for blending (the modding guides' "Enable Blending
    ///   on, Enable Testing off", 0x00ED) blends.
    #[test]
    fn landscape_skirts_roads_and_decals_select_their_draw() {
        let skirt = Material::from_lighting(&lighting(0x8240_0309, 0x8021), None, None);
        let road = Material::from_lighting(&lighting(0x8240_0101, 0x8021), None, None);
        for m in [&skirt, &road] {
            let k = m.pipeline_key();
            assert!(!k.decal && k.blend.is_none() && k.depth_write && k.depth_test);
            let u = m.uniform(G);
            assert_eq!(u.flags[0] & material_flags::DECAL, 0);
            assert_eq!(u.flags[1], AlphaCompare::Always as u32);
        }
        let decal = Material::from_lighting(
            &lighting(0x8e40_0309, 0x8028),
            None,
            Some(&alpha(0x12ec, 28)),
        );
        let k = decal.pipeline_key();
        assert!(k.decal && k.blend.is_none() && k.depth_test && !k.depth_write);
        let u = decal.uniform(G);
        assert_ne!(u.flags[0] & material_flags::DECAL, 0);
        assert_ne!(u.flags[0] & material_flags::VERTEX_ALPHA, 0);
        assert_eq!(u.flags[1], AlphaCompare::Greater as u32);
        assert!((u.params[2] - 28.0 / 255.0).abs() < 1e-6);

        let blended_decal = Material::from_lighting(
            &lighting(0x8e40_0309, 0x8028),
            None,
            Some(&alpha(0x00ed, 0)),
        );
        assert!(blended_decal.is_blended() && blended_decal.pipeline_key().decal);
        assert!(blended_decal.alpha.test.is_none());
    }

    #[test]
    fn face_detail_map_comes_from_slot_3_of_face_shaders() {
        let tex = set(&["d.dds", "n.dds", "", "detail.dds", "", "", "", "s.dds"]);
        let mk = |t: u32| {
            let mut l = lighting(0, 0);
            l.shader_type = t;
            Material::from_lighting(&l, Some(&tex), None)
        };
        let face = mk(4);
        assert_eq!(face.face_detail_texture(), Some("textures/detail.dds"));
        assert_ne!(face.uniform(G).flags[0] & material_flags::FACE_DETAIL, 0);
        // Slot 3 of other shader types is a height (parallax) map.
        for t in [0, 1, 3, 5] {
            let m = mk(t);
            assert_eq!(m.face_detail_texture(), None, "type {t}");
            assert_eq!(m.uniform(G).flags[0] & material_flags::FACE_DETAIL, 0);
        }
        // A face without slot 3 has no detail map.
        let mut l = lighting(0, 0);
        l.shader_type = 4;
        let bare = Material::from_lighting(&l, Some(&set(&["d.dds"])), None);
        assert_eq!(bare.face_detail_texture(), None);
    }

    #[test]
    fn overlay_blends_dark_skin_up_and_keeps_grey_neutral() {
        // Below 0.5 it doubles the product, above it screens.
        assert_eq!(overlay([0.3, 0.25, 0.0], [0.5, 0.4, 1.0]), [0.3, 0.2, 0.0]);
        let o = overlay([0.8, 1.0, 0.5], [0.5, 0.2, 0.2]);
        assert!((o[0] - 0.8).abs() < 1e-6, "mid grey tint is neutral");
        assert!((o[1] - 1.0).abs() < 1e-6);
        assert!((o[2] - 0.2).abs() < 1e-6);
        // Vanilla Redguard woman: hand diffuse 0.30/0.25/0.23, QNAM tone.
        let skin = overlay([0.30, 0.25, 0.23], [0.443, 0.341, 0.267]);
        assert!(skin[0] > 0.25 && skin[0] < 0.30);
    }

    #[test]
    fn slots_can_be_replaced_by_index() {
        let mut s = TextureSlots::default();
        for i in 0..8u8 {
            s.set_slot(i, format!("t{i}"));
        }
        s.set_slot(8, "ignored".into());
        assert_eq!(s.diffuse.as_deref(), Some("t0"));
        assert_eq!(s.env_mask.as_deref(), Some("t5"));
        assert_eq!(s.backlight.as_deref(), Some("t7"));
        assert_eq!(s.iter().count(), 8);
    }

    #[test]
    fn model_space_normals_without_a_specular_map_have_no_specular() {
        // Vanilla female hands: MSN, specular on, gloss 80, no slot 7.
        let hands = Material::from_lighting(
            &lighting(slsf1::SPECULAR | slsf1::MODEL_SPACE_NORMALS, 0),
            Some(&set(&["d.dds", "n_msn.dds", "sk.dds", "", "", "", "", ""])),
            None,
        );
        // The shader reads the specular mask from binding 3 (black without
        // a texture): a full mask would make the skin a mirror.
        assert_ne!(hands.uniform(G).flags[0] & material_flags::SPEC_MAP, 0);
        assert_eq!(hands.mask_texture(), None);
    }

    #[test]
    fn uniform_packs_flags_and_alpha_test() {
        let f2 = slsf2::VERTEX_COLORS | slsf2::GLOW_MAP;
        let m = Material::from_lighting(
            &lighting(slsf1::SPECULAR, f2),
            Some(&set(&["d.dds", "n.dds", "g.dds"])),
            Some(&alpha(4844, 51)),
        );
        let u = m.uniform(G);
        let f = u.flags[0];
        assert_ne!(f & material_flags::VERTEX_COLORS, 0);
        assert_ne!(f & material_flags::SPECULAR, 0);
        assert_ne!(f & material_flags::GLOW_MAP, 0);
        assert_ne!(f & material_flags::NORMAL_MAP, 0);
        assert_eq!(f & material_flags::UNLIT, 0);
        assert_eq!(u.flags[1], AlphaCompare::Greater as u32);
        assert!((u.params[2] - 0.2).abs() < 1e-6);
        assert_eq!(u.uv, [0.25, 0.5, 2.0, 3.0]);
        assert_eq!(size_of::<MaterialUniform>(), 160);
    }

    #[test]
    fn uniform_colours_are_raw_by_default_and_linear_on_request() {
        let m = Material {
            emissive_color: [0.5, 1.0, 0.0],
            specular_color: [0.5, 0.5, 0.5],
            ..Material::default()
        };
        let g = m.uniform(G);
        assert_eq!(&g.emissive[..3], &[0.5, 1.0, 0.0]);
        assert_eq!(g.specular[0], 0.5);
        let u = m.uniform(crate::lights::ShadingSpace::Linear);
        let half = crate::lights::srgb_to_linear(0.5);
        assert_eq!(&u.emissive[..3], &[half, 1.0, 0.0]);
        assert_eq!(u.specular[0], half);
    }

    #[test]
    fn glow_flag_without_texture_is_ignored_in_uniform() {
        let m = Material::from_lighting(&lighting(0, slsf2::GLOW_MAP), None, None);
        assert_eq!(m.uniform(G).flags[0] & material_flags::GLOW_MAP, 0);
    }
}

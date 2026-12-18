//! CPU side of the water pass: water styles (what a `WATR` record tells the
//! shader), planes, and the uniform block `water.wgsl` reads.
//!
//! Shading model. The `WATR` fields are named after xEdit (see
//! `sky_records::water`) and described by the Creation Kit wiki's
//! `WaterType` page; how the original combines them is not public, so the
//! maths below is a reading of those descriptions, not the original's
//! shader:
//!
//! ```text
//! path      = distance the view ray travels under the surface to the scene
//!             behind it (depth buffer; "far" where nothing was drawn)
//! depth     = surface z - scene z           (vertical, 0 at the shore)
//! fog       = fog amount * saturate((path - fog near) / (fog far - fog near))
//! body      = mix(shallow, deep, saturate(depth / fog far)) * light
//! N         = normalise(sum_i amplitude_i * noise_i(xy / uv scale_i + velocity_i * t))
//! at depth  = mix(depth property, 1, saturate(depth / fog far))
//!             (per effect: reflections, refraction, normals, specular)
//! refracted = scene at the pixel moved by N.xy * refraction magnitude
//!             (kept in place where that pixel lies above the water)
//! rendered  = screen-space reflection of the scene toward
//!             reflect(V, mix(up, N, reflection magnitude)), else the sky
//! reflected = mix(reflection colour, rendered, reflectivity)
//! F         = fresnel + (1 - fresnel) * (1 - N.V)^5
//! shore     = saturate(depth / SHORE_FADE)  (fades reflections into the bank)
//! colour    = mix(mix(refracted, body, fog), reflected, F * shore * at depth)
//!             + sun specular * shore * at depth
//! ```
//!
//! The CK wiki: the reflectivity amount "blends between the solid
//! reflection color and the rendered reflection texture"; the reflection
//! and refraction magnitudes scale how much the noise normals distort the
//! reflections and refractions; the fog "is achieved by changing the
//! transparency of the water color", shallow at the near plane, deep at
//! the far plane. The depth properties have no public description: here
//! each is the share of its effect left at the shore line, reaching full
//! strength at the far fog plane (UNVERIFIED).
//!
//! The weather's water multiplier (`WTHR` `NAM0` slot 14) multiplies the
//! shallow, deep and reflection colours ([`SkyColors::water_multiplier`];
//! white without a weather).
//!
//! The original renders its reflections from a mirrored camera; the
//! renderer traces them in screen space instead (what is off screen or
//! hidden falls back to the sky).
//!
//! Under water. When the eye is below a plane ([`WaterPlane::submerges`])
//! the frame's fog becomes the water's under-water fog (`DNAM` 140, 144,
//! 148: amount, near and far plane, see [`WaterStyle::under_water_fog`]),
//! counted along the part of each view ray below the surface
//! (`Frame::counts.w`, `apply_fog`), the frame clears to its far colour,
//! and the water's image space (`INAM`) grades the finished frame
//! ([`crate::ColorGrade`]). The surface seen from below
//! ([`seen_from_below`]) shows what is above it through the circle of
//! refraction (Snell's window, [`WATER_INDEX`]) and mirrors the fogged
//! depths outside it (total internal reflection), with Schlick's
//! approximation between ([`from_below`]). The related waters (`GNAM`,
//! [`pick_related`]) swap the style by the hour and when submerged.
//! The fog colour (shallow at the near plane to deep at the far plane,
//! like the above-water fog) and the share of the fog at the eye are
//! readings of the CK wiki's description: TODO(unverified).
//!
//! The pass reads a copy of the opaque scene (for refraction and
//! reflections) and writes the final colour, premultiplied by the vertex
//! alpha of water meshes. [`composite`] is the same arithmetic on the CPU,
//! for tests.
//!
//! Colours are authored gamma-encoded like every other colour; the caller
//! converts them for the shading space through [`WaterStyle::uniform`].

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec2, Vec3};

use std::sync::Arc;

use crate::grade::ColorGrade;
use crate::lights::{Fog, ShadingSpace};

/// Vertical depth (world units) over which reflections and specular fade in
/// from the shore line, so the bank shows no bright rim.
pub const SHORE_FADE: f32 = 8.0;

/// Path length used where the depth buffer holds nothing (sky, void).
pub const NO_SCENE_PATH: f32 = 1.0e5;

/// Screen-space refraction offset (fraction of the screen width) per unit
/// of refraction magnitude and of noise normal slope, at
/// [`REFRACTION_REFERENCE_DISTANCE`] or nearer. Tuned by eye.
pub const REFRACTION_SCALE: f32 = 0.0006;

/// Distance (world units) beyond which the refraction offset shrinks with
/// distance, as a fixed displacement under the surface would.
pub const REFRACTION_REFERENCE_DISTANCE: f32 = 600.0;

/// Index of refraction of water (public optics, not a game value).
pub const WATER_INDEX: f32 = 1.33;

/// Reflectance at normal incidence between air and water,
/// ((n - 1) / (n + 1))^2.
pub const AIR_WATER_F0: f32 = 0.02;

/// The under-water fog (`WATR` `DNAM` 140, 144, 148).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UnderFog {
    /// 0..1 strongest fog.
    pub amount: f32,
    /// Distance where it starts and where it is strongest (world units;
    /// the near plane is often negative in vanilla: -1400 for rivers).
    pub near: f32,
    pub far: f32,
}

impl Default for UnderFog {
    /// xEdit's defaults.
    fn default() -> Self {
        UnderFog {
            amount: 1.0,
            near: 0.0,
            far: 1000.0,
        }
    }
}

/// The waters a water type names for other situations (`WATR` `GNAM`),
/// each one level deep (their own `related` is empty).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RelatedWaters {
    pub daytime: Option<Arc<WaterStyle>>,
    pub nighttime: Option<Arc<WaterStyle>>,
    pub underwater: Option<Arc<WaterStyle>>,
}

/// Which of the related waters (daytime, nighttime, underwater) to use:
/// the underwater one when `submerged` and it is set, else the
/// nighttime one at night, else the daytime one. `None` keeps the water
/// type itself.
pub fn pick_related<T: Clone>(related: &[Option<T>; 3], night: bool, submerged: bool) -> Option<T> {
    submerged
        .then(|| related[2].clone())
        .flatten()
        .or_else(|| related[usize::from(night)].clone())
}

/// One scrolling normal-map layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaterLayer {
    /// Texture coordinate scroll, UV units per second.
    pub velocity: Vec2,
    /// UV units per world unit (the texture repeats every `1 / scale`).
    pub scale: f32,
    /// Normal strength.
    pub amplitude: f32,
}

/// The share of an effect left at the shore line, per effect (the `WATR`
/// depth properties, xEdit's names).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DepthProperties {
    pub reflections: f32,
    pub refraction: f32,
    pub normals: f32,
    pub specular: f32,
}

impl Default for DepthProperties {
    /// Every effect at full strength at any depth.
    fn default() -> Self {
        DepthProperties {
            reflections: 1.0,
            refraction: 1.0,
            normals: 1.0,
            specular: 1.0,
        }
    }
}

/// How one water type looks.
#[derive(Debug, Clone, PartialEq)]
pub struct WaterStyle {
    /// Unique key (the `WATR` EditorID); equal names share GPU state.
    pub name: String,
    pub shallow: Vec3,
    pub deep: Vec3,
    pub reflection: Vec3,
    /// Above-water fog: the distance through water where it starts and
    /// where it reaches `fog_amount` (world units).
    pub fog_near: f32,
    pub fog_far: f32,
    /// 0..1 strongest fog: how much of the scene below the deepest water
    /// still hides.
    pub fog_amount: f32,
    /// Schlick reflectance at normal incidence.
    pub fresnel_amount: f32,
    /// Blend from the solid reflection colour (0) to the rendered
    /// reflection (1).
    pub reflectivity: f32,
    /// How much the noise normals distort the reflection (0..1).
    pub reflection_magnitude: f32,
    /// How much the noise normals distort the refraction (the `WATR`
    /// value: 9 for creeks, 40 for rivers and lakes, 79 for blood).
    pub refraction_magnitude: f32,
    pub depth: DepthProperties,
    pub sun_specular_power: f32,
    pub sun_specular_magnitude: f32,
    pub layers: [WaterLayer; 3],
    /// Normalised paths of the noise (normal map) textures, one per layer.
    pub noise_textures: [Option<String>; 3],
    /// Fog while the eye is under this water (`DNAM` 140..148).
    pub under_fog: UnderFog,
    /// The image space seen from under the water (`INAM`), reduced to its
    /// colour grade.
    pub image_space: Option<ColorGrade>,
    /// `GNAM`.
    pub related: RelatedWaters,
}

impl Default for WaterStyle {
    /// A plain blue-green pond, for water without a usable `WATR`.
    fn default() -> Self {
        WaterStyle {
            name: String::new(),
            shallow: Vec3::new(0.15, 0.2, 0.1),
            deep: Vec3::new(0.02, 0.06, 0.07),
            reflection: Vec3::new(0.4, 0.48, 0.45),
            fog_near: 0.0,
            fog_far: 150.0,
            fog_amount: 0.9,
            fresnel_amount: 0.05,
            reflectivity: 1.0,
            reflection_magnitude: 0.4,
            refraction_magnitude: 10.0,
            depth: DepthProperties::default(),
            sun_specular_power: 1000.0,
            sun_specular_magnitude: 1.0,
            layers: [WaterLayer {
                velocity: Vec2::new(0.002, 0.0),
                scale: 1.0 / 1024.0,
                amplitude: 0.5,
            }; 3],
            noise_textures: [None, None, None],
            under_fog: UnderFog::default(),
            image_space: None,
            related: RelatedWaters::default(),
        }
    }
}

/// A horizontal water rectangle.
#[derive(Debug, Clone, PartialEq)]
pub struct WaterPlane {
    /// South-west and north-east corners (x, y) in world units.
    pub min: Vec2,
    pub max: Vec2,
    /// World Z.
    pub height: f32,
    pub style: std::sync::Arc<WaterStyle>,
}

impl WaterPlane {
    /// Whether `eye` is under the water: inside the rectangle and below
    /// the surface.
    pub fn submerges(&self, eye: Vec3) -> bool {
        eye.z < self.height
            && eye.x >= self.min.x
            && eye.x <= self.max.x
            && eye.y >= self.min.y
            && eye.y <= self.max.y
    }

    /// The model matrix that maps the unit quad (0..1 in x and y, z 0) onto
    /// the plane.
    pub fn model(&self) -> Mat4 {
        Mat4::from_translation(self.min.extend(self.height))
            * Mat4::from_scale((self.max - self.min).extend(1.0))
    }
}

/// Per-style uniform block, mirrored by `Water` in `water.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct WaterUniform {
    pub inv_view_proj: [[f32; 4]; 4],
    /// rgb shallow colour (times the water multiplier), w fog near.
    pub shallow: [f32; 4],
    /// rgb deep colour (times the water multiplier), w fog far.
    pub deep: [f32; 4],
    /// rgb reflection colour (times the water multiplier), w fog amount.
    pub reflection: [f32; 4],
    /// rgb horizon sky colour, w reflectivity.
    pub sky_horizon: [f32; 4],
    /// rgb upper sky colour, w sun specular power.
    pub sky_upper: [f32; 4],
    /// rgb lower sky colour, w 1 when a sky colour is known.
    pub sky_lower: [f32; 4],
    /// x fresnel amount, y sun specular magnitude, z unused, w time in
    /// seconds.
    pub params: [f32; 4],
    /// Viewport width, height; z 1 when screen-space reflections are on.
    pub screen: [f32; 4],
    /// x reflection magnitude, y refraction offset scale (screen widths
    /// per unit of normal slope), z refraction reference distance.
    pub distortion: [f32; 4],
    /// Depth properties: reflections, refraction, normals, specular.
    pub depth: [f32; 4],
    /// Per layer: xy scroll velocity, z scale, w amplitude.
    pub layers: [[f32; 4]; 3],
}

/// The sky colours the water reflects, and the weather's water tint.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkyColors {
    pub horizon: Vec3,
    pub upper: Vec3,
    pub lower: Vec3,
    /// The weather's water multiplier (`WTHR` `NAM0` slot 14) at the
    /// current hour; white when the weather has none.
    pub water_multiplier: Vec3,
}

/// The water's colours after the weather: shallow, deep and reflection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaterColors {
    pub shallow: Vec3,
    pub deep: Vec3,
    pub reflection: Vec3,
}

impl WaterStyle {
    /// The related waters, then this style: every style whose noise
    /// textures the water needs.
    pub fn with_related(&self) -> impl Iterator<Item = &WaterStyle> {
        [
            self.related.daytime.as_deref(),
            self.related.nighttime.as_deref(),
            self.related.underwater.as_deref(),
        ]
        .into_iter()
        .flatten()
        .chain(std::iter::once(self))
    }

    /// The distance fog of the view from under this water: from the
    /// shallow colour at the near plane to the deep colour at the far
    /// plane (both under the weather's water multiplier), at most
    /// the fog amount. TODO(unverified): the CK wiki describes the fog
    /// only above water.
    pub fn under_water_fog(&self, multiplier: Vec3) -> Fog {
        let c = self.colors(multiplier);
        Fog {
            near: self.under_fog.near,
            far: self.under_fog.far,
            near_color: c.shallow,
            far_color: c.deep,
            power: 1.0,
            // 0 would mean "unset" (no limit) to the fog.
            max: self.under_fog.amount.clamp(1e-4, 1.0),
        }
    }

    /// Fog over a view-ray path of `path` world units under the surface.
    pub fn fog(&self, path: f32) -> f32 {
        let span = (self.fog_far - self.fog_near).max(1.0);
        ((path - self.fog_near) / span).clamp(0.0, 1.0) * self.fog_amount
    }

    /// Fresnel reflectance for `n_dot_v` (cosine between the normal and
    /// the view direction).
    pub fn fresnel(&self, n_dot_v: f32) -> f32 {
        let f0 = self.fresnel_amount;
        (f0 + (1.0 - f0) * (1.0 - n_dot_v.clamp(0.0, 1.0)).powi(5)).clamp(0.0, 1.0)
    }

    /// Strength of an effect whose depth property is `share` at vertical
    /// depth `depth`: `share` at the shore, full at the far fog plane.
    pub fn at_depth(&self, share: f32, depth: f32) -> f32 {
        let t = (depth / self.fog_far.max(1.0)).clamp(0.0, 1.0);
        share + (1.0 - share) * t
    }

    /// The reflected colour: the solid reflection colour blended toward the
    /// rendered reflection (`rendered`) by the reflectivity.
    pub fn reflected(&self, reflection: Vec3, rendered: Vec3) -> Vec3 {
        reflection.lerp(rendered, self.reflectivity)
    }

    /// The colours under weather water multiplier `multiplier`.
    pub fn colors(&self, multiplier: Vec3) -> WaterColors {
        WaterColors {
            shallow: self.shallow * multiplier,
            deep: self.deep * multiplier,
            reflection: self.reflection * multiplier,
        }
    }

    /// Builds the uniform for one frame. `sky` is the current sky (none in
    /// interiors: the reflection colour stands for it, untinted).
    pub fn uniform(
        &self,
        space: ShadingSpace,
        inv_view_proj: Mat4,
        sky: Option<SkyColors>,
        time: f32,
        screen: (u32, u32),
    ) -> WaterUniform {
        let c = |v: Vec3| space.color(v);
        let tinted = self.colors(sky.map_or(Vec3::ONE, |s| s.water_multiplier));
        let s = sky.unwrap_or(SkyColors {
            horizon: tinted.reflection,
            upper: tinted.reflection,
            lower: tinted.reflection,
            water_multiplier: Vec3::ONE,
        });
        let layer = |l: &WaterLayer| [l.velocity.x, l.velocity.y, l.scale, l.amplitude];
        let d = &self.depth;
        WaterUniform {
            inv_view_proj: inv_view_proj.to_cols_array_2d(),
            shallow: c(tinted.shallow).extend(self.fog_near).to_array(),
            deep: c(tinted.deep).extend(self.fog_far).to_array(),
            reflection: c(tinted.reflection).extend(self.fog_amount).to_array(),
            sky_horizon: c(s.horizon).extend(self.reflectivity).to_array(),
            sky_upper: c(s.upper).extend(self.sun_specular_power).to_array(),
            sky_lower: c(s.lower)
                .extend(f32::from(u8::from(sky.is_some())))
                .to_array(),
            params: [self.fresnel_amount, self.sun_specular_magnitude, 0.0, time],
            screen: [screen.0 as f32, screen.1 as f32, 1.0, 0.0],
            distortion: [
                self.reflection_magnitude,
                self.refraction_magnitude * REFRACTION_SCALE,
                REFRACTION_REFERENCE_DISTANCE,
                0.0,
            ],
            depth: [d.reflections, d.refraction, d.normals, d.specular],
            layers: [
                layer(&self.layers[0]),
                layer(&self.layers[1]),
                layer(&self.layers[2]),
            ],
        }
    }
}

/// CPU twin of `fs_water` for one pixel: the (refracted) scene colour
/// `scene` behind water `depth` units deep, seen along a path of `path`
/// units under the surface, with body colour `body`, rendered reflection
/// `rendered` (scene or sky), reflection colour `reflection` and
/// `n_dot_v`. Returns the final colour.
#[allow(clippy::too_many_arguments)]
pub fn composite(
    style: &WaterStyle,
    scene: Vec3,
    body: Vec3,
    rendered: Vec3,
    reflection: Vec3,
    depth: f32,
    path: f32,
    n_dot_v: f32,
) -> Vec3 {
    let shore = (depth / SHORE_FADE).clamp(0.0, 1.0);
    let fog = style.fog(path);
    let f = style.fresnel(n_dot_v) * shore * style.at_depth(style.depth.reflections, depth);
    let under = scene.lerp(body, fog);
    under.lerp(style.reflected(reflection, rendered), f)
}

/// Whether the eye at `eye` sees the water surface point `at` from below:
/// it lies behind the surface's plane there. `normal` is the surface
/// normal, turned to face up (water surfaces face the sky whichever way
/// a mesh's normals were authored; a zero normal is taken as straight
/// up). Comparing the eye height with the point's would hide the parts
/// of a sloped or stepped mesh above eye height though their top faces
/// the eye (#116). CPU twin of `seen_from_below` in `water.wgsl`.
pub fn seen_from_below(normal: Vec3, at: Vec3, eye: Vec3) -> bool {
    let n = if normal.length_squared() < 1e-12 {
        Vec3::Z
    } else if normal.z < 0.0 {
        -normal
    } else {
        normal
    };
    n.dot(eye - at) < 0.0
}

/// The share of the surface seen from below that mirrors the water's own
/// depths rather than showing what is above it, for a view ray making
/// angle `acos(cos_water)` with the normal inside the water: 1 beyond the
/// critical angle (total internal reflection, about 48.75 degrees),
/// Schlick's approximation of Fresnel's reflectance before it, taken with
/// the cosine of the refracted angle as for a ray leaving the denser
/// medium. CPU twin of `from_below` in `water.wgsl`.
pub fn from_below(cos_water: f32) -> f32 {
    let c = cos_water.clamp(0.0, 1.0);
    let sin2_air = (1.0 - c * c) * WATER_INDEX * WATER_INDEX;
    if sin2_air >= 1.0 {
        return 1.0;
    }
    let cos_air = (1.0 - sin2_air).sqrt();
    AIR_WATER_F0 + (1.0 - AIR_WATER_F0) * (1.0 - cos_air).powi(5)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uniform_size_is_a_multiple_of_16() {
        assert_eq!(size_of::<WaterUniform>(), 64 + 10 * 16 + 3 * 16);
        assert_eq!(size_of::<WaterUniform>() % 16, 0);
    }

    #[test]
    fn plane_model_maps_the_unit_quad_to_the_rectangle() {
        let p = WaterPlane {
            min: Vec2::new(4096.0, -8192.0),
            max: Vec2::new(8192.0, -4096.0),
            height: -12.5,
            style: Default::default(),
        };
        let m = p.model();
        assert_eq!(
            m.transform_point3(Vec3::new(0.0, 0.0, 0.0)),
            Vec3::new(4096.0, -8192.0, -12.5)
        );
        assert_eq!(
            m.transform_point3(Vec3::new(1.0, 1.0, 0.0)),
            Vec3::new(8192.0, -4096.0, -12.5)
        );
    }

    fn sky() -> SkyColors {
        SkyColors {
            horizon: Vec3::splat(0.8),
            upper: Vec3::splat(0.4),
            lower: Vec3::splat(0.6),
            water_multiplier: Vec3::ONE,
        }
    }

    #[test]
    fn uniform_carries_style_and_sky() {
        let st = WaterStyle {
            fog_near: -10.0,
            fog_far: 150.0,
            fog_amount: 0.7,
            sun_specular_power: 70.0,
            reflection_magnitude: 0.42,
            refraction_magnitude: 40.0,
            depth: DepthProperties {
                reflections: 0.3,
                refraction: 0.95,
                normals: 0.1,
                specular: 0.9,
            },
            ..WaterStyle::default()
        };
        let u = st.uniform(
            ShadingSpace::Gamma,
            Mat4::IDENTITY,
            Some(sky()),
            3.0,
            (1280, 720),
        );
        assert_eq!(
            (u.shallow[3], u.deep[3], u.reflection[3]),
            (-10.0, 150.0, 0.7)
        );
        assert_eq!(u.sky_upper, [0.4, 0.4, 0.4, 70.0]);
        assert_eq!(u.sky_lower[3], 1.0);
        assert_eq!(u.params[3], 3.0);
        assert_eq!(u.screen, [1280.0, 720.0, 1.0, 0.0]);
        assert_eq!(u.distortion[0], 0.42);
        assert!((u.distortion[1] - 40.0 * REFRACTION_SCALE).abs() < 1e-9);
        assert_eq!(u.depth, [0.3, 0.95, 0.1, 0.9]);
        let none = st.uniform(ShadingSpace::Gamma, Mat4::IDENTITY, None, 0.0, (1, 1));
        assert_eq!(none.sky_lower[3], 0.0);
        assert_eq!(none.sky_horizon[..3], none.reflection[..3]);
    }

    #[test]
    fn the_weather_water_multiplier_tints_the_water_colours() {
        let st = WaterStyle {
            shallow: Vec3::new(0.2, 0.4, 0.6),
            deep: Vec3::new(0.1, 0.1, 0.1),
            reflection: Vec3::new(0.5, 0.5, 0.5),
            ..WaterStyle::default()
        };
        // SkyrimClear at night: (31, 63, 75).
        let night = Vec3::new(31.0, 63.0, 75.0) / 255.0;
        let c = st.colors(night);
        assert!((c.shallow - st.shallow * night).length() < 1e-6);
        assert!((c.deep - st.deep * night).length() < 1e-6);
        assert!((c.reflection - st.reflection * night).length() < 1e-6);
        let u = st.uniform(
            ShadingSpace::Gamma,
            Mat4::IDENTITY,
            Some(SkyColors {
                water_multiplier: night,
                ..sky()
            }),
            0.0,
            (1, 1),
        );
        assert!((Vec3::from_slice(&u.shallow[..3]) - c.shallow).length() < 1e-6);
        assert!((Vec3::from_slice(&u.reflection[..3]) - c.reflection).length() < 1e-6);
        // White leaves the record's colours; so does an interior (no sky).
        assert_eq!(st.colors(Vec3::ONE).shallow, st.shallow);
        let inside = st.uniform(ShadingSpace::Gamma, Mat4::IDENTITY, None, 0.0, (1, 1));
        assert_eq!(Vec3::from_slice(&inside.deep[..3]), st.deep);
    }

    /// `DefaultWater` (Update.esm): fog -10..150, amount 0.7, fresnel 0.1,
    /// reflectivity 0.8, depth properties 0.3, 0.95, 0.1, 0.9.
    fn default_water() -> WaterStyle {
        WaterStyle {
            fog_near: -10.0,
            fog_far: 150.0,
            fog_amount: 0.7,
            fresnel_amount: 0.1,
            reflectivity: 0.8,
            depth: DepthProperties {
                reflections: 0.3,
                refraction: 0.95,
                normals: 0.1,
                specular: 0.9,
            },
            ..WaterStyle::default()
        }
    }

    #[test]
    fn shallow_water_shows_its_bed() {
        // The #106 pond: about 30 units deep, seen at 25 degrees down
        // (a path of 30 / sin 25 = 71 units under water).
        let st = default_water();
        let bed = Vec3::new(0.4, 0.3, 0.2);
        let body = Vec3::new(0.05, 0.05, 0.03);
        let sky = Vec3::splat(0.7);
        let c = composite(
            &st,
            bed,
            body,
            sky,
            st.reflection,
            30.0,
            71.0,
            25f32.to_radians().sin(),
        );
        // Mostly the bed: less than half of it is replaced.
        let kept = (c - body).length() / (bed - body).length();
        assert!(kept > 0.5, "bed kept {kept}");
        // And it is tinted, not left untouched.
        assert!(c.x < bed.x - 0.05);
    }

    #[test]
    fn deep_water_turns_to_the_body_colour_up_to_the_fog_amount() {
        let st = default_water();
        assert_eq!(st.fog(10_000.0), 0.7);
        assert_eq!(st.fog(-50.0), 0.0);
        assert!((st.fog(70.0) - 0.35).abs() < 1e-6);
        // Looking straight down, the reflection is only the base fresnel.
        assert!((st.fresnel(1.0) - 0.1).abs() < 1e-6);
        // At grazing angles the reflection takes over.
        assert!(st.fresnel(0.0) > 0.99);
    }

    #[test]
    fn reflectivity_blends_the_reflection_colour_toward_the_rendered_reflection() {
        let st = default_water();
        let colour = Vec3::new(0.4, 0.5, 0.6);
        let scene = Vec3::new(1.0, 0.0, 0.0);
        let r = st.reflected(colour, scene);
        assert!((r - (colour * 0.2 + scene * 0.8)).length() < 1e-6);
        let mirror = WaterStyle {
            reflectivity: 1.0,
            ..default_water()
        };
        assert_eq!(mirror.reflected(colour, scene), scene);
        let solid = WaterStyle {
            reflectivity: 0.0,
            ..default_water()
        };
        assert_eq!(solid.reflected(colour, scene), colour);
    }

    #[test]
    fn depth_properties_are_the_share_left_at_the_shore() {
        let st = default_water();
        // Normals 0.1: a tenth of the ripples at the shore line, all of
        // them from the far fog plane (150) down.
        assert!((st.at_depth(st.depth.normals, 0.0) - 0.1).abs() < 1e-6);
        assert!((st.at_depth(st.depth.normals, 75.0) - 0.55).abs() < 1e-6);
        assert_eq!(st.at_depth(st.depth.normals, 400.0), 1.0);
        // A share of 1 is full strength everywhere.
        assert_eq!(st.at_depth(1.0, 0.0), 1.0);
    }

    #[test]
    fn grazing_views_of_deep_water_mirror_the_rendered_scene() {
        let st = default_water();
        let scene_above = Vec3::new(0.9, 0.2, 0.1);
        let c = composite(
            &st,
            Vec3::ZERO,
            Vec3::splat(0.05),
            scene_above,
            st.reflection,
            500.0,
            5000.0,
            0.0,
        );
        let expect = st.reflected(st.reflection, scene_above);
        assert!((c - expect).length() < 1e-4, "{c} vs {expect}");
    }

    #[test]
    fn the_shore_line_has_no_reflection_rim() {
        let st = default_water();
        let bed = Vec3::new(0.4, 0.3, 0.2);
        let c = composite(&st, bed, Vec3::ZERO, Vec3::ONE, Vec3::ONE, 0.0, 0.0, 0.1);
        // At depth 0: only the near-plane fog (10 / 160 * 0.7), no sky.
        assert!((c - bed).length() < 0.05, "{c}");
    }

    #[test]
    fn a_flat_plane_is_seen_from_below_only_under_it() {
        let up = Vec3::Z;
        let at = Vec3::new(0.0, 0.0, 100.0);
        assert!(!seen_from_below(up, at, Vec3::new(500.0, 0.0, 300.0)));
        assert!(seen_from_below(up, at, Vec3::new(500.0, 0.0, -50.0)));
    }

    /// #116: a sloped or stepped water mesh (a mineral pool terrace, a
    /// stream running downhill) is seen from above where the eye is in
    /// front of its surface, even below the fragment's height.
    #[test]
    fn a_sloped_surface_above_eye_height_is_seen_from_above() {
        // A stream face rising toward +y at 30 degrees.
        let n = Vec3::new(0.0, -0.5, 0.866).normalize();
        let at = Vec3::new(0.0, 0.0, 150.0);
        // Downstream, lower than the fragment, looking up at the face.
        let eye = Vec3::new(0.0, -600.0, 100.0);
        assert!(eye.z < at.z);
        assert!(!seen_from_below(n, at, eye));
        // Under the face.
        assert!(seen_from_below(n, at, Vec3::new(0.0, 100.0, 120.0)));
    }

    /// Water meshes face up whichever way their normals were authored.
    #[test]
    fn a_downward_mesh_normal_counts_as_up() {
        let at = Vec3::new(0.0, 0.0, 100.0);
        let above = Vec3::new(0.0, 0.0, 400.0);
        assert!(!seen_from_below(-Vec3::Z, at, above));
        assert!(seen_from_below(-Vec3::Z, at, Vec3::new(0.0, 0.0, 0.0)));
        // A degenerate normal falls back to up.
        assert!(!seen_from_below(Vec3::ZERO, at, above));
    }

    fn plane(min: (f32, f32), max: (f32, f32), height: f32) -> WaterPlane {
        WaterPlane {
            min: Vec2::new(min.0, min.1),
            max: Vec2::new(max.0, max.1),
            height,
            style: Arc::default(),
        }
    }

    #[test]
    fn the_eye_is_submerged_below_the_surface_inside_the_rectangle() {
        let p = plane((0.0, 0.0), (4096.0, 4096.0), 100.0);
        assert!(p.submerges(Vec3::new(10.0, 10.0, 99.0)));
        assert!(!p.submerges(Vec3::new(10.0, 10.0, 100.0)));
        assert!(!p.submerges(Vec3::new(10.0, 10.0, 101.0)));
        // Under the surface's height but outside the rectangle: dry.
        assert!(!p.submerges(Vec3::new(-1.0, 10.0, 0.0)));
        assert!(!p.submerges(Vec3::new(10.0, 4097.0, 0.0)));
        // Far below still counts: the water has no floor.
        assert!(p.submerges(Vec3::new(4096.0, 0.0, -9000.0)));
    }

    #[test]
    fn related_waters_follow_the_hour_and_the_depth() {
        let r = [Some("day"), Some("night"), Some("under")];
        assert_eq!(pick_related(&r, false, false), Some("day"));
        assert_eq!(pick_related(&r, true, false), Some("night"));
        // Submerged wins over the hour.
        assert_eq!(pick_related(&r, false, true), Some("under"));
        assert_eq!(pick_related(&r, true, true), Some("under"));
        // Without an underwater water the hour still picks.
        let r = [Some("day"), Some("night"), None];
        assert_eq!(pick_related(&r, true, true), Some("night"));
        // A missing one keeps the water type itself.
        let r = [None, Some("night"), None];
        assert_eq!(pick_related(&r, false, false), None);
        assert_eq!(pick_related(&[None::<u8>; 3], true, true), None);
    }

    #[test]
    fn under_water_fog_runs_from_shallow_to_deep_colour_up_to_the_amount() {
        let style = WaterStyle {
            shallow: Vec3::new(0.2, 0.4, 0.4),
            deep: Vec3::new(0.0, 0.1, 0.1),
            under_fog: UnderFog {
                amount: 0.9,
                near: -1400.0,
                far: 2000.0,
            },
            ..WaterStyle::default()
        };
        let fog = style.under_water_fog(Vec3::ONE);
        let (c, a) = fog.at(-1400.0);
        assert_eq!((c, a), (style.shallow, 0.0));
        let (c, a) = fog.at(5000.0);
        assert_eq!(c, style.deep);
        assert!((a - 0.9).abs() < 1e-6);
        // Already misty at the eye: the near plane is behind it.
        assert!(fog.at(0.0).1 > 0.3);
        // The weather's water multiplier tints it like the surface.
        let tinted = style.under_water_fog(Vec3::new(1.0, 0.5, 0.0));
        assert_eq!(tinted.far_color, Vec3::new(0.0, 0.05, 0.0));
        // No fog amount: no fog at all (0 must not read as "no limit").
        let none = WaterStyle {
            under_fog: UnderFog {
                amount: 0.0,
                ..style.under_fog
            },
            ..style
        };
        assert!(none.under_water_fog(Vec3::ONE).at(1.0e5).1 < 1e-3);
    }

    #[test]
    fn the_surface_seen_from_below_shows_the_sky_in_a_cone_and_mirrors_outside() {
        // Straight up: nearly all transmitted.
        assert!(from_below(1.0) < 0.03);
        // The critical angle is asin(1 / 1.33) = 48.75 degrees.
        let critical = (1.0 / WATER_INDEX).asin();
        assert!(from_below(critical.cos() + 0.01) < 1.0);
        assert!(from_below(critical.cos() + 0.01) > 0.2);
        assert_eq!(from_below(critical.cos() - 0.01), 1.0);
        // Grazing: total internal reflection.
        assert_eq!(from_below(0.0), 1.0);
        // Monotonic toward the critical angle.
        assert!(from_below(0.9) < from_below(0.7));
    }

    #[test]
    fn related_styles_are_listed_with_the_style() {
        let night = Arc::new(WaterStyle {
            name: "Night".into(),
            ..WaterStyle::default()
        });
        let s = WaterStyle {
            name: "Day".into(),
            related: RelatedWaters {
                nighttime: Some(night),
                ..RelatedWaters::default()
            },
            ..WaterStyle::default()
        };
        let names: Vec<&str> = s.with_related().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["Night", "Day"]);
    }
}

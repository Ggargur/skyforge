//! CPU side of the water pass: water styles (what a `WATR` record tells the
//! shader), planes, and the uniform block `water.wgsl` reads.
//!
//! Shading model. The `WATR` fields are named after xEdit (see
//! `sky_records::water`); the way they combine is not public, so the maths
//! below is a plain reading of the field names, not the original's shader:
//!
//! ```text
//! path      = distance the view ray travels under the surface to the scene
//!             behind it (depth buffer; "far" where nothing was drawn)
//! depth     = surface z - scene z           (vertical, 0 at the shore)
//! fog       = fog amount * saturate((path - fog near) / (fog far - fog near))
//! body      = mix(shallow, deep, saturate(depth / fog far)) * light
//! N         = normalise(sum_i amplitude_i * noise_normal(xy / uv scale_i + velocity_i * t))
//! F         = reflectivity * (fresnel + (1 - fresnel) * (1 - N.V)^5)
//! reflected = sky colour toward reflect(V, N), tinted by the reflection colour
//! shore     = saturate(depth / SHORE_FADE)  (fades reflections into the bank)
//! under     = mix(scene, body, fog)         (the scene comes from blending)
//! colour    = mix(under, reflected, F * shore) + sun specular * shore
//! ```
//!
//! Seen from below (eye under the surface) fog and shore are 0, so the
//! surface is clear: the under-water fog (`DNAM` 140..148) is not modelled.
//!
//! The pass blends premultiplied: the fragment writes
//! `body * fog * (1 - F) + reflected * F + specular` with alpha
//! `1 - (1 - fog) * (1 - F)`, so shallow water shows its bed and only the
//! deep or distant water turns to the body colour. [`composite`] is the
//! same arithmetic on the CPU, for tests.
//!
//! Colours are authored gamma-encoded like every other colour; the caller
//! converts them for the shading space through [`WaterStyle::uniform`].

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec2, Vec3};

use crate::lights::ShadingSpace;

/// Vertical depth (world units) over which reflections and specular fade in
/// from the shore line, so the bank shows no bright rim.
pub const SHORE_FADE: f32 = 8.0;

/// Path length used where the depth buffer holds nothing (sky, void).
pub const NO_SCENE_PATH: f32 = 1.0e5;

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
    /// Scales the fresnel term.
    pub reflectivity: f32,
    pub sun_specular_power: f32,
    pub sun_specular_magnitude: f32,
    pub layers: [WaterLayer; 3],
    /// Normalised path of the noise (normal map) texture.
    pub noise_texture: Option<String>,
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
            sun_specular_power: 1000.0,
            sun_specular_magnitude: 1.0,
            layers: [WaterLayer {
                velocity: Vec2::new(0.002, 0.0),
                scale: 1.0 / 1024.0,
                amplitude: 0.5,
            }; 3],
            noise_texture: None,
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
    /// rgb shallow colour, w fog near.
    pub shallow: [f32; 4],
    /// rgb deep colour, w fog far.
    pub deep: [f32; 4],
    /// rgb reflection colour, w fog amount.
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
    /// Viewport width, height.
    pub screen: [f32; 4],
    /// Per layer: xy scroll velocity, z scale, w amplitude.
    pub layers: [[f32; 4]; 3],
}

/// The sky colours the water reflects.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkyColors {
    pub horizon: Vec3,
    pub upper: Vec3,
    pub lower: Vec3,
}

impl WaterStyle {
    /// Fog over a view-ray path of `path` world units under the surface.
    pub fn fog(&self, path: f32) -> f32 {
        let span = (self.fog_far - self.fog_near).max(1.0);
        ((path - self.fog_near) / span).clamp(0.0, 1.0) * self.fog_amount
    }

    /// Fresnel reflectance for `n_dot_v` (cosine between the normal and
    /// the view direction).
    pub fn fresnel(&self, n_dot_v: f32) -> f32 {
        let f0 = self.fresnel_amount;
        ((f0 + (1.0 - f0) * (1.0 - n_dot_v.clamp(0.0, 1.0)).powi(5)) * self.reflectivity)
            .clamp(0.0, 1.0)
    }

    /// Builds the uniform for one frame. `sky` is the current sky (none in
    /// interiors: the reflection colour is used alone).
    pub fn uniform(
        &self,
        space: ShadingSpace,
        inv_view_proj: Mat4,
        sky: Option<SkyColors>,
        time: f32,
        screen: (u32, u32),
    ) -> WaterUniform {
        let c = |v: Vec3| space.color(v);
        let s = sky.unwrap_or(SkyColors {
            horizon: self.reflection,
            upper: self.reflection,
            lower: self.reflection,
        });
        let layer = |l: &WaterLayer| [l.velocity.x, l.velocity.y, l.scale, l.amplitude];
        WaterUniform {
            inv_view_proj: inv_view_proj.to_cols_array_2d(),
            shallow: c(self.shallow).extend(self.fog_near).to_array(),
            deep: c(self.deep).extend(self.fog_far).to_array(),
            reflection: c(self.reflection).extend(self.fog_amount).to_array(),
            sky_horizon: c(s.horizon).extend(self.reflectivity).to_array(),
            sky_upper: c(s.upper).extend(self.sun_specular_power).to_array(),
            sky_lower: c(s.lower)
                .extend(f32::from(u8::from(sky.is_some())))
                .to_array(),
            params: [self.fresnel_amount, self.sun_specular_magnitude, 0.0, time],
            screen: [screen.0 as f32, screen.1 as f32, 0.0, 0.0],
            layers: [
                layer(&self.layers[0]),
                layer(&self.layers[1]),
                layer(&self.layers[2]),
            ],
        }
    }
}

/// CPU twin of the blend `fs_water` sets up, for one pixel: the scene
/// colour `scene` behind water `depth` units deep, seen along a path of
/// `path` units under the surface, with body colour `body`, reflected
/// colour `reflected` and `n_dot_v`. Returns the final colour.
pub fn composite(
    style: &WaterStyle,
    scene: Vec3,
    body: Vec3,
    reflected: Vec3,
    depth: f32,
    path: f32,
    n_dot_v: f32,
) -> Vec3 {
    let shore = (depth / SHORE_FADE).clamp(0.0, 1.0);
    let fog = style.fog(path);
    let f = style.fresnel(n_dot_v) * shore;
    let src = body * fog * (1.0 - f) + reflected * f;
    let alpha = 1.0 - (1.0 - fog) * (1.0 - f);
    src + scene * (1.0 - alpha)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uniform_size_is_a_multiple_of_16() {
        assert_eq!(size_of::<WaterUniform>(), 64 + 8 * 16 + 3 * 16);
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

    #[test]
    fn uniform_carries_style_and_sky() {
        let st = WaterStyle {
            fog_near: -10.0,
            fog_far: 150.0,
            fog_amount: 0.7,
            sun_specular_power: 70.0,
            ..WaterStyle::default()
        };
        let sky = SkyColors {
            horizon: Vec3::splat(0.8),
            upper: Vec3::splat(0.4),
            lower: Vec3::splat(0.6),
        };
        let u = st.uniform(
            ShadingSpace::Gamma,
            Mat4::IDENTITY,
            Some(sky),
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
        let none = st.uniform(ShadingSpace::Gamma, Mat4::IDENTITY, None, 0.0, (1, 1));
        assert_eq!(none.sky_lower[3], 0.0);
        assert_eq!(none.sky_horizon[..3], none.reflection[..3]);
    }

    /// `DefaultWater` (Update.esm): fog -10..150, amount 0.7, fresnel 0.1,
    /// reflectivity 0.8.
    fn default_water() -> WaterStyle {
        WaterStyle {
            fog_near: -10.0,
            fog_far: 150.0,
            fog_amount: 0.7,
            fresnel_amount: 0.1,
            reflectivity: 0.8,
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
        let c = composite(&st, bed, body, sky, 30.0, 71.0, 25f32.to_radians().sin());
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
        assert!((st.fresnel(1.0) - 0.08).abs() < 1e-6);
        // At grazing angles the reflection takes over.
        assert!(st.fresnel(0.0) > 0.79);
    }

    #[test]
    fn the_shore_line_has_no_reflection_rim() {
        let st = default_water();
        let bed = Vec3::new(0.4, 0.3, 0.2);
        let c = composite(&st, bed, Vec3::ZERO, Vec3::ONE, 0.0, 0.0, 0.1);
        // At depth 0: only the near-plane fog (10 / 160 * 0.7), no sky.
        assert!((c - bed).length() < 0.05, "{c}");
    }
}

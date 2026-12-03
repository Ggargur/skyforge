//! CPU side of the water pass: water styles (what a `WATR` record tells the
//! shader), planes, and the uniform block `water.wgsl` reads.
//!
//! Shading model (first pass; the original's exact maths is not public, the
//! mapping of `WATR` fields marked "guess" in `sky_records::water` is
//! reused here):
//!
//! ```text
//! thickness = water surface z - scene z below it   (depth buffer, 0 at the shore)
//! depth_t   = 1 - exp(-thickness / depth_range)
//! body      = mix(shallow, deep, depth_t) * light
//! N         = normalise(sum_i amplitude_i * noise_normal(uv_i + velocity_i * t))
//! F         = fresnel(N . V)            Schlick, scaled by reflectivity
//! reflected = sky colour toward reflect(V, N), tinted by the reflection colour
//! colour    = mix(body, reflected, F) + sun specular
//! alpha     = shore fade * mix(0.35, 1, depth_t), raised to F
//! ```
//!
//! Colours are authored gamma-encoded like every other colour; the caller
//! converts them for the shading space through [`WaterStyle::uniform`].

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec2, Vec3};

use crate::lights::ShadingSpace;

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
    /// World units of water over which shallow turns deep.
    pub depth_range: f32,
    /// Water fog (near and far distance from the eye, amount).
    pub fog_near: f32,
    pub fog_far: f32,
    pub fog_amount: f32,
    pub fresnel_amount: f32,
    pub reflectivity: f32,
    pub specular_power: f32,
    /// 0..1 base opacity of deep water.
    pub opacity: f32,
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
            depth_range: 256.0,
            fog_near: 0.0,
            fog_far: 1500.0,
            fog_amount: 0.5,
            fresnel_amount: 0.1,
            reflectivity: 0.5,
            specular_power: 90.0,
            opacity: 0.9,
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
    /// rgb shallow colour, w depth range.
    pub shallow: [f32; 4],
    /// rgb deep colour, w fog amount.
    pub deep: [f32; 4],
    /// rgb reflection colour, w fresnel amount.
    pub reflection: [f32; 4],
    /// rgb horizon sky colour, w reflectivity.
    pub sky_horizon: [f32; 4],
    /// rgb upper sky colour, w sun specular power.
    pub sky_upper: [f32; 4],
    /// rgb lower sky colour, w 1 when a sky colour is known.
    pub sky_lower: [f32; 4],
    /// x fog near, y fog far, z opacity, w time in seconds.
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
            shallow: c(self.shallow).extend(self.depth_range).to_array(),
            deep: c(self.deep).extend(self.fog_amount).to_array(),
            reflection: c(self.reflection).extend(self.fresnel_amount).to_array(),
            sky_horizon: c(s.horizon).extend(self.reflectivity).to_array(),
            sky_upper: c(s.upper).extend(self.specular_power).to_array(),
            sky_lower: c(s.lower)
                .extend(f32::from(u8::from(sky.is_some())))
                .to_array(),
            params: [self.fog_near, self.fog_far, self.opacity, time],
            screen: [screen.0 as f32, screen.1 as f32, 0.0, 0.0],
            layers: [
                layer(&self.layers[0]),
                layer(&self.layers[1]),
                layer(&self.layers[2]),
            ],
        }
    }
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
            depth_range: 300.0,
            specular_power: 70.0,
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
        assert_eq!(u.shallow[3], 300.0);
        assert_eq!(u.sky_upper, [0.4, 0.4, 0.4, 70.0]);
        assert_eq!(u.sky_lower[3], 1.0);
        assert_eq!(u.params[3], 3.0);
        let none = st.uniform(ShadingSpace::Gamma, Mat4::IDENTITY, None, 0.0, (1, 1));
        assert_eq!(none.sky_lower[3], 0.0);
        assert_eq!(none.sky_horizon[..3], none.reflection[..3]);
    }
}

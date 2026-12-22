//! CPU side of the sky pass: per-frame sky parameters and the uniform block
//! the sky shader reads.
//!
//! The dome is built from the climate's sky NIFs (`BSSkyShaderProperty`
//! shapes, see [`crate::model::SkyKind`]); everything that changes with the
//! hour and the weather arrives as a [`SkyFrame`].
//!
//! Colour rules (public nif.xml data plus measurement of the vanilla meshes,
//! checked in `tests/it/real_data.rs`):
//!
//! * atmosphere: vertex colour `rgb` are weights of the horizon (red), lower
//!   (green) and upper (blue) sky colours, vertex alpha fades the dome out
//!   below the horizon;
//! * clouds: `texture * layer colour`, alpha `texture.a * vertex alpha *
//!   layer alpha`; cloud layer `i` of the weather is the `i`-th cloud shape
//!   of the cloud NIF in file order;
//! * stars: additive `texture * stars colour`;
//! * sun and glare: additive camera-facing quads toward the sun.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

use crate::lights::ShadingSpace;

/// Radius the dome models are scaled to (world units around the eye).
pub const DOME_RADIUS: f32 = 480.0;

/// Distance of the sun quads from the eye.
pub const SUN_DISTANCE: f32 = 400.0;

/// Half-size of the sun disc and of its glare, as angular tangents.
pub const SUN_HALF_SIZE: f32 = 0.6;
pub const GLARE_HALF_SIZE: f32 = 1.6;

/// One weather cloud layer for this frame.
#[derive(Debug, Clone, PartialEq)]
pub struct CloudFrame {
    /// Weather layer index (= index of the cloud shape in the cloud NIF).
    pub layer: usize,
    /// Normalised texture path (must be uploaded with `upload_texture`).
    pub texture: String,
    pub color: Vec3,
    pub alpha: f32,
    /// Accumulated scroll in UV units.
    pub uv_offset: [f32; 2],
}

/// The sun disc and its glare for this frame.
#[derive(Debug, Clone, PartialEq)]
pub struct SunFrame {
    /// Unit vector toward the sun.
    pub to_sun: Vec3,
    pub disc_color: Vec3,
    pub glare_color: Vec3,
    pub texture: String,
    pub glare_texture: String,
}

/// Everything the sky pass needs for one frame.
#[derive(Debug, Clone, PartialEq)]
pub struct SkyFrame {
    pub upper: Vec3,
    pub lower: Vec3,
    pub horizon: Vec3,
    pub stars: Vec3,
    /// The weather's water multiplier (`WTHR` `NAM0` slot 14), tinting
    /// the water's colours; white leaves them as authored.
    pub water_multiplier: Vec3,
    pub clouds: Vec<CloudFrame>,
    pub sun: Option<SunFrame>,
}

impl Default for SkyFrame {
    fn default() -> Self {
        SkyFrame {
            upper: Vec3::ZERO,
            lower: Vec3::ZERO,
            horizon: Vec3::ZERO,
            stars: Vec3::ZERO,
            water_multiplier: Vec3::ONE,
            clouds: Vec::new(),
            sun: None,
        }
    }
}

/// Shader kind codes, mirrored by `sky.wgsl`.
pub mod code {
    pub const ATMOSPHERE: f32 = 0.0;
    pub const CLOUDS: f32 = 1.0;
    pub const STARS: f32 = 2.0;
    pub const BILLBOARD: f32 = 3.0;
    pub const DISC: f32 = 4.0;
}

/// Per-draw uniform block (mirrored by `Sky` in `sky.wgsl`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct SkyUniform {
    /// Tint (clouds, stars, sun) or the upper sky colour.
    pub c0: [f32; 4],
    /// Lower sky colour.
    pub c1: [f32; 4],
    /// Horizon colour.
    pub c2: [f32; 4],
    /// uv offset xy, scale zw.
    pub uv: [f32; 4],
    /// Billboard: unit direction to the sun xyz, half-size w.
    pub dir: [f32; 4],
    /// x kind code, y alpha, z position scale.
    pub params: [f32; 4],
    pub model: [[f32; 4]; 4],
}

impl SkyUniform {
    pub fn new(kind: f32) -> SkyUniform {
        SkyUniform {
            c0: [1.0; 4],
            c1: [0.0; 4],
            c2: [0.0; 4],
            uv: [0.0, 0.0, 1.0, 1.0],
            dir: [0.0, 0.0, 1.0, 0.0],
            params: [kind, 1.0, 1.0, 0.0],
            model: Mat4::IDENTITY.to_cols_array_2d(),
        }
    }
}

/// An authored (gamma-encoded) colour as the shader wants it in `space`.
pub fn color4(space: ShadingSpace, c: Vec3) -> [f32; 4] {
    space.color(c).extend(1.0).to_array()
}

/// Scale that brings a model whose farthest vertex (from the origin, in model
/// space) is `radius` out to [`DOME_RADIUS`]. Zero-sized models stay as they
/// are.
pub fn dome_scale(radius: f32) -> f32 {
    if radius > 1e-3 {
        DOME_RADIUS / radius
    } else {
        1.0
    }
}

/// Orthonormal frame of a sun quad facing the eye: `(right, up)` for the unit
/// direction `d` toward the sun, Z being world up. The twin of the
/// construction in `vs_billboard`.
pub fn billboard_axes(d: Vec3) -> (Vec3, Vec3) {
    let helper = if d.z.abs() > 0.999 { Vec3::X } else { Vec3::Z };
    let right = helper.cross(d).normalize();
    let up = d.cross(right);
    (right, up)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uniform_is_16_byte_aligned_and_sized() {
        assert_eq!(size_of::<SkyUniform>(), 6 * 16 + 64);
        assert_eq!(size_of::<SkyUniform>() % 16, 0);
    }

    #[test]
    fn dome_scale_brings_stars_out_to_the_dome() {
        assert!((dome_scale(15.0) * 15.0 - DOME_RADIUS).abs() < 1e-3);
        assert_eq!(dome_scale(0.0), 1.0);
        assert!((dome_scale(500.0) - 0.96).abs() < 1e-6);
    }

    #[test]
    fn billboard_axes_are_orthonormal_and_face_the_sun() {
        for d in [
            Vec3::X,
            Vec3::new(0.3, -0.5, 0.8).normalize(),
            Vec3::Z,
            -Vec3::Y,
        ] {
            let (r, u) = billboard_axes(d);
            assert!((r.length() - 1.0).abs() < 1e-5 && (u.length() - 1.0).abs() < 1e-5);
            assert!(r.dot(u).abs() < 1e-5 && r.dot(d).abs() < 1e-5 && u.dot(d).abs() < 1e-5);
        }
        // Up stays toward the sky for a sun above the horizon.
        let (_, u) = billboard_axes(Vec3::new(1.0, 0.0, 0.3).normalize());
        assert!(u.z > 0.0);
    }

    #[test]
    fn nam0_sun_colour_maps_to_the_shader_in_rgb_order() {
        // Vanilla DefaultWeather-style day sun (79, 72, 66), via the same
        // byte to float conversion the model uses.
        let c = Vec3::new(79.0, 72.0, 66.0) / 255.0;
        let u = color4(ShadingSpace::Gamma, c);
        assert_eq!(u, [79.0 / 255.0, 72.0 / 255.0, 66.0 / 255.0, 1.0]);
        assert!(
            u[0] > u[1] && u[1] > u[2],
            "warm grey: red >= green >= blue"
        );
        // Sky colours use the same path: red stays in slot 0.
        assert_eq!(
            color4(ShadingSpace::Gamma, Vec3::new(1.0, 0.0, 0.0))[..3],
            [1.0, 0.0, 0.0]
        );
        assert_eq!(
            color4(ShadingSpace::Gamma, Vec3::new(0.0, 0.0, 1.0))[..3],
            [0.0, 0.0, 1.0]
        );
    }

    #[test]
    fn colours_follow_the_shading_space() {
        assert_eq!(color4(ShadingSpace::Gamma, Vec3::splat(0.5))[0], 0.5);
        assert!(color4(ShadingSpace::Linear, Vec3::splat(0.5))[0] < 0.25);
        assert_eq!(SkyUniform::new(code::STARS).params[0], 2.0);
    }
}

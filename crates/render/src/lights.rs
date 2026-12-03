//! Scene lighting, the shading colour space and the per-frame uniform.
//!
//! Colours are authored like the game's (gamma-encoded, as in the ESP
//! records and NIF properties). By default they are used as-is, because
//! the original shades in gamma space; [`ShadingSpace::Linear`] converts
//! them for the optional linear pipeline.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

/// Colour space lighting is computed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ShadingSpace {
    /// The original's model (default): UNORM texture sampling, no colour
    /// conversion, lighting maths on gamma-encoded values, UNORM target.
    #[default]
    Gamma,
    /// Optional, non-default enhancement: colour textures sampled through
    /// sRGB views, colours linearised, linear lighting, sRGB target. Changes
    /// the look (softer mid-tone falloff than the game).
    Linear,
}

impl ShadingSpace {
    /// The render-target format this space needs, derived from a surface
    /// or offscreen base format.
    pub fn target_format(self, base: wgpu::TextureFormat) -> wgpu::TextureFormat {
        match self {
            ShadingSpace::Gamma => base.remove_srgb_suffix(),
            ShadingSpace::Linear => base.add_srgb_suffix(),
        }
    }

    /// Converts an authored (gamma-encoded) colour for the shader.
    pub fn color(self, c: Vec3) -> Vec3 {
        match self {
            ShadingSpace::Gamma => c,
            ShadingSpace::Linear => srgb_to_linear3(c),
        }
    }
}

/// sRGB transfer function, gamma-encoded → linear.
pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// [`srgb_to_linear`] per RGB channel.
pub fn srgb_to_linear3(c: Vec3) -> Vec3 {
    Vec3::new(
        srgb_to_linear(c.x),
        srgb_to_linear(c.y),
        srgb_to_linear(c.z),
    )
}

/// Point lights the shader evaluates per fragment.
pub const MAX_POINT_LIGHTS: usize = 16;

/// A spherical light with a finite radius (attenuation reaches 0 there):
/// `att = saturate(1 - d / radius) ^ falloff`. A negative `color` subtracts
/// light (the game's "negative" lights); the shader clamps the total at 0.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointLight {
    pub position: Vec3,
    pub color: Vec3,
    pub radius: f32,
    /// Falloff exponent (LIGH `DATA`, 1 = linear).
    pub falloff: f32,
}

/// Sun, ambient and local lights.
#[derive(Debug, Clone, PartialEq)]
pub struct Lighting {
    /// Direction the sunlight travels (from the sun toward the scene).
    pub sun_direction: Vec3,
    pub sun_color: Vec3,
    pub ambient: Vec3,
    pub points: Vec<PointLight>,
}

impl Default for Lighting {
    /// Neutral daylight from the upper front-left.
    fn default() -> Self {
        Lighting {
            sun_direction: Vec3::new(-0.4, 0.5, -0.75).normalize(),
            sun_color: Vec3::new(1.0, 0.95, 0.85),
            ambient: Vec3::splat(0.35),
            points: Vec::new(),
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct PointLightRaw {
    /// xyz position, w radius.
    pub position_radius: [f32; 4],
    /// rgb colour, w falloff exponent.
    pub color: [f32; 4],
}

/// Frame uniform block, mirrored by `Frame` in `shader.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct FrameUniform {
    pub view_proj: [[f32; 4]; 4],
    pub eye: [f32; 4],
    /// Unit vector *toward* the sun.
    pub to_sun: [f32; 4],
    pub sun_color: [f32; 4],
    pub ambient: [f32; 4],
    /// x: number of valid point lights; y: 1 when shading is linear
    /// (vertex colours are then linearised in the shader).
    pub counts: [u32; 4],
    pub points: [PointLightRaw; MAX_POINT_LIGHTS],
}

impl Lighting {
    /// Builds the uniform; when there are too many point lights the ones
    /// nearest to `eye` win.
    pub fn uniform(&self, view_proj: Mat4, eye: Vec3, space: ShadingSpace) -> FrameUniform {
        let mut lights: Vec<&PointLight> = self.points.iter().collect();
        lights.sort_by(|a, b| {
            let da = a.position.distance(eye) - a.radius;
            let db = b.position.distance(eye) - b.radius;
            da.total_cmp(&db)
        });
        lights.truncate(MAX_POINT_LIGHTS);
        let mut points = [PointLightRaw::zeroed(); MAX_POINT_LIGHTS];
        for (slot, l) in points.iter_mut().zip(&lights) {
            *slot = PointLightRaw {
                position_radius: l.position.extend(l.radius).to_array(),
                color: space.color(l.color).extend(l.falloff).to_array(),
            };
        }
        let to_sun = (-self.sun_direction).normalize_or(Vec3::Z);
        FrameUniform {
            view_proj: view_proj.to_cols_array_2d(),
            eye: eye.extend(1.0).to_array(),
            to_sun: to_sun.extend(0.0).to_array(),
            sun_color: space.color(self.sun_color).extend(1.0).to_array(),
            ambient: space.color(self.ambient).extend(1.0).to_array(),
            counts: [
                lights.len() as u32,
                u32::from(space == ShadingSpace::Linear),
                0,
                0,
            ],
            points,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uniform_size_is_16_byte_multiple() {
        assert_eq!(size_of::<FrameUniform>() % 16, 0);
        assert_eq!(
            size_of::<FrameUniform>(),
            64 + 5 * 16 + MAX_POINT_LIGHTS * 32
        );
    }

    #[test]
    fn srgb_transfer_matches_reference_points() {
        assert_eq!(srgb_to_linear(0.0), 0.0);
        assert!((srgb_to_linear(1.0) - 1.0).abs() < 1e-6);
        assert!((srgb_to_linear(0.5) - 0.214_041).abs() < 1e-5);
        assert!((srgb_to_linear(0.04) - 0.04 / 12.92).abs() < 1e-7);
    }

    #[test]
    fn gamma_is_the_default_and_keeps_colours_and_unorm_targets() {
        assert_eq!(ShadingSpace::default(), ShadingSpace::Gamma);
        let l = Lighting {
            sun_color: Vec3::splat(0.5),
            ambient: Vec3::splat(0.25),
            ..Lighting::default()
        };
        let u = l.uniform(Mat4::IDENTITY, Vec3::ZERO, ShadingSpace::default());
        assert_eq!(u.sun_color, [0.5, 0.5, 0.5, 1.0]);
        assert_eq!(u.ambient[0], 0.25);
        assert_eq!(u.counts[1], 0, "shader must not linearise vertex colours");
        use wgpu::TextureFormat as F;
        assert_eq!(
            ShadingSpace::Gamma.target_format(F::Bgra8UnormSrgb),
            F::Bgra8Unorm
        );
        assert_eq!(
            ShadingSpace::Linear.target_format(F::Bgra8Unorm),
            F::Bgra8UnormSrgb
        );
    }

    #[test]
    fn light_colours_reach_the_shader_linear() {
        let l = Lighting {
            sun_color: Vec3::splat(0.5),
            ambient: Vec3::splat(0.5),
            points: vec![PointLight {
                position: Vec3::ZERO,
                color: Vec3::new(1.0, 0.5, 0.0),
                radius: 1.0,
                falloff: 1.0,
            }],
            ..Lighting::default()
        };
        let u = l.uniform(Mat4::IDENTITY, Vec3::ZERO, ShadingSpace::Linear);
        assert_eq!(u.counts[1], 1);
        let half = srgb_to_linear(0.5);
        assert_eq!(u.sun_color, [half, half, half, 1.0]);
        assert_eq!(u.ambient[0], half);
        assert_eq!(u.points[0].color, [1.0, half, 0.0, 1.0]);
    }

    #[test]
    fn sun_vector_points_toward_the_sun() {
        let l = Lighting {
            sun_direction: Vec3::NEG_Z,
            ..Lighting::default()
        };
        let u = l.uniform(Mat4::IDENTITY, Vec3::ZERO, ShadingSpace::Gamma);
        assert_eq!(u.to_sun, [0.0, 0.0, 1.0, 0.0]);
    }

    #[test]
    fn nearest_point_lights_are_kept() {
        let points = (0..MAX_POINT_LIGHTS + 4)
            .map(|i| PointLight {
                position: Vec3::new(i as f32 * 100.0, 0.0, 0.0),
                color: Vec3::ONE,
                radius: 10.0,
                falloff: 1.0,
            })
            .collect();
        let l = Lighting {
            points,
            ..Lighting::default()
        };
        let u = l.uniform(
            Mat4::IDENTITY,
            Vec3::new(-50.0, 0.0, 0.0),
            ShadingSpace::Gamma,
        );
        assert_eq!(u.counts[0] as usize, MAX_POINT_LIGHTS);
        assert_eq!(u.points[0].position_radius, [0.0, 0.0, 0.0, 10.0]);
        let max_x = u
            .points
            .iter()
            .map(|p| p.position_radius[0])
            .fold(0.0, f32::max);
        assert_eq!(max_x, (MAX_POINT_LIGHTS - 1) as f32 * 100.0);
    }
}

/// Picks the point lights to evaluate, keeping the choice stable.
///
/// Each frame the lights ranked by `distance - radius` to the eye compete
/// for [`MAX_POINT_LIGHTS`] slots, but a light that already holds a slot is
/// only displaced by one that is closer by more than `margin` units, so
/// lights do not pop in and out while the camera hovers around a boundary.
#[derive(Debug, Clone, Default)]
pub struct LightSelector {
    selected: Vec<usize>,
    pub margin: f32,
}

impl LightSelector {
    pub fn new(margin: f32) -> Self {
        LightSelector {
            selected: Vec::new(),
            margin,
        }
    }

    /// Chooses up to 16 of `all` for a camera at `eye`.
    pub fn select(&mut self, all: &[PointLight], eye: Vec3) -> Vec<PointLight> {
        let score = |i: usize| all[i].position.distance(eye) - all[i].radius;
        self.selected.retain(|&i| i < all.len());
        let mut order: Vec<usize> = (0..all.len()).collect();
        order.sort_by(|&a, &b| score(a).total_cmp(&score(b)));
        for i in order {
            if self.selected.contains(&i) {
                continue;
            }
            if self.selected.len() < MAX_POINT_LIGHTS {
                self.selected.push(i);
                continue;
            }
            // Challenger vs the worst holder.
            let Some((slot, worst)) = self
                .selected
                .iter()
                .enumerate()
                .map(|(s, &j)| (s, score(j)))
                .max_by(|a, b| a.1.total_cmp(&b.1))
            else {
                break;
            };
            if score(i) + self.margin < worst {
                self.selected[slot] = i;
            } else {
                break;
            }
        }
        self.selected.iter().map(|&i| all[i]).collect()
    }
}

#[cfg(test)]
mod selector_tests {
    use super::*;

    fn lights(xs: &[f32]) -> Vec<PointLight> {
        xs.iter()
            .map(|&x| PointLight {
                position: Vec3::new(x, 0.0, 0.0),
                color: Vec3::ONE,
                radius: 0.0,
                falloff: 1.0,
            })
            .collect()
    }

    #[test]
    fn keeps_the_nearest_sixteen_initially() {
        let xs: Vec<f32> = (0..20).map(|i| i as f32 * 100.0).collect();
        let all = lights(&xs);
        let mut s = LightSelector::new(50.0);
        let got = s.select(&all, Vec3::ZERO);
        assert_eq!(got.len(), MAX_POINT_LIGHTS);
        assert!(got.iter().all(|l| l.position.x <= 1500.0));
    }

    #[test]
    fn hysteresis_prevents_flapping_near_a_tie() {
        // 16 holders at x=100 and a challenger at x=-100.
        let mut xs: Vec<f32> = vec![100.0; 16];
        xs.push(-100.0);
        let all = lights(&xs);
        let mut s = LightSelector::new(50.0);
        let first = s.select(&all, Vec3::new(0.0, 0.0, 0.0));
        assert!(first.iter().all(|l| l.position.x == 100.0));
        // The camera moves so the challenger is nearer by 40 (< margin).
        let again = s.select(&all, Vec3::new(-20.0, 0.0, 0.0));
        assert_eq!(first, again);
        // Nearer by 120 (> margin): it takes a slot.
        let swapped = s.select(&all, Vec3::new(-60.0, 0.0, 0.0));
        assert_eq!(swapped.len(), MAX_POINT_LIGHTS);
        assert!(swapped.iter().any(|l| l.position.x == -100.0));
    }

    #[test]
    fn a_clearly_closer_light_displaces_the_farthest() {
        let mut xs: Vec<f32> = (0..16).map(|i| 500.0 + i as f32).collect();
        xs.push(0.0);
        let all = lights(&xs);
        let mut s = LightSelector::new(50.0);
        s.selected = (0..16).collect();
        let got = s.select(&all, Vec3::ZERO);
        assert!(got.iter().any(|l| l.position.x == 0.0));
        assert!(!got.iter().any(|l| l.position.x == 515.0));
    }
}

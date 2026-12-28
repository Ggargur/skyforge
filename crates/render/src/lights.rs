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
    /// How its strength changes over time; `color` is at full strength.
    pub flicker: Option<Flicker>,
    /// The source whose colour the light takes, and the strength that
    /// colour is scaled by (negative for a negative light). `color` is
    /// what the source last gave.
    pub emittance: Option<(u64, f32)>,
}

/// Knots of a flicker's noise in one of its cycles.
const FLICKER_KNOTS: u64 = 8;

/// A light that flickers or pulses (LIGH `DATA`'s effect).
///
/// From the Creation Kit wiki "Light": "Period" is the time of a complete
/// cycle and "Intensity Amplitude" how far the light can dim below its
/// fade. TODO(unverified): the shape of the dimming is not public. A pulse
/// is a raised cosine here; a flicker goes smoothly between eight random
/// depths a cycle, and repeats each cycle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flicker {
    /// Seconds of one cycle, above 0.
    pub period: f32,
    /// The most it dims, as a part of the light's full strength (0..1).
    pub depth: f32,
    /// Pulses instead of flickering.
    pub pulse: bool,
    /// Which light it is: sets where in its cycle it starts, and a
    /// flicker's depths, so two lights do not move in step.
    pub seed: u64,
}

impl Flicker {
    /// The part of the full strength the light has `time` seconds in.
    pub fn factor(&self, time: f64) -> f32 {
        let start = f64::from(noise(self.seed));
        let cycle = (time / f64::from(self.period) + start).rem_euclid(1.0) as f32;
        let wave = if self.pulse {
            0.5 - 0.5 * (cycle * std::f32::consts::TAU).cos()
        } else {
            let at = cycle * FLICKER_KNOTS as f32;
            let knot = |k: u64| noise(self.seed ^ ((k % FLICKER_KNOTS + 1) << 32));
            let t = at.fract() * at.fract() * (3.0 - 2.0 * at.fract());
            let a = knot(at as u64);
            a + (knot(at as u64 + 1) - a) * t
        };
        let dim = self.depth * wave;
        if dim.is_finite() {
            1.0 - dim.clamp(0.0, 1.0)
        } else {
            1.0
        }
    }
}

/// A number in 0..1 for `n`, unlike that of its neighbours: the finaliser of
/// SplitMix64. (One multiplication is not enough: a flicker's knots, a fixed
/// step apart, would alternate between two depths.)
fn noise(n: u64) -> f32 {
    let mut z = n.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((z ^ (z >> 31)) >> 40) as f32 / (1 << 24) as f32
}

/// Distance fog (cell `XCLL`).
///
/// Equation (public sources: UESP `XCLL`, Creation Kit "Fog Near / Far /
/// Power / Max"; the exact engine code is not public, so the details marked
/// UNVERIFIED are best guesses):
///
/// ```text
/// t      = saturate((d - near) / (far - near))      d = distance to the eye
/// amount = min(t ^ power, max)                      power <= 0 reads as 1,
///                                                   max <= 0 reads as 1 (UNVERIFIED)
/// fog    = mix(near_color, far_color, t)            UNVERIFIED blend of the two colours
/// out    = mix(shaded, fog, amount)                 in the shading space (gamma by default)
/// ```
///
/// Additive-blended geometry fades to black instead of the fog colour
/// (fogging an additive layer with a bright colour would add light).
/// `XCLL` "fog clip distance" is a cull distance and is not applied.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fog {
    pub near: f32,
    pub far: f32,
    pub near_color: Vec3,
    pub far_color: Vec3,
    pub power: f32,
    pub max: f32,
}

impl Fog {
    /// Fog colour and opacity at `distance`; the Rust twin of `apply_fog` in
    /// `shader.wgsl`.
    pub fn at(&self, distance: f32) -> (Vec3, f32) {
        let range = self.far - self.near;
        let t = if range > 0.0 {
            ((distance - self.near) / range).clamp(0.0, 1.0)
        } else if distance >= self.far {
            1.0
        } else {
            0.0
        };
        let power = if self.power > 0.0 { self.power } else { 1.0 };
        let max = if self.max > 0.0 {
            self.max.min(1.0)
        } else {
            1.0
        };
        (
            self.near_color.lerp(self.far_color, t),
            t.powf(power).min(max),
        )
    }

    /// Applies the fog to a shaded colour at `distance`.
    pub fn apply(&self, color: Vec3, distance: f32) -> Vec3 {
        let (fog, amount) = self.at(distance);
        color.lerp(fog, amount)
    }

    /// What the original clears to: the colour at infinity.
    pub fn clear_color(&self) -> Vec3 {
        self.far_color
    }
}

/// Sun, ambient and local lights.
#[derive(Debug, Clone, PartialEq)]
pub struct Lighting {
    pub fog: Option<Fog>,
    /// Direction the sunlight travels (from the sun toward the scene).
    pub sun_direction: Vec3,
    pub sun_color: Vec3,
    pub ambient: Vec3,
    /// Directional ambient, e.g. a weather's `DALC`, in the records' order
    /// +X, -X, +Y, -Y, +Z, -Z, each named for the way its light travels: a
    /// face turned to +Z takes the `-Z` colour. When set, the shaders blend
    /// the colours by the squared normal instead of using the flat `ambient`.
    pub ambient_cube: Option<[Vec3; 6]>,
    pub points: Vec<PointLight>,
    /// The place's image space, grading the finished frame (none: as is).
    pub image_space: Option<crate::grade::ColorGrade>,
}

impl Default for Lighting {
    /// Neutral daylight from the upper front-left.
    fn default() -> Self {
        Lighting {
            sun_direction: Vec3::new(-0.4, 0.5, -0.75).normalize(),
            sun_color: Vec3::new(1.0, 0.95, 0.85),
            ambient: Vec3::splat(0.35),
            ambient_cube: None,
            points: Vec::new(),
            fog: None,
            image_space: None,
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
    /// rgb near colour, w near distance.
    pub fog_near: [f32; 4],
    /// rgb far colour, w far distance.
    pub fog_far: [f32; 4],
    /// x power, y max, z 1 when fog is on, w the height of the water
    /// surface over the eye when `counts.w` is 1.
    pub fog_params: [f32; 4],
    /// x: number of valid point lights; y: 1 when shading is linear
    /// (vertex colours are then linearised in the shader); z: 1 when
    /// `ambient_cube` is valid; w: 1 when the eye is under water (see
    /// [`FrameUniform::under_water`]), 2 for its view model
    /// ([`FrameUniform::uncovered`]).
    pub counts: [u32; 4],
    /// Directional ambient as [`Lighting::ambient_cube`] (rgb, w unused).
    pub ambient_cube: [[f32; 4]; 6],
    pub points: [PointLightRaw; MAX_POINT_LIGHTS],
}

impl FrameUniform {
    /// The uniform for an eye under the water surface at height
    /// `surface`: the fog counts only the part of each view ray below the
    /// surface (`apply_fog` in `shader.wgsl`), so what lies above the
    /// water is fogged by its way through the water alone.
    pub fn under_water(mut self, surface: f32) -> FrameUniform {
        self.counts[3] = 1;
        self.fog_params[3] = surface;
        self
    }

    /// For the view model under water (`counts.w` 2): fogged as the rest,
    /// but the surface mirrors nothing of it (`through_surface` in
    /// `shader.wgsl`).
    pub fn uncovered(mut self) -> FrameUniform {
        if self.counts[3] != 0 {
            self.counts[3] = 2;
        }
        self
    }
}

/// The part of the straight line from `eye` to `point` below the water
/// surface at height `surface`, for an eye under it: the whole distance
/// for a point under the surface too, else the distance to where the
/// line crosses it. CPU twin of the fog distance of `apply_fog`.
pub fn distance_under_water(eye: Vec3, point: Vec3, surface: f32) -> f32 {
    let d = eye.distance(point);
    if point.z <= surface || point.z <= eye.z {
        return d;
    }
    d * ((surface - eye.z) / (point.z - eye.z)).clamp(0.0, 1.0)
}

impl Lighting {
    /// The light on an upward face: the ambient cube's -Z colour, else the
    /// flat ambient.
    pub fn ambient_up(&self) -> Vec3 {
        self.ambient_cube.map_or(self.ambient, |c| c[5])
    }

    /// The light the water's body colour is lit with: the ambient on an
    /// upward face plus half the sun (`fs_water` in `water.wgsl`), at most
    /// white.
    pub fn water_light(&self) -> Vec3 {
        (self.ambient_up() + self.sun_color * 0.5).min(Vec3::ONE)
    }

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
        let (fog_near, fog_far, fog_params) = match &self.fog {
            Some(f) => (
                space.color(f.near_color).extend(f.near).to_array(),
                space.color(f.far_color).extend(f.far).to_array(),
                [f.power, f.max, 1.0, 0.0],
            ),
            None => ([0.0; 4], [0.0; 4], [0.0; 4]),
        };
        let mut ambient_cube = [[0.0; 4]; 6];
        if let Some(cube) = &self.ambient_cube {
            for (slot, c) in ambient_cube.iter_mut().zip(cube) {
                *slot = space.color(*c).extend(0.0).to_array();
            }
        }
        let to_sun = (-self.sun_direction).normalize_or(Vec3::Z);
        FrameUniform {
            view_proj: view_proj.to_cols_array_2d(),
            eye: eye.extend(1.0).to_array(),
            to_sun: to_sun.extend(0.0).to_array(),
            sun_color: space.color(self.sun_color).extend(1.0).to_array(),
            ambient: space.color(self.ambient).extend(1.0).to_array(),
            fog_near,
            fog_far,
            fog_params,
            counts: [
                lights.len() as u32,
                u32::from(space == ShadingSpace::Linear),
                u32::from(self.ambient_cube.is_some()),
                0,
            ],
            ambient_cube,
            points,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn fog_factor_at_near_far_and_beyond() {
        let f = super::Fog {
            near: 100.0,
            far: 300.0,
            near_color: Vec3::new(1.0, 0.0, 0.0),
            far_color: Vec3::new(0.0, 0.0, 1.0),
            power: 2.0,
            max: 0.8,
        };
        assert_eq!(f.at(0.0).1, 0.0);
        assert_eq!(f.at(100.0).1, 0.0);
        let (c, a) = f.at(200.0);
        assert!((a - 0.25).abs() < 1e-6);
        assert!((c - Vec3::new(0.5, 0.0, 0.5)).length() < 1e-6);
        // At and beyond far the clamp (max) holds, colour is the far colour.
        for d in [300.0, 5000.0] {
            let (c, a) = f.at(d);
            assert!((a - 0.8).abs() < 1e-6);
            assert_eq!(c, f.far_color);
        }
        assert_eq!(f.apply(Vec3::ONE, 5000.0), Vec3::ONE.lerp(f.far_color, 0.8));
        assert_eq!(f.clear_color(), f.far_color);
    }

    #[test]
    fn fog_defaults_for_unset_power_max_and_empty_range() {
        let f = super::Fog {
            near: 0.0,
            far: 100.0,
            near_color: Vec3::ZERO,
            far_color: Vec3::ONE,
            power: 0.0,
            max: 0.0,
        };
        assert!((f.at(50.0).1 - 0.5).abs() < 1e-6);
        assert_eq!(f.at(200.0).1, 1.0);
        let g = super::Fog {
            near: 50.0,
            far: 50.0,
            ..f
        };
        assert_eq!((g.at(49.0).1, g.at(50.0).1), (0.0, 1.0));
    }

    #[test]
    fn the_water_is_lit_by_the_ambient_from_above_and_half_the_sun() {
        let mut l = Lighting {
            ambient: Vec3::splat(0.2),
            sun_color: Vec3::new(0.8, 0.4, 0.0),
            ..Lighting::default()
        };
        assert!(
            (l.water_light() - Vec3::new(0.6, 0.4, 0.2))
                .abs()
                .max_element()
                < 1e-6
        );
        // The ambient cube's -Z colour wins when there is one.
        let mut cube = [Vec3::ZERO; 6];
        cube[5] = Vec3::splat(0.5);
        l.ambient_cube = Some(cube);
        assert_eq!(l.ambient_up(), Vec3::splat(0.5));
        // Never brighter than white.
        l.sun_color = Vec3::splat(3.0);
        assert_eq!(l.water_light(), Vec3::ONE);
    }

    #[test]
    fn under_water_marks_the_uniform_with_the_surface_height() {
        let l = Lighting::default();
        let dry = l.uniform(Mat4::IDENTITY, Vec3::ZERO, ShadingSpace::Gamma);
        assert_eq!((dry.counts[3], dry.fog_params[3]), (0, 0.0));
        let wet = dry.under_water(-12.5);
        assert_eq!((wet.counts[3], wet.fog_params[3]), (1, -12.5));
        // Nothing else changes.
        assert_eq!(wet.fog_params[..3], dry.fog_params[..3]);
        assert_eq!(wet.counts[..3], dry.counts[..3]);
    }

    #[test]
    fn fog_counts_only_the_way_through_the_water() {
        let eye = Vec3::new(0.0, 0.0, -100.0);
        // A point under the surface: the whole way.
        assert_eq!(
            distance_under_water(eye, Vec3::new(300.0, 0.0, -500.0), 0.0),
            { eye.distance(Vec3::new(300.0, 0.0, -500.0)) }
        );
        // Straight up through the surface 100 above the eye: only that.
        let up = distance_under_water(eye, Vec3::new(0.0, 0.0, 5000.0), 0.0);
        assert!((up - 100.0).abs() < 1e-3);
        // A slanted ray crosses the surface part of the way along.
        let p = Vec3::new(400.0, 0.0, 200.0);
        let d = distance_under_water(eye, p, 0.0);
        assert!((d - eye.distance(p) / 3.0).abs() < 1e-3);
        // Level with the eye or below it never leaves the water.
        let level = Vec3::new(900.0, 0.0, -100.0);
        assert_eq!(distance_under_water(eye, level, 0.0), 900.0);
    }

    #[test]
    fn uniform_carries_fog() {
        let f = super::Fog {
            near: 1.0,
            far: 2.0,
            near_color: Vec3::splat(0.5),
            far_color: Vec3::splat(0.25),
            power: 3.0,
            max: 0.9,
        };
        let l = Lighting {
            fog: Some(f),
            ..Lighting::default()
        };
        let u = l.uniform(Mat4::IDENTITY, Vec3::ZERO, ShadingSpace::Gamma);
        assert_eq!(u.fog_near, [0.5, 0.5, 0.5, 1.0]);
        assert_eq!(u.fog_far, [0.25, 0.25, 0.25, 2.0]);
        assert_eq!(u.fog_params, [3.0, 0.9, 1.0, 0.0]);
        let off = Lighting::default().uniform(Mat4::IDENTITY, Vec3::ZERO, ShadingSpace::Gamma);
        assert_eq!(off.fog_params[2], 0.0);
    }

    use super::*;

    #[test]
    fn ambient_cube_is_packed_and_flagged() {
        let mut l = Lighting::default();
        let off = l.uniform(Mat4::IDENTITY, Vec3::ZERO, ShadingSpace::Gamma);
        assert_eq!(off.counts[2], 0);
        l.ambient_cube = Some([
            Vec3::new(0.1, 0.0, 0.0),
            Vec3::new(0.2, 0.0, 0.0),
            Vec3::new(0.3, 0.0, 0.0),
            Vec3::new(0.4, 0.0, 0.0),
            Vec3::new(0.5, 0.0, 0.0),
            Vec3::new(0.6, 0.0, 0.0),
        ]);
        let u = l.uniform(Mat4::IDENTITY, Vec3::ZERO, ShadingSpace::Gamma);
        assert_eq!(u.counts[2], 1);
        assert_eq!(u.ambient_cube[0][0], 0.1);
        assert_eq!(u.ambient_cube[5][0], 0.6);
    }

    #[test]
    fn uniform_size_is_16_byte_multiple() {
        assert_eq!(size_of::<FrameUniform>() % 16, 0);
        assert_eq!(
            size_of::<FrameUniform>(),
            64 + 8 * 16 + 6 * 16 + MAX_POINT_LIGHTS * 32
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
                flicker: None,
                emittance: None,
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
                flicker: None,
                emittance: None,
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
        // A light its emittance source has turned off takes no slot.
        let lit = |i: usize| all[i].color != Vec3::ZERO;
        self.selected.retain(|&i| i < all.len() && lit(i));
        let mut order: Vec<usize> = (0..all.len()).filter(|&i| lit(i)).collect();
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
mod flicker_tests {
    use super::*;

    #[test]
    fn a_light_dims_within_its_depth_and_repeats_each_period() {
        for pulse in [false, true] {
            let f = Flicker {
                period: 3.0,
                depth: 0.4,
                pulse,
                seed: 7,
            };
            let values: Vec<f32> = (0..300).map(|i| f.factor(f64::from(i) * 0.01)).collect();
            assert!(values.iter().all(|v| (0.6..=1.0).contains(v)), "{values:?}");
            let low = values.iter().copied().fold(1.0, f32::min);
            let high = values.iter().copied().fold(0.0, f32::max);
            assert!(high - low > 0.1, "pulse {pulse}: {low}..{high}");
            // No jumps: it moves smoothly from frame to frame.
            assert!(values.windows(2).all(|w| (w[0] - w[1]).abs() < 0.03));
            assert!((f.factor(0.7) - f.factor(3.7)).abs() < 1e-4);
            let other = Flicker { seed: 8, ..f };
            assert!((f.factor(0.0) - other.factor(0.0)).abs() > 1e-3);
        }
    }

    #[test]
    fn a_flicker_is_no_regular_beat() {
        // Local ids of the first three plugins, as `GlobalFormId` packs them.
        for seed in [7, 0x1_A2B3, 0xD_0B1F, 1 << 32 | 0x1234, 2 << 32 | 0x4F00] {
            let f = Flicker {
                period: 1.0,
                depth: 1.0,
                pulse: false,
                seed,
            };
            // Two knots on, it is somewhere else than where it was.
            let apart = (0..100)
                .map(|i| f64::from(i) * 0.01)
                .map(|t| (f.factor(t) - f.factor(t + 0.25)).abs())
                .fold(0.0, f32::max);
            assert!(apart > 0.2, "seed {seed:#x}: {apart}");
        }
    }

    #[test]
    fn hostile_numbers_keep_the_light_between_dark_and_full() {
        for bad in [0.0, -1.0, f32::NAN, f32::INFINITY, 1e30, f32::MIN_POSITIVE] {
            for pulse in [false, true] {
                let f = Flicker {
                    period: bad,
                    depth: bad,
                    pulse,
                    seed: u64::MAX,
                };
                for time in [0.0, 1e12, f64::NAN] {
                    let v = f.factor(time);
                    assert!((0.0..=1.0).contains(&v), "{bad} {time}: {v}");
                }
            }
        }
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
                flicker: None,
                emittance: None,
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
    fn a_light_that_is_dark_takes_no_slot() {
        let mut all = lights(&[0.0, 100.0]);
        let mut s = LightSelector::new(50.0);
        assert_eq!(s.select(&all, Vec3::ZERO).len(), 2);
        all[0].color = Vec3::ZERO;
        assert_eq!(s.select(&all, Vec3::ZERO), [all[1]]);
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

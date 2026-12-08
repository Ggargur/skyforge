//! Precipitation (rain, snow): what a weather's particles look like, as
//! the renderer draws them in a box around the camera. The pure side; the
//! pass is in `precipitation_gpu.rs` and the shader in `precipitation.wgsl`.
//!
//! The `SPGD` record gives the texture, particle size, fall speed, box
//! size and density (UESP, xEdit). How the original turns a density into
//! a particle count and a size into world units is not documented: the
//! constants here are UNVERIFIED, chosen by eye.

use bytemuck::{Pod, Zeroable};

/// Particles per unit of density (UNVERIFIED).
pub const PARTICLES_PER_DENSITY: f32 = 2500.0;
/// The most particles one precipitation draws.
pub const MAX_PARTICLES: u32 = 24_000;
/// Box side when the record has none (the 40-byte `DATA`).
pub const DEFAULT_BOX_SIZE: f32 = 1024.0;
/// World units per unit of particle size (UNVERIFIED).
pub const PARTICLE_SIZE_SCALE: f32 = 3.0;
/// Seconds of fall a rain streak covers (UNVERIFIED).
pub const RAIN_STREAK_SECONDS: f32 = 0.04;

/// One precipitation to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct PrecipitationFrame {
    /// Normalised texture path; nothing is drawn until it is uploaded.
    pub texture: String,
    /// Snow faces the camera and drifts; rain is a streak along its fall.
    pub snow: bool,
    /// Side of the box around the camera.
    pub box_size: f32,
    pub particles: u32,
    /// Width and height of a particle, world units.
    pub size: [f32; 2],
    /// Fall speed, units per second.
    pub fall_speed: f32,
    /// Spin of a snow particle, radians per second.
    pub spin: f32,
    /// Sub-images of the texture, across and down.
    pub subtextures: [u32; 2],
    /// Radius of a snow particle's drift, world units.
    pub drift: f32,
    /// Sideways travel per unit of fall (the wind).
    pub lean: f32,
    /// 0 (invisible) to 1.
    pub opacity: f32,
    /// Seconds; drives the fall.
    pub time: f32,
}

/// Particles for a density, never more than [`MAX_PARTICLES`].
pub fn particle_count(density: f32) -> u32 {
    ((density.max(0.0) * PARTICLES_PER_DENSITY) as u32).min(MAX_PARTICLES)
}

/// How visible the precipitation of the weather fading in is at
/// transition `t`: it starts at the weather's `begin` (`DATA` precipitation
/// begin fade in, 0-255 of the transition) and is full at the end.
pub fn fade_in(t: f32, begin: u8) -> f32 {
    let b = f32::from(begin) / 255.0;
    if b >= 1.0 {
        return if t >= 1.0 { 1.0 } else { 0.0 };
    }
    ((t - b) / (1.0 - b)).clamp(0.0, 1.0)
}

/// How visible the precipitation of the weather fading out is at
/// transition `t`: gone at the weather's `end` (`DATA` precipitation end
/// fade out).
pub fn fade_out(t: f32, end: u8) -> f32 {
    let e = f32::from(end) / 255.0;
    if e <= 0.0 {
        return 0.0;
    }
    (1.0 - t / e).clamp(0.0, 1.0)
}

/// Mirrored by `Precipitation` in `precipitation.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct PrecipitationUniform {
    pub params: [f32; 4],
    pub shape: [f32; 4],
    pub atlas: [f32; 4],
}

impl PrecipitationUniform {
    pub fn of(f: &PrecipitationFrame) -> PrecipitationUniform {
        // `time` is the caller's clock as it is: the caller keeps it
        // small (wrapping it) so the fall keeps its precision.
        PrecipitationUniform {
            params: [
                f.box_size,
                f.opacity.clamp(0.0, 1.0),
                f.time,
                f32::from(u8::from(f.snow)),
            ],
            shape: [f.size[0], f.size[1], f.fall_speed, f.spin],
            atlas: [
                f.subtextures[0].max(1) as f32,
                f.subtextures[1].max(1) as f32,
                f.drift,
                f.lean,
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn density_gives_a_bounded_particle_count() {
        assert_eq!(particle_count(0.0), 0);
        assert_eq!(particle_count(-1.0), 0);
        assert_eq!(particle_count(1.0), 2500);
        assert_eq!(particle_count(2.0), 5000);
        assert_eq!(particle_count(100.0), MAX_PARTICLES);
    }

    #[test]
    fn precipitation_fades_in_late_and_out_early() {
        // In from 20% of the transition on.
        assert_eq!(fade_in(0.1, 51), 0.0);
        assert!((fade_in(0.6, 51) - 0.5).abs() < 1e-5);
        assert_eq!(fade_in(1.0, 51), 1.0);
        assert_eq!(fade_in(0.5, 255), 0.0);
        assert_eq!(fade_in(1.0, 255), 1.0);
        assert_eq!(fade_in(0.0, 0), 0.0);
        // Out by 80% of the transition.
        assert_eq!(fade_out(0.0, 204), 1.0);
        assert!((fade_out(0.4, 204) - 0.5).abs() < 1e-5);
        assert_eq!(fade_out(0.9, 204), 0.0);
        assert_eq!(fade_out(0.0, 0), 0.0);
    }

    #[test]
    fn the_uniform_carries_the_frame() {
        let f = PrecipitationFrame {
            texture: "textures/effects/fxraindrops.dds".into(),
            snow: false,
            box_size: 1300.0,
            particles: 2500,
            size: [1.0, 20.0],
            fall_speed: 675.0,
            spin: 0.0,
            subtextures: [4, 0],
            drift: 0.0,
            lean: 0.1,
            opacity: 2.0,
            time: 3.0,
        };
        let u = PrecipitationUniform::of(&f);
        assert_eq!(u.params, [1300.0, 1.0, 3.0, 0.0]);
        assert_eq!(u.shape, [1.0, 20.0, 675.0, 0.0]);
        assert_eq!(u.atlas, [4.0, 1.0, 0.0, 0.1]);
        assert_eq!(std::mem::size_of::<PrecipitationUniform>(), 48);
    }
}

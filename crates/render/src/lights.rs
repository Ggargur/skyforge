//! Scene lighting and the per-frame uniform block.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

/// Point lights the shader evaluates per fragment.
pub const MAX_POINT_LIGHTS: usize = 16;

/// A spherical light with a finite radius (attenuation reaches 0 there).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointLight {
    pub position: Vec3,
    pub color: Vec3,
    pub radius: f32,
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
    /// x: number of valid point lights.
    pub counts: [u32; 4],
    pub points: [PointLightRaw; MAX_POINT_LIGHTS],
}

impl Lighting {
    /// Builds the uniform; when there are too many point lights the ones
    /// nearest to `eye` win.
    pub fn uniform(&self, view_proj: Mat4, eye: Vec3) -> FrameUniform {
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
                color: l.color.extend(1.0).to_array(),
            };
        }
        let to_sun = (-self.sun_direction).normalize_or(Vec3::Z);
        FrameUniform {
            view_proj: view_proj.to_cols_array_2d(),
            eye: eye.extend(1.0).to_array(),
            to_sun: to_sun.extend(0.0).to_array(),
            sun_color: self.sun_color.extend(1.0).to_array(),
            ambient: self.ambient.extend(1.0).to_array(),
            counts: [lights.len() as u32, 0, 0, 0],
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
    fn sun_vector_points_toward_the_sun() {
        let l = Lighting {
            sun_direction: Vec3::NEG_Z,
            ..Lighting::default()
        };
        let u = l.uniform(Mat4::IDENTITY, Vec3::ZERO);
        assert_eq!(u.to_sun, [0.0, 0.0, 1.0, 0.0]);
    }

    #[test]
    fn nearest_point_lights_are_kept() {
        let points = (0..MAX_POINT_LIGHTS + 4)
            .map(|i| PointLight {
                position: Vec3::new(i as f32 * 100.0, 0.0, 0.0),
                color: Vec3::ONE,
                radius: 10.0,
            })
            .collect();
        let l = Lighting {
            points,
            ..Lighting::default()
        };
        let u = l.uniform(Mat4::IDENTITY, Vec3::new(-50.0, 0.0, 0.0));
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

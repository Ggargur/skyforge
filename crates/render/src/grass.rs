//! Landscape grass (CPU side): the instances of one cell, grouped by grass
//! model, and the visibility test of the grass pass.
//!
//! A cell's grass is one instance buffer per grass model; the pass draws
//! each model once per visible cell, instanced. Cells outside the view
//! frustum or wholly beyond the fade distance are skipped on the CPU; the
//! shader fades each instance out over [`GrassFrame::fade_range`] past
//! [`GrassFrame::fade_start`] (the original's `fGrassStartFadeDistance`
//! and `fGrassFadeRange`).

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4};

use crate::mesh::Aabb;

/// One grass instance as uploaded to the GPU (36 bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct GrassInstance {
    /// World position of the root.
    pub position: [f32; 3],
    /// Rotation about the up axis, radians.
    pub yaw: f32,
    /// Horizontal scale, vertical scale, sway speed (radians per second).
    pub scale_wave: [f32; 3],
    /// Up axis (signed normalised) and the sway phase (-1..1 for -π..π).
    pub up: [i8; 4],
    /// Tint, gamma encoded; alpha unused.
    pub color: [u8; 4],
}

impl GrassInstance {
    pub fn new(
        position: [f32; 3],
        yaw: f32,
        scale: [f32; 2],
        wave_rate: f32,
        up: [f32; 3],
        phase: f32,
        color: [f32; 3],
    ) -> GrassInstance {
        let snorm = |v: f32| (v.clamp(-1.0, 1.0) * 127.0).round() as i8;
        let unorm = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        GrassInstance {
            position,
            yaw,
            scale_wave: [scale[0], scale[1], wave_rate],
            up: [
                snorm(up[0]),
                snorm(up[1]),
                snorm(up[2]),
                snorm(phase / std::f32::consts::PI),
            ],
            color: [unorm(color[0]), unorm(color[1]), unorm(color[2]), 255],
        }
    }

    /// Instance attributes in shader location order 5..=8.
    pub const ATTRIBUTES: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
        5 => Float32x4,
        6 => Float32x3,
        7 => Snorm8x4,
        8 => Unorm8x4,
    ];

    /// Vertex buffer layout (per-instance step).
    pub fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: size_of::<GrassInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

/// The instances of one grass model in a cell.
#[derive(Debug, Clone, PartialEq)]
pub struct GrassBatch {
    /// Normalised `meshes/...nif`.
    pub model: String,
    pub instances: Vec<GrassInstance>,
}

/// How far above its root the tallest grass is assumed to reach, for the
/// bounds of a cell's grass.
pub const GRASS_BOUNDS_MARGIN: f32 = 256.0;

/// The grass of one cell.
#[derive(Debug, Clone, PartialEq)]
pub struct GrassMesh {
    pub batches: Vec<GrassBatch>,
    /// Around every instance, grown by [`GRASS_BOUNDS_MARGIN`].
    pub bounds: Aabb,
}

impl GrassMesh {
    /// `None` without instances.
    pub fn new(mut batches: Vec<GrassBatch>) -> Option<GrassMesh> {
        batches.retain(|b| !b.instances.is_empty());
        let roots = Aabb::from_points(
            batches
                .iter()
                .flat_map(|b| &b.instances)
                .map(|i| Vec3::from_array(i.position)),
        )?;
        Some(GrassMesh {
            batches,
            bounds: Aabb {
                min: roots.min - Vec3::splat(GRASS_BOUNDS_MARGIN),
                max: roots.max + Vec3::splat(GRASS_BOUNDS_MARGIN),
            },
        })
    }

    pub fn instance_count(&self) -> usize {
        self.batches.iter().map(|b| b.instances.len()).sum()
    }
}

/// `fGrassStartFadeDistance` of the original's high preset.
pub const DEFAULT_GRASS_FADE_START: f32 = 7000.0;
/// `fGrassFadeRange`.
pub const DEFAULT_GRASS_FADE_RANGE: f32 = 1000.0;

/// Per-frame grass parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GrassFrame {
    /// Seconds, for the sway.
    pub time: f32,
    /// Distance from the eye where grass starts to fade out.
    pub fade_start: f32,
    /// Distance over which it fades to nothing.
    pub fade_range: f32,
    /// Sway amplitude multiplier (1: a light breeze).
    pub wind: f32,
}

impl Default for GrassFrame {
    fn default() -> Self {
        GrassFrame {
            time: 0.0,
            fade_start: DEFAULT_GRASS_FADE_START,
            fade_range: DEFAULT_GRASS_FADE_RANGE,
            wind: 1.0,
        }
    }
}

impl GrassFrame {
    /// Distance past which nothing is drawn.
    pub fn fade_end(&self) -> f32 {
        self.fade_start + self.fade_range.max(0.0)
    }

    /// How much of an instance at distance `d` is left (the shader's
    /// `grass_fade`).
    pub fn fade(&self, d: f32) -> f32 {
        if self.fade_range <= 0.0 {
            return if d < self.fade_start { 1.0 } else { 0.0 };
        }
        1.0 - ((d - self.fade_start) / self.fade_range).clamp(0.0, 1.0)
    }
}

/// The left, right, bottom and top planes of a view-projection matrix
/// (`dot(plane.xyz, p) + plane.w >= 0` inside). The near and far planes
/// are left out: they depend on the depth convention, and distance is
/// tested separately.
pub fn side_planes(view_proj: &Mat4) -> [Vec4; 4] {
    let (x, y, w) = (view_proj.row(0), view_proj.row(1), view_proj.row(3));
    [w + x, w - x, w + y, w - y]
}

/// Whether `b` may be seen: not wholly outside one of `planes`.
pub fn box_in_planes(planes: &[Vec4], b: &Aabb) -> bool {
    planes.iter().all(|p| {
        // The corner farthest along the plane normal.
        let v = Vec3::new(
            if p.x >= 0.0 { b.max.x } else { b.min.x },
            if p.y >= 0.0 { b.max.y } else { b.min.y },
            if p.z >= 0.0 { b.max.z } else { b.min.z },
        );
        p.truncate().dot(v) + p.w >= 0.0
    })
}

/// Distance from `p` to the nearest point of `b` (0 inside).
pub fn box_distance(b: &Aabb, p: Vec3) -> f32 {
    (p.clamp(b.min, b.max) - p).length()
}

/// Whether grass with `bounds` is drawn: within the fade distance of
/// `eye` and inside the view.
pub fn grass_visible(bounds: &Aabb, eye: Vec3, planes: &[Vec4], frame: &GrassFrame) -> bool {
    box_distance(bounds, eye) < frame.fade_end() && box_in_planes(planes, bounds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::FlyCamera;

    fn inst(x: f32, y: f32, z: f32) -> GrassInstance {
        GrassInstance::new(
            [x, y, z],
            0.0,
            [1.0, 1.0],
            1.0,
            [0.0, 0.0, 1.0],
            0.0,
            [1.0; 3],
        )
    }

    #[test]
    fn instances_pack_to_36_bytes() {
        assert_eq!(size_of::<GrassInstance>(), 36);
        let i = GrassInstance::new(
            [1.0, 2.0, 3.0],
            0.5,
            [1.5, 2.0],
            3.0,
            [0.0, -1.0, 0.5],
            std::f32::consts::PI,
            [1.0, 0.5, 2.0],
        );
        assert_eq!(i.up, [0, -127, 64, 127]);
        assert_eq!(i.color, [255, 128, 255, 255]);
        assert_eq!(i.scale_wave, [1.5, 2.0, 3.0]);
    }

    #[test]
    fn a_mesh_drops_empty_batches_and_bounds_its_instances() {
        assert!(GrassMesh::new(Vec::new()).is_none());
        let empty = GrassBatch {
            model: "a".into(),
            instances: Vec::new(),
        };
        assert!(GrassMesh::new(vec![empty.clone()]).is_none());
        let m = GrassMesh::new(vec![
            empty,
            GrassBatch {
                model: "b".into(),
                instances: vec![inst(0.0, 0.0, 10.0), inst(100.0, 50.0, -10.0)],
            },
        ])
        .expect("mesh");
        assert_eq!(m.batches.len(), 1);
        assert_eq!(m.instance_count(), 2);
        assert_eq!(
            m.bounds.min,
            Vec3::new(0.0, 0.0, -10.0) - GRASS_BOUNDS_MARGIN
        );
        assert_eq!(
            m.bounds.max,
            Vec3::new(100.0, 50.0, 10.0) + GRASS_BOUNDS_MARGIN
        );
    }

    #[test]
    fn fade_runs_from_one_to_zero_over_the_range() {
        let f = GrassFrame::default();
        assert_eq!(f.fade(0.0), 1.0);
        assert_eq!(f.fade(7000.0), 1.0);
        assert!((f.fade(7500.0) - 0.5).abs() < 1e-6);
        assert_eq!(f.fade(8000.0), 0.0);
        assert_eq!(f.fade_end(), 8000.0);
        let hard = GrassFrame {
            fade_range: 0.0,
            ..f
        };
        assert_eq!((hard.fade(6999.0), hard.fade(7000.0)), (1.0, 0.0));
    }

    #[test]
    fn grass_is_culled_behind_beside_and_beyond() {
        let cam = FlyCamera {
            position: Vec3::new(0.0, 0.0, 100.0),
            yaw: 0.0,
            pitch: 0.0,
            ..FlyCamera::default()
        };
        let planes = side_planes(&cam.view_projection(16.0 / 9.0));
        let f = GrassFrame::default();
        let cell = |x: f32, y: f32| Aabb {
            min: Vec3::new(x - 500.0, y - 500.0, 0.0),
            max: Vec3::new(x + 500.0, y + 500.0, 200.0),
        };
        assert!(
            grass_visible(&cell(3000.0, 0.0), cam.position, &planes, &f),
            "ahead"
        );
        assert!(
            grass_visible(&cell(0.0, 0.0), cam.position, &planes, &f),
            "around the eye"
        );
        assert!(
            !grass_visible(&cell(-3000.0, 0.0), cam.position, &planes, &f),
            "behind"
        );
        assert!(
            !grass_visible(&cell(1000.0, 9000.0), cam.position, &planes, &f),
            "beside"
        );
        assert!(
            !grass_visible(&cell(9000.0, 0.0), cam.position, &planes, &f),
            "too far"
        );
        assert!(
            grass_visible(&cell(8400.0, 0.0), cam.position, &planes, &f),
            "fading"
        );
    }
}

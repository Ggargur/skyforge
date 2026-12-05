//! Collision shapes ready to insert: a model's pieces at a reference
//! scale, and a cell's landscape. Building a triangle mesh builds its
//! BVH, so this runs on the loader's worker threads.

use rapier3d::math::{Pose, Rotation, Vector};
use rapier3d::prelude::{SharedShape, TriMeshFlags};

use crate::collision::{ModelCollision, Part, Piece};
use crate::units::to_havok;

/// Vertices per landscape side (`LAND` heights are 33 × 33).
pub const LAND_GRID: usize = 33;
/// Game units between landscape vertices.
pub const LAND_SPACING: f32 = 128.0;

/// The shapes of one model at one scale.
#[derive(Clone, Default)]
pub struct ModelShapes {
    /// Every triangle of the selected parts in one mesh.
    pub mesh: Option<SharedShape>,
    /// Every primitive of the selected parts (one shape or a compound).
    pub convex: Option<SharedShape>,
    pub triangles: usize,
    pub primitives: usize,
}

impl std::fmt::Debug for ModelShapes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelShapes")
            .field("mesh", &self.mesh.is_some())
            .field("convex", &self.convex.is_some())
            .field("triangles", &self.triangles)
            .field("primitives", &self.primitives)
            .finish()
    }
}

impl ModelShapes {
    pub fn is_empty(&self) -> bool {
        self.mesh.is_none() && self.convex.is_none()
    }

    /// The shapes, each placed at the model's origin.
    pub fn shapes(&self) -> impl Iterator<Item = &SharedShape> {
        self.mesh.iter().chain(self.convex.iter())
    }
}

fn v(p: glam::Vec3) -> Vector {
    Vector::new(p.x, p.y, p.z)
}

fn finite(p: glam::Vec3) -> bool {
    p.is_finite()
}

/// A primitive piece scaled by `s`, with its placement.
fn primitive(piece: &Piece, s: f32) -> Option<(Pose, SharedShape)> {
    match piece {
        Piece::Ball { center, radius } => (finite(*center) && radius.is_finite() && *radius > 0.0)
            .then(|| {
                (
                    Pose::from_translation(v(*center * s)),
                    SharedShape::ball(radius * s),
                )
            }),
        Piece::Cuboid {
            rotation,
            center,
            half_extents,
            border,
        } => {
            let ok = finite(*center) && finite(*half_extents) && rotation.is_finite();
            let h = *half_extents * s;
            (ok && h.min_element() >= 0.0).then(|| {
                let r = Rotation::from_xyzw(rotation.x, rotation.y, rotation.z, rotation.w);
                let shape = if *border > 0.0 {
                    SharedShape::round_cuboid(h.x, h.y, h.z, border * s)
                } else {
                    SharedShape::cuboid(h.x, h.y, h.z)
                };
                (Pose::from_parts(v(*center * s), r), shape)
            })
        }
        Piece::Capsule { a, b, radius } => {
            (finite(*a) && finite(*b) && radius.is_finite() && *radius > 0.0).then(|| {
                (
                    Pose::IDENTITY,
                    SharedShape::capsule(v(*a * s), v(*b * s), radius * s),
                )
            })
        }
        Piece::Convex { points, border } => {
            if !points.iter().all(|p| finite(*p)) {
                return None;
            }
            let pts: Vec<Vector> = points.iter().map(|p| v(*p * s)).collect();
            let shape = if *border > 0.0 {
                SharedShape::round_convex_hull(&pts, border * s)
            } else {
                SharedShape::convex_hull(&pts)
            }?;
            Some((Pose::IDENTITY, shape))
        }
        Piece::Mesh { .. } => None,
    }
}

/// Builds the shapes of the parts of `model` that `keep` accepts, scaled
/// by `scale` (a reference's `XSCL`). Degenerate pieces are dropped.
pub fn model_shapes(
    model: &ModelCollision,
    scale: f32,
    keep: impl Fn(&Part) -> bool,
) -> ModelShapes {
    let mut vertices: Vec<Vector> = Vec::new();
    let mut triangles: Vec<[u32; 3]> = Vec::new();
    let mut prims: Vec<(Pose, SharedShape)> = Vec::new();
    for part in model.parts.iter().filter(|p| keep(p)) {
        for piece in &part.pieces {
            match piece {
                Piece::Mesh {
                    vertices: vs,
                    triangles: ts,
                } => {
                    if !vs.iter().all(|p| finite(*p)) {
                        continue;
                    }
                    let base = vertices.len() as u32;
                    vertices.extend(vs.iter().map(|p| v(*p * scale)));
                    triangles.extend(ts.iter().map(|t| t.map(|i| i + base)));
                }
                p => prims.extend(primitive(p, scale)),
            }
        }
    }
    let tri_count = triangles.len();
    let mesh = if triangles.is_empty() {
        None
    } else {
        SharedShape::trimesh_with_flags(
            vertices,
            triangles,
            TriMeshFlags::FIX_INTERNAL_EDGES | TriMeshFlags::DELETE_DEGENERATE_TRIANGLES,
        )
        .ok()
    };
    let primitives = prims.len();
    let convex = match prims.len() {
        0 => None,
        1 if prims[0].0 == Pose::IDENTITY => prims.pop().map(|(_, s)| s),
        _ => Some(SharedShape::compound(prims)),
    };
    ModelShapes {
        mesh,
        convex,
        triangles: tri_count,
        primitives,
    }
}

/// The landscape of the cell whose south-west corner is at `origin` (game
/// units), from its 33 × 33 absolute heights (`row * 33 + col`, row 0
/// south), as a triangle mesh in Havok units. Squares are split along the
/// south-west to north-east diagonal, like the drawn landscape, so the
/// ground stood on is the ground seen. `None` for a wrong height count.
pub fn terrain_shape(origin: glam::Vec2, heights: &[f32]) -> Option<SharedShape> {
    if heights.len() != LAND_GRID * LAND_GRID || !heights.iter().all(|h| h.is_finite()) {
        return None;
    }
    let mut vertices = Vec::with_capacity(heights.len());
    for r in 0..LAND_GRID {
        for c in 0..LAND_GRID {
            vertices.push(Vector::new(
                to_havok(origin.x + c as f32 * LAND_SPACING),
                to_havok(origin.y + r as f32 * LAND_SPACING),
                to_havok(heights[r * LAND_GRID + c]),
            ));
        }
    }
    let n = LAND_GRID as u32;
    let mut tris = Vec::with_capacity(32 * 32 * 2);
    for r in 0..n - 1 {
        for c in 0..n - 1 {
            let sw = r * n + c;
            let se = sw + 1;
            let nw = sw + n;
            let ne = nw + 1;
            tris.push([sw, se, ne]);
            tris.push([sw, ne, nw]);
        }
    }
    SharedShape::trimesh_with_flags(vertices, tris, TriMeshFlags::FIX_INTERNAL_EDGES).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::Motion;
    use glam::{Quat, Vec3};
    use rapier3d::prelude::Ray;

    fn part(pieces: Vec<Piece>) -> ModelCollision {
        ModelCollision {
            parts: vec![Part {
                layer: 1,
                motion: Motion::Fixed,
                mass: 0.0,
                phantom: false,
                pieces,
            }],
        }
    }

    fn down_hit(shape: &SharedShape, x: f32, y: f32) -> Option<f32> {
        let ray = Ray::new(Vector::new(x, y, 100.0), Vector::new(0.0, 0.0, -1.0));
        shape
            .cast_ray(&Pose::IDENTITY, &ray, 1000.0, true)
            .map(|t| 100.0 - t)
    }

    #[test]
    fn box_scales_with_the_reference() {
        let m = part(vec![Piece::Cuboid {
            rotation: Quat::IDENTITY,
            center: Vec3::new(0.0, 0.0, 1.0),
            half_extents: Vec3::new(1.0, 1.0, 1.0),
            border: 0.0,
        }]);
        let s = model_shapes(&m, 2.0, |_| true);
        assert!(s.mesh.is_none());
        let shape = s.convex.unwrap();
        // Centre (0,0,2), half 2: top at z = 4.
        assert!((down_hit(&shape, 0.0, 0.0).unwrap() - 4.0).abs() < 1e-4);
        assert!(down_hit(&shape, 2.5, 0.0).is_none());
    }

    #[test]
    fn meshes_merge_and_primitives_compound() {
        let quad = Piece::Mesh {
            vertices: vec![
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::new(1.0, 1.0, 0.0),
            ],
            triangles: vec![[0, 1, 2], [2, 1, 3]],
        };
        let m = part(vec![
            quad.clone(),
            Piece::Ball {
                center: Vec3::new(5.0, 0.0, 0.0),
                radius: 1.0,
            },
            quad,
            Piece::Capsule {
                a: Vec3::ZERO,
                b: Vec3::Z,
                radius: 0.5,
            },
        ]);
        let s = model_shapes(&m, 1.0, |_| true);
        assert_eq!((s.triangles, s.primitives), (4, 2));
        assert!(s.mesh.is_some() && s.convex.is_some());
        let ball = down_hit(s.convex.as_ref().unwrap(), 5.0, 0.0).unwrap();
        assert!((ball - 1.0).abs() < 1e-4);
        // `keep` filters parts.
        assert!(model_shapes(&m, 1.0, |_| false).is_empty());
    }

    #[test]
    fn convex_border_grows_the_hull() {
        let cube: Vec<Vec3> = (0..8)
            .map(|i| Vec3::new((i & 1) as f32, ((i >> 1) & 1) as f32, ((i >> 2) & 1) as f32))
            .collect();
        let m = part(vec![Piece::Convex {
            points: cube,
            border: 0.1,
        }]);
        let s = model_shapes(&m, 1.0, |_| true);
        let top = down_hit(s.convex.as_ref().unwrap(), 0.5, 0.5).unwrap();
        assert!((top - 1.1).abs() < 1e-3, "{top}");
    }

    #[test]
    fn degenerate_pieces_are_dropped() {
        let m = part(vec![
            Piece::Ball {
                center: Vec3::NAN,
                radius: 1.0,
            },
            Piece::Convex {
                points: vec![Vec3::ZERO; 4],
                border: 0.0,
            },
        ]);
        assert!(model_shapes(&m, 1.0, |_| true).is_empty());
    }

    #[test]
    fn terrain_follows_heights_and_the_drawn_diagonal() {
        // A ridge: height 128 on the south-east corner vertex of the first
        // square only. With the SW-NE split, the SE vertex belongs only to
        // the south-east triangle, so the north-west half stays flat.
        let mut h = vec![0.0f32; LAND_GRID * LAND_GRID];
        h[1] = 128.0;
        let t = terrain_shape(glam::Vec2::new(4096.0, 0.0), &h).unwrap();
        let at = |x: f32, y: f32| down_hit(&t, to_havok(x), to_havok(y)).unwrap();
        // Inside the SE triangle near the SE corner: high.
        assert!(at(4096.0 + 120.0, 4.0) > to_havok(100.0));
        // Inside the NW triangle: flat.
        assert!(at(4096.0 + 8.0, 120.0).abs() < 1e-4);
        assert!(terrain_shape(glam::Vec2::ZERO, &h[1..]).is_none());
    }
}

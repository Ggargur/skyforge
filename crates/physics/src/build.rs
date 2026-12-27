//! Collision shapes ready to insert: a model's pieces at a reference
//! scale, and a cell's landscape. Building a triangle mesh builds its
//! BVH, so this runs on the loader's worker threads.

use std::sync::Arc;

use rapier3d::math::{Pose, Rotation, Vector};
use rapier3d::prelude::{SharedShape, TriMeshFlags};

use crate::collision::{BodyParams, Frame, Joint, JointKind, ModelCollision, Part, Piece};
use crate::layers::{LayerMask, layer};
use crate::units::to_havok;

/// Vertices per landscape side (`LAND` heights are 33 × 33).
pub const LAND_GRID: usize = 33;
/// Game units between landscape vertices.
pub const LAND_SPACING: f32 = 128.0;

/// What a part of a model becomes in the world.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Left out.
    Skip,
    /// A fixed collider the character collides with.
    Static,
    /// Part of the model's simulated body.
    Dynamic,
    /// Part of the model's trigger volume (a sensor).
    Trigger,
}

/// A simulated body of a model, in the model's frame (its pose is the
/// model's at rest): every dynamic part merged, or, in a model whose
/// bodies are jointed, one `bhkRigidBody`.
#[derive(Clone)]
pub struct BodyShape {
    /// The block of the node the body moves (when drawn): the node of its
    /// heaviest part.
    pub node: u32,
    /// Pieces in model space (a compound when there are several).
    pub shape: SharedShape,
    /// Kilograms, summed over the merged parts.
    pub mass: f32,
    /// Parameters of the merged parts, weighted by mass.
    pub params: BodyParams,
    /// The authored centre of mass (mass-weighted over the merged parts),
    /// in model space at the model's scale.
    pub centre_of_mass: Vector,
    /// The authored inertia tensor at the model's scale
    /// ([`Part::inertia`]), for a body of a single part.
    pub inertia: Option<glam::Mat3>,
    /// The Havok material of each piece of `shape`, in order (0: unknown).
    pub materials: Arc<[u32]>,
}

impl std::fmt::Debug for BodyShape {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BodyShape")
            .field("mass", &self.mass)
            .field("params", &self.params)
            .finish()
    }
}

/// Friction and restitution of a fixed surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Surface {
    pub friction: f32,
    pub restitution: f32,
}

impl Default for Surface {
    /// The values vanilla bodies are authored with.
    fn default() -> Self {
        let p = BodyParams::default();
        Surface {
            friction: p.friction,
            restitution: p.restitution,
        }
    }
}

/// The shapes of one model at one scale.
#[derive(Clone, Default)]
pub struct ModelShapes {
    /// Every triangle of the static parts in one mesh.
    pub mesh: Option<SharedShape>,
    /// Every primitive of the static parts (one shape or a compound).
    pub convex: Option<SharedShape>,
    /// The fixed parts of an animated model, apart so that they can move:
    /// each with the block of the node that carries it and its Havok
    /// material (0: unknown), at rest.
    pub keyed: Vec<(u32, u32, SharedShape)>,
    /// The indices into `keyed` of the parts on the trap layer.
    pub trap: Vec<usize>,
    /// The indices into `keyed` of a door's leaves ([`Part::swings`]).
    pub leaves: Vec<usize>,
    /// The simulated bodies: none, the dynamic parts merged into one, or
    /// one per `bhkRigidBody` when they are jointed.
    pub bodies: Vec<BodyShape>,
    /// Joints between [`ModelShapes::bodies`] (or a body and the model's
    /// fixed frame).
    pub joints: Vec<JointShape>,
    /// [`ModelCollision::cart`], at scale 1.
    pub cart: Option<crate::world::CartRig>,
    /// The trigger volume, when the model has trigger parts.
    pub sensor: Option<SharedShape>,
    /// Friction and restitution of the fixed parts (their mean), for
    /// Havok's way of combining two surfaces: the product.
    pub surface: Surface,
    pub triangles: usize,
    pub primitives: usize,
    /// The Havok material of each triangle of [`ModelShapes::mesh`], in
    /// its order (0: unknown).
    pub mesh_materials: Arc<[u32]>,
    /// The Havok material of each primitive of [`ModelShapes::convex`]
    /// (the compound's children in order, or its one shape).
    pub convex_materials: Arc<[u32]>,
    /// Every fixed part is on a layer only characters collide with (stair
    /// helpers, character-only collision boxes): simulated bodies pass
    /// through the fixed shapes.
    pub character_only: bool,
}

impl std::fmt::Debug for ModelShapes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelShapes")
            .field("mesh", &self.mesh.is_some())
            .field("convex", &self.convex.is_some())
            .field("bodies", &self.bodies)
            .field("joints", &self.joints.len())
            .field("sensor", &self.sensor.is_some())
            .field("triangles", &self.triangles)
            .field("primitives", &self.primitives)
            .finish()
    }
}

impl ModelShapes {
    pub fn is_empty(&self) -> bool {
        self.mesh.is_none()
            && self.convex.is_none()
            && self.keyed.is_empty()
            && self.bodies.is_empty()
            && self.sensor.is_none()
    }

    /// The fixed shapes, each placed at the model's origin.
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

/// The convex hull of a mesh piece, as a primitive (a simulated body
/// cannot be a triangle mesh: rapier has no mesh-against-mesh contacts and
/// a mesh has no volume).
fn hull(piece: &Piece, s: f32) -> Option<(Pose, SharedShape)> {
    let Piece::Mesh { vertices, .. } = piece else {
        return None;
    };
    if !vertices.iter().all(|p| finite(*p)) {
        return None;
    }
    let pts: Vec<Vector> = vertices.iter().map(|p| v(*p * s)).collect();
    Some((Pose::IDENTITY, SharedShape::convex_hull(&pts)?))
}

/// Shapes in one: the shape itself when it sits at the origin, else a
/// compound.
fn combine(mut prims: Vec<(Pose, SharedShape)>) -> Option<SharedShape> {
    match prims.len() {
        0 => None,
        1 if prims[0].0 == Pose::IDENTITY => prims.pop().map(|(_, s)| s),
        _ => Some(SharedShape::compound(prims)),
    }
}

/// The merged body of the dynamic parts `parts` at scale `s`.
fn body_shape(parts: &[&Part], s: f32) -> Option<BodyShape> {
    let mut prims: Vec<(Pose, SharedShape)> = Vec::new();
    let mut materials = Vec::new();
    for part in parts {
        for (k, piece) in part.pieces.iter().enumerate() {
            let prim = match piece {
                Piece::Mesh { .. } => hull(piece, s),
                p => primitive(p, s),
            };
            if let Some(prim) = prim {
                prims.push(prim);
                materials.push(part.materials.get(k).copied().unwrap_or(0));
            }
        }
    }
    let shape = combine(prims)?;
    let mass: f32 = parts.iter().map(|p| p.mass.max(0.0)).sum();
    if !(mass.is_finite() && mass > 0.0) {
        return None;
    }
    let centre = parts
        .iter()
        .map(|p| p.centre_of_mass * p.mass.max(0.0))
        .sum::<glam::Vec3>()
        / mass
        * s;
    let weighted = |f: fn(&BodyParams) -> f32| {
        parts
            .iter()
            .map(|p| f(&p.body) * p.mass.max(0.0))
            .sum::<f32>()
            / mass
    };
    let node = parts
        .iter()
        .max_by(|a, b| a.mass.total_cmp(&b.mass))
        .map_or(0, |p| p.node);
    Some(BodyShape {
        node,
        shape,
        mass,
        params: BodyParams {
            friction: weighted(|b| b.friction),
            restitution: weighted(|b| b.restitution),
            linear_damping: weighted(|b| b.linear_damping),
            angular_damping: weighted(|b| b.angular_damping),
            gravity_factor: weighted(|b| b.gravity_factor),
        },
        centre_of_mass: if centre.is_finite() {
            v(centre)
        } else {
            Vector::ZERO
        },
        // Several parts merged would need theirs moved to the common
        // centre of mass: the shape's stands for them.
        inertia: match parts {
            [only] => only.inertia.map(|i| i * (s * s)),
            _ => None,
        },
        materials: materials.into(),
    })
}

/// A joint between two bodies of a model, or a body and the model's fixed
/// frame, at the model's scale.
#[derive(Debug, Clone, PartialEq)]
pub struct JointShape {
    /// Index in [`ModelShapes::bodies`].
    pub a: usize,
    /// Index in [`ModelShapes::bodies`]; `None`: the model's fixed frame
    /// (a fixed or keyframed body, or the world).
    pub b: Option<usize>,
    /// The joint's frames in the model's frame (scaled), which is each
    /// body's frame at rest.
    pub frame_a: Pose,
    pub frame_b: Pose,
    pub kind: JointKind,
    pub friction: f32,
    pub strength: Option<f32>,
    pub breaks_at: Option<f32>,
}

fn pose(f: &Frame, s: f32) -> Pose {
    let r = f.rotation;
    Pose::from_parts(v(f.pivot * s), Rotation::from_xyzw(r.x, r.y, r.z, r.w))
}

/// The simulated bodies of `dynamic` and the joints between them. A model
/// without joints between its bodies, or with skinned geometry (whose
/// bones the bodies would move, which is not drawn yet), merges them into
/// one rigid body, joints dropped. Otherwise each `bhkRigidBody` is a body
/// and each constraint with a dynamic entity a joint; the other entity,
/// when it is not simulated (a fixed bracket), is the model's fixed frame.
fn bodies_and_joints(
    model: &ModelCollision,
    dynamic: &[&Part],
    s: f32,
) -> (Vec<BodyShape>, Vec<JointShape>) {
    let merged = || (body_shape(dynamic, s).into_iter().collect(), Vec::new());
    let is_dynamic = |b: u32| dynamic.iter().any(|p| p.rigid_body == Some(b));
    let usable: Vec<&Joint> = model
        .joints
        .iter()
        .filter(|j| is_dynamic(j.a) || j.b.is_some_and(is_dynamic))
        .collect();
    if model.skinned || usable.is_empty() {
        return merged();
    }
    let mut blocks: Vec<u32> = Vec::new();
    let mut bodies = Vec::new();
    for b in dynamic.iter().filter_map(|p| p.rigid_body) {
        if blocks.contains(&b) {
            continue;
        }
        let parts: Vec<&Part> = dynamic
            .iter()
            .copied()
            .filter(|p| p.rigid_body == Some(b))
            .collect();
        if let Some(shape) = body_shape(&parts, s) {
            blocks.push(b);
            bodies.push(shape);
        }
    }
    let index = |b: u32| blocks.iter().position(|&x| x == b);
    let mut joints = Vec::new();
    for j in usable {
        let (a, b) = (index(j.a), j.b.and_then(index));
        // A simulated entity first: the other is fixed (or simulated).
        let (a, b, fa, fb) = match (a, b) {
            (Some(a), b) => (a, b, &j.frame_a, &j.frame_b),
            (None, Some(b)) => (b, None, &j.frame_b, &j.frame_a),
            (None, None) => continue,
        };
        let kind = match j.kind {
            JointKind::Rail { limits } => JointKind::Rail {
                limits: limits.map(|l| l * s),
            },
            JointKind::Spring { length } => JointKind::Spring { length: length * s },
            k => k,
        };
        joints.push(JointShape {
            a,
            b,
            frame_a: pose(fa, s),
            frame_b: pose(fb, s),
            kind,
            friction: j.friction,
            strength: j.strength,
            breaks_at: j.breaks_at,
        });
    }
    if bodies.is_empty() {
        return merged();
    }
    (bodies, joints)
}

/// The trigger volume of `parts` at scale `s`: primitives and meshes in
/// one compound (meshes as convex hulls).
fn sensor_shape(parts: &[&Part], s: f32) -> Option<SharedShape> {
    let mut prims: Vec<(Pose, SharedShape)> = Vec::new();
    for part in parts {
        for piece in &part.pieces {
            prims.extend(match piece {
                // A compound cannot hold a triangle mesh, and a trigger
                // volume is convex in practice: its hull stands in.
                Piece::Mesh { .. } => hull(piece, s),
                p => primitive(p, s),
            });
        }
    }
    combine(prims)
}

/// The shapes of one part: its primitives in one, each mesh on
/// its own.
fn keyed_shapes(part: &Part, s: f32) -> impl Iterator<Item = SharedShape> {
    let mesh = move |piece: &Piece| {
        let Piece::Mesh {
            vertices,
            triangles,
        } = piece
        else {
            return None;
        };
        if !vertices.iter().all(|p| finite(*p)) {
            return None;
        }
        let points = vertices.iter().map(|p| v(*p * s)).collect();
        let count = vertices.len() as u32;
        let triangles = (triangles.iter().copied())
            .filter(|t| t.iter().all(|&i| i < count))
            .collect();
        SharedShape::trimesh_with_flags(points, triangles, TriMeshFlags::FIX_INTERNAL_EDGES).ok()
    };
    let prims = part.pieces.iter().filter_map(|p| primitive(p, s)).collect();
    (part.pieces.iter().filter_map(mesh)).chain(combine(prims))
}

/// Builds the shapes of `model` scaled by `scale` (a reference's `XSCL`),
/// each part going where `role` sends it. Degenerate pieces are dropped.
pub fn model_shapes(
    model: &ModelCollision,
    scale: f32,
    role: impl Fn(&Part) -> Role,
) -> ModelShapes {
    let mut vertices: Vec<Vector> = Vec::new();
    let mut triangles: Vec<[u32; 3]> = Vec::new();
    let mut prims: Vec<(Pose, SharedShape)> = Vec::new();
    let mut mesh_materials: Vec<u32> = Vec::new();
    let mut convex_materials: Vec<u32> = Vec::new();
    let mut dynamic: Vec<&Part> = Vec::new();
    let mut triggers: Vec<&Part> = Vec::new();
    let mut fixed = (0.0f32, 0.0f32, 0u32);
    let mut keyed = Vec::new();
    let mut trap = Vec::new();
    let mut leaves = Vec::new();
    let mut character_only = true;
    for part in &model.parts {
        match role(part) {
            Role::Skip => continue,
            Role::Dynamic => {
                dynamic.push(part);
                continue;
            }
            Role::Trigger => {
                triggers.push(part);
                continue;
            }
            Role::Static => {
                character_only &= LayerMask::CHARACTER_ONLY.contains(part.layer);
                fixed = (
                    fixed.0 + part.body.friction,
                    fixed.1 + part.body.restitution,
                    fixed.2 + 1,
                );
                // Which nodes a graph moves is not known here, and a moved
                // part is not always marked keyframed (portcullises).
                if model.animated || part.swings {
                    let material = part.materials.first().copied().unwrap_or(0);
                    let first = keyed.len();
                    keyed.extend(keyed_shapes(part, scale).map(|s| (part.node, material, s)));
                    if part.swings {
                        leaves.extend(first..keyed.len());
                    }
                    if part.layer == layer::TRAP {
                        trap.extend(first..keyed.len());
                    }
                    continue;
                }
            }
        }
        for (k, piece) in part.pieces.iter().enumerate() {
            let material = part.materials.get(k).copied().unwrap_or(0);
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
                    // Degenerate triangles go here rather than in the mesh
                    // builder, so the mesh's triangles stay in the order of
                    // `mesh_materials`.
                    for t in ts {
                        let [a, b, c] = t.map(|i| vertices.get((i + base) as usize).copied());
                        let (Some(a), Some(b), Some(c)) = (a, b, c) else {
                            continue;
                        };
                        if a == b || b == c || a == c {
                            continue;
                        }
                        triangles.push(t.map(|i| i + base));
                        mesh_materials.push(material);
                    }
                }
                p => {
                    if let Some(prim) = primitive(p, scale) {
                        prims.push(prim);
                        convex_materials.push(material);
                    }
                }
            }
        }
    }
    let tri_count = triangles.len();
    let mesh = if triangles.is_empty() {
        None
    } else {
        // No DELETE_DEGENERATE_TRIANGLES: the loop above already drops
        // them, and a second filter could get out of step with
        // `mesh_materials`.
        SharedShape::trimesh_with_flags(vertices, triangles, TriMeshFlags::FIX_INTERNAL_EDGES).ok()
    };
    debug_assert!(mesh.as_ref().is_none_or(|m| {
        m.as_trimesh()
            .is_some_and(|t| t.indices().len() == mesh_materials.len())
    }));
    let primitives = prims.len();
    let convex = combine(prims);
    let (bodies, joints) = bodies_and_joints(model, &dynamic, scale);
    ModelShapes {
        cart: model.cart,
        keyed,
        trap,
        leaves,
        mesh,
        convex,
        bodies,
        joints,
        sensor: sensor_shape(&triggers, scale),
        surface: if fixed.2 > 0 && fixed.0.is_finite() && fixed.1.is_finite() {
            Surface {
                friction: fixed.0 / fixed.2 as f32,
                restitution: fixed.1 / fixed.2 as f32,
            }
        } else {
            Surface::default()
        },
        triangles: tri_count,
        primitives,
        mesh_materials: mesh_materials.into(),
        convex_materials: convex_materials.into(),
        character_only: character_only && fixed.2 > 0,
    }
}

/// The landscape of the cell whose south-west corner is at `origin` (game
/// units), from its 33 × 33 absolute heights (`row * 33 + col`, row 0
/// south), as a triangle mesh in Havok units. Squares are split along the
/// south-west to north-east diagonal, like the drawn landscape, so the
/// ground stood on is the ground seen. The quadrants `hidden` flags (0
/// south-west, 1 south-east, 2 north-west, 3 north-east; the cell's
/// `XCLC` land flags) are left out, as they are not drawn. `None` for a
/// wrong height count, or with every quadrant hidden.
pub fn terrain_shape(
    origin: glam::Vec2,
    heights: &[f32],
    hidden: [bool; 4],
) -> Option<SharedShape> {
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
    let half = (n - 1) / 2;
    let mut tris = Vec::with_capacity(32 * 32 * 2);
    for r in 0..n - 1 {
        for c in 0..n - 1 {
            if hidden[usize::from(r >= half) * 2 + usize::from(c >= half)] {
                continue;
            }
            let sw = r * n + c;
            let se = sw + 1;
            let nw = sw + n;
            let ne = nw + 1;
            tris.push([sw, se, ne]);
            tris.push([sw, ne, nw]);
        }
    }
    if tris.is_empty() {
        return None;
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
                ..Part::default()
            }],
            ..Default::default()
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
        let s = model_shapes(&m, 2.0, |_| Role::Static);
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
        let s = model_shapes(&m, 1.0, |_| Role::Static);
        assert_eq!((s.triangles, s.primitives), (4, 2));
        assert!(s.mesh.is_some() && s.convex.is_some());
        let ball = down_hit(s.convex.as_ref().unwrap(), 5.0, 0.0).unwrap();
        assert!((ball - 1.0).abs() < 1e-4);
        // `keep` filters parts.
        assert!(model_shapes(&m, 1.0, |_| Role::Skip).is_empty());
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
        let s = model_shapes(&m, 1.0, |_| Role::Static);
        let top = down_hit(s.convex.as_ref().unwrap(), 0.5, 0.5).unwrap();
        assert!((top - 1.1).abs() < 1e-3, "{top}");
    }

    fn dynamic(mass: f32, friction: f32, pieces: Vec<Piece>) -> Part {
        Part {
            layer: 4,
            motion: Motion::Dynamic,
            mass,
            body: BodyParams {
                friction,
                ..BodyParams::default()
            },
            pieces,
            ..Part::default()
        }
    }

    fn ball(x: f32) -> Piece {
        Piece::Ball {
            center: Vec3::new(x, 0.0, 0.0),
            radius: 0.5,
        }
    }

    #[test]
    fn roles_send_parts_to_statics_bodies_and_sensors() {
        let model = ModelCollision {
            parts: vec![
                dynamic(4.0, 0.5, vec![ball(0.0)]),
                Part {
                    layer: 12,
                    phantom: true,
                    pieces: vec![ball(3.0)],
                    ..Part::default()
                },
                Part {
                    layer: 1,
                    pieces: vec![ball(6.0)],
                    ..Part::default()
                },
                Part {
                    layer: 2,
                    pieces: vec![ball(9.0)],
                    ..Part::default()
                },
            ],
            ..Default::default()
        };
        let s = model_shapes(&model, 1.0, |p| match p.layer {
            4 => Role::Dynamic,
            12 => Role::Trigger,
            1 => Role::Static,
            _ => Role::Skip,
        });
        assert_eq!(s.primitives, 1, "one static ball");
        assert!(!s.bodies.is_empty() && s.sensor.is_some() && s.convex.is_some());
        assert!(!s.is_empty());
        assert_eq!(s.shapes().count(), 1, "the body and sensor are not fixed");
        // Nothing but skipped parts: empty.
        assert!(model_shapes(&model, 1.0, |_| Role::Skip).is_empty());
    }

    #[test]
    fn dynamic_parts_merge_into_one_body_with_summed_mass() {
        let model = ModelCollision {
            parts: vec![
                dynamic(1.0, 0.2, vec![ball(0.0)]),
                dynamic(3.0, 0.6, vec![ball(2.0)]),
            ],
            ..Default::default()
        };
        let b = model_shapes(&model, 1.0, |_| Role::Dynamic)
            .bodies
            .into_iter()
            .next()
            .unwrap();
        assert_eq!(b.mass, 4.0);
        // Friction weighted by mass: (0.2 + 3 * 0.6) / 4 = 0.5.
        assert!((b.params.friction - 0.5).abs() < 1e-6, "{:?}", b.params);
        // Two balls 2 m apart: a compound spanning 3 m.
        let aabb = b.shape.compute_local_aabb();
        assert!((aabb.maxs.x - aabb.mins.x - 3.0).abs() < 1e-4);
    }

    #[test]
    fn the_merged_body_keeps_the_authored_centre_of_mass_scaled() {
        let at = |m: f32, x: f32| Part {
            centre_of_mass: Vec3::new(x, 0.0, 0.0),
            ..dynamic(m, 0.5, vec![ball(x)])
        };
        let model = ModelCollision {
            parts: vec![at(1.0, 0.0), at(3.0, 2.0)],
            ..Default::default()
        };
        let b = model_shapes(&model, 2.0, |_| Role::Dynamic)
            .bodies
            .into_iter()
            .next()
            .unwrap();
        // (1 * 0 + 3 * 2) / 4 = 1.5, at scale 2.
        assert!(
            (b.centre_of_mass.x - 3.0).abs() < 1e-5,
            "{:?}",
            b.centre_of_mass
        );
        assert_eq!((b.centre_of_mass.y, b.centre_of_mass.z), (0.0, 0.0));
    }

    #[test]
    fn fixed_parts_give_the_surface_their_mean_friction_and_restitution() {
        let solid = |f: f32, r: f32| Part {
            layer: 1,
            motion: Motion::Fixed,
            body: BodyParams {
                friction: f,
                restitution: r,
                ..BodyParams::default()
            },
            pieces: vec![ball(0.0)],
            ..Part::default()
        };
        let model = ModelCollision {
            parts: vec![solid(0.2, 0.0), solid(0.6, 0.5)],
            ..Default::default()
        };
        let s = model_shapes(&model, 1.0, |_| Role::Static).surface;
        assert!((s.friction - 0.4).abs() < 1e-6 && (s.restitution - 0.25).abs() < 1e-6);
        // Nothing fixed: the vanilla defaults.
        let s = model_shapes(&ModelCollision::default(), 1.0, |_| Role::Static).surface;
        assert_eq!(s, Surface::default());
    }

    #[test]
    fn a_dynamic_mesh_is_simulated_as_its_convex_hull() {
        let cube: Vec<Vec3> = (0..8)
            .map(|i| Vec3::new((i & 1) as f32, ((i >> 1) & 1) as f32, ((i >> 2) & 1) as f32))
            .collect();
        let mesh = Piece::Mesh {
            vertices: cube,
            triangles: vec![[0, 1, 2], [1, 3, 2], [4, 6, 5], [5, 6, 7]],
        };
        let model = ModelCollision {
            parts: vec![dynamic(2.0, 0.5, vec![mesh])],
            ..Default::default()
        };
        let s = model_shapes(&model, 2.0, |_| Role::Dynamic);
        let b = s.bodies.into_iter().next().unwrap();
        assert!(s.mesh.is_none());
        // The hull of the unit cube at scale 2 has the volume of 8.
        let volume = b.shape.mass_properties(1.0).mass();
        assert!((volume - 8.0).abs() < 1e-3, "{volume}");
    }

    #[test]
    fn a_dynamic_part_without_mass_has_no_body() {
        let model = ModelCollision {
            parts: vec![dynamic(0.0, 0.5, vec![ball(0.0)])],
            ..Default::default()
        };
        assert!(
            model_shapes(&model, 1.0, |_| Role::Dynamic)
                .bodies
                .is_empty()
        );
    }

    #[test]
    fn trigger_parts_make_one_sensor_volume() {
        let tri = Piece::Mesh {
            vertices: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z],
            triangles: vec![[0, 1, 2], [0, 1, 3], [0, 2, 3], [1, 2, 3]],
        };
        let model = ModelCollision {
            parts: vec![Part {
                layer: 12,
                phantom: true,
                pieces: vec![ball(0.0), tri],
                ..Part::default()
            }],
            ..Default::default()
        };
        let s = model_shapes(&model, 1.0, |_| Role::Trigger);
        assert!(s.sensor.is_some());
        assert!(s.bodies.is_empty() && s.convex.is_none() && s.mesh.is_none());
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
        assert!(model_shapes(&m, 1.0, |_| Role::Static).is_empty());
    }

    #[test]
    fn terrain_follows_heights_and_the_drawn_diagonal() {
        // A ridge: height 128 on the south-east corner vertex of the first
        // square only. With the SW-NE split, the SE vertex belongs only to
        // the south-east triangle, so the north-west half stays flat.
        let mut h = vec![0.0f32; LAND_GRID * LAND_GRID];
        h[1] = 128.0;
        let t = terrain_shape(glam::Vec2::new(4096.0, 0.0), &h, [false; 4]).unwrap();
        let at = |x: f32, y: f32| down_hit(&t, to_havok(x), to_havok(y)).unwrap();
        // Inside the SE triangle near the SE corner: high.
        assert!(at(4096.0 + 120.0, 4.0) > to_havok(100.0));
        // Inside the NW triangle: flat.
        assert!(at(4096.0 + 8.0, 120.0).abs() < 1e-4);
        assert!(terrain_shape(glam::Vec2::ZERO, &h[1..], [false; 4]).is_none());
    }

    /// A quadrant the cell hides has no ground (#148); with all four
    /// hidden there is no shape at all.
    #[test]
    fn hidden_quadrants_are_left_out_of_the_terrain() {
        let h = vec![64.0f32; LAND_GRID * LAND_GRID];
        let t = terrain_shape(glam::Vec2::ZERO, &h, [false, true, true, false]).unwrap();
        let at = |x: f32, y: f32| down_hit(&t, to_havok(x), to_havok(y));
        assert!(at(1000.0, 1000.0).is_some(), "south-west is solid");
        assert!(at(3000.0, 1000.0).is_none(), "south-east is hidden");
        assert!(at(1000.0, 3000.0).is_none(), "north-west is hidden");
        assert!(at(3000.0, 3000.0).is_some(), "north-east is solid");
        assert!(terrain_shape(glam::Vec2::ZERO, &h, [true; 4]).is_none());
    }
}

//! A model's collision, read from its NIF: every rigid body (and phantom)
//! hanging off a node, with its Havok shape tree flattened into pieces
//! placed in model space, in Havok units.
//!
//! Placement: the owning node's root-space transform (game units, scaled
//! into Havok units), then for `bhkRigidBodyT` the body's translation and
//! rotation, then every `bhkTransformShape`/`bhkConvexTransformShape` on
//! the way down. A plain `bhkRigidBody`'s translation and rotation are
//! ignored, as nif.xml documents and NifSkope does.

use glam::{Affine3A, Mat3, Mat4, Quat, Vec3};
use sky_nif::{Block, CompressedMeshData, HavokShape, Nif, Ref, RigidBody, motion};

use crate::units::HAVOK_SCALE;

/// How a body moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    /// Never moves (statics, architecture, furniture).
    Fixed,
    /// Moved by animation, not by forces (doors, traps).
    Keyframed,
    /// Simulated (clutter, items).
    Dynamic,
}

/// One convex primitive or triangle mesh in model space (Havok units).
#[derive(Debug, Clone, PartialEq)]
pub enum Piece {
    Ball {
        center: Vec3,
        radius: f32,
    },
    /// A box with rounded edges (`border` is Havok's convex radius).
    Cuboid {
        rotation: Quat,
        center: Vec3,
        half_extents: Vec3,
        border: f32,
    },
    Capsule {
        a: Vec3,
        b: Vec3,
        radius: f32,
    },
    /// The convex hull of `points`, grown by `border`.
    Convex {
        points: Vec<Vec3>,
        border: f32,
    },
    Mesh {
        vertices: Vec<Vec3>,
        triangles: Vec<[u32; 3]>,
    },
}

impl Piece {
    /// Number of triangles (0 for primitives).
    pub fn triangles(&self) -> usize {
        match self {
            Piece::Mesh { triangles, .. } => triangles.len(),
            _ => 0,
        }
    }
}

/// One rigid body or phantom of a model.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    /// Collision layer of the body's filter.
    pub layer: u8,
    pub motion: Motion,
    /// Kilograms (0 for fixed bodies).
    pub mass: f32,
    /// A phantom (`bhkSimpleShapePhantom`): reports overlaps, never blocks.
    pub phantom: bool,
    pub pieces: Vec<Piece>,
}

/// Everything collidable in one model.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ModelCollision {
    pub parts: Vec<Part>,
}

/// Deepest shape nesting followed (vanilla stays under 5).
const MAX_DEPTH: usize = 16;

fn motion_of(rb: &RigidBody) -> Motion {
    match rb.motion_system {
        motion::KEYFRAMED => Motion::Keyframed,
        motion::FIXED | motion::CHARACTER => Motion::Fixed,
        _ if rb.mass > 0.0 => Motion::Dynamic,
        _ => Motion::Fixed,
    }
}

fn quat(q: [f32; 4]) -> Quat {
    let q = Quat::from_xyzw(q[0], q[1], q[2], q[3]);
    if q.length_squared() > 1e-6 {
        q.normalize()
    } else {
        Quat::IDENTITY
    }
}

/// A node's root-space transform as an affine map into Havok units.
fn node_affine(t: &sky_nif::Transform) -> Affine3A {
    let r = Mat3::from_cols_array_2d(&t.rotation).transpose();
    Affine3A::from_mat3_translation(r * t.scale, Vec3::from(t.translation) / HAVOK_SCALE)
}

/// Uniform scale of an affine map (length of its first axis).
fn scale_of(xf: &Affine3A) -> f32 {
    Vec3::from(xf.matrix3.x_axis).length()
}

/// Rotation of an affine map with its scale removed.
fn rotation_of(xf: &Affine3A) -> Quat {
    let s = scale_of(xf);
    if s <= 0.0 {
        return Quat::IDENTITY;
    }
    Quat::from_mat3(&(Mat3::from(xf.matrix3) / s)).normalize()
}

/// Reads every rigid body and phantom of `nif`. Bodies the file does not
/// resolve (dangling references, unknown shapes) are skipped; a model
/// without Havok blocks gives an empty [`ModelCollision`].
pub fn model_collision(nif: &Nif) -> ModelCollision {
    let mut parts = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for v in nif.walk() {
        let Some(av) = v.block.av_object() else {
            continue;
        };
        let Some(co) = nif.get_ref::<sky_nif::CollisionObject>(av.collision) else {
            continue;
        };
        // A node shared by several parents is walked once per path; its
        // body is placed once (the first path, like `transform_of`).
        if !seen.insert(v.index) {
            continue;
        }
        let node = node_affine(&v.transform);
        match nif.resolve(co.body) {
            Some(Block::RigidBody(rb)) => {
                let xf = if rb.transformed {
                    node * Affine3A::from_rotation_translation(
                        quat(rb.rotation),
                        Vec3::new(rb.translation[0], rb.translation[1], rb.translation[2]),
                    )
                } else {
                    node
                };
                let mut pieces = Vec::new();
                shape_pieces(nif, rb.shape, xf, 0, &mut pieces);
                if !pieces.is_empty() {
                    parts.push(Part {
                        layer: rb.filter.layer,
                        motion: motion_of(rb),
                        mass: rb.mass,
                        phantom: false,
                        pieces,
                    });
                }
            }
            Some(Block::Phantom(p)) => {
                let xf = node * Affine3A::from_mat4(Mat4::from_cols_array(&p.transform));
                let mut pieces = Vec::new();
                shape_pieces(nif, p.shape, xf, 0, &mut pieces);
                if !pieces.is_empty() {
                    parts.push(Part {
                        layer: p.filter.layer,
                        motion: Motion::Fixed,
                        mass: 0.0,
                        phantom: true,
                        pieces,
                    });
                }
            }
            _ => {}
        }
    }
    ModelCollision { parts }
}

fn mesh_piece(verts: &[[f32; 3]], tris: Vec<[u32; 3]>, xf: Affine3A) -> Option<Piece> {
    if tris.is_empty() {
        return None;
    }
    let vertices = verts
        .iter()
        .map(|v| xf.transform_point3(Vec3::from(*v)))
        .collect();
    Some(Piece::Mesh {
        vertices,
        triangles: tris,
    })
}

fn cms_piece(data: &CompressedMeshData, xf: Affine3A) -> Option<Piece> {
    let (verts, tris) = data.triangles();
    mesh_piece(&verts, tris, xf)
}

/// Twelve points around each end of a cylinder: a hull close to it.
fn cylinder_points(a: Vec3, b: Vec3, radius: f32) -> Vec<Vec3> {
    let axis = (b - a).normalize_or_zero();
    if axis == Vec3::ZERO {
        return Vec::new();
    }
    let u = axis.any_orthonormal_vector();
    let w = axis.cross(u);
    let mut out = Vec::with_capacity(24);
    for i in 0..12 {
        let t = i as f32 * std::f32::consts::TAU / 12.0;
        let d = (u * t.cos() + w * t.sin()) * radius;
        out.push(a + d);
        out.push(b + d);
    }
    out
}

fn shape_pieces(nif: &Nif, shape: Ref, xf: Affine3A, depth: usize, out: &mut Vec<Piece>) {
    if depth > MAX_DEPTH {
        return;
    }
    let Some(shape) = nif.get_ref::<HavokShape>(shape) else {
        return;
    };
    let s = scale_of(&xf);
    match shape {
        HavokShape::Sphere { radius, .. } => out.push(Piece::Ball {
            center: xf.transform_point3(Vec3::ZERO),
            radius: radius * s,
        }),
        HavokShape::Box {
            radius,
            half_extents,
            ..
        } => out.push(Piece::Cuboid {
            rotation: rotation_of(&xf),
            center: xf.transform_point3(Vec3::ZERO),
            half_extents: Vec3::from(*half_extents) * s,
            border: radius * s,
        }),
        HavokShape::Capsule { radius, a, b, .. } => out.push(Piece::Capsule {
            a: xf.transform_point3(Vec3::from(*a)),
            b: xf.transform_point3(Vec3::from(*b)),
            radius: radius * s,
        }),
        HavokShape::Cylinder {
            radius,
            a,
            b,
            cylinder_radius,
            ..
        } => {
            let pts = cylinder_points(
                Vec3::new(a[0], a[1], a[2]),
                Vec3::new(b[0], b[1], b[2]),
                *cylinder_radius,
            );
            if !pts.is_empty() {
                out.push(Piece::Convex {
                    points: pts.iter().map(|p| xf.transform_point3(*p)).collect(),
                    border: radius * s,
                });
            }
        }
        HavokShape::ConvexVertices {
            radius, vertices, ..
        } => {
            if vertices.len() >= 4 {
                out.push(Piece::Convex {
                    points: vertices
                        .iter()
                        .map(|v| xf.transform_point3(Vec3::new(v[0], v[1], v[2])))
                        .collect(),
                    border: radius * s,
                });
            }
        }
        HavokShape::Transform {
            shape, transform, ..
        } => {
            let m = Affine3A::from_mat4(Mat4::from_cols_array(transform));
            shape_pieces(nif, *shape, xf * m, depth + 1, out);
        }
        HavokShape::List { shapes, .. } => {
            for sub in shapes {
                shape_pieces(nif, *sub, xf, depth + 1, out);
            }
        }
        HavokShape::MoppBvTree { shape, .. } => shape_pieces(nif, *shape, xf, depth + 1, out),
        HavokShape::CompressedMesh { data, .. } => {
            if let Some(d) = nif.get_ref::<CompressedMeshData>(*data) {
                out.extend(cms_piece(d, xf));
            }
        }
        HavokShape::NiTriStrips { strips, scale, .. } => {
            // TODO(unverified): vertices taken as Havok units times the
            // shape's scale (27 vanilla files, levers and the like).
            let k = Affine3A::from_scale(Vec3::new(scale[0], scale[1], scale[2]));
            for r in strips {
                if let Some(d) = nif.get_ref::<sky_nif::NiTriGeometryData>(*r) {
                    let tris = d
                        .triangles
                        .iter()
                        .filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2])
                        .filter(|t| t.iter().all(|&i| usize::from(i) < d.vertices.len()))
                        .map(|t| t.map(u32::from))
                        .collect();
                    out.extend(mesh_piece(&d.vertices, tris, xf * k));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{NifWriter, rigid_body};

    fn approx(a: Vec3, b: Vec3) -> bool {
        (a - b).abs().max_element() < 1e-4
    }

    #[test]
    fn model_without_collision_is_empty() {
        let mut w = NifWriter::new();
        w.node(&[], -1, [0.0; 3], 1.0);
        let nif = w.parse();
        assert!(model_collision(&nif).parts.is_empty());
    }

    #[test]
    fn box_on_a_translated_node_is_placed_in_havok_units() {
        let mut w = NifWriter::new();
        // 0: root node at (70, 0, 0) game units = (1.000.., 0, 0) m.
        w.node(&[], 1, [HAVOK_SCALE, 0.0, 0.0], 1.0);
        w.collision_object(0, 2);
        w.block("bhkRigidBody", rigid_body(3, 1, [9.0; 3], 0.0, 7));
        w.box_shape([1.0, 2.0, 0.5], 0.01);
        let m = model_collision(&w.parse());
        assert_eq!(m.parts.len(), 1);
        let p = &m.parts[0];
        assert_eq!((p.layer, p.motion, p.phantom), (1, Motion::Fixed, false));
        let Piece::Cuboid {
            center,
            half_extents,
            border,
            ..
        } = p.pieces[0]
        else {
            panic!("not a box: {:?}", p.pieces[0]);
        };
        // bhkRigidBody (not T) ignores its translation.
        assert!(approx(center, Vec3::new(1.0, 0.0, 0.0)), "{center}");
        assert!(approx(half_extents, Vec3::new(1.0, 2.0, 0.5)));
        assert!((border - 0.01).abs() < 1e-6);
    }

    #[test]
    fn rigid_body_t_and_transform_shapes_compose() {
        let mut w = NifWriter::new();
        // Node scaled 2x: shapes double too.
        w.node(&[], 1, [0.0; 3], 2.0);
        w.collision_object(0, 2);
        w.block("bhkRigidBodyT", rigid_body(3, 4, [0.0, 0.0, 1.0], 5.0, 3));
        // Transform shape: +1 m along x, around a sphere of 0.5 m.
        let mut m = [0.0f32; 16];
        m[0] = 1.0;
        m[5] = 1.0;
        m[10] = 1.0;
        m[15] = 1.0;
        m[12] = 1.0;
        w.transform_shape(4, m);
        w.sphere(0.5);
        let p = &model_collision(&w.parse()).parts[0];
        assert_eq!(p.motion, Motion::Dynamic);
        assert_eq!(p.mass, 5.0);
        let Piece::Ball { center, radius } = p.pieces[0] else {
            panic!("not a ball");
        };
        // node(2x) * T(0,0,1) * T(1,0,0): (2, 0, 2).
        assert!(approx(center, Vec3::new(2.0, 0.0, 2.0)), "{center}");
        assert!((radius - 1.0).abs() < 1e-6);
    }

    #[test]
    fn list_and_mopp_compressed_mesh() {
        let mut w = NifWriter::new();
        w.node(&[], 1, [0.0; 3], 1.0);
        w.collision_object(0, 2);
        w.block("bhkRigidBody", rigid_body(3, 1, [0.0; 3], 0.0, 7));
        w.list(&[4, 5]);
        w.mopp(6);
        w.capsule([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 0.25);
        w.cms(7);
        w.cms_data_quad();
        let p = &model_collision(&w.parse()).parts[0];
        assert_eq!(p.pieces.len(), 2);
        assert_eq!(p.pieces[0].triangles(), 2);
        assert!(matches!(p.pieces[1], Piece::Capsule { radius, .. } if radius == 0.25));
    }

    #[test]
    fn phantoms_are_marked() {
        let mut w = NifWriter::new();
        w.node(&[], 1, [0.0; 3], 1.0);
        w.sp_collision_object(0, 2);
        w.phantom(3, 12);
        w.sphere(1.0);
        let p = &model_collision(&w.parse()).parts[0];
        assert!(p.phantom);
        assert_eq!(p.layer, 12);
    }

    #[test]
    fn keyframed_bodies_are_not_dynamic() {
        let mut w = NifWriter::new();
        w.node(&[], 1, [0.0; 3], 1.0);
        w.collision_object(0, 2);
        w.block("bhkRigidBody", rigid_body(3, 2, [0.0; 3], 10.0, 6));
        w.sphere(1.0);
        assert_eq!(
            model_collision(&w.parse()).parts[0].motion,
            Motion::Keyframed
        );
    }
}

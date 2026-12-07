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
use sky_nif::{Block, CompressedMeshData, HavokFilter, HavokShape, Nif, Ref, RigidBody, motion};

use crate::units::HAVOK_SCALE;

/// How a body moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Motion {
    /// Never moves (statics, architecture, furniture).
    #[default]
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

/// How a simulated body behaves, from the body's construction info.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BodyParams {
    pub friction: f32,
    pub restitution: f32,
    pub linear_damping: f32,
    pub angular_damping: f32,
    /// Multiplier of gravity on this body.
    pub gravity_factor: f32,
}

impl Default for BodyParams {
    /// The values vanilla bodies are authored with.
    fn default() -> Self {
        BodyParams {
            friction: 0.5,
            restitution: 0.4,
            linear_damping: 0.1,
            angular_damping: 0.05,
            gravity_factor: 1.0,
        }
    }
}

/// One rigid body or phantom of a model.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Part {
    /// Collision layer of the body's filter.
    pub layer: u8,
    pub motion: Motion,
    /// Kilograms (0 for fixed bodies).
    pub mass: f32,
    /// A phantom (`bhkSimpleShapePhantom`): reports overlaps, never blocks.
    pub phantom: bool,
    /// The filter's "no collision" flag (markers, animation objects and
    /// effects carry it): the part collides with nothing.
    pub no_collision: bool,
    pub body: BodyParams,
    /// The body's authored centre of mass in model space (Havok units).
    pub centre_of_mass: Vec3,
    pub pieces: Vec<Piece>,
}

/// Everything collidable in one model.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ModelCollision {
    pub parts: Vec<Part>,
}

/// Deepest shape nesting followed (vanilla stays under 5).
const MAX_DEPTH: usize = 16;

/// How a body moves. A dynamic body with constraints (hanging signs,
/// hanging game, impaled corpses, cart wheels) is `Fixed`: constraints are parsed
/// but not simulated yet, and a free body would drop off its hook.
fn motion_of(rb: &RigidBody) -> Motion {
    match rb.motion_system {
        motion::KEYFRAMED => Motion::Keyframed,
        motion::FIXED | motion::CHARACTER => Motion::Fixed,
        _ if rb.mass > 0.0 && rb.constraints.iter().all(Option::is_none) => Motion::Dynamic,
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
                let base = Part {
                    layer: rb.filter.layer,
                    motion: motion_of(rb),
                    mass: rb.mass,
                    phantom: false,
                    no_collision: rb.filter.no_collision(),
                    body: BodyParams {
                        friction: rb.friction,
                        restitution: rb.restitution,
                        linear_damping: rb.linear_damping,
                        angular_damping: rb.angular_damping,
                        gravity_factor: rb.gravity_factor,
                    },
                    centre_of_mass: {
                        let c = xf.transform_point3(Vec3::new(
                            rb.center[0],
                            rb.center[1],
                            rb.center[2],
                        ));
                        if c.is_finite() { c } else { Vec3::ZERO }
                    },
                    pieces: Vec::new(),
                };
                parts.extend(split_by_filter(base, pieces));
            }
            Some(Block::Phantom(p)) => {
                let xf = node * Affine3A::from_mat4(Mat4::from_cols_array(&p.transform));
                let mut pieces = Vec::new();
                shape_pieces(nif, p.shape, xf, 0, &mut pieces);
                let base = Part {
                    layer: p.filter.layer,
                    phantom: true,
                    no_collision: p.filter.no_collision(),
                    ..Part::default()
                };
                parts.extend(split_by_filter(base, pieces));
            }
            _ => {}
        }
    }
    ModelCollision { parts }
}

/// A piece with the filter that overrides its body's, when the shape
/// carries its own (the materials of a compressed mesh).
type Tagged = (Piece, Option<HavokFilter>);

/// The parts of one body: its pieces, except those whose own filter puts
/// them on another layer (or switches collision off), which become
/// fixed parts of their own. Nothing when there are no pieces.
fn split_by_filter(base: Part, pieces: Vec<Tagged>) -> Vec<Part> {
    let key = |f: &HavokFilter| (f.layer, f.no_collision());
    let own = (base.layer, base.no_collision);
    let mut parts: Vec<Part> = Vec::new();
    for (piece, filter) in pieces {
        let k = filter.as_ref().map_or(own, key);
        if let Some(p) = parts.iter_mut().find(|p| (p.layer, p.no_collision) == k) {
            p.pieces.push(piece);
            continue;
        }
        let mut p = if k == own {
            base.clone()
        } else {
            Part {
                layer: k.0,
                no_collision: k.1,
                phantom: base.phantom,
                ..Part::default()
            }
        };
        p.pieces.push(piece);
        parts.push(p);
    }
    parts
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

/// The pieces of a compressed mesh, one per material, each tagged with
/// the material's filter. `scale` is the shape's own scale (1 in vanilla).
fn cms_pieces(data: &CompressedMeshData, xf: Affine3A, scale: [f32; 4], out: &mut Vec<Tagged>) {
    let k = Vec3::new(scale[0], scale[1], scale[2]);
    let k = if k.is_finite() && k.min_element() > 0.0 {
        k
    } else {
        Vec3::ONE
    };
    let xf = xf * Affine3A::from_scale(k);
    for g in data.triangles_by_material() {
        let filter = g
            .material
            .and_then(|m| data.chunk_materials.get(m))
            .map(|m| m.filter);
        if let Some(p) = mesh_piece(&g.vertices, g.triangles, xf) {
            out.push((p, filter));
        }
    }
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

fn shape_pieces(nif: &Nif, shape: Ref, xf: Affine3A, depth: usize, out: &mut Vec<Tagged>) {
    if depth > MAX_DEPTH {
        return;
    }
    let Some(shape) = nif.get_ref::<HavokShape>(shape) else {
        return;
    };
    let s = scale_of(&xf);
    match shape {
        HavokShape::Sphere { radius, .. } => out.push((
            Piece::Ball {
                center: xf.transform_point3(Vec3::ZERO),
                radius: radius * s,
            },
            None,
        )),
        HavokShape::Box {
            radius,
            half_extents,
            ..
        } => out.push((
            Piece::Cuboid {
                rotation: rotation_of(&xf),
                center: xf.transform_point3(Vec3::ZERO),
                half_extents: Vec3::from(*half_extents) * s,
                border: radius * s,
            },
            None,
        )),
        HavokShape::Capsule { radius, a, b, .. } => out.push((
            Piece::Capsule {
                a: xf.transform_point3(Vec3::from(*a)),
                b: xf.transform_point3(Vec3::from(*b)),
                radius: radius * s,
            },
            None,
        )),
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
                out.push((
                    Piece::Convex {
                        points: pts.iter().map(|p| xf.transform_point3(*p)).collect(),
                        border: radius * s,
                    },
                    None,
                ));
            }
        }
        HavokShape::ConvexVertices {
            radius, vertices, ..
        } => {
            if vertices.len() >= 4 {
                out.push((
                    Piece::Convex {
                        points: vertices
                            .iter()
                            .map(|v| xf.transform_point3(Vec3::new(v[0], v[1], v[2])))
                            .collect(),
                        border: radius * s,
                    },
                    None,
                ));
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
        HavokShape::CompressedMesh { data, scale, .. } => {
            if let Some(d) = nif.get_ref::<CompressedMeshData>(*data) {
                cms_pieces(d, xf, *scale, out);
            }
        }
        HavokShape::NiTriStrips { strips, scale, .. } => {
            // The strips' vertices are in game units, not Havok's metres
            // (a lever is 30 wide, a cave ceiling 2048): taken as Havok
            // units they made 27 vanilla models 70 times too large, e.g.
            // the uprooted pine whose collision spanned 170000 units.
            let k = Affine3A::from_scale(Vec3::new(scale[0], scale[1], scale[2]) / HAVOK_SCALE);
            for r in strips {
                if let Some(d) = nif.get_ref::<sky_nif::NiTriGeometryData>(*r) {
                    let tris = d
                        .triangles
                        .iter()
                        .filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2])
                        .filter(|t| t.iter().all(|&i| usize::from(i) < d.vertices.len()))
                        .map(|t| t.map(u32::from))
                        .collect();
                    out.extend(mesh_piece(&d.vertices, tris, xf * k).map(|p| (p, None)));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{Body, NifWriter, rigid_body};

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
        // 1: a child node at (70, 0, 0) game units = (1.000.., 0, 0) m (the
        // root's own transform is the placement's, not the model's).
        w.node(&[1], -1, [0.0; 3], 1.0);
        w.node(&[], 2, [HAVOK_SCALE, 0.0, 0.0], 1.0);
        w.collision_object(1, 3);
        w.block("bhkRigidBody", rigid_body(4, 1, [9.0; 3], 0.0, 7));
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
        w.node(&[1], -1, [0.0; 3], 1.0);
        w.node(&[], 2, [0.0; 3], 2.0);
        w.collision_object(1, 3);
        w.block("bhkRigidBodyT", rigid_body(4, 4, [0.0, 0.0, 1.0], 5.0, 3));
        // Transform shape: +1 m along x, around a sphere of 0.5 m.
        let mut m = [0.0f32; 16];
        m[0] = 1.0;
        m[5] = 1.0;
        m[10] = 1.0;
        m[15] = 1.0;
        m[12] = 1.0;
        w.transform_shape(5, m);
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

    #[test]
    fn the_no_collision_flag_is_kept() {
        let mut w = NifWriter::new();
        w.node(&[], 1, [0.0; 3], 1.0);
        w.collision_object(0, 2);
        let body = Body {
            flags: 0x41,
            ..Body::new(3, 4, 5.0, 3)
        };
        w.block("bhkRigidBody", body.bytes());
        w.sphere(0.5);
        let p = &model_collision(&w.parse()).parts[0];
        assert!(p.no_collision);
        assert_eq!(p.layer, 4);
    }

    #[test]
    fn the_authored_centre_of_mass_is_kept_in_model_space() {
        let mut w = NifWriter::new();
        w.node(&[], 1, [0.0; 3], 1.0);
        w.collision_object(0, 2);
        let body = Body {
            center: [0.1, 0.2, 0.3],
            ..Body::new(3, 4, 5.0, 3)
        };
        w.block("bhkRigidBody", body.bytes());
        w.sphere(0.5);
        let p = &model_collision(&w.parse()).parts[0];
        assert!(
            approx(p.centre_of_mass, Vec3::new(0.1, 0.2, 0.3)),
            "{}",
            p.centre_of_mass
        );
    }

    #[test]
    fn a_linked_group_is_not_a_collision_switch() {
        // 0x80 is "linked group" (nif.xml's CollisionFilterFlags): vanilla
        // buckets, food and doors carry it and collide.
        let mut w = NifWriter::new();
        w.node(&[], 1, [0.0; 3], 1.0);
        w.collision_object(0, 2);
        let body = Body {
            flags: 0x83,
            ..Body::new(3, 4, 5.0, 3)
        };
        w.block("bhkRigidBody", body.bytes());
        w.sphere(0.5);
        let p = &model_collision(&w.parse()).parts[0];
        assert!(!p.no_collision);
        assert_eq!(p.motion, Motion::Dynamic);
    }

    #[test]
    fn a_dynamic_body_with_constraints_stays_where_it_hangs() {
        // Constraints are not simulated yet: a free body would drop off its
        // hook, so it is a fixed collider at its rest pose.
        let mut w = NifWriter::new();
        w.node(&[], 1, [0.0; 3], 1.0);
        w.collision_object(0, 2);
        let body = Body {
            constrained: true,
            ..Body::new(3, 4, 5.0, 3)
        };
        w.block("bhkRigidBody", body.bytes());
        w.sphere(0.5);
        let p = &model_collision(&w.parse()).parts[0];
        assert_eq!(p.motion, Motion::Fixed);
        assert_eq!(p.layer, 4);
    }

    #[test]
    fn body_parameters_come_from_the_construction_info() {
        let mut w = NifWriter::new();
        w.node(&[], 1, [0.0; 3], 1.0);
        w.collision_object(0, 2);
        let body = Body {
            friction: 0.8,
            restitution: 0.15,
            linear_damping: 0.3,
            angular_damping: 0.2,
            gravity_factor: 0.5,
            ..Body::new(3, 4, 5.0, 3)
        };
        w.block("bhkRigidBody", body.bytes());
        w.sphere(0.5);
        let p = &model_collision(&w.parse()).parts[0];
        assert!(!p.no_collision);
        assert_eq!(
            p.body,
            BodyParams {
                friction: 0.8,
                restitution: 0.15,
                linear_damping: 0.3,
                angular_damping: 0.2,
                gravity_factor: 0.5,
            }
        );
    }

    /// A body (layer 1) over a 1 m quad whose compressed mesh has the
    /// given scale and material filter.
    fn cms_body(scale: [f32; 3], layer: u8, flags: u8) -> ModelCollision {
        let mut w = NifWriter::new();
        w.node(&[], 1, [0.0; 3], 1.0);
        w.collision_object(0, 2);
        w.block("bhkRigidBody", rigid_body(3, 1, [0.0; 3], 0.0, 7));
        w.cms_scaled(4, scale);
        w.cms_data_grid_layer(
            &[[0, 0, 0], [1000, 0, 0], [0, 1000, 0], [1000, 1000, 0]],
            &[4],
            &[0, 1, 2, 3],
            layer,
            flags,
        );
        model_collision(&w.parse())
    }

    #[test]
    fn compressed_mesh_scale_applies() {
        let m = cms_body([2.0, 3.0, 1.0], 1, 0);
        let Piece::Mesh { vertices, .. } = &m.parts[0].pieces[0] else {
            panic!("not a mesh");
        };
        let max = vertices.iter().fold(Vec3::ZERO, |a, v| a.max(*v));
        assert!(approx(max, Vec3::new(2.0, 3.0, 0.0)), "{max}");
        // A degenerate scale is ignored.
        let m = cms_body([0.0, 0.0, 0.0], 1, 0);
        let Piece::Mesh { vertices, .. } = &m.parts[0].pieces[0] else {
            panic!("not a mesh");
        };
        let max = vertices.iter().fold(Vec3::ZERO, |a, v| a.max(*v));
        assert!(approx(max, Vec3::new(1.0, 1.0, 0.0)), "{max}");
    }

    /// `bhkNiTriStripsShape` geometry is authored in game units (levers,
    /// coffins, cave ceilings and the uprooted pine are all as large as
    /// they look), unlike every other Havok shape.
    #[test]
    fn nitristrips_vertices_are_game_units() {
        let mut w = NifWriter::new();
        w.node(&[], 1, [0.0; 3], 1.0);
        w.collision_object(0, 2);
        w.block("bhkRigidBody", rigid_body(3, 1, [0.0; 3], 0.0, 7));
        w.tri_strips_shape(&[4], [1.0, 1.0, 1.0]);
        w.tri_strips_data(&[
            [0.0, 0.0, 0.0],
            [HAVOK_SCALE, 0.0, 0.0],
            [0.0, 2.0 * HAVOK_SCALE, 0.0],
        ]);
        let m = model_collision(&w.parse());
        let Piece::Mesh {
            vertices,
            triangles,
        } = &m.parts[0].pieces[0]
        else {
            panic!("not a mesh: {:?}", m.parts[0].pieces[0]);
        };
        assert_eq!(triangles.len(), 1);
        assert!(
            approx(vertices[1], Vec3::new(1.0, 0.0, 0.0)),
            "{}",
            vertices[1]
        );
        assert!(
            approx(vertices[2], Vec3::new(0.0, 2.0, 0.0)),
            "{}",
            vertices[2]
        );
    }

    #[test]
    fn compressed_mesh_material_filters_override_the_body_layer() {
        // Same layer as the body: one part.
        let m = cms_body([1.0; 3], 1, 0);
        assert_eq!(m.parts.len(), 1);
        assert_eq!((m.parts[0].layer, m.parts[0].no_collision), (1, false));
        // The material puts the mesh on the trigger layer.
        let m = cms_body([1.0; 3], 12, 0);
        assert_eq!(m.parts.len(), 1);
        assert_eq!(m.parts[0].layer, 12);
        // Or switches collision off.
        let m = cms_body([1.0; 3], 1, 0x40);
        assert!(m.parts[0].no_collision);
    }

    #[test]
    fn pieces_with_other_filters_split_into_parts() {
        let own = Part {
            layer: 1,
            mass: 3.0,
            motion: Motion::Dynamic,
            ..Part::default()
        };
        let ball = Piece::Ball {
            center: Vec3::ZERO,
            radius: 1.0,
        };
        let other = HavokFilter {
            layer: 12,
            flags: 0,
            group: 0,
        };
        let same = HavokFilter {
            layer: 1,
            flags: 0,
            group: 0,
        };
        let parts = split_by_filter(
            own,
            vec![
                (ball.clone(), None),
                (ball.clone(), Some(other)),
                (ball.clone(), Some(same)),
                (ball, Some(other)),
            ],
        );
        assert_eq!(parts.len(), 2);
        assert_eq!((parts[0].layer, parts[0].pieces.len()), (1, 2));
        assert_eq!(parts[0].motion, Motion::Dynamic);
        assert_eq!((parts[1].layer, parts[1].pieces.len()), (12, 2));
        assert_eq!((parts[1].motion, parts[1].mass), (Motion::Fixed, 0.0));
    }
}

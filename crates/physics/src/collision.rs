//! A model's collision, read from its NIF: every rigid body (and phantom)
//! hanging off a node, with its Havok shape tree flattened into pieces
//! placed in model space, in Havok units.
//!
//! Placement: the owning node's root-space transform (game units, scaled
//! into Havok units), then for `bhkRigidBodyT` the body's translation and
//! rotation, then every `bhkTransformShape`/`bhkConvexTransformShape` on
//! the way down. A plain `bhkRigidBody`'s translation and rotation are
//! ignored, as nif.xml documents and NifSkope does.

use std::collections::HashMap;

use glam::{Affine3A, Mat3, Mat4, Quat, Vec3};
use sky_nif::{
    Block, CompressedMeshData, Constraint, ConstraintKind, HavokFilter, HavokShape, Nif, Ref,
    RigidBody, motion,
};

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
    /// The body's authored inertia tensor about that centre, in model axes
    /// (kg and Havok units); `None` without one that can be used.
    pub inertia: Option<Mat3>,
    pub pieces: Vec<Piece>,
    /// The Havok material of each piece (`SkyrimHavokMaterial`: the CRC32
    /// of the lowercase material name), in the order of `pieces`; 0 when
    /// unknown. May be shorter than `pieces` (parts built by hand).
    pub materials: Vec<u32>,
    /// The block of the node the body hangs off (what it moves when
    /// drawn).
    pub node: u32,
    /// The block of the `bhkRigidBody` (`None` for phantoms): what
    /// constraints name.
    pub rigid_body: Option<u32>,
    /// A door's leaf: the model's `Open` or `Close` sequence moves its
    /// node. It follows the door's pose
    /// ([`crate::CollisionWorld::set_door`]).
    pub swings: bool,
}

/// The node blocks that the sequences `Open` and `Close` move, and all
/// that hangs off them: the ones whose translation or rotation keys
/// change. A door's frame has none, or one that stays put.
fn swinging_nodes(nif: &Nif) -> std::collections::HashSet<u32> {
    let mut named = std::collections::HashSet::new();
    for block in nif.blocks() {
        let Block::Sequence(s) = block else {
            continue;
        };
        let door = |n: &str| n.eq_ignore_ascii_case("open") || n.eq_ignore_ascii_case("close");
        if !s.name.as_deref().is_some_and(door) {
            continue;
        }
        for c in &s.blocks {
            let Some(Block::Interpolator(i)) = nif.resolve(c.interpolator) else {
                continue;
            };
            let sky_nif::Interpolator::Transform { data, .. } = **i else {
                continue;
            };
            let moves = matches!(nif.resolve(data), Some(Block::AnimData(d))
                if matches!(&**d, sky_nif::AnimData::Transform(t) if keys_move(t)));
            if moves && let Some(n) = &c.node_name {
                named.insert(n.as_str());
            }
        }
    }
    let mut moved = std::collections::HashSet::new();
    if named.is_empty() {
        return moved;
    }
    // The walk gives a parent before its children.
    for v in nif.walk() {
        let own = v.block.av_object().and_then(|a| a.name());
        if own.is_some_and(|n| named.contains(n)) || v.parent.is_some_and(|p| moved.contains(&p)) {
            moved.insert(v.index);
        }
    }
    moved
}

/// Whether the keys take a node anywhere: two of one channel differ.
fn keys_move(t: &sky_nif::TransformData) -> bool {
    fn vary<T: Copy>(keys: &[sky_nif::Key<T>], apart: impl Fn(T, T) -> bool) -> bool {
        let first = keys.first().map(|k| k.value);
        first.is_some_and(|a| keys.iter().any(|k| apart(a, k.value)))
    }
    let float = |g: &sky_nif::KeyGroup<f32>| vary(&g.keys, |a, b| (a - b).abs() > 1e-4);
    let turns = match &t.rotation {
        sky_nif::RotationKeys::Quaternion { keys, .. } => vary(keys, |a, b| {
            a.iter().zip(b).any(|(a, b)| (a - b).abs() > 1e-4)
        }),
        sky_nif::RotationKeys::Xyz { x, y, z } => float(x) || float(y) || float(z),
    };
    turns
        || vary(&t.translation.keys, |a, b| {
            a.iter().zip(b).any(|(a, b)| (a - b).abs() > 1e-2)
        })
}

/// A joint's frame in model space (Havok units): its pivot, and a
/// rotation whose X axis is the joint's main axis (a hinge's axis, a
/// ragdoll's twist, a rail's direction) and Y its zero-angle direction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub pivot: Vec3,
    pub rotation: Quat,
}

/// What a joint lets its bodies do. Angles in radians, lengths in Havok
/// units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum JointKind {
    /// The pivots stay together (`bhkBallAndSocketConstraint`, the links
    /// of `bhkBallSocketConstraintChain`).
    Ball,
    /// Turns about X only, within `limits` when there are any
    /// (`bhkHingeConstraint`, `bhkLimitedHingeConstraint`).
    Hinge { limits: Option<[f32; 2]> },
    /// A cone of `cone` around X (as swing about Y), `plane` about Z and
    /// `twist` about X (`bhkRagdollConstraint`).
    Ragdoll {
        cone: f32,
        plane: [f32; 2],
        twist: [f32; 2],
    },
    /// Slides along X within `limits` (`bhkPrismaticConstraint`).
    Rail { limits: [f32; 2] },
    /// The pivots stay `length` apart (`bhkStiffSpringConstraint`).
    Spring { length: f32 },
}

/// A constraint between two bodies of a model, in model space.
#[derive(Debug, Clone, PartialEq)]
pub struct Joint {
    /// The `bhkRigidBody` blocks of the two entities; `b` is `None` when
    /// the constraint holds A to the world.
    pub a: u32,
    pub b: Option<u32>,
    pub frame_a: Frame,
    pub frame_b: Frame,
    pub kind: JointKind,
    /// Friction (Havok's `Max Friction`) against turning, 0 for none.
    pub friction: f32,
    /// `bhkMalleableConstraint`: below 1 the joint gives.
    pub strength: Option<f32>,
    /// `bhkBreakableConstraint`: the threshold past which it breaks.
    pub breaks_at: Option<f32>,
}

/// Everything collidable in one model.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ModelCollision {
    /// The model names a behavior graph: its keyframed parts are placed
    /// by node, so that they can follow it.
    pub animated: bool,
    pub parts: Vec<Part>,
    /// Constraints between the model's bodies.
    pub joints: Vec<Joint>,
    /// The model has skinned geometry (whose bones its bodies may move).
    pub skinned: bool,
    /// The model's parts as a cart's, when it is one.
    pub cart: Option<crate::world::CartRig>,
}

/// Deepest shape nesting followed (vanilla stays under 5).
const MAX_DEPTH: usize = 16;

/// How a body moves. Constrained dynamic bodies (hanging signs, cart
/// wheels) are dynamic too: their constraints become joints
/// ([`ModelCollision::joints`]). In a skinned model (hanging game,
/// corpses) they stay fixed: its bones are not simulated, and its bodies
/// merged into one free body would fall off their hooks.
fn motion_of(rb: &RigidBody, skinned: bool) -> Motion {
    let constrained = rb.constraints.iter().any(Option::is_some);
    match rb.motion_system {
        motion::KEYFRAMED => Motion::Keyframed,
        motion::FIXED | motion::CHARACTER => Motion::Fixed,
        _ if rb.mass > 0.0 && !(skinned && constrained) => Motion::Dynamic,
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
pub(crate) fn node_affine(t: &sky_nif::Transform) -> Affine3A {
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

/// The model key prefix of a primitive reference (`XPRM`): a box or a
/// sphere the reference itself is, with no model file.
/// `primitive:box:hx,hy,hz:layer` (half extents in game units, the `XTRI`
/// layer) or `primitive:sphere:r:layer`; `sky_world` writes them.
pub const PRIMITIVE_PREFIX: &str = "primitive:";

/// The collision of a primitive model key ([`PRIMITIVE_PREFIX`]): one
/// fixed part on its layer, centred on the reference. `None` for any other
/// key, or a malformed one.
pub fn primitive_collision(key: &str) -> Option<ModelCollision> {
    let mut it = key.strip_prefix(PRIMITIVE_PREFIX)?.split(':');
    let (kind, size, layer) = (it.next()?, it.next()?, it.next()?);
    let size = size
        .split(',')
        .map(|v| v.parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0))
        .collect::<Option<Vec<f32>>>()?;
    let layer: u8 = layer.parse().ok()?;
    let piece = match (kind, size.as_slice()) {
        ("box", &[x, y, z]) => Piece::Cuboid {
            rotation: Quat::IDENTITY,
            center: Vec3::ZERO,
            half_extents: Vec3::new(x, y, z) / HAVOK_SCALE,
            border: 0.0,
        },
        ("sphere", &[r]) => Piece::Ball {
            center: Vec3::ZERO,
            radius: r / HAVOK_SCALE,
        },
        _ => return None,
    };
    Some(ModelCollision {
        parts: vec![Part {
            layer,
            pieces: vec![piece],
            ..Part::default()
        }],
        ..ModelCollision::default()
    })
}

/// Reads every rigid body and phantom of `nif`. Bodies the file does not
/// resolve (dangling references, unknown shapes) are skipped; a model
/// without Havok blocks gives an empty [`ModelCollision`].
pub fn model_collision(nif: &Nif) -> ModelCollision {
    let animated = nif.blocks().iter().any(|b| {
        matches!(b, Block::ExtraData(e)
            if matches!(e.value, sky_nif::ExtraValue::BehaviorGraph { .. }))
    });
    let skinned = nif
        .blocks()
        .iter()
        .any(|b| matches!(b, Block::SkinInstance(_)));
    // A graph's models move whatever it names; a door without one swings
    // by its sequences.
    let swinging = if animated {
        Default::default()
    } else {
        swinging_nodes(nif)
    };
    let mut parts = Vec::new();
    let mut seen = std::collections::HashSet::new();
    // Body block to the body's frame in model space.
    let mut frames: HashMap<u32, Affine3A> = HashMap::new();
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
                if let Some(b) = co.body {
                    frames.insert(b, xf);
                }
                let mut pieces = Vec::new();
                shape_pieces(nif, rb.shape, xf, 0, &mut pieces);
                let base = Part {
                    node: v.index,
                    rigid_body: co.body,
                    swings: swinging.contains(&v.index),
                    layer: rb.filter.layer,
                    motion: motion_of(rb, skinned),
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
                    inertia: inertia_of(&rb.inertia, xf),
                    pieces: Vec::new(),
                    materials: Vec::new(),
                };
                parts.extend(split_by_filter(base, pieces));
            }
            Some(Block::Phantom(p)) => {
                let xf = node * Affine3A::from_mat4(Mat4::from_cols_array(&p.transform));
                let mut pieces = Vec::new();
                shape_pieces(nif, p.shape, xf, 0, &mut pieces);
                let base = Part {
                    node: v.index,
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
    let joints = nif
        .blocks()
        .iter()
        .filter_map(|b| match b {
            Block::Constraint(c) => Some(joints_of(c, &frames)),
            _ => None,
        })
        .flatten()
        .collect();
    ModelCollision {
        animated,
        cart: crate::world::CartRig::read(nif, &parts),
        parts,
        joints,
        skinned,
    }
}

fn v3(v: [f32; 4]) -> Vec3 {
    Vec3::new(v[0], v[1], v[2])
}

/// A frame in body space (pivot, main axis, zero-angle axis) taken to
/// model space by the body's transform `xf`. `None` when the axes are
/// degenerate.
fn frame(xf: &Affine3A, pivot: [f32; 4], x: [f32; 4], y: [f32; 4]) -> Option<Frame> {
    let x = xf.transform_vector3(v3(x)).try_normalize()?;
    let y = xf.transform_vector3(v3(y));
    let y = (y - x * y.dot(x)).try_normalize()?;
    let z = x.cross(y);
    let pivot = xf.transform_point3(v3(pivot));
    pivot.is_finite().then(|| Frame {
        pivot,
        rotation: Quat::from_mat3(&Mat3::from_cols(x, y, z)).normalize(),
    })
}

/// The frame of a joint with no axes of its own (ball joints, springs):
/// the pivot.
fn point_frame(xf: &Affine3A, pivot: [f32; 4]) -> Option<Frame> {
    let pivot = xf.transform_point3(v3(pivot));
    pivot.is_finite().then_some(Frame {
        pivot,
        rotation: Quat::IDENTITY,
    })
}

/// `[min, max]` when both are numbers and in order.
fn angle_range(min: f32, max: f32) -> Option<[f32; 2]> {
    (min.is_finite() && max.is_finite() && min <= max).then_some([min, max])
}

/// The joints of a constraint block between bodies in `frames` (body
/// block to its model-space transform): one, or one per link of a chain.
/// A constraint on a body the model does not place, or with degenerate
/// frames, gives none. Entity B missing means the world, whose frame is
/// model space.
fn joints_of(c: &Constraint, frames: &HashMap<u32, Affine3A>) -> Vec<Joint> {
    if let ConstraintKind::Chain {
        entities, pivots, ..
    } = &c.kind
    {
        let mut out = Vec::new();
        for (pair, (pa, pb)) in entities.windows(2).zip(pivots) {
            let (Some(a), Some(b)) = (pair[0], pair[1]) else {
                continue;
            };
            let (Some(xa), Some(xb)) = (frames.get(&a), frames.get(&b)) else {
                continue;
            };
            if let (Some(frame_a), Some(frame_b)) = (point_frame(xa, *pa), point_frame(xb, *pb)) {
                out.push(Joint {
                    a,
                    b: Some(b),
                    frame_a,
                    frame_b,
                    kind: JointKind::Ball,
                    friction: 0.0,
                    strength: None,
                    breaks_at: None,
                });
            }
        }
        return out;
    }
    let Some((a, xa)) = c.entity_a.and_then(|i| frames.get(&i).map(|xf| (i, *xf))) else {
        return Vec::new();
    };
    let b = c.entity_b;
    if b.is_some_and(|i| !frames.contains_key(&i)) {
        return Vec::new();
    }
    let xb = b
        .and_then(|i| frames.get(&i))
        .copied()
        .unwrap_or(Affine3A::IDENTITY);
    let hinge = |f: &sky_nif::HingeFrame, xf: &Affine3A| frame(xf, f.pivot, f.axis, f.perp1);
    let (kind, fa, fb, friction) = match &c.kind {
        ConstraintKind::BallAndSocket { pivot_a, pivot_b } => (
            JointKind::Ball,
            point_frame(&xa, *pivot_a),
            point_frame(&xb, *pivot_b),
            0.0,
        ),
        ConstraintKind::Hinge { a: ha, b: hb } => (
            JointKind::Hinge { limits: None },
            hinge(ha, &xa),
            hinge(hb, &xb),
            0.0,
        ),
        ConstraintKind::LimitedHinge {
            a: ha,
            b: hb,
            min_angle,
            max_angle,
            max_friction,
            ..
        } => (
            JointKind::Hinge {
                limits: angle_range(*min_angle, *max_angle),
            },
            hinge(ha, &xa),
            hinge(hb, &xb),
            *max_friction,
        ),
        ConstraintKind::Ragdoll {
            a: ra,
            b: rb,
            cone_max_angle,
            plane_min_angle,
            plane_max_angle,
            twist_min_angle,
            twist_max_angle,
            max_friction,
            ..
        } => (
            JointKind::Ragdoll {
                cone: cone_max_angle.abs(),
                plane: angle_range(*plane_min_angle, *plane_max_angle).unwrap_or([0.0; 2]),
                twist: angle_range(*twist_min_angle, *twist_max_angle).unwrap_or([0.0; 2]),
            },
            frame(&xa, ra.pivot, ra.twist, ra.plane),
            frame(&xb, rb.pivot, rb.twist, rb.plane),
            *max_friction,
        ),
        ConstraintKind::Prismatic {
            a: pa,
            b: pb,
            min_distance,
            max_distance,
            friction,
            ..
        } => (
            JointKind::Rail {
                limits: [*min_distance, max_distance.max(*min_distance)],
            },
            frame(&xa, pa[3], pa[0], pa[2]),
            frame(&xb, pb[3], pb[0], pb[2]),
            *friction,
        ),
        ConstraintKind::StiffSpring {
            pivot_a,
            pivot_b,
            length,
        } => (
            JointKind::Spring {
                length: length.abs(),
            },
            point_frame(&xa, *pivot_a),
            point_frame(&xb, *pivot_b),
            0.0,
        ),
        ConstraintKind::Chain { .. } => return Vec::new(),
    };
    let (Some(frame_a), Some(frame_b)) = (fa, fb) else {
        return Vec::new();
    };
    vec![Joint {
        a,
        b,
        frame_a,
        frame_b,
        kind,
        friction: if friction.is_finite() {
            friction.max(0.0)
        } else {
            0.0
        },
        strength: c.strength.filter(|s| s.is_finite()),
        breaks_at: c.breakable.map(|b| b.threshold).filter(|t| t.is_finite()),
    }]
}

/// A piece with the filter that overrides its body's, when the shape
/// carries its own (the materials of a compressed mesh), and its Havok
/// material.
type Tagged = (Piece, Option<HavokFilter>, u32);

/// The parts of one body: its pieces, except those whose own filter puts
/// them on another layer (or switches collision off), which become
/// fixed parts of their own. Nothing when there are no pieces.
fn split_by_filter(base: Part, pieces: Vec<Tagged>) -> Vec<Part> {
    let key = |f: &HavokFilter| (f.layer, f.no_collision());
    let own = (base.layer, base.no_collision);
    let mut parts: Vec<Part> = Vec::new();
    for (piece, filter, material) in pieces {
        let k = filter.as_ref().map_or(own, key);
        if let Some(p) = parts.iter_mut().find(|p| (p.layer, p.no_collision) == k) {
            p.materials.resize(p.pieces.len(), 0);
            p.pieces.push(piece);
            p.materials.push(material);
            continue;
        }
        let mut p = if k == own {
            base.clone()
        } else {
            Part {
                layer: k.0,
                no_collision: k.1,
                phantom: base.phantom,
                node: base.node,
                ..Part::default()
            }
        };
        p.materials.resize(p.pieces.len(), 0);
        p.pieces.push(piece);
        p.materials.push(material);
        parts.push(p);
    }
    parts
}

/// The `cinfo`'s inertia tensor (three columns of four floats, in the
/// body's axes) turned into the model's axes by the body's frame `xf`.
fn inertia_of(m: &[f32; 12], xf: Affine3A) -> Option<Mat3> {
    let body = Mat3::from_cols(
        Vec3::new(m[0], m[1], m[2]),
        Vec3::new(m[4], m[5], m[6]),
        Vec3::new(m[8], m[9], m[10]),
    );
    let (scale, turn, _) = xf.to_scale_rotation_translation();
    let turn = Mat3::from_quat(turn);
    let out = turn * body * turn.transpose() * (scale.x * scale.x);
    out.is_finite().then_some(out)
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
        let m = g.material.and_then(|m| data.chunk_materials.get(m));
        if let Some(p) = mesh_piece(&g.vertices, g.triangles, xf) {
            out.push((p, m.map(|m| m.filter), m.map_or(0, |m| m.material)));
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
        HavokShape::Sphere { radius, material } => out.push((
            Piece::Ball {
                center: xf.transform_point3(Vec3::ZERO),
                radius: radius * s,
            },
            None,
            *material,
        )),
        HavokShape::Box {
            radius,
            half_extents,
            material,
        } => out.push((
            Piece::Cuboid {
                rotation: rotation_of(&xf),
                center: xf.transform_point3(Vec3::ZERO),
                half_extents: Vec3::from(*half_extents) * s,
                border: radius * s,
            },
            None,
            *material,
        )),
        HavokShape::Capsule {
            radius,
            a,
            b,
            material,
        } => out.push((
            Piece::Capsule {
                a: xf.transform_point3(Vec3::from(*a)),
                b: xf.transform_point3(Vec3::from(*b)),
                radius: radius * s,
            },
            None,
            *material,
        )),
        HavokShape::Cylinder {
            radius,
            a,
            b,
            cylinder_radius,
            material,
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
                    *material,
                ));
            }
        }
        HavokShape::ConvexVertices {
            radius,
            vertices,
            material,
            ..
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
                    *material,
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
        HavokShape::NiTriStrips {
            strips,
            scale,
            material,
            ..
        } => {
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
                    out.extend(mesh_piece(&d.vertices, tris, xf * k).map(|p| (p, None, *material)));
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

    /// The tensor turns with the body's frame into the model's axes.
    #[test]
    fn an_inertia_is_read_in_the_models_axes() {
        let mut m = [0.0; 12];
        (m[0], m[5], m[10]) = (1.0, 2.0, 3.0);
        let quarter = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let i = inertia_of(&m, Affine3A::from_quat(quarter)).unwrap();
        let want = Mat3::from_diagonal(Vec3::new(2.0, 1.0, 3.0));
        assert!(i.abs_diff_eq(want, 1e-5), "{i}");
        m[0] = f32::NAN;
        assert_eq!(inertia_of(&m, Affine3A::IDENTITY), None);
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

    /// A sign: a fixed bracket on the root (block 2) and a dynamic board
    /// on a child node 1 m along x (block 6), hinged about x at the
    /// bracket.
    fn sign() -> Nif {
        let mut w = NifWriter::new();
        w.node(&[4], 1, [0.0; 3], 1.0); // 0
        w.collision_object(0, 2); // 1
        w.block("bhkRigidBody", rigid_body(3, 1, [0.0; 3], 0.0, 7)); // 2
        w.box_shape([0.1, 0.1, 0.1], 0.0); // 3
        w.node(&[], 5, [HAVOK_SCALE, 0.0, 0.0], 1.0); // 4
        w.collision_object(4, 6); // 5
        let board = Body {
            constrained: true,
            ..Body::new(7, 4, 5.0, 1)
        };
        w.block("bhkRigidBody", board.bytes()); // 6
        w.box_shape([0.5, 0.05, 0.3], 0.0); // 7
        // Pivot: the board's origin (1 m along x in model space) and the
        // same point in the bracket's space.
        w.limited_hinge(
            6,
            2,
            [1.0, 0.0, 0.0],
            [0.0, 0.0, -1.0],
            [0.0, 0.0, 0.5],
            [1.0, 0.0, 0.5],
            [-1.0, 1.0],
            2.0,
        ); // 8
        w.parse()
    }

    #[test]
    fn constrained_dynamic_bodies_are_dynamic_and_their_constraints_joints() {
        let m = model_collision(&sign());
        assert_eq!(m.parts.len(), 2);
        let board = m.parts.iter().find(|p| p.rigid_body == Some(6)).unwrap();
        assert_eq!((board.motion, board.node), (Motion::Dynamic, 4));
        let bracket = m.parts.iter().find(|p| p.rigid_body == Some(2)).unwrap();
        assert_eq!((bracket.motion, bracket.node), (Motion::Fixed, 0));
        assert_eq!(m.joints.len(), 1);
        let j = &m.joints[0];
        assert_eq!((j.a, j.b), (6, Some(2)));
        assert_eq!(
            j.kind,
            JointKind::Hinge {
                limits: Some([-1.0, 1.0])
            }
        );
        assert_eq!(j.friction, 2.0);
        // Both pivots land on the same model-space point.
        assert!(
            approx(j.frame_a.pivot, Vec3::new(1.0, 0.0, 0.5)),
            "{:?}",
            j.frame_a
        );
        assert!(
            approx(j.frame_b.pivot, Vec3::new(1.0, 0.0, 0.5)),
            "{:?}",
            j.frame_b
        );
        // X is the axis, Y the zero angle.
        assert!(approx(j.frame_a.rotation * Vec3::X, Vec3::X));
        assert!(approx(j.frame_a.rotation * Vec3::Y, Vec3::NEG_Z));
        assert!(!m.skinned);
    }

    #[test]
    fn a_skinned_model_keeps_its_constrained_bodies_fixed() {
        // Hanging game: its bones are not simulated yet, and one merged
        // free body would fall off the hook.
        let mut w = NifWriter::new();
        w.node(&[], 1, [0.0; 3], 1.0); // 0
        w.collision_object(0, 2); // 1
        let hooked = Body {
            constrained: true,
            ..Body::new(3, 4, 5.0, 1)
        };
        w.block("bhkRigidBody", hooked.bytes()); // 2
        w.sphere(0.5); // 3
        w.ball_and_socket(2, -1, [0.0; 3], [0.0; 3]); // 4
        w.skin_instance(); // 5
        let m = model_collision(&w.parse());
        assert!(m.skinned);
        assert_eq!(m.parts[0].motion, Motion::Fixed);
    }

    #[test]
    fn constraints_on_bodies_the_model_does_not_place_are_dropped() {
        let mut w = NifWriter::new();
        w.node(&[], 1, [0.0; 3], 1.0);
        w.collision_object(0, 2);
        w.block("bhkRigidBody", Body::new(3, 4, 5.0, 1).bytes());
        w.sphere(0.5);
        // B is a block that is no body: dropped. B -1: the world.
        w.ball_and_socket(2, 3, [0.0; 3], [0.0; 3]);
        w.stiff_spring(2, -1, [0.0, 0.0, 0.5], [0.0, 0.0, 2.0], 1.5);
        let m = model_collision(&w.parse());
        assert_eq!(m.joints.len(), 1);
        assert_eq!((m.joints[0].a, m.joints[0].b), (2, None));
        assert_eq!(m.joints[0].kind, JointKind::Spring { length: 1.5 });
    }

    #[test]
    fn breakable_and_ragdoll_constraints() {
        let mut w = NifWriter::new();
        w.node(&[], 1, [0.0; 3], 1.0);
        w.collision_object(0, 2);
        w.block("bhkRigidBody", Body::new(3, 4, 5.0, 1).bytes());
        w.sphere(0.5);
        w.breakable_hinge(2, -1, [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0; 3], 30.0);
        w.ragdoll(2, -1, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0; 3], 0.6);
        let m = model_collision(&w.parse());
        assert_eq!(m.joints.len(), 2);
        assert_eq!(m.joints[0].breaks_at, Some(30.0));
        assert_eq!(m.joints[0].kind, JointKind::Hinge { limits: None });
        assert!(matches!(
            m.joints[1].kind,
            JointKind::Ragdoll { cone, twist, .. } if cone == 0.6 && twist == [-0.2, 0.2]
        ));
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
                (ball.clone(), None, 1),
                (ball.clone(), Some(other), 2),
                (ball.clone(), Some(same), 3),
                (ball, Some(other), 4),
            ],
        );
        assert_eq!(parts.len(), 2);
        assert_eq!((parts[0].layer, parts[0].pieces.len()), (1, 2));
        assert_eq!(parts[0].materials, [1, 3]);
        assert_eq!(parts[1].materials, [2, 4]);
        assert_eq!(parts[0].motion, Motion::Dynamic);
        assert_eq!((parts[1].layer, parts[1].pieces.len()), (12, 2));
        assert_eq!((parts[1].motion, parts[1].mass), (Motion::Fixed, 0.0));
    }
}

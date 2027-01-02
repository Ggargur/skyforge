//! Ragdolls: an actor's skeleton as simulated bodies once it dies.
//!
//! The bodies and joints come from the skeleton's collision
//! ([`ModelCollision`]: the human `skeleton.nif` has 18 `bhkRigidBody`
//! bones on the biped layer and 17 ragdoll and limited hinge
//! constraints), or from [`capsule_chain`] for a skeleton without them.
//! Every dynamic part becomes a body whatever its layer (the biped layer
//! is one the character controller ignores, so the world's own model
//! loading drops them); they collide with the world but not with one
//! another (as Havok's ragdolls, one system group) nor with the actors'
//! capsules. Each turns with the inertia and the damping its skeleton
//! gives it, as they are.
//!
//! A body starts where its bone is (a transform relative to the rest
//! pose, [`CollisionWorld::add_ragdoll`]), with the velocity given, and
//! falls. [`CollisionWorld::ragdoll`] hands back each body's transform:
//! the model-to-world map that puts its bone where the body is.
//!
//! An actor's ragdoll ([`CollisionWorld::add_actor_ragdoll`]) starts
//! from the pose the actor died in, its bones' world transforms by name,
//! moving with the killing blow (a push given before the ragdoll exists
//! waits for it). A severed head is a ragdoll of one ball
//! ([`CollisionWorld::add_head`]).
//!
//! A push of the whole body ([`CollisionWorld::push_ragdoll`]: a blast, a
//! shout, a spell) adds one velocity to every body. A blow with a place
//! ([`CollisionWorld::strike_ragdoll`]: a weapon, an arrow) lands on the
//! body nearest to it: the momentum is that of the whole body at the
//! blow's velocity, half given to every body by its mass and half by how
//! near it is to the place, the struck body's at the place itself, so it
//! turns too. TODO(unverified): how the original shares a death force
//! out; no public source says.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use glam::{Mat4, Quat, Vec3};
use rapier3d::math::{Matrix, Pose, Rotation, Vector};
use rapier3d::parry::shape::SharedShape;
use rapier3d::prelude::{
    ActiveHooks, ImpulseJointHandle, MassProperties, Ray, RigidBodyBuilder, RigidBodyHandle,
};

use super::{CollisionWorld, body_mass, draw_id, game_point, havok_point, joint, quat_of, solid};
use crate::build::{Role, model_shapes};
use crate::collision::{BodyParams, Frame, Joint, JointKind, ModelCollision, Motion, Part, Piece};
use crate::fall::{Tumble, deep_water};
use crate::hull::{CONTROLLER_LAYER, Hull, HullPart};
use crate::player::PlayerConfig;
use crate::units::{HAVOK_SCALE, to_game, to_havok};

/// The bodies of one ragdoll.
#[derive(Debug)]
pub(super) struct Ragdoll {
    /// Each body and the skeleton node (block index) it moves.
    pub(super) bodies: Vec<(u32, RigidBodyHandle)>,
    joints: Vec<ImpulseJointHandle>,
    scale: f32,
    /// The skeleton it was made of, when made by path.
    rig: Option<Arc<SkeletonRig>>,
    /// The names of the bodies' bones, in `bodies`' order (when made by
    /// path).
    names: Option<Arc<[String]>>,
    /// Its fall, once pushed.
    pub(super) tumble: Option<Tumble>,
}

/// A skeleton's ragdoll, read once: its collision (or a capsule chain
/// where it has none), and each node's lowercase name and rest transform
/// (node to model root, game units).
#[derive(Debug, Default)]
pub(super) struct SkeletonRig {
    model: ModelCollision,
    names: HashMap<u32, String>,
    rest: HashMap<u32, Mat4>,
    /// The skeleton's `BBX` bound (`BSBound` extra data): centre and half
    /// extents, game units.
    bound: Option<(Vec3, Vec3)>,
    /// What others meet of a living actor at scale 1 ([`crate::Hull`]).
    hull: Option<Hull>,
    /// What the crosshair meets on a living actor: each ragdoll body's
    /// node and shape at scale 1, and how far from the model's origin
    /// they reach at rest (game units). Built on first use.
    pickable: OnceLock<(Vec<(u32, SharedShape)>, f32)>,
}

/// Names of the bones a skeleton without ragdoll data gets capsules
/// for ([`capsule_chain`]).
const CHAIN_BONES: &[&str] = &[
    "pelvis", "spine", "neck", "head", "thigh", "calf", "upperarm", "forearm",
];
/// Most capsules a fallback chain gets.
const MAX_CHAIN: usize = 20;
/// Most bodies (and joints) a skeleton's own ragdoll may have; the
/// vanilla ones have a few dozen at most.
const MAX_BODIES: usize = 128;
/// Most pushes kept for ragdolls yet to be made.
pub(super) const MAX_PENDING_PUSHES: usize = 256;
/// Steps a push waits for its ragdoll (two seconds): the corpse's
/// ragdoll is made a frame or two after the blow, or never (a killing
/// blow on an actor that is not drawn).
pub(super) const PENDING_PUSH_STEPS: u64 = 120;
/// A severed head's ball: radius (game units) and mass (kg).
/// TODO(unverified): sized to a human head, not read from the game.
const HEAD_RADIUS: f32 = 9.0;
const HEAD_MASS: f32 = 5.0;
const HEAD_DAMPING: f32 = 0.5;
/// The share of a blow's momentum that goes by where it lands, the rest
/// moving the whole body. TODO(unverified): a choice of ours.
const BY_PLACE: f32 = 0.5;
/// A ragdoll none of whose bodies is faster than this (Havok units a
/// second) is settling: its bodies, and what they touch, get
/// [`SETTLE_ITERATIONS`] solver iterations over the world's. With the
/// world's alone long chains of joints never converged, and a corpse in
/// five crept for good; with more while they still fly, the landing of
/// some threw them back up. TODO(unverified): Havok's solver settings are
/// not public; both measured here.
const SETTLING_SPEED: f32 = 3.0;
/// See [`SETTLING_SPEED`].
const SETTLE_ITERATIONS: usize = 4;

/// What waits for a ragdoll yet to be made.
#[derive(Debug, Default)]
pub(super) struct Push {
    /// The velocity for every body.
    all: Vec3,
    /// A blow's velocity and where it lands.
    blow: Option<(Vec3, Vec3)>,
    /// The step it was last added to.
    at: u64,
}

/// The bit a severed head's key has over its actor's ([`head_key`]).
pub(super) const HEAD_BIT: u64 = 1 << 62;
/// The node a severed head's ball has in its actor's saved ragdoll
/// ([`super::RagdollState`]): no skeleton has so many nodes.
pub const HEAD_NODE: u32 = u32::MAX;

/// The key of the head severed from the actor `key` (its own ragdoll).
pub const fn head_key(key: u64) -> u64 {
    key ^ HEAD_BIT
}

fn rest_of(t: &sky_nif::Transform) -> Mat4 {
    let r = glam::Mat3::from_cols_array_2d(&t.rotation).transpose() * t.scale;
    Mat4::from_cols(
        r.x_axis.extend(0.0),
        r.y_axis.extend(0.0),
        r.z_axis.extend(0.0),
        Vec3::from(t.translation).extend(1.0),
    )
}

impl SkeletonRig {
    /// The ragdoll of skeleton `nif` (see [`SkeletonRig`]).
    pub(super) fn of(nif: &sky_nif::Nif) -> SkeletonRig {
        let bound = nif.blocks().iter().find_map(|b| match b {
            sky_nif::Block::ExtraData(e) if e.name.as_deref() == Some("BBX") => match e.value {
                sky_nif::ExtraValue::Bound { center, dimensions } => {
                    let (c, d) = (Vec3::from_array(center), Vec3::from_array(dimensions));
                    (c.is_finite() && d.is_finite()).then_some((c, d.abs()))
                }
                _ => None,
            },
            _ => None,
        });
        let mut names = HashMap::new();
        let mut rest = HashMap::new();
        let mut parents = HashMap::new();
        let mut order = Vec::new();
        for v in nif.walk() {
            let Some(name) = v.block.av_object().and_then(|a| a.name()) else {
                continue;
            };
            if rest.contains_key(&v.index) {
                continue;
            }
            names.insert(v.index, name.to_ascii_lowercase());
            rest.insert(v.index, rest_of(&v.transform));
            if let Some(p) = v.parent {
                parents.insert(v.index, p);
            }
            order.push(v.index);
        }
        let mut model = crate::collision::model_collision(nif);
        // Before a capsule chain may replace the model.
        // A skeleton's phantom carries its node's place in its own
        // transform too, which the model's parts add to the node's: take
        // one of the two off.
        let at = |node: &u32| rest.get(node).map_or(Vec3::ZERO, |m| m.w_axis.truncate());
        let hull = Hull::new(
            model
                .parts
                .iter()
                .filter(|p| p.phantom && !p.no_collision && p.layer == CONTROLLER_LAYER)
                .filter(|p| at(&p.node).z.abs() < 1.0)
                .flat_map(|p| {
                    let node = at(&p.node);
                    p.pieces
                        .iter()
                        .filter_map(hull_part)
                        .map(move |h| HullPart {
                            a: h.a - node,
                            b: h.b - node,
                            ..h
                        })
                }),
        )
        .or_else(|| bound.and_then(|(c, h)| Hull::lying(c, h)));
        let dynamic = model
            .parts
            .iter()
            .filter(|p| p.motion == Motion::Dynamic)
            .count();
        // More bodies or joints than any skeleton has is a broken (or
        // hostile) file: the capsule chain instead.
        let ragdoll = (2..=MAX_BODIES).contains(&dynamic)
            && !model.joints.is_empty()
            && model.joints.len() <= MAX_BODIES;
        if !ragdoll {
            // Capsules along the main bones, each joined to its nearest
            // chosen ancestor.
            let chosen: Vec<u32> = order
                .iter()
                .copied()
                .filter(|n| {
                    let name = &names[n];
                    CHAIN_BONES.iter().any(|b| name.contains(b))
                })
                .take(MAX_CHAIN)
                .collect();
            let bones: Vec<(u32, Mat4, Option<usize>)> = chosen
                .iter()
                .map(|&n| {
                    let mut up = parents.get(&n).copied();
                    let parent = loop {
                        match up {
                            Some(p) => match chosen.iter().position(|&c| c == p) {
                                Some(i) => break Some(i),
                                None => up = parents.get(&p).copied(),
                            },
                            None => break None,
                        }
                    };
                    (n, rest[&n], parent)
                })
                .collect();
            model = capsule_chain(&bones);
        }
        SkeletonRig {
            model,
            names,
            rest,
            bound,
            hull,
            pickable: OnceLock::new(),
        }
    }

    fn pickable(&self) -> &(Vec<(u32, SharedShape)>, f32) {
        self.pickable.get_or_init(|| {
            let shapes = model_shapes(&self.model, 1.0, ragdoll_role);
            let mut far = 0.0f32;
            let bodies = shapes
                .bodies
                .into_iter()
                .map(|b| {
                    let a = b.shape.compute_local_aabb();
                    let reach = a.center().length() + a.half_extents().length();
                    far = far.max(to_game(reach));
                    (b.node, b.shape)
                })
                .collect();
            (bodies, far)
        })
    }
}

/// A phantom's piece (Havok units) as a part of a hull (game units). The
/// riekling's convex body becomes an upright capsule over its bounds.
fn hull_part(piece: &Piece) -> Option<HullPart> {
    let part = |a: Vec3, b: Vec3, radius: f32| HullPart {
        a: a * HAVOK_SCALE,
        b: b * HAVOK_SCALE,
        radius: radius * HAVOK_SCALE,
    };
    let over = |lo: Vec3, hi: Vec3| {
        let (mid, half) = ((lo + hi) * 0.5, (hi - lo) * 0.5);
        let r = half.x.max(half.y).min(half.z);
        let up = Vec3::Z * (half.z - r);
        part(mid - up, mid + up, r)
    };
    match piece {
        Piece::Capsule { a, b, radius } => Some(part(*a, *b, *radius)),
        Piece::Ball { center, radius } => Some(part(*center, *center, *radius)),
        Piece::Convex { points, .. } => {
            let lo = points.iter().copied().reduce(Vec3::min)?;
            let hi = points.iter().copied().reduce(Vec3::max)?;
            Some(over(lo, hi))
        }
        _ => None,
    }
}

/// The bodies of a skeleton that are its ragdoll's.
fn ragdoll_role(p: &Part) -> Role {
    if p.motion == Motion::Dynamic && !p.phantom && !p.no_collision {
        Role::Dynamic
    } else {
        Role::Skip
    }
}

/// Least a principal moment of an authored inertia may be, as a part of
/// the shape's largest, before it is taken as broken: the smallest in the
/// game's skeletons is about 0.007.
const LEAST_INERTIA: f32 = 1.0e-3;

/// `mass` (a body's, its inertia from the shape) with the skeleton's
/// authored inertia instead, if it has one that a body can turn by.
fn authored_inertia(mass: MassProperties, inertia: Option<glam::Mat3>) -> MassProperties {
    let Some(i) = inertia else {
        return mass;
    };
    // The axes are sought on a tensor of about 1 and the moments scaled
    // back: the search's tolerances are absolute, and lose the axes of a
    // small actor's.
    let size = i
        .to_cols_array()
        .into_iter()
        .fold(0.0f32, |a, b| a.max(b.abs()));
    if !(size.is_finite() && size > 0.0) {
        return mass;
    }
    let unit = MassProperties::with_inertia_matrix(
        mass.local_com,
        mass.mass(),
        Matrix::from_cols_array(&i.to_cols_array().map(|v| v / size)),
    );
    let authored = MassProperties::with_principal_inertia_frame(
        mass.local_com,
        mass.mass(),
        unit.principal_inertia() * size,
        unit.principal_inertia_local_frame,
    );
    let least = mass.principal_inertia().max_element() * LEAST_INERTIA;
    let moments = authored.principal_inertia();
    if moments.is_finite() && moments.min_element() > least {
        authored
    } else {
        mass
    }
}

/// Where an actor's node of a lowercase name is, node to world.
pub type BoneAt<'a> = dyn Fn(&str) -> Option<Mat4> + 'a;

/// One body of a ragdoll: the node it moves and where (the map from the
/// model's rest frame to the world, scale included).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RagdollBone {
    pub node: u32,
    pub transform: Mat4,
}

impl CollisionWorld {
    /// Makes a ragdoll of `model` (a skeleton's collision) for `key`
    /// placed at `xf` (model to world, game units, uniform scale): each
    /// body at `start(node)` (the node's rest-to-now map in model space;
    /// the rest pose without one), moving at `velocity` (game units a
    /// second). Replaces one `key` had. Returns how many bodies it has.
    pub fn add_ragdoll(
        &mut self,
        key: u64,
        model: &ModelCollision,
        xf: Mat4,
        start: &dyn Fn(u32) -> Option<Mat4>,
        velocity: Vec3,
    ) -> usize {
        self.remove_ragdoll(key);
        self.make_ragdoll(key, model, xf, start, velocity, None)
    }

    /// [`CollisionWorld::add_ragdoll`], `key` having none.
    fn make_ragdoll(
        &mut self,
        key: u64,
        model: &ModelCollision,
        xf: Mat4,
        start: &dyn Fn(u32) -> Option<Mat4>,
        velocity: Vec3,
        blow: Option<(Vec3, Vec3)>,
    ) -> usize {
        let (scale, _, _) = xf.to_scale_rotation_translation();
        let scale = scale.x.abs();
        if !(xf.is_finite() && scale.is_finite() && scale > 1e-6) {
            return 0;
        }
        let shapes = model_shapes(model, scale, ragdoll_role);
        let mut bodies = Vec::new();
        let mut handles = Vec::new();
        for (i, b) in shapes.bodies.iter().enumerate() {
            let Some(mut mass) = body_mass(&b.shape, b.mass) else {
                handles.push(None);
                continue;
            };
            if b.centre_of_mass.is_finite() {
                mass.local_com = b.centre_of_mass;
            }
            mass = authored_inertia(mass, b.inertia);
            // Model to world for this body: the placement times the
            // bone's move from rest, scale taken out (bodies are rigid).
            let now = xf * start(b.node).unwrap_or(Mat4::IDENTITY);
            let (_, rot, t) = now.to_scale_rotation_translation();
            let pose = Pose::from_parts(
                havok_point(t),
                Rotation::from_xyzw(rot.x, rot.y, rot.z, rot.w).normalize(),
            );
            let id = draw_id(key, i as u64 + 1);
            let rb = RigidBodyBuilder::dynamic()
                .pose(pose)
                .linvel(havok_point(velocity))
                .linear_damping(b.params.linear_damping.max(0.0))
                // The skeleton's: a floor of our own slowed every limb.
                // A negative one would feed the spin.
                .angular_damping(b.params.angular_damping.max(0.0))
                .ccd_enabled(true)
                .user_data(u128::from(id));
            let h = self.physics.insert_body(rb);
            let c = solid(b.shape.clone(), b.params.friction, b.params.restitution)
                .mass_properties(mass)
                // One system: the bodies pass through one another.
                .active_hooks(ActiveHooks::FILTER_CONTACT_PAIRS)
                .user_data(u128::from(id))
                .build();
            self.physics.insert_collider(c, Some(h));
            bodies.push((b.node, h));
            handles.push(Some(h));
        }
        let mut joints = Vec::new();
        for j in &shapes.joints {
            let (Some(Some(a)), Some(Some(b))) = (
                handles.get(j.a).copied(),
                j.b.and_then(|b| handles.get(b).copied()),
            ) else {
                continue;
            };
            let mut g = joint(j);
            g.set_contacts_enabled(false);
            joints.push(self.physics.insert_impulse_joint(a, b, g));
        }
        let n = bodies.len();
        if n > 0 {
            self.ragdolls.insert(
                key,
                Ragdoll {
                    bodies,
                    joints,
                    scale,
                    rig: None,
                    names: None,
                    tumble: None,
                },
            );
            if let Some((v, at)) = blow {
                self.apply_blow(key, v, at);
            }
            // A save's pose for it: it lies as it fell (the save's
            // velocity replaces the one given), its head where it
            // rolled.
            if let Some(s) = self.take_restored_ragdoll(key) {
                self.pose_ragdoll(&s);
            }
            if key & HEAD_BIT == 0 {
                self.restore_head(key);
            }
        }
        n
    }

    /// Makes the ragdoll of an actor drawn at `xf` with the skeleton
    /// `path` (read through the world's model source once per path):
    /// each bone starts where `pose` puts it (its world transform, game
    /// units, by lowercase name; at rest for the bones it does not
    /// name), moving at `velocity` plus a push waiting for `key`
    /// ([`CollisionWorld::push_ragdoll`]). Returns how many bodies it
    /// has (0 when the skeleton cannot be read).
    pub fn add_actor_ragdoll(
        &mut self,
        key: u64,
        path: &str,
        xf: Mat4,
        pose: &dyn Fn(&str) -> Option<Mat4>,
        velocity: Vec3,
    ) -> usize {
        let rig = self.skeleton_rig(path);
        let push = self.pending_pushes.remove(&key).unwrap_or_default();
        // Made again (drawn again: beheaded) while it falls: it goes on
        // moving as it was.
        let moving = self.ragdoll_velocity(key).unwrap_or(Vec3::ZERO);
        let tumble = self.ragdolls.get(&key).and_then(|r| r.tumble);
        self.remove_ragdoll(key);
        let inv = xf.inverse();
        // The rest-to-now map of each node, in model space.
        let start = |node: u32| {
            let now = pose(rig.names.get(&node)?)?;
            let rest = rig.rest.get(&node)?;
            let m = inv * now * rest.inverse();
            m.is_finite().then_some(m)
        };
        let v = velocity + push.all + moving;
        let n = self.make_ragdoll(key, &rig.model, xf, &start, v, push.blow);
        if let Some(r) = self.ragdolls.get_mut(&key) {
            let names: Vec<String> = r
                .bodies
                .iter()
                .map(|(node, _)| rig.names.get(node).cloned().unwrap_or_default())
                .collect();
            r.names = Some(names.into());
            r.rig = Some(rig);
            r.tumble = tumble;
        }
        if push.all != Vec3::ZERO || push.blow.is_some() {
            self.arm_tumble(key);
        }
        n
    }

    /// Makes the ragdoll of a corpse placed dead with a ragdoll pose
    /// (`XRGD`, [`PlacedBone`]): like [`CollisionWorld::add_actor_ragdoll`],
    /// each body starting where the pose puts it ([`placed_pose`]).
    /// Without a skeleton that has as many bodies as the pose, it starts
    /// from the rest pose. Returns how many bodies it has.
    pub fn add_placed_ragdoll(
        &mut self,
        key: u64,
        path: &str,
        xf: Mat4,
        placed: &[PlacedBone],
    ) -> usize {
        let rig = self.skeleton_rig(path);
        let pose = placed_pose(&rig.model, xf, placed);
        let by_name: HashMap<&str, Mat4> = pose
            .iter()
            .filter_map(|(node, m)| Some((rig.names.get(node)?.as_str(), *m)))
            .collect();
        self.add_actor_ragdoll(
            key,
            path,
            xf,
            &|name| by_name.get(name).copied(),
            Vec3::ZERO,
        )
    }

    /// The character controller's capsule (radius, height) of an actor
    /// with the skeleton `path` drawn at `scale` ([`capsule_of_bound`]);
    /// `None` when the skeleton has no bound.
    pub fn skeleton_capsule(&mut self, path: &str, scale: f32) -> Option<(f32, f32)> {
        let (center, half) = self.skeleton_rig(path).bound?;
        capsule_of_bound(center, half, scale)
    }

    /// The hull ([`crate::Hull`]) of an actor with the skeleton `path`
    /// drawn at `scale`; `None` when its capsule says it all (people).
    pub fn skeleton_hull(&mut self, path: &str, scale: f32) -> Option<Hull> {
        self.skeleton_rig(path).hull.as_ref()?.scaled(scale)
    }

    /// Says which skeleton the living actor `key` is posed with, so
    /// that [`CollisionWorld::actor_ray`] can meet its bones' bodies.
    /// Nothing without a capsule ([`CollisionWorld::set_actor`]).
    pub fn set_actor_skeleton(&mut self, key: u64, path: &str) {
        let rig = self.skeleton_rig(path);
        if let Some(a) = self.actors.get_mut(&key) {
            a.rig = Some(rig);
        }
    }

    /// Whether the ray passes near enough to the living actor `key` to
    /// meet it however it is posed: `None` when `key` is no living actor
    /// (no capsule, or its ragdoll lies there).
    pub fn actor_near(&self, key: u64, origin: Vec3, dir: Vec3, max: f32) -> Option<bool> {
        if self.ragdolls.contains_key(&key) {
            return None;
        }
        let a = self.actors.get(&key)?;
        let dir = dir.try_normalize()?;
        let rest = a.rig.as_ref().map_or(0.0, |r| r.pickable().1);
        let scale = a
            .rig
            .as_ref()
            .and_then(|r| r.bound)
            .and_then(|(c, h)| capsule_of_bound(c, h, 1.0))
            .map_or(1.0, |(radius, _)| a.radius / radius);
        // Half as far again for what an animation reaches past the rest
        // pose, and a height for a body drawn off its capsule (getting
        // on furniture).
        let near = rest * scale * 1.5 + a.height;
        let t = (a.feet - origin).dot(dir).clamp(0.0, max.max(0.0));
        Some((origin + dir * t).distance(a.feet) <= near)
    }

    /// Where the ray first meets the living actor `key` within `max`
    /// units: on the bodies of its skeleton's ragdoll where `bone` puts
    /// them (the node `bone` names by its lowercase name, to world), else
    /// (no pose, no skeleton, no body it names) on its capsule. `None`
    /// when `key` is no living actor, `Some(None)` for a miss.
    ///
    /// TODO(unverified): what of an actor the original's activation pick
    /// meets is not publicly documented.
    pub fn actor_ray(
        &self,
        key: u64,
        origin: Vec3,
        dir: Vec3,
        max: f32,
        bone: Option<&BoneAt<'_>>,
    ) -> Option<Option<f32>> {
        if self.ragdolls.contains_key(&key) {
            return None;
        }
        let a = self.actors.get(&key)?;
        let dir = dir.try_normalize()?;
        let posed = a.rig.as_ref().zip(bone).and_then(|(rig, bone)| {
            let mut known = false;
            let mut best: Option<f32> = None;
            for (node, shape) in &rig.pickable().0 {
                let Some((name, rest)) = rig.names.get(node).zip(rig.rest.get(node)) else {
                    continue;
                };
                let Some(now) = bone(name) else {
                    continue;
                };
                // The ray in the model's rest frame, where the shape is.
                let back = (now * rest.inverse()).inverse();
                let o = back.transform_point3(origin);
                let d = back.transform_vector3(dir);
                let len = d.length();
                if !(o.is_finite() && len.is_finite() && len > 1e-6) {
                    continue;
                }
                known = true;
                let d = d / len;
                let ray = Ray::new(havok_point(o), Vector::new(d.x, d.y, d.z));
                if let Some(t) = shape.cast_ray(&Pose::IDENTITY, &ray, to_havok(max * len), true) {
                    let t = to_game(t) / len;
                    best = Some(best.map_or(t, |b| b.min(t)));
                }
            }
            known.then_some(best)
        });
        if let Some(hit) = posed {
            return Some(hit);
        }
        let ray = Ray::new(havok_point(origin), Vector::new(dir.x, dir.y, dir.z));
        let hit = self
            .physics
            .colliders
            .get(a.handle)
            .and_then(|c| c.shape().cast_ray(c.position(), &ray, to_havok(max), true));
        Some(hit.map(to_game))
    }

    /// The ragdoll of skeleton `path`, read once.
    fn skeleton_rig(&mut self, path: &str) -> Arc<SkeletonRig> {
        match self.skeletons.get(path) {
            Some(r) => Arc::clone(r),
            None => {
                let rig = (self.source)(path)
                    .ok()
                    .and_then(|b| sky_nif::Nif::parse(&b).ok())
                    .map(|n| SkeletonRig::of(&n))
                    .unwrap_or_default();
                let rig = Arc::new(rig);
                self.skeletons.insert(path.to_owned(), Arc::clone(&rig));
                rig
            }
        }
    }

    /// Pushes `key`'s ragdoll: adds `velocity` (game units a second) to
    /// each of its bodies; kept for it when it is yet to be made (the
    /// blow lands before the body falls).
    pub fn push_ragdoll(&mut self, key: u64, velocity: Vec3) {
        if !velocity.is_finite() {
            return;
        }
        let Some(r) = self.ragdolls.get(&key) else {
            if let Some(p) = self.pending_push(key) {
                p.all += velocity;
            }
            return;
        };
        for &(_, h) in &r.bodies {
            if let Some(b) = self.physics.bodies.get_mut(h) {
                let v = b.linvel();
                b.set_linvel(v + havok_point(velocity), true);
            }
        }
        self.arm_tumble(key);
    }

    /// Strikes `key`'s ragdoll with a blow that moves the whole body at
    /// `velocity` (game units a second) and lands at `place` (world, game
    /// units; it need not be on a body): see the module docs. Kept for it
    /// when it is yet to be made. Without a finite place it is a push of
    /// the whole body.
    pub fn strike_ragdoll(&mut self, key: u64, velocity: Vec3, place: Vec3) {
        if !velocity.is_finite() {
            return;
        }
        if !place.is_finite() {
            return self.push_ragdoll(key, velocity);
        }
        if !self.ragdolls.contains_key(&key) {
            if let Some(p) = self.pending_push(key) {
                let before = p.blow.map_or(Vec3::ZERO, |b| b.0);
                p.blow = Some((before + velocity, place));
            }
            return;
        }
        self.apply_blow(key, velocity, place);
        self.arm_tumble(key);
    }

    /// The entry of what waits for `key`'s ragdoll, unless too many wait.
    fn pending_push(&mut self, key: u64) -> Option<&mut Push> {
        if self.pending_pushes.len() >= MAX_PENDING_PUSHES
            && !self.pending_pushes.contains_key(&key)
        {
            return None;
        }
        let at = self.steps;
        let p = self.pending_pushes.entry(key).or_default();
        p.at = at;
        Some(p)
    }

    /// [`CollisionWorld::strike_ragdoll`] on the ragdoll there is.
    fn apply_blow(&mut self, key: u64, velocity: Vec3, place: Vec3) {
        let Some(r) = self.ragdolls.get(&key) else {
            return;
        };
        let at = havok_point(place);
        // Each body's handle, mass and centre, and the struck one: the
        // nearest to the place, with the point of it met.
        let mut bodies = Vec::with_capacity(r.bodies.len());
        let mut struck: Option<(f32, usize, Vector)> = None;
        for &(_, h) in &r.bodies {
            let Some(b) = self.physics.bodies.get_mut(h) else {
                continue;
            };
            // A body not stepped yet has no mass of its own so far.
            b.recompute_mass_properties_from_colliders(&self.physics.colliders);
            let Some(c) = b
                .colliders()
                .first()
                .and_then(|&c| self.physics.colliders.get(c))
            else {
                continue;
            };
            let centre = b.position().transform_point(c.mass_properties().local_com);
            let met = c.shape().project_point(c.position(), at, true).point;
            let gap = (met - at).length();
            if struck.is_none_or(|s| gap < s.0) {
                struck = Some((gap, bodies.len(), met));
            }
            bodies.push((h, b.mass(), centre));
        }
        let Some((_, struck, met)) = struck else {
            return;
        };
        // How far the place counts for: half the body's own reach.
        let reach = bodies
            .iter()
            .map(|b| (b.2 - bodies[0].2).length())
            .fold(0.0, f32::max)
            * 0.5;
        let near = |centre: Vector| {
            let d = (centre - met).length() / reach.max(1.0e-3);
            1.0 / (1.0 + d * d)
        };
        let mass: f32 = bodies.iter().map(|b| b.1).sum();
        let weighed: f32 = bodies.iter().map(|b| b.1 * near(b.2)).sum();
        // A place so far off that no body is near it: the whole body.
        if !(weighed > 0.0 && (mass / weighed).is_finite()) {
            return self.push_ragdoll(key, velocity);
        }
        for (i, &(h, m, centre)) in bodies.iter().enumerate() {
            let share = 1.0 - BY_PLACE + BY_PLACE * near(centre) * mass / weighed;
            let gain = havok_point(velocity * share);
            if !gain.is_finite() {
                continue;
            }
            let Some(b) = self.physics.bodies.get_mut(h) else {
                continue;
            };
            if i == struck {
                b.apply_impulse_at_point(gain * m, met, true);
            } else {
                let v = b.linvel();
                b.set_linvel(v + gain, true);
            }
        }
    }

    /// After a step: the settling ragdolls get more of the solver
    /// ([`SETTLING_SPEED`]). Those asleep are left alone.
    pub(super) fn settle_ragdolls(&mut self) {
        for r in self.ragdolls.values() {
            let bodies = &self.physics.bodies;
            let settling = r.bodies.iter().all(|&(_, h)| {
                bodies
                    .get(h)
                    .is_none_or(|b| b.linvel().length() < SETTLING_SPEED)
            });
            let want = if settling { SETTLE_ITERATIONS } else { 0 };
            for &(_, h) in &r.bodies {
                // `get_mut` marks a body as changed: only one that is to.
                let due =
                    self.physics.bodies.get(h).is_some_and(|b| {
                        !b.is_sleeping() && b.additional_solver_iterations() != want
                    });
                if due && let Some(b) = self.physics.bodies.get_mut(h) {
                    b.set_additional_solver_iterations(want);
                }
            }
        }
    }

    /// The height of `r`'s lowest body and how fast its first goes up
    /// (game units).
    fn low_and_rising(&self, r: &Ragdoll) -> Option<(Vec3, f32)> {
        let first = self.physics.bodies.get(r.bodies.first()?.1)?;
        let vz = game_point(first.linvel()).z;
        let low = r
            .bodies
            .iter()
            .filter_map(|&(_, h)| self.physics.bodies.get(h))
            .map(|b| game_point(b.translation()).z)
            .fold(f32::INFINITY, f32::min);
        let at = game_point(first.translation()).truncate().extend(low);
        (at.is_finite() && vz.is_finite()).then_some((at, vz))
    }

    /// Measures `key`'s fall from where it is, unless it is measured.
    fn arm_tumble(&mut self, key: u64) {
        let Some((at, _)) = self.ragdolls.get(&key).and_then(|r| self.low_and_rising(r)) else {
            return;
        };
        if let Some(r) = self.ragdolls.get_mut(&key) {
            r.tumble.get_or_insert(Tumble::from(at.z));
        }
    }

    /// After a step: the pushed ragdolls' falls ([`crate::fall`]).
    pub(super) fn step_falls(&mut self) {
        let mut moved = Vec::new();
        for (&key, r) in &self.ragdolls {
            let Some(mut tumble) = r.tumble else {
                continue;
            };
            let Some((at, vz)) = self.low_and_rising(r) else {
                continue;
            };
            let fell = tumble.step(at.z, vz).map(|height| (height, at));
            // At rest it is measured no more, until pushed again.
            let tumble = (!self.ragdoll_asleep(key)).then_some(tumble);
            moved.push((key, tumble, fell));
        }
        // By key, whatever order the map gave.
        moved.sort_unstable_by_key(|m| m.0);
        for (key, tumble, fell) in moved {
            if let Some(r) = self.ragdolls.get_mut(&key) {
                r.tumble = tumble;
            }
            if let Some((height, at)) = fell
                && !deep_water(self, at, PlayerConfig::default().height)
                && self.ragdoll_falls.len() < MAX_PENDING_PUSHES
            {
                self.ragdoll_falls.push((key, height));
            }
        }
    }

    /// The falls of pushed ragdolls that ended since the last call, by
    /// key: the height in game units.
    pub fn take_ragdoll_falls(&mut self) -> Vec<(u64, f32)> {
        std::mem::take(&mut self.ragdoll_falls)
    }

    /// Makes the head severed from the actor `key` a body of its own (a
    /// ball, key [`head_key`]) where `at` puts it (its node to world,
    /// game units), moving at `velocity`. Replaces one it had.
    pub fn add_head(&mut self, key: u64, at: Mat4, velocity: Vec3) -> bool {
        let model = ModelCollision {
            animated: false,
            cart: None,
            parts: vec![Part {
                layer: 8,
                motion: Motion::Dynamic,
                mass: HEAD_MASS,
                node: 0,
                rigid_body: Some(0),
                pieces: vec![Piece::Ball {
                    center: Vec3::ZERO,
                    radius: HEAD_RADIUS / HAVOK_SCALE,
                }],
                // A ball has nothing to stop it rolling but this.
                // TODO(unverified): not the skeleton's.
                body: BodyParams {
                    angular_damping: HEAD_DAMPING,
                    ..BodyParams::default()
                },
                ..Part::default()
            }],
            joints: Vec::new(),
            skinned: false,
        };
        // The ball's centre is the head node's origin (the neck joint):
        // TODO(unverified) close enough for a head rolling on the ground.
        self.add_ragdoll(head_key(key), &model, at, &|_| None, velocity) > 0
    }

    /// Drops the pushes that waited [`PENDING_PUSH_STEPS`] for a
    /// ragdoll that did not come.
    pub(super) fn expire_pushes(&mut self) {
        if self.pending_pushes.is_empty() {
            return;
        }
        let now = self.steps;
        self.pending_pushes
            .retain(|_, p| now <= p.at + PENDING_PUSH_STEPS);
    }

    /// The mean velocity of `key`'s ragdoll's bodies (game units a
    /// second), if it has one.
    fn ragdoll_velocity(&self, key: u64) -> Option<Vec3> {
        let r = self.ragdolls.get(&key)?;
        let (sum, n) = r
            .bodies
            .iter()
            .filter_map(|&(_, h)| self.physics.bodies.get(h))
            .fold((Vec3::ZERO, 0u32), |(s, n), b| {
                (s + game_point(b.linvel()), n + 1)
            });
        let v = sum / n.max(1) as f32;
        (n > 0 && v.is_finite()).then_some(v)
    }

    /// Makes the head severed from `key` again from a save's state for
    /// it, if there is one and it is not a body already
    /// ([`CollisionWorld::take_restored_heads`] tells the game).
    pub(super) fn restore_head(&mut self, key: u64) {
        let head = head_key(key);
        if self.ragdolls.contains_key(&head) {
            return;
        }
        let Some((at, first)) = self.restored_ragdolls.get(&head).and_then(|r| {
            let b = r.state.bodies.first()?;
            let at = Mat4::from_rotation_translation(b.rotation.normalize(), b.position);
            at.is_finite().then_some((at, r.applied.is_none()))
        }) else {
            return;
        };
        if self.add_head(key, at, Vec3::ZERO)
            && first
            && self.restored_heads.len() < MAX_PENDING_PUSHES
        {
            self.restored_heads.push(key);
        }
    }

    /// The actors whose severed head a save's state made again since the
    /// last call: the game draws them beheaded.
    pub fn take_restored_heads(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.restored_heads)
    }

    /// The actors whose severed head a loaded save did not have since the
    /// last call (it was taken out of the world): the game stops drawing
    /// it ([`CollisionWorld::restore_ragdolls`]).
    pub fn take_dropped_heads(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.dropped_heads)
    }

    /// Where the head severed from `key` is (its node to world), if it
    /// is a body ([`CollisionWorld::add_head`]).
    pub fn head(&self, key: u64) -> Option<Mat4> {
        self.ragdoll(head_key(key))?.first().map(|b| b.transform)
    }

    /// The world transforms (game units) of the bones `key`'s ragdoll
    /// moves, and their lowercase names (the same list, by address, for
    /// every call); the rest follow their parents. Only for one made by
    /// [`CollisionWorld::add_actor_ragdoll`].
    pub fn ragdoll_bones(&self, key: u64) -> Option<(Arc<[String]>, Vec<Mat4>)> {
        let r = self.ragdolls.get(&key)?;
        let rig = r.rig.as_ref()?;
        let names = r.names.clone()?;
        let bones = r
            .bodies
            .iter()
            .map(|&(node, h)| {
                let rest = rig.rest.get(&node).copied().unwrap_or(Mat4::IDENTITY);
                match self.physics.bodies.get(h) {
                    Some(b) => {
                        let p = b.position();
                        Mat4::from_scale_rotation_translation(
                            Vec3::splat(r.scale),
                            quat_of(&p.rotation),
                            game_point(p.translation),
                        ) * rest
                    }
                    None => Mat4::ZERO,
                }
            })
            .collect();
        Some((names, bones))
    }

    /// The nearest of `key`'s ragdoll's bodies along the ray from
    /// `origin` (game units) toward `dir`, within `max`: its distance;
    /// `None` when there is no such ragdoll.
    pub fn ragdoll_ray(&self, key: u64, origin: Vec3, dir: Vec3, max: f32) -> Option<Option<f32>> {
        let r = self.ragdolls.get(&key)?;
        let dir = dir.try_normalize()?;
        let ray = Ray::new(havok_point(origin), Vector::new(dir.x, dir.y, dir.z));
        let max = to_havok(max);
        let nearest = r
            .bodies
            .iter()
            .filter_map(|&(_, h)| self.physics.bodies.get(h))
            .flat_map(|b| b.colliders().iter().copied())
            .filter_map(|c| self.physics.colliders.get(c))
            .filter_map(|c| c.shape().cast_ray(c.position(), &ray, max, true))
            .min_by(f32::total_cmp);
        Some(nearest.map(to_game))
    }

    /// Where each body of `key`'s ragdoll is (see the module docs).
    pub fn ragdoll(&self, key: u64) -> Option<Vec<RagdollBone>> {
        let r = self.ragdolls.get(&key)?;
        Some(
            r.bodies
                .iter()
                .filter_map(|&(node, h)| {
                    let b = self.physics.bodies.get(h)?;
                    let p = b.position();
                    Some(RagdollBone {
                        node,
                        transform: Mat4::from_scale_rotation_translation(
                            Vec3::splat(r.scale),
                            quat_of(&p.rotation),
                            game_point(p.translation),
                        ),
                    })
                })
                .collect(),
        )
    }

    /// Where `key`'s ragdoll's bodies are: each one's centre of mass in
    /// the world (game units), in [`CollisionWorld::ragdoll`]'s order.
    /// The transform that one hands back maps the model's rest frame, so
    /// its translation is where the model's origin is carried, not where
    /// the body is.
    pub fn ragdoll_places(&self, key: u64) -> Option<Vec<Vec3>> {
        let r = self.ragdolls.get(&key)?;
        Some(
            r.bodies
                .iter()
                .filter_map(|&(_, h)| {
                    let b = self.physics.bodies.get(h)?;
                    let c = self.physics.colliders.get(*b.colliders().first()?)?;
                    let com = c.mass_properties().local_com;
                    Some(game_point(b.position().transform_point(com)))
                })
                .collect(),
        )
    }

    /// Whether every body of `key`'s ragdoll has come to rest.
    pub fn ragdoll_asleep(&self, key: u64) -> bool {
        self.ragdolls.get(&key).is_some_and(|r| {
            r.bodies.iter().all(|&(_, h)| {
                self.physics
                    .bodies
                    .get(h)
                    .is_none_or(|b| b.is_sleeping() || b.linvel().length() < 0.05)
            })
        })
    }

    /// The ragdolls there are.
    pub fn ragdoll_keys(&self) -> Vec<u64> {
        self.ragdolls.keys().copied().collect()
    }

    /// Takes `key`'s ragdoll out of the world.
    pub fn remove_ragdoll(&mut self, key: u64) {
        self.ragdoll_falls.retain(|f| f.0 != key);
        let Some(r) = self.ragdolls.remove(&key) else {
            return;
        };
        for j in r.joints {
            self.physics.remove_impulse_joint(j);
        }
        for (_, h) in r.bodies {
            self.physics.remove_body(h);
        }
    }
}

/// A ragdoll for a skeleton without one: a capsule from each of `bones`
/// (node block, its rest transform in model space, game units) to its
/// child in the list, ball-jointed to its parent's. `bones` lists each
/// bone with the index of its parent in the list (parents first). The
/// leaves get a short capsule along their parent's direction.
/// TODO(unverified): the masses and radii are guesses.
pub fn capsule_chain(bones: &[(u32, Mat4, Option<usize>)]) -> ModelCollision {
    let mut parts = Vec::new();
    let mut joints = Vec::new();
    let to_havok = |p: Vec3| p / HAVOK_SCALE;
    for (i, &(node, rest, parent)) in bones.iter().enumerate() {
        let start = rest.w_axis.truncate();
        let child = bones
            .iter()
            .find(|b| b.2 == Some(i))
            .map(|b| b.1.w_axis.truncate());
        let end = match (child, parent) {
            (Some(c), _) => c,
            (None, Some(p)) => {
                let from = bones[p].1.w_axis.truncate();
                start + (start - from).normalize_or(Vec3::Z) * 8.0
            }
            (None, None) => start + Vec3::Z * 8.0,
        };
        let length = start.distance(end);
        let radius = (length * 0.25).clamp(2.0, 8.0);
        let body = i as u32;
        parts.push(Part {
            layer: 8,
            motion: Motion::Dynamic,
            mass: 5.0,
            node,
            rigid_body: Some(body),
            centre_of_mass: to_havok((start + end) * 0.5),
            pieces: vec![Piece::Capsule {
                a: to_havok(start),
                b: to_havok(end),
                radius: radius / HAVOK_SCALE,
            }],
            ..Part::default()
        });
        if let Some(p) = parent {
            let frame = Frame {
                pivot: to_havok(start),
                rotation: Quat::IDENTITY,
            };
            joints.push(Joint {
                a: body,
                b: Some(p as u32),
                frame_a: frame,
                frame_b: frame,
                kind: JointKind::Ragdoll {
                    cone: 0.8,
                    plane: [-0.8, 0.8],
                    twist: [-0.5, 0.5],
                },
                friction: 0.0,
                strength: None,
                breaks_at: None,
            });
        }
    }
    ModelCollision {
        animated: false,
        parts,
        joints,
        skinned: false,
        cart: None,
    }
}

/// The capsule (radius, height; game units) of the character controller
/// for a skeleton whose `BBX` bound (`BSBound` on its root: centre and
/// half extents) is given, drawn at `scale`: as wide as the bound's half
/// width across (x; actors face +y), as tall as its top. The human
/// `skeleton.nif`'s bound (centre (0, 0, 64), half extents (22, 14, 64))
/// is the player's 22 by 128.
///
/// TODO(unverified): that the original sizes its controller from the
/// bound (modders resize creatures' collision there) and how; a long
/// creature (a horse, a dragon) gets a capsule as wide as its body, not
/// as long. A bound with no size gives `None`.
pub fn capsule_of_bound(center: Vec3, half: Vec3, scale: f32) -> Option<(f32, f32)> {
    let s = scale.abs();
    let radius = half.x.abs() * s;
    let height = (center.z + half.z.abs()) * s;
    (radius.is_finite() && height.is_finite() && radius > 0.5 && height > 0.5)
        .then(|| (radius, height.max(2.0 * radius)))
}

/// One body of a corpse's placed ragdoll pose (`XRGD`): the first is
/// the root body, placed from the reference; each other one is placed
/// from its parent body (the body its constraint hangs it from).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacedBone {
    /// Offset from the parent (the reference for the root), in its
    /// frame, game units.
    pub position: Vec3,
    /// Turn from the parent's frame.
    pub rotation: Quat,
}

/// Where a placed pose puts each body's node (world transforms, by node
/// block), for a model drawn at `xf`.
///
/// The pose's entries follow the model's dynamic bodies in the order of
/// their `bhkRigidBody` blocks; each body's frame is its node's. The
/// root is `xf · T(position) · R(rotation)`, any other body its
/// parent's `· T(position) · R(rotation)`, so the reference's scale
/// scales the offsets. A pose whose length is not the number of bodies
/// (another skeleton's) places nothing.
pub fn placed_pose(model: &ModelCollision, xf: Mat4, placed: &[PlacedBone]) -> HashMap<u32, Mat4> {
    let mut bodies: Vec<&Part> = model
        .parts
        .iter()
        .filter(|p| p.motion == Motion::Dynamic && !p.phantom && p.rigid_body.is_some())
        .collect();
    bodies.sort_by_key(|p| p.rigid_body);
    let mut out = HashMap::new();
    if bodies.is_empty() || bodies.len() != placed.len() {
        return out;
    }
    let index: HashMap<u32, usize> = bodies
        .iter()
        .enumerate()
        .filter_map(|(i, p)| Some((p.rigid_body?, i)))
        .collect();
    // Each body's parent: the other end of the joint that hangs it.
    let parent: Vec<Option<usize>> = bodies
        .iter()
        .map(|p| {
            let rb = p.rigid_body?;
            let j = model.joints.iter().find(|j| j.a == rb)?;
            index.get(&j.b?).copied()
        })
        .collect();
    let mut world: Vec<Option<Mat4>> = vec![None; bodies.len()];
    // Parents come before their children in the vanilla skeletons; a
    // few passes settle any other order, and a loop stays unplaced.
    for _ in 0..bodies.len() {
        let mut changed = false;
        for i in 0..bodies.len() {
            if world[i].is_some() {
                continue;
            }
            let from = match parent[i] {
                Some(p) if i > 0 => match world[p] {
                    Some(m) => m,
                    None => continue,
                },
                // The root, or a body hung from nothing: from the
                // reference.
                _ => xf,
            };
            let b = placed[i];
            let m =
                from * Mat4::from_translation(b.position) * Mat4::from_quat(b.rotation.normalize());
            if m.is_finite() {
                world[i] = Some(m);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    for (i, p) in bodies.iter().enumerate() {
        if let Some(m) = world[i] {
            out.insert(p.node, m);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::tests::{floor, steps, world};
    use glam::Mat3;

    /// A standing chain: pelvis, spine, head.
    fn chain() -> ModelCollision {
        let at = |z: f32| Mat4::from_translation(Vec3::new(0.0, 0.0, z));
        capsule_chain(&[
            (10, at(60.0), None),
            (11, at(90.0), Some(0)),
            (12, at(120.0), Some(1)),
        ])
    }

    #[test]
    fn a_ragdoll_falls_and_comes_to_rest_on_the_floor() {
        let mut w = world();
        floor(&mut w);
        let model = chain();
        assert_eq!(model.parts.len(), 3);
        assert_eq!(model.joints.len(), 2);
        let n = w.add_ragdoll(
            7,
            &model,
            Mat4::IDENTITY,
            &|_| None,
            Vec3::new(0.0, 50.0, 0.0),
        );
        assert_eq!(n, 3);
        // It stops an arrow, but no camera: a killing blow's stands close.
        steps(&mut w, 1);
        let above = Vec3::new(0.0, 0.0, 600.0);
        assert!(w.world_ray(above, -Vec3::Z, 1000.0).expect("the head") < 500.0);
        let cam = w.camera_ray(above, -Vec3::Z, 1000.0).expect("the floor");
        assert!((cam - 600.0).abs() < 1.0, "{cam}");
        let head = |w: &CollisionWorld| {
            let bones = w.ragdoll(7).expect("ragdoll");
            let b = bones.iter().find(|b| b.node == 12).expect("head");
            b.transform.transform_point3(Vec3::new(0.0, 0.0, 120.0))
        };
        assert!((head(&w).z - 120.0).abs() < 1.0, "starts standing");
        steps(&mut w, 600);
        let h = head(&w);
        // Down on the floor, not through it.
        assert!(h.z < 40.0 && h.z > -5.0, "{h}");
        assert!(w.ragdoll_asleep(7));
        w.remove_ragdoll(7);
        assert!(w.ragdoll(7).is_none());
    }

    #[test]
    fn a_pushed_ragdoll_tells_its_fall_and_one_made_in_the_air_none() {
        for (push, water, fell) in [
            (true, None, true),
            (false, None, false),
            (true, Some(400.0), false),
        ] {
            let mut w = world();
            floor(&mut w);
            if let Some(s) = water {
                w.set_water(1, glam::Vec2::splat(-4000.0), glam::Vec2::splat(4000.0), s);
            }
            let at = Mat4::from_translation(Vec3::new(0.0, 0.0, 1000.0));
            w.add_ragdoll(7, &chain(), at, &|_| None, Vec3::ZERO);
            if push {
                w.push_ragdoll(7, Vec3::new(0.0, 30.0, 0.0));
            }
            steps(&mut w, 900);
            let falls = w.take_ragdoll_falls();
            assert!(w.ragdoll_asleep(7));
            if fell {
                assert_eq!(falls.len(), 1, "{falls:?}");
                assert!(
                    falls[0].0 == 7 && (falls[0].1 - 1000.0).abs() < 60.0,
                    "{falls:?}"
                );
                // At rest, one more push and no fall of the old height.
                w.push_ragdoll(7, Vec3::new(0.0, 0.0, 100.0));
                steps(&mut w, 300);
                assert_eq!(w.take_ragdoll_falls(), []);
            } else {
                assert_eq!(falls, []);
            }
        }
    }

    /// The velocity (game units a second) of the pelvis and the head of
    /// the chain standing still, after a blow or push of 100 along x.
    fn hit(place: Option<Vec3>, made_after: bool) -> (Vec3, Vec3, f32) {
        let mut w = world();
        chain_rig(&mut w, "meshes/s.nif");
        let v = Vec3::new(100.0, 0.0, 0.0);
        let make = |w: &mut CollisionWorld| {
            w.add_actor_ragdoll(3, "meshes/s.nif", Mat4::IDENTITY, &|_| None, Vec3::ZERO)
        };
        if !made_after {
            make(&mut w);
        }
        match place {
            Some(at) => w.strike_ragdoll(3, v, at),
            None => w.push_ragdoll(3, v),
        }
        if made_after {
            make(&mut w);
        }
        let bodies: Vec<_> = w.ragdolls[&3]
            .bodies
            .iter()
            .map(|&(_, h)| &w.physics.bodies[h])
            .collect();
        let speed = |i: usize| game_point(bodies[i].linvel());
        // All three weigh the same.
        let mean = (speed(0) + speed(1) + speed(2)) / 3.0;
        assert!((mean - v).length() < 0.5, "as strong on the whole: {mean}");
        let spin = bodies
            .iter()
            .map(|b| b.angvel().length())
            .fold(0.0, f32::max);
        (speed(0), speed(2), spin)
    }

    #[test]
    fn a_blow_moves_most_where_it_lands_and_a_push_moves_all_alike() {
        for made_after in [false, true] {
            let (pelvis, head, spin) = hit(Some(Vec3::new(-20.0, 0.0, 135.0)), made_after);
            assert!(head.x > pelvis.x * 1.5, "head {head} pelvis {pelvis}");
            assert!(spin > 0.5, "off its centre it turns: {spin}");
            let (pelvis, head, _) = hit(Some(Vec3::new(-20.0, 0.0, 62.0)), made_after);
            assert!(pelvis.x > head.x * 1.5, "head {head} pelvis {pelvis}");
            let (pelvis, head, spin) = hit(None, made_after);
            assert!(
                (head - pelvis).length() < 1e-3 && spin == 0.0,
                "{head} {pelvis}"
            );
        }
    }

    /// A flying ragdoll gets the world's iterations, one settling more.
    #[test]
    fn a_settling_ragdoll_gets_more_of_the_solver() {
        let mut w = world();
        floor(&mut w);
        let at = Mat4::from_translation(Vec3::new(0.0, 0.0, 1000.0));
        w.add_ragdoll(7, &chain(), at, &|_| None, Vec3::new(400.0, 0.0, 0.0));
        let extra = |w: &CollisionWorld| {
            w.physics.bodies[w.ragdolls[&7].bodies[0].1].additional_solver_iterations()
        };
        steps(&mut w, 1);
        assert_eq!(extra(&w), 0);
        steps(&mut w, 600);
        assert_eq!(extra(&w), SETTLE_ITERATIONS);
    }

    /// A corpse asleep wakes to a blow, a lone ball takes it whole, and a
    /// blow still waiting does not cross a load.
    #[test]
    fn a_blow_reaches_a_sleeping_corpse_and_a_lone_head_and_no_loaded_game() {
        let mut w = world();
        floor(&mut w);
        chain_rig(&mut w, "meshes/s.nif");
        w.add_actor_ragdoll(3, "meshes/s.nif", Mat4::IDENTITY, &|_| None, Vec3::ZERO);
        steps(&mut w, 900);
        assert!(w.ragdoll_asleep(3));
        let v = Vec3::new(100.0, 0.0, 0.0);
        w.strike_ragdoll(3, v, Vec3::new(0.0, 0.0, 500.0));
        assert!(!w.ragdoll_asleep(3));

        let at = Mat4::from_translation(Vec3::new(200.0, 0.0, 150.0));
        assert!(w.add_head(5, at, Vec3::ZERO));
        w.strike_ragdoll(head_key(5), v, Vec3::new(0.0, 0.0, 150.0));
        let head = w.ragdolls[&head_key(5)].bodies[0].1;
        let got = game_point(w.physics.bodies[head].linvel());
        assert!((got - v).length() < 0.5, "{got}");

        // A finite place too far to be near any body: the whole body.
        w.strike_ragdoll(head_key(5), v, Vec3::splat(f32::MAX));
        let got = game_point(w.physics.bodies[head].linvel());
        assert!((got - 2.0 * v).length() < 1.0, "{got}");

        w.strike_ragdoll(9, v, Vec3::ZERO);
        w.restore_ragdolls(Vec::new());
        assert!(w.pending_pushes.is_empty());
    }

    #[test]
    fn a_load_ends_the_falls_under_way() {
        let mut w = world();
        floor(&mut w);
        let at = Mat4::from_translation(Vec3::new(0.0, 0.0, 1000.0));
        w.add_ragdoll(7, &chain(), at, &|_| None, Vec3::ZERO);
        w.push_ragdoll(7, Vec3::new(0.0, 30.0, 0.0));
        steps(&mut w, 30);
        w.restore_ragdolls(Vec::new());
        steps(&mut w, 900);
        assert_eq!(w.take_ragdoll_falls(), []);
    }

    /// The angular damping and principal inertia (Havok units) of each of
    /// `key`'s bodies.
    fn turning(w: &CollisionWorld, key: u64) -> Vec<(f32, Vec3)> {
        w.ragdolls[&key]
            .bodies
            .iter()
            .map(|&(_, h)| {
                let b = &w.physics.bodies[h];
                let c = &w.physics.colliders[b.colliders()[0]];
                let i = c.mass_properties().principal_inertia();
                (b.angular_damping(), Vec3::new(i.x, i.y, i.z))
            })
            .collect()
    }

    /// A small actor's tensors are tiny, and no less exact for it.
    #[test]
    fn a_tiny_tensor_keeps_its_moments_and_axes() {
        for size in [1.0f32, 1e-3, 1e-5, 1e-7] {
            for k in 0..40 {
                let k = k as f32;
                let turn = Mat3::from_euler(glam::EulerRot::XYZ, k * 0.7, k * 0.31, k * 1.3);
                let moments = Vec3::new(3.0, 2.9, 1.0) * size;
                let tensor = turn * Mat3::from_diagonal(moments) * turn.transpose();
                let mass = MassProperties::new(Vector::ZERO, 1.0, Vector::splat(size));
                let got = authored_inertia(mass, Some(tensor));
                let frame = Mat3::from_quat(quat_of(&got.principal_inertia_local_frame));
                let m = got.principal_inertia();
                let back =
                    frame * Mat3::from_diagonal(Vec3::new(m.x, m.y, m.z)) * frame.transpose();
                let off = (back - tensor)
                    .to_cols_array()
                    .into_iter()
                    .fold(0.0f32, |a, b| a.max(b.abs()));
                assert!(off < 1e-3 * size, "{size} {k}: off by {off}");
            }
        }
    }

    /// A limb turns by what its skeleton says, not by the capsule's shape
    /// nor with a damping of our own.
    #[test]
    fn a_body_turns_with_its_skeletons_inertia_and_damping() {
        let authored = Vec3::new(0.3, 0.2, 0.1);
        let made = |inertia: Option<Vec3>, damping: f32, scale: f32| {
            let mut model = chain();
            for p in &mut model.parts {
                p.inertia = inertia.map(glam::Mat3::from_diagonal);
                p.body.angular_damping = damping;
                p.body.linear_damping = damping;
            }
            let mut w = world();
            let xf = Mat4::from_scale(Vec3::splat(scale));
            assert_eq!(w.add_ragdoll(7, &model, xf, &|_| None, Vec3::ZERO), 3);
            for &(_, h) in &w.ragdolls[&7].bodies {
                let b = &w.physics.bodies[h];
                assert_eq!(b.linear_damping(), b.angular_damping());
            }
            turning(&w, 7)
        };
        let sorted = |v: Vec3| {
            let mut a = v.to_array();
            a.sort_by(f32::total_cmp);
            Vec3::from_array(a)
        };
        let of_shape = made(None, 0.05, 1.0)[0].1;
        for (damping, i) in made(Some(authored), 0.05, 1.0) {
            assert_eq!(damping, 0.05);
            assert!(sorted(i).distance(sorted(authored)) < 1e-4, "{i}");
        }
        // Twice as large: the same mass twice as far from the centre.
        let big = sorted(made(Some(authored), 0.05, 2.0)[0].1);
        assert!(big.distance(sorted(authored) * 4.0) < 1e-3, "{big}");
        // What no body can turn by is left to the shape, and a damping
        // that would feed a spin is none.
        for bad in [
            Vec3::ZERO,
            Vec3::splat(-1.0),
            Vec3::splat(f32::NAN),
            Vec3::splat(f32::INFINITY),
            Vec3::splat(1.0e-30),
            Vec3::new(1.0, 1.0, 0.0),
        ] {
            let (damping, i) = made(Some(bad), -3.0, 1.0)[0];
            assert_eq!(damping, 0.0);
            assert!(i.distance(of_shape) < 1e-5, "{bad}: {i}");
        }
        for bad in [f32::NAN, f32::NEG_INFINITY] {
            assert_eq!(made(None, bad, 1.0)[0].0, 0.0);
        }
    }

    #[test]
    fn capsules_come_from_the_skeleton_bound() {
        let human = (Vec3::new(0.0, 0.0, 64.0), Vec3::new(22.0, 14.0, 64.0));
        assert_eq!(capsule_of_bound(human.0, human.1, 1.0), Some((22.0, 128.0)));
        // A tall Nord (height 1.03) and a scaled-down child.
        let (r, h) = capsule_of_bound(human.0, human.1, 1.03).unwrap();
        assert!((r - 22.66).abs() < 1e-3 && (h - 131.84).abs() < 1e-3);
        // A low, wide creature: never shorter than its width.
        assert_eq!(
            capsule_of_bound(Vec3::new(0.0, 0.0, 10.0), Vec3::new(30.0, 40.0, 10.0), 1.0),
            Some((30.0, 60.0))
        );
        assert_eq!(capsule_of_bound(Vec3::ZERO, Vec3::ZERO, 1.0), None);
        assert_eq!(capsule_of_bound(human.0, human.1, f32::NAN), None);
        let mut w = world();
        chain_rig(&mut w, "meshes/s.nif");
        assert_eq!(w.skeleton_capsule("meshes/s.nif", 1.0), Some((22.0, 128.0)));
        assert_eq!(w.skeleton_capsule("meshes/none.nif", 1.0), None);
    }

    #[test]
    fn a_living_actor_is_met_on_its_capsule_or_its_posed_bodies() {
        let mut w = world();
        chain_rig(&mut w, "meshes/s.nif");
        let feet = Vec3::new(100.0, 0.0, 0.0);
        let level = |z: f32| Vec3::new(0.0, 0.0, z);
        let ray = |w: &CollisionWorld, z: f32| w.actor_ray(7, level(z), Vec3::X, 180.0, None);
        assert_eq!(ray(&w, 100.0), None, "no one there");
        w.set_actor(7, feet, 22.0, 128.0);
        w.set_actor_skeleton(7, "meshes/s.nif");
        // A new size keeps the skeleton.
        w.set_actor(7, feet, 22.0, 126.0);
        let t = ray(&w, 100.0).unwrap().unwrap();
        assert!((t - 78.0).abs() < 0.5, "the capsule: {t}");
        assert_eq!(ray(&w, 200.0), Some(None), "over it");
        assert_eq!(w.actor_near(7, level(60.0), Vec3::X, 180.0), Some(true));
        assert_eq!(
            w.actor_near(7, level(60.0), -Vec3::X * 40.0, 180.0),
            Some(true)
        );
        let far = Vec3::new(-5000.0, 0.0, 60.0);
        assert_eq!(w.actor_near(7, far, Vec3::X, 180.0), Some(false));
        // Posed 40 units lower than it rests, at the capsule's place (the
        // fixture's nodes are blocks 10 to 12, named by the rig).
        let names = w.skeletons["meshes/s.nif"].names.clone();
        let rest = w.skeletons["meshes/s.nif"].rest.clone();
        let low = |name: &str| {
            let node = names.iter().find(|(_, n)| *n == name)?.0;
            Some(Mat4::from_translation(feet - Vec3::Z * 40.0) * rest[node])
        };
        let posed = |z: f32| w.actor_ray(7, level(z), Vec3::X, 180.0, Some(&low));
        assert!(posed(50.0).unwrap().is_some(), "on the lowered spine");
        assert_eq!(posed(120.0), Some(None), "where its head stood");
        // A pose naming none of its bones says nothing: the capsule.
        let unknown = w.actor_ray(7, level(100.0), Vec3::X, 180.0, Some(&|_| None));
        assert!(unknown.unwrap().is_some());
        // Dead: the ragdoll's ray answers instead.
        w.add_actor_ragdoll(
            7,
            "meshes/s.nif",
            Mat4::from_translation(feet),
            &|_| None,
            Vec3::ZERO,
        );
        assert_eq!(ray(&w, 100.0), None);
        w.remove_ragdoll(7);
        w.remove_actor(7);
        assert_eq!(ray(&w, 100.0), None);
    }

    /// A placed pose: the root at the reference turned onto its back,
    /// each other body from its parent's frame.
    #[test]
    fn a_placed_pose_chains_each_body_from_its_parent() {
        let model = chain();
        let at = Mat4::from_translation(Vec3::new(100.0, 0.0, 10.0));
        let back = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        let up = |z: f32| PlacedBone {
            position: Vec3::new(0.0, 0.0, z),
            rotation: Quat::IDENTITY,
        };
        let placed = [
            PlacedBone {
                position: Vec3::ZERO,
                rotation: back,
            },
            up(30.0),
            up(30.0),
        ];
        let pose = placed_pose(&model, at, &placed);
        let p = |n| pose[&n].w_axis.truncate();
        assert!(p(10).distance(Vec3::new(100.0, 0.0, 10.0)) < 1e-4);
        // On its back: the spine runs along +Y, level with the root.
        assert!(
            p(11).distance(Vec3::new(100.0, 30.0, 10.0)) < 1e-3,
            "{}",
            p(11)
        );
        assert!(
            p(12).distance(Vec3::new(100.0, 60.0, 10.0)) < 1e-3,
            "{}",
            p(12)
        );
        // A scaled reference scales the offsets.
        let big = at * Mat4::from_scale(Vec3::splat(2.0));
        let pose = placed_pose(&model, big, &placed);
        assert!((pose[&12].w_axis.y - 120.0).abs() < 1e-3);
        // Another skeleton's pose (one body short): nothing placed.
        assert!(placed_pose(&model, at, &placed[..2]).is_empty());
    }

    #[test]
    fn a_placed_corpse_starts_lying_and_stays_down() {
        let mut w = world();
        floor(&mut w);
        let model = chain();
        let back = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        let placed = [
            PlacedBone {
                position: Vec3::ZERO,
                rotation: back,
            },
            PlacedBone {
                position: Vec3::new(0.0, 0.0, 30.0),
                rotation: Quat::IDENTITY,
            },
            PlacedBone {
                position: Vec3::new(0.0, 0.0, 30.0),
                rotation: Quat::IDENTITY,
            },
        ];
        // The chain's rest pose stands from 60 up; the placed pose lies
        // at 10.
        let at = Mat4::from_translation(Vec3::new(0.0, 0.0, 10.0));
        let pose = placed_pose(&model, at, &placed);
        let n = w.add_ragdoll(
            5,
            &model,
            at,
            &|node| {
                let rest = Mat4::from_translation(Vec3::new(0.0, 0.0, 30.0 * (node - 8) as f32));
                Some(at.inverse() * *pose.get(&node)? * rest.inverse())
            },
            Vec3::ZERO,
        );
        assert_eq!(n, 3);
        let head = |w: &CollisionWorld| {
            let bones = w.ragdoll(5).expect("ragdoll");
            let b = bones.iter().find(|b| b.node == 12).expect("head");
            b.transform.transform_point3(Vec3::new(0.0, 0.0, 120.0))
        };
        assert!(head(&w).z < 20.0, "starts lying: {}", head(&w));
        steps(&mut w, 300);
        assert!(head(&w).z < 25.0, "stays down: {}", head(&w));
    }

    #[test]
    fn a_ragdoll_starts_where_its_bones_are() {
        let mut w = world();
        let model = chain();
        let lift = Mat4::from_translation(Vec3::new(0.0, 0.0, 500.0));
        let up = Mat4::from_translation(Vec3::new(0.0, 0.0, 10.0));
        w.add_ragdoll(3, &model, lift, &|n| (n == 12).then_some(up), Vec3::ZERO);
        let bones = w.ragdoll(3).expect("ragdoll");
        let z = |n| {
            bones
                .iter()
                .find(|b| b.node == n)
                .expect("bone")
                .transform
                .w_axis
                .z
        };
        assert!((z(10) - 500.0).abs() < 1e-3);
        assert!((z(12) - 510.0).abs() < 1e-3);
    }

    /// The chain as a skeleton read from `path`: pelvis, spine, head.
    fn chain_rig(w: &mut CollisionWorld, path: &str) {
        let at = |z: f32| Mat4::from_translation(Vec3::new(0.0, 0.0, z));
        let names = [(10, "pelvis"), (11, "spine"), (12, "head")];
        w.skeletons.insert(
            path.to_owned(),
            Arc::new(SkeletonRig {
                model: chain(),
                names: names.iter().map(|&(n, s)| (n, s.to_owned())).collect(),
                rest: [(10, at(60.0)), (11, at(90.0)), (12, at(120.0))].into(),
                hull: None,
                bound: Some((Vec3::new(0.0, 0.0, 64.0), Vec3::new(22.0, 14.0, 64.0))),
                pickable: OnceLock::new(),
            }),
        );
    }

    /// An actor's ragdoll starts in the pose it died in, pushed by the
    /// blow that landed before it was made; its bones come back by name.
    #[test]
    fn an_actor_ragdoll_starts_from_its_death_pose_with_the_blow() {
        let mut w = world();
        chain_rig(&mut w, "meshes/s.nif");
        let xf = Mat4::from_translation(Vec3::new(100.0, 0.0, 500.0));
        // Died bent: the head 20 units ahead of where it stands at rest.
        let pose = |name: &str| {
            (name == "head").then(|| Mat4::from_translation(Vec3::new(100.0, 20.0, 620.0)))
        };
        w.push_ragdoll(4, Vec3::new(300.0, 0.0, 0.0));
        assert_eq!(
            w.add_actor_ragdoll(4, "meshes/s.nif", xf, &pose, Vec3::ZERO),
            3
        );
        let (names, bones) = w.ragdoll_bones(4).expect("bones");
        assert_eq!(&names[..], ["pelvis", "spine", "head"]);
        let head = bones[2].w_axis.truncate();
        assert!(
            head.distance(Vec3::new(100.0, 20.0, 620.0)) < 1e-3,
            "{head}"
        );
        let pelvis = bones[0].w_axis.truncate();
        assert!(
            pelvis.distance(Vec3::new(100.0, 0.0, 560.0)) < 1e-3,
            "{pelvis}"
        );
        // The same name list every time.
        assert!(Arc::ptr_eq(&names, &w.ragdoll_bones(4).unwrap().0));
        steps(&mut w, 10);
        let (_, moved) = w.ragdoll_bones(4).unwrap();
        assert!(
            moved[0].w_axis.x > 110.0,
            "thrown along the blow: {}",
            moved[0].w_axis
        );
        // A push on a ragdoll that is there moves it at once.
        w.push_ragdoll(4, Vec3::new(0.0, 500.0, 0.0));
        steps(&mut w, 10);
        assert!(w.ragdoll_bones(4).unwrap().1[0].w_axis.y > 20.0);
    }

    /// The crosshair finds a corpse where its ragdoll lies, and a
    /// severed head is a ball of its own.
    #[test]
    fn a_ragdoll_is_picked_where_it_lies_and_a_head_falls_alone() {
        let mut w = world();
        floor(&mut w);
        w.add_ragdoll(
            5,
            &chain(),
            Mat4::from_translation(Vec3::new(0.0, 0.0, 10.0)),
            &|_| None,
            Vec3::ZERO,
        );
        let down = Vec3::new(0.0, 0.0, -1.0);
        let hit = w.ray_hit(5, Vec3::new(0.0, 0.0, 300.0), down, 500.0);
        assert!(
            matches!(hit, Some(Some(t)) if t > 100.0 && t < 250.0),
            "{hit:?}"
        );
        assert_eq!(
            w.ray_hit(5, Vec3::new(500.0, 0.0, 300.0), down, 500.0),
            Some(None)
        );
        let at = Mat4::from_translation(Vec3::new(200.0, 0.0, 150.0));
        assert!(w.add_head(5, at, Vec3::new(50.0, 0.0, 0.0)));
        assert!(
            (w.head(5).unwrap().w_axis.truncate() - Vec3::new(200.0, 0.0, 150.0)).length() < 1e-3
        );
        steps(&mut w, 600);
        let h = w.head(5).unwrap().w_axis.truncate();
        assert!(h.z > 0.0 && h.z < 20.0 && h.x > 200.0, "on the floor: {h}");
        w.remove_ragdoll(head_key(5));
        assert!(w.head(5).is_none());
        assert!(w.ragdoll(5).is_some(), "the body stays");
    }

    /// Nothing hostile in a blow reaches the bodies.
    #[test]
    fn a_blow_from_nowhere_or_of_nothing_breaks_nothing() {
        let mut w = world();
        chain_rig(&mut w, "meshes/s.nif");
        let v = Vec3::new(100.0, 0.0, 0.0);
        w.add_actor_ragdoll(3, "meshes/s.nif", Mat4::IDENTITY, &|_| None, Vec3::ZERO);
        for place in [
            Vec3::NAN,
            Vec3::INFINITY,
            Vec3::splat(1e30),
            Vec3::splat(f32::MAX),
            Vec3::ZERO,
        ] {
            w.strike_ragdoll(3, v, place);
            w.strike_ragdoll(3, Vec3::NAN, place);
        }
        steps(&mut w, 5);
        let places = w.ragdoll_places(3).unwrap();
        assert!(places.iter().all(|p| p.is_finite()), "{places:?}");
    }

    /// A push for a ragdoll that never comes is dropped after a while,
    /// and does not hit a corpse made later.
    #[test]
    fn a_push_without_its_ragdoll_is_dropped() {
        let mut w = world();
        chain_rig(&mut w, "meshes/s.nif");
        w.push_ragdoll(9, Vec3::new(900.0, 0.0, 0.0));
        assert_eq!(w.pending_pushes.len(), 1);
        steps(&mut w, PENDING_PUSH_STEPS as usize + 2);
        assert!(w.pending_pushes.is_empty());
        let xf = Mat4::from_translation(Vec3::new(0.0, 0.0, 500.0));
        w.add_actor_ragdoll(9, "meshes/s.nif", xf, &|_| None, Vec3::ZERO);
        steps(&mut w, 10);
        let (_, bones) = w.ragdoll_bones(9).unwrap();
        assert!(bones[0].w_axis.x.abs() < 1.0, "{}", bones[0].w_axis);
    }

    /// An actor's ragdoll made again while it falls (the corpse drawn
    /// again, beheaded) keeps moving as it was.
    #[test]
    fn a_ragdoll_made_again_keeps_its_velocity() {
        let mut w = world();
        chain_rig(&mut w, "meshes/s.nif");
        let xf = Mat4::from_translation(Vec3::new(0.0, 0.0, 500.0));
        w.push_ragdoll(4, Vec3::new(300.0, 0.0, 0.0));
        w.add_actor_ragdoll(4, "meshes/s.nif", xf, &|_| None, Vec3::ZERO);
        steps(&mut w, 2);
        w.add_actor_ragdoll(4, "meshes/s.nif", xf, &|_| None, Vec3::ZERO);
        steps(&mut w, 10);
        let (_, bones) = w.ragdoll_bones(4).unwrap();
        assert!(bones[0].w_axis.x > 30.0, "{}", bones[0].w_axis);
    }
}

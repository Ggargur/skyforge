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
//! capsules.
//!
//! A body starts where its bone is (a transform relative to the rest
//! pose, [`CollisionWorld::add_ragdoll`]), with the velocity given, and
//! falls. [`CollisionWorld::ragdoll`] hands back each body's transform:
//! the model-to-world map that puts its bone where the body is.

use std::collections::HashMap;
use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};
use rapier3d::math::{Pose, Rotation};
use rapier3d::prelude::{ActiveHooks, ImpulseJointHandle, RigidBodyBuilder, RigidBodyHandle};

use super::{CollisionWorld, body_mass, draw_id, game_point, havok_point, joint, quat_of, solid};
use crate::build::{Role, model_shapes};
use crate::collision::{Frame, Joint, JointKind, ModelCollision, Motion, Part, Piece};
use crate::units::HAVOK_SCALE;

/// The bodies of one ragdoll.
#[derive(Debug)]
pub(super) struct Ragdoll {
    /// Each body and the skeleton node (block index) it moves.
    pub(super) bodies: Vec<(u32, RigidBodyHandle)>,
    joints: Vec<ImpulseJointHandle>,
    scale: f32,
    /// The skeleton it was made of, when made by path.
    rig: Option<Arc<SkeletonRig>>,
}

/// A skeleton's ragdoll, read once: its collision (or a capsule chain
/// where it has none), and each node's lowercase name and rest transform
/// (node to model root, game units).
#[derive(Debug, Default)]
pub(super) struct SkeletonRig {
    model: ModelCollision,
    names: HashMap<u32, String>,
    rest: HashMap<u32, Mat4>,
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
        SkeletonRig { model, names, rest }
    }
}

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
        let (scale, _, _) = xf.to_scale_rotation_translation();
        let scale = scale.x.abs();
        if !(xf.is_finite() && scale.is_finite() && scale > 1e-6) {
            return 0;
        }
        let shapes = model_shapes(model, scale, |p: &Part| {
            if p.motion == Motion::Dynamic && !p.phantom && !p.no_collision {
                Role::Dynamic
            } else {
                Role::Skip
            }
        });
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
                .linear_damping(b.params.linear_damping.max(0.1))
                .angular_damping(b.params.angular_damping.max(0.5))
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
                },
            );
            // A save's pose for it: it lies as it fell.
            if let Some(s) = self.take_restored_ragdoll(key) {
                self.pose_ragdoll(&s);
            }
        }
        n
    }

    /// Makes the ragdoll of an actor drawn at `xf` with the skeleton
    /// `path` (read through the world's model source once per path):
    /// it starts at the skeleton's rest pose. Returns how many bodies it
    /// has (0 when the skeleton cannot be read).
    pub fn add_actor_ragdoll(&mut self, key: u64, path: &str, xf: Mat4, velocity: Vec3) -> usize {
        let rig = match self.skeletons.get(path) {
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
        };
        let n = self.add_ragdoll(key, &rig.model, xf, &|_| None, velocity);
        if let Some(r) = self.ragdolls.get_mut(&key) {
            r.rig = Some(rig);
        }
        n
    }

    /// The world transforms (game units) of the bones `key`'s ragdoll
    /// moves, by lowercase name; the rest follow their parents. Only for
    /// one made by [`CollisionWorld::add_actor_ragdoll`].
    pub fn ragdoll_bones(&self, key: u64) -> Option<HashMap<String, Mat4>> {
        let rig = self.ragdolls.get(&key)?.rig.clone()?;
        Some(
            self.ragdoll(key)?
                .into_iter()
                .filter_map(|b| {
                    let name = rig.names.get(&b.node)?;
                    let rest = rig.rest.get(&b.node)?;
                    Some((name.clone(), b.transform * *rest))
                })
                .collect(),
        )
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
        parts,
        joints,
        skinned: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::tests::{floor, steps, world};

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
}

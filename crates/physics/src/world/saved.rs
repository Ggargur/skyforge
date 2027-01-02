//! What a save keeps of the simulation: the placed bodies that became
//! dynamic (moved clutter, the parts of a jointed instance) and the
//! ragdolls, each body's pose, velocity and whether it sleeps.
//!
//! [`CollisionWorld::body_states`] and [`CollisionWorld::ragdoll_states`]
//! read them; [`CollisionWorld::restore_bodies`] and
//! [`CollisionWorld::restore_ragdolls`] give them back. A body whose
//! instance is in the world takes its state at once; the others when
//! their instance is inserted (its shapes are built on workers) or the
//! ragdoll made ([`CollisionWorld::add_ragdoll`]): a clutter item in
//! flight goes on flying, one at rest stays asleep where it lay, and a
//! corpse keeps the pose it fell in instead of falling again from its
//! rest pose. Anonymous instances ([`super::ANONYMOUS`]) are no
//! reference and are not kept.

use glam::{Quat, Vec3};
use rapier3d::math::{Pose, Rotation, Vector};
use rapier3d::prelude::RigidBodyType;

use super::ragdoll::{HEAD_BIT, HEAD_NODE, MAX_PENDING_PUSHES, head_key};
use super::{ANONYMOUS, CollisionWorld, draw_id, game_point, havok_point, quat_of};

/// States kept at most for instances and ragdolls not in the world yet.
pub const MAX_RESTORED: usize = 1 << 14;

/// Steps a state is kept after it was applied: an instance taken out and
/// put in again meanwhile (the game moves a reference it first showed at
/// its record's place) takes it again.
pub const RESTORE_GRACE_STEPS: u64 = 120;

/// A saved state and the step it was applied at (None: not yet).
#[derive(Debug, Clone)]
pub(super) struct Restored<T> {
    pub(super) state: T,
    pub(super) applied: Option<u64>,
}

impl<T> Restored<T> {
    fn new(state: T) -> Self {
        Restored {
            state,
            applied: None,
        }
    }
}

/// A simulated body's state ([`CollisionWorld::body_states`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BodyState {
    /// The instance's key (the reference).
    pub key: u64,
    /// Which body of the instance (0 unless jointed).
    pub part: u32,
    /// Game units.
    pub position: Vec3,
    pub rotation: Quat,
    /// Game units a second.
    pub velocity: Vec3,
    /// Radians a second.
    pub spin: Vec3,
    pub asleep: bool,
}

/// One body of a ragdoll ([`RagdollState`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RagdollBodyState {
    /// The skeleton node (block index) it moves.
    pub node: u32,
    /// Game units.
    pub position: Vec3,
    pub rotation: Quat,
    /// Game units a second.
    pub velocity: Vec3,
    /// Radians a second.
    pub spin: Vec3,
}

/// A ragdoll's state ([`CollisionWorld::ragdoll_states`]).
#[derive(Debug, Clone, PartialEq)]
pub struct RagdollState {
    /// The actor's key.
    pub key: u64,
    pub bodies: Vec<RagdollBodyState>,
    pub asleep: bool,
}

fn finite(v: Vec3) -> bool {
    v.is_finite()
}

fn pose_of(position: Vec3, rotation: Quat) -> Option<Pose> {
    if !(finite(position) && rotation.is_finite() && rotation.length_squared() > 1e-6) {
        return None;
    }
    let r = rotation.normalize();
    Some(Pose::from_parts(
        havok_point(position),
        Rotation::from_xyzw(r.x, r.y, r.z, r.w).normalize(),
    ))
}

fn velocity(v: Vec3) -> Vector {
    if finite(v) {
        havok_point(v)
    } else {
        Vector::ZERO
    }
}

fn spin(v: Vec3) -> Vector {
    if finite(v) {
        Vector::new(v.x, v.y, v.z)
    } else {
        Vector::ZERO
    }
}

impl CollisionWorld {
    /// Every placed body that is dynamic (something moved it), in key and
    /// part order. See the module docs.
    pub fn body_states(&self) -> Vec<BodyState> {
        let mut out: Vec<BodyState> = self
            .bodies
            .iter()
            .filter(|(_, d)| d.key & ANONYMOUS == 0)
            .filter_map(|(&id, d)| {
                let b = self.physics.bodies.get(d.handle)?;
                if !b.is_dynamic() {
                    return None;
                }
                let p = b.position();
                let w = b.angvel();
                Some(BodyState {
                    key: d.key,
                    part: super::part_of(id) as u32,
                    position: game_point(p.translation),
                    rotation: quat_of(&p.rotation),
                    velocity: game_point(b.linvel()),
                    spin: Vec3::new(w.x, w.y, w.z),
                    asleep: b.is_sleeping(),
                })
            })
            .collect();
        // Not yet in the world: kept for a save made before they come.
        out.extend(
            self.restored_bodies
                .values()
                .filter(|r| r.applied.is_none())
                .flat_map(|r| r.state.iter().copied()),
        );
        out.sort_by_key(|s| (s.key, s.part));
        out.dedup_by_key(|s| (s.key, s.part));
        out
    }

    /// Gives bodies the state a save had (see the module docs). Replaces
    /// the states given before that were not applied yet.
    pub fn restore_bodies(&mut self, states: Vec<BodyState>) {
        self.restored_bodies.clear();
        for s in states {
            if s.key & ANONYMOUS != 0 || s.part > 0x7e {
                continue;
            }
            if self.restored_bodies.len() >= MAX_RESTORED
                && !self.restored_bodies.contains_key(&s.key)
            {
                break;
            }
            self.restored_bodies
                .entry(s.key)
                .or_insert_with(|| Restored::new(Vec::new()))
                .state
                .push(s);
        }
        let keys: Vec<u64> = self.restored_bodies.keys().copied().collect();
        for key in keys {
            self.apply_restored_bodies(key);
        }
    }

    /// The states waiting for instance `key`, applied when its bodies are
    /// in the world: made dynamic, put where they were, moving as they
    /// were, asleep if they were.
    pub(super) fn apply_restored_bodies(&mut self, key: u64) {
        let inserted = self
            .by_key
            .get(&key)
            .and_then(|&i| self.entries.get(i))
            .is_some_and(|e| e.state != super::EntryState::Waiting);
        if !inserted {
            return;
        }
        let steps = self.steps;
        let Some(states) = self.restored_bodies.get_mut(&key).map(|r| {
            r.applied = Some(steps);
            r.state.clone()
        }) else {
            return;
        };
        let Some(first) = self.bodies.get(&key).map(|d| d.handle) else {
            return;
        };
        self.activate_handle(first);
        for s in states {
            let id = draw_id(key, u64::from(s.part));
            let Some(pose) = pose_of(s.position, s.rotation) else {
                continue;
            };
            let Some(d) = self.bodies.get_mut(&id) else {
                continue;
            };
            d.prev = pose;
            d.curr = pose;
            d.anchor = pose;
            d.slow_steps = 0;
            d.still_steps = 0;
            d.place = pose.translation;
            d.place_steps = 0;
            if let Some(b) = self.physics.bodies.get_mut(d.handle) {
                if b.body_type() != RigidBodyType::Dynamic {
                    b.set_body_type(RigidBodyType::Dynamic, true);
                }
                b.set_position(pose, true);
                b.set_linvel(velocity(s.velocity), true);
                b.set_angvel(spin(s.spin), true);
                if s.asleep {
                    b.sleep();
                } else {
                    b.wake_up(true);
                }
            }
            self.dirty.insert(id);
        }
    }

    /// Every ragdoll's bodies, by key. See the module docs. A severed
    /// head is a body of its actor's ([`HEAD_NODE`]); one whose actor
    /// has no ragdoll is not kept.
    pub fn ragdoll_states(&self) -> Vec<RagdollState> {
        let mut out: Vec<RagdollState> = self
            .ragdolls
            .iter()
            .filter(|(k, _)| *k & (ANONYMOUS | HEAD_BIT) == 0)
            .map(|(&key, r)| RagdollState {
                key,
                bodies: r
                    .bodies
                    .iter()
                    .filter_map(|&(node, h)| {
                        let b = self.physics.bodies.get(h)?;
                        let p = b.position();
                        let w = b.angvel();
                        Some(RagdollBodyState {
                            node,
                            position: game_point(p.translation),
                            rotation: quat_of(&p.rotation),
                            velocity: game_point(b.linvel()),
                            spin: Vec3::new(w.x, w.y, w.z),
                        })
                    })
                    .collect(),
                asleep: self.ragdoll_asleep(key),
            })
            .collect();
        out.extend(
            self.restored_ragdolls
                .iter()
                .filter(|(k, r)| *k & HEAD_BIT == 0 && r.applied.is_none())
                .map(|(_, r)| r.state.clone()),
        );
        out.sort_by_key(|r| r.key);
        out.dedup_by_key(|r| r.key);
        for s in &mut out {
            if s.bodies.iter().any(|b| b.node == HEAD_NODE) {
                continue;
            }
            let head = match self.ragdolls.get(&head_key(s.key)) {
                Some(r) => r.bodies.first().and_then(|&(_, h)| {
                    let b = self.physics.bodies.get(h)?;
                    let p = b.position();
                    let w = b.angvel();
                    Some(RagdollBodyState {
                        node: HEAD_NODE,
                        position: game_point(p.translation),
                        rotation: quat_of(&p.rotation),
                        velocity: game_point(b.linvel()),
                        spin: Vec3::new(w.x, w.y, w.z),
                    })
                }),
                // Waiting for its actor's ragdoll.
                None => self
                    .restored_ragdolls
                    .get(&head_key(s.key))
                    .filter(|r| r.applied.is_none())
                    .and_then(|r| r.state.bodies.first())
                    .map(|b| RagdollBodyState {
                        node: HEAD_NODE,
                        ..*b
                    }),
            };
            s.bodies.extend(head);
        }
        out
    }

    /// Gives ragdolls the poses a save had: one there now is posed at
    /// once, the others when they are made. Replaces those given before
    /// that were not applied yet. A severed head of the game left behind
    /// that the save does not have (saved before the beheading) goes
    /// ([`CollisionWorld::take_dropped_heads`]); one it has stays, posed
    /// as saved, and its actor is drawn beheaded again
    /// ([`CollisionWorld::take_restored_heads`]).
    pub fn restore_ragdolls(&mut self, states: Vec<RagdollState>) {
        self.restored_ragdolls.clear();
        self.reposed = true;
        // No blow still waiting, and no fall under way, goes over into
        // the loaded game.
        self.pending_pushes.clear();
        self.ragdoll_falls.clear();
        for r in self.ragdolls.values_mut() {
            r.tumble = None;
        }
        // What the game left behind was to be told of belongs to it.
        self.restored_heads.clear();
        self.dropped_heads.clear();
        for mut s in states.into_iter().take(MAX_RESTORED) {
            if s.key & (ANONYMOUS | HEAD_BIT) != 0 {
                continue;
            }
            // Its severed head: a ragdoll of its own, made with it.
            if let Some(i) = s.bodies.iter().position(|b| b.node == HEAD_NODE) {
                let head = RagdollBodyState {
                    node: 0,
                    ..s.bodies.remove(i)
                };
                s.bodies.retain(|b| b.node != HEAD_NODE);
                let key = head_key(s.key);
                self.restored_ragdolls.insert(
                    key,
                    Restored::new(RagdollState {
                        key,
                        bodies: vec![head],
                        asleep: s.asleep,
                    }),
                );
            }
            self.restored_ragdolls.insert(s.key, Restored::new(s));
        }
        let mut heads: Vec<u64> = self
            .ragdolls
            .keys()
            .filter(|k| *k & HEAD_BIT != 0)
            .copied()
            .collect();
        heads.sort_unstable();
        for head in heads {
            let owner = head_key(head);
            let kept = self.restored_ragdolls.contains_key(&head);
            if !kept {
                self.remove_ragdoll(head);
            }
            let told = if kept {
                &mut self.restored_heads
            } else {
                &mut self.dropped_heads
            };
            if told.len() < MAX_PENDING_PUSHES {
                told.push(owner);
            }
        }
        let keys: Vec<u64> = self
            .restored_ragdolls
            .keys()
            .filter(|k| self.ragdolls.contains_key(k))
            .copied()
            .collect();
        for key in keys {
            if let Some(s) = self.take_restored_ragdoll(key) {
                self.pose_ragdoll(&s);
            }
            if key & HEAD_BIT == 0 {
                self.restore_head(key);
            }
        }
    }

    /// Whether a load posed the ragdolls anew since the last call: what
    /// was last seen of one at rest is no longer where it lies.
    pub fn take_reposed(&mut self) -> bool {
        std::mem::take(&mut self.reposed)
    }

    /// The saved state for the ragdoll `key` about to be made, if any
    /// (marked applied: it is dropped [`RESTORE_GRACE_STEPS`] later).
    pub(super) fn take_restored_ragdoll(&mut self, key: u64) -> Option<RagdollState> {
        let steps = self.steps;
        self.restored_ragdolls.get_mut(&key).map(|r| {
            r.applied = Some(steps);
            r.state.clone()
        })
    }

    /// Drops the states applied more than [`RESTORE_GRACE_STEPS`] ago.
    pub(super) fn expire_restored(&mut self) {
        if self.restored_bodies.is_empty() && self.restored_ragdolls.is_empty() {
            return;
        }
        let now = self.steps;
        let live = |a: Option<u64>| a.is_none_or(|a| now <= a + RESTORE_GRACE_STEPS);
        self.restored_bodies.retain(|_, r| live(r.applied));
        self.restored_ragdolls.retain(|_, r| live(r.applied));
    }

    /// Puts the bodies of the ragdoll `s.key` where `s` has them.
    pub(super) fn pose_ragdoll(&mut self, s: &RagdollState) {
        let Some(r) = self.ragdolls.get(&s.key) else {
            return;
        };
        for &(node, h) in &r.bodies {
            let Some(saved) = s.bodies.iter().find(|b| b.node == node) else {
                continue;
            };
            let Some(pose) = pose_of(saved.position, saved.rotation) else {
                continue;
            };
            if let Some(b) = self.physics.bodies.get_mut(h) {
                b.set_position(pose, true);
                b.set_linvel(velocity(saved.velocity), true);
                b.set_angvel(spin(saved.spin), true);
                if s.asleep {
                    b.sleep();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use glam::Mat4;

    use super::*;
    use crate::world::ragdoll::capsule_chain;
    use crate::world::tests::{floor, steps, world};

    fn at(x: f32, y: f32, z: f32) -> Mat4 {
        Mat4::from_translation(Vec3::new(x, y, z))
    }

    /// A kicked drifter (no gravity, no damping) in flight.
    fn flying() -> CollisionWorld {
        let mut w = world();
        w.add_reference(1, "meshes/drifter.nif", at(0.0, 0.0, 500.0));
        w.add_reference(2, "meshes/clutter.nif", at(300.0, 0.0, 500.0));
        assert!(w.settle(Duration::from_secs(5)));
        assert!(w.kick(1, Vec3::new(70.0, 0.0, 0.0)));
        steps(&mut w, 30);
        w
    }

    #[test]
    fn only_bodies_something_moved_are_kept_with_their_velocity() {
        let w = flying();
        let s = w.body_states();
        assert_eq!(s.len(), 1, "the fixed one is not kept: {s:?}");
        assert_eq!((s[0].key, s[0].part), (1, 0));
        assert!((s[0].velocity.x - 70.0).abs() < 1.0, "{:?}", s[0]);
        assert!((s[0].position.x - 35.0).abs() < 2.0, "{:?}", s[0]);
        assert!(!s[0].asleep);
    }

    #[test]
    fn a_body_restored_before_its_instance_is_in_flies_on_from_there() {
        let saved = flying().body_states();
        let mut w = world();
        w.restore_bodies(saved.clone());
        assert_eq!(w.body_states(), saved, "kept until it comes");
        // The game places the reference where the runtime says it is.
        w.add_reference(1, "meshes/drifter.nif", at(35.0, 0.0, 500.0));
        assert!(w.settle(Duration::from_secs(5)));
        let back = w.body_states();
        assert_eq!(back.len(), 1);
        assert!((back[0].position - saved[0].position).length() < 1e-3);
        assert!((back[0].velocity - saved[0].velocity).length() < 1e-2);
        steps(&mut w, 30);
        let x = w.body_states()[0].position.x;
        assert!((x - (saved[0].position.x + 35.0)).abs() < 2.0, "{x}");
        assert!(
            w.take_promoted().iter().any(|p| p.key == 1),
            "drawn by its body"
        );
    }

    #[test]
    fn an_instance_put_in_again_right_after_takes_its_state_again() {
        let saved = flying().body_states();
        let mut w = world();
        w.restore_bodies(saved.clone());
        // Shown first where its record has it, then moved where the
        // runtime has it: taken out and put in again.
        w.add_reference(1, "meshes/drifter.nif", at(0.0, 0.0, 500.0));
        assert!(w.settle(Duration::from_secs(5)));
        steps(&mut w, 2);
        w.remove_references(&[1]);
        w.add_reference(1, "meshes/drifter.nif", at(35.0, 0.0, 500.0));
        assert!(w.settle(Duration::from_secs(5)));
        let back = w.body_states();
        assert_eq!(back.len(), 1, "moving again");
        assert!((back[0].velocity - saved[0].velocity).length() < 1e-2);
        // Long after, it is the body's own business.
        steps(&mut w, RESTORE_GRACE_STEPS as usize + 2);
        assert!(w.restored_bodies.is_empty());
    }

    #[test]
    fn a_body_restored_while_in_the_world_takes_the_state_at_once() {
        let saved = flying().body_states();
        let mut w = world();
        w.add_reference(1, "meshes/drifter.nif", at(0.0, 0.0, 500.0));
        assert!(w.settle(Duration::from_secs(5)));
        assert!(w.body_states().is_empty());
        w.restore_bodies(saved.clone());
        let back = w.body_states();
        assert!((back[0].position - saved[0].position).length() < 1e-3);
    }

    #[test]
    fn a_sleeping_body_is_restored_asleep_where_it_lay() {
        let mut w = world();
        floor(&mut w);
        w.add_reference(5, "meshes/clutter.nif", at(0.0, 0.0, 100.0));
        assert!(w.settle(Duration::from_secs(5)));
        w.activate(5);
        steps(&mut w, 600);
        let saved = w.body_states();
        assert!(saved[0].asleep, "{saved:?}");
        let mut w2 = world();
        floor(&mut w2);
        w2.restore_bodies(saved.clone());
        w2.add_reference(5, "meshes/clutter.nif", at(0.0, 0.0, saved[0].position.z));
        assert!(w2.settle(Duration::from_secs(5)));
        let back = w2.body_states();
        assert!(back[0].asleep);
        assert!((back[0].position - saved[0].position).length() < 1e-3);
    }

    #[test]
    fn states_that_make_no_sense_are_left_out() {
        let mut w = world();
        w.add_reference(1, "meshes/drifter.nif", at(0.0, 0.0, 500.0));
        assert!(w.settle(Duration::from_secs(5)));
        w.restore_bodies(vec![BodyState {
            key: 1,
            part: 0,
            position: Vec3::NAN,
            rotation: Quat::IDENTITY,
            velocity: Vec3::INFINITY,
            spin: Vec3::ZERO,
            asleep: false,
        }]);
        steps(&mut w, 2);
        for s in w.body_states() {
            assert!(s.position.is_finite() && s.velocity.is_finite());
        }
        w.restore_bodies(vec![BodyState {
            key: ANONYMOUS | 3,
            part: 0,
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            velocity: Vec3::ZERO,
            spin: Vec3::ZERO,
            asleep: false,
        }]);
        assert!(w.restored_bodies.is_empty());
    }

    fn chain() -> crate::ModelCollision {
        capsule_chain(&[
            (10, at(0.0, 0.0, 60.0), None),
            (11, at(0.0, 0.0, 90.0), Some(0)),
            (12, at(0.0, 0.0, 120.0), Some(1)),
        ])
    }

    #[test]
    fn a_corpse_made_again_lies_as_it_fell() {
        let mut w = world();
        floor(&mut w);
        w.add_ragdoll(7, &chain(), Mat4::IDENTITY, &|_| None, Vec3::Y * 50.0);
        steps(&mut w, 600);
        let saved = w.ragdoll_states();
        assert_eq!(saved.len(), 1);
        assert!(saved[0].asleep);
        assert_eq!(saved[0].bodies.len(), 3);
        let mut w2 = world();
        floor(&mut w2);
        w2.restore_ragdolls(saved.clone());
        assert_eq!(w2.ragdoll_states(), saved, "kept until made");
        w2.add_ragdoll(7, &chain(), Mat4::IDENTITY, &|_| None, Vec3::ZERO);
        let back = w2.ragdoll_states();
        for (a, b) in back[0].bodies.iter().zip(&saved[0].bodies) {
            assert_eq!(a.node, b.node);
            assert!((a.position - b.position).length() < 1e-3, "{a:?} {b:?}");
        }
        // Where its bodies are (their transforms turn about the model's
        // origin, far from them).
        let places = w2.ragdoll_places(7).unwrap();
        steps(&mut w2, 60);
        for (a, b) in w2.ragdoll_places(7).unwrap().iter().zip(&places) {
            assert!(a.distance(*b) < 5.0, "it does not fall again: {a} {b}");
        }
    }

    /// A beheaded corpse is saved with its head as one of its bodies
    /// (no key of its own: a save names references only); made again,
    /// the head comes back where it lay, and the game is told.
    #[test]
    fn a_severed_head_is_kept_with_its_corpse() {
        let mut w = world();
        floor(&mut w);
        w.add_ragdoll(7, &chain(), Mat4::IDENTITY, &|_| None, Vec3::ZERO);
        assert!(w.add_head(7, at(80.0, 0.0, 40.0), Vec3::new(30.0, 0.0, 0.0)));
        steps(&mut w, 600);
        let saved = w.ragdoll_states();
        assert_eq!(saved.len(), 1, "one state, the actor's: {saved:?}");
        assert_eq!(saved[0].key, 7);
        let head = *saved[0]
            .bodies
            .iter()
            .find(|b| b.node == HEAD_NODE)
            .expect("the head");
        assert!(head.position.x > 80.0, "{head:?}");
        let mut w2 = world();
        floor(&mut w2);
        w2.restore_ragdolls(saved.clone());
        assert_eq!(w2.ragdoll_states(), saved, "kept until made");
        assert!(w2.head(7).is_none());
        w2.add_ragdoll(7, &chain(), Mat4::IDENTITY, &|_| None, Vec3::ZERO);
        let back = w2.head(7).expect("made with its body");
        assert!((back.w_axis.truncate() - head.position).length() < 1e-3);
        assert_eq!(w2.take_restored_heads(), vec![7]);
        assert!(w2.take_restored_heads().is_empty(), "told once");
        assert_eq!(w2.ragdoll_states().len(), 1);
        // Its body made again soon after: the head is not made twice.
        w2.add_ragdoll(7, &chain(), Mat4::IDENTITY, &|_| None, Vec3::ZERO);
        assert!(w2.take_restored_heads().is_empty());
        assert!(w2.head(7).is_some());
    }

    /// A save from before a beheading: the head severed since goes and
    /// the game is told; one the save has stays and its actor is drawn
    /// beheaded again.
    #[test]
    fn a_load_drops_the_heads_the_save_does_not_have() {
        let mut w = world();
        floor(&mut w);
        w.add_ragdoll(7, &chain(), Mat4::IDENTITY, &|_| None, Vec3::ZERO);
        assert!(w.add_head(7, at(80.0, 0.0, 40.0), Vec3::ZERO));
        steps(&mut w, 30);
        let with_head = w.ragdoll_states();
        // Beheaded after the save: the actor is alive in it.
        assert!(w.add_head(9, at(-80.0, 0.0, 40.0), Vec3::ZERO));
        assert!(w.head(9).is_some());
        w.restore_ragdolls(with_head);
        assert!(w.head(9).is_none(), "the head the save lacks goes");
        assert_eq!(w.take_dropped_heads(), vec![9]);
        assert!(w.take_dropped_heads().is_empty(), "told once");
        assert!(w.head(7).is_some(), "the saved one stays");
        assert_eq!(w.take_restored_heads(), vec![7]);
        // A save with no heads: both go.
        assert!(w.add_head(9, at(-80.0, 0.0, 40.0), Vec3::ZERO));
        w.restore_ragdolls(Vec::new());
        assert!(w.head(7).is_none() && w.head(9).is_none());
        assert_eq!(w.take_dropped_heads(), vec![7, 9]);
        assert!(w.take_restored_heads().is_empty());
    }

    /// Heads a save made again but the game was not told of yet belong
    /// to the game left behind when another save loads.
    #[test]
    fn a_second_load_forgets_the_heads_not_told_yet() {
        let mut w = world();
        floor(&mut w);
        w.add_ragdoll(7, &chain(), Mat4::IDENTITY, &|_| None, Vec3::ZERO);
        assert!(w.add_head(7, at(80.0, 0.0, 40.0), Vec3::ZERO));
        steps(&mut w, 30);
        let saved = w.ragdoll_states();
        let mut w2 = world();
        floor(&mut w2);
        w2.restore_ragdolls(saved);
        w2.add_ragdoll(7, &chain(), Mat4::IDENTITY, &|_| None, Vec3::ZERO);
        w2.remove_ragdoll(head_key(7));
        w2.remove_ragdoll(7);
        // Not taken before the next load, which has no heads.
        w2.restore_ragdolls(Vec::new());
        assert!(w2.take_restored_heads().is_empty());
    }

    /// A corpse with a save's pose lies as it fell, not as it died: the
    /// pose and velocity of the save win over the death pose and a push
    /// waiting for it.
    #[test]
    fn a_saved_pose_wins_over_the_death_pose_and_a_push() {
        let mut w = world();
        floor(&mut w);
        w.add_ragdoll(7, &chain(), Mat4::IDENTITY, &|_| None, Vec3::ZERO);
        steps(&mut w, 600);
        let saved = w.ragdoll_states();
        let mut w2 = world();
        floor(&mut w2);
        w2.restore_ragdolls(saved.clone());
        w2.push_ragdoll(7, Vec3::new(900.0, 0.0, 0.0));
        let bent = Mat4::from_translation(Vec3::new(0.0, 40.0, 0.0));
        w2.add_ragdoll(7, &chain(), Mat4::IDENTITY, &|_| Some(bent), Vec3::ZERO);
        let back = w2.ragdoll_states();
        for (a, b) in back[0].bodies.iter().zip(&saved[0].bodies) {
            assert!((a.position - b.position).length() < 1e-3, "{a:?} {b:?}");
            assert!(a.velocity.length() < 1.0, "{a:?}");
        }
    }
}

//! Skeletal animation of actors: an HKX animation posing a skeleton NIF.
//!
//! An actor with an [`ActorAnimation`](crate::actor::ActorAnimation) loads
//! its Havok skeleton (`skeleton.hkx`) and its idle (both through
//! [`sky_hkx`], on the scene's workers). Each frame its [`Rig`] samples
//! the idle, looping, at the scene's animation time plus a per-actor
//! phase ([`phase`]), and turns the bone-local `hkQsTransform`s into node
//! transforms of the skeleton NIF, matched by name (case-insensitive):
//! a NIF node with a Havok bone of the same name takes that bone's local
//! transform, every other node keeps its NIF transform relative to its
//! (possibly animated) parent. The skin palettes then use the posed nodes
//! ([`crate::skin::extend_palette`]).
//!
//! A Havok quaternion `[x, y, z, w]` gives the same matrix as the NIF's
//! rotation rows (checked on the human skeleton: every reference-pose
//! bone matches its NIF node, `sky-hkx`'s real-data test), so it converts
//! directly to a `glam` rotation.
//!
//! Posing runs on the main thread: only animated actors within
//! [`crate::scene::ANIMATION_DISTANCE`] of the camera are re-posed each
//! frame (only their palette ranges are uploaded); farther ones keep their
//! last pose. The scene does no frustum culling, so actors behind the
//! camera but within the distance are still posed. The clock is absolute
//! (scene time plus phase), so an actor coming back in range resumes
//! where the others are, without accumulated drift.
//!
//! # Locomotion
//!
//! An actor the AI drives ([`crate::Scene::set_actor_motion`]) is posed
//! from up to three clips instead: idle, forward walk and forward run,
//! each sampled at its own time (wrapped by its length) and blended by the
//! weights of its [`LocomotionPose`] (see `sky_ai::locomotion` for how
//! they follow the speed). Per bone the translations and scales are the
//! weighted mean and the rotations the normalised weighted sum of the
//! quaternions, each flipped into the first one's hemisphere (nlerp).
//! TODO(unverified): the original blends in its behavior graphs (#69).
//!
//! Unverified (viewer choices): the distance, the phase spread (a hash of the actor's
//! key over the idle's length; the original starts idles when the actor
//! loads and varies them through the behavior graph), playing only the
//! base idle (no idle variations, no behavior graph), and ignoring root
//! motion and float tracks.

use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};
use sky_hkx::{AnimationContainer, Binding, QsTransform};

use crate::actor::LocomotionPose;
use crate::skin::Skeleton;

/// `hkQsTransform` → matrix (translation · rotation · scale).
pub fn qs_to_mat4(q: &QsTransform) -> Mat4 {
    let r = Quat::from_array(q.rotation);
    let r = if r.length_squared() > 1e-12 {
        r.normalize()
    } else {
        Quat::IDENTITY
    };
    Mat4::from_scale_rotation_translation(Vec3::from(q.scale), r, Vec3::from(q.translation))
}

/// The time offset of the actor `key` into an animation of `duration`
/// seconds: an FNV-1a hash of the key spread over the duration, so actors
/// side by side do not move in step and a reload looks the same.
pub fn phase(key: &str, duration: f32) -> f32 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    if duration > 0.0 {
        (h >> 11) as f32 / (1u64 << 53) as f32 * duration
    } else {
        0.0
    }
}

/// Scratch buffers for posing (reused across actors and frames).
#[derive(Debug, Default)]
pub struct PoseScratch {
    tracks: Vec<QsTransform>,
    bones: Vec<QsTransform>,
    local: Vec<Mat4>,
    /// Weighted sums of the blended clips: translation, scale, rotation.
    sum: Vec<(Vec3, Vec3, Quat)>,
}

/// Wraps an unwrapped clip time into `0..duration`.
fn wrap(t: f64, duration: f32) -> f32 {
    if duration > 0.0 {
        t.rem_euclid(f64::from(duration)) as f32
    } else {
        0.0
    }
}

/// An idle bound to one skeleton NIF.
#[derive(Debug, Clone)]
pub struct Rig {
    skeleton: Arc<AnimationContainer>,
    idle: Arc<AnimationContainer>,
    walk: Option<Arc<AnimationContainer>>,
    run: Option<Arc<AnimationContainer>>,
    /// Furniture poses ([`crate::actor::ActorAnimation::poses`]); `None`
    /// for one not loaded.
    poses: Vec<Option<Arc<AnimationContainer>>>,
    /// Havok bone → NIF node.
    bone_to_node: Vec<Option<usize>>,
    phase: f32,
}

impl Rig {
    /// Binds the first skeleton of `skeleton` and the first animation of
    /// `idle` to `nif`; `None` when either is missing or no bone matches.
    pub fn new(
        nif: &Skeleton,
        skeleton: Arc<AnimationContainer>,
        idle: Arc<AnimationContainer>,
        key: &str,
    ) -> Option<Rig> {
        let hk = skeleton.skeletons.first()?;
        let anim = idle.animations.first()?;
        let bone_to_node: Vec<Option<usize>> = hk
            .bones
            .iter()
            .map(|b| nif.index.get(&b.name.to_ascii_lowercase()).copied())
            .collect();
        if bone_to_node.iter().all(Option::is_none) {
            return None;
        }
        let phase = phase(key, anim.duration);
        Some(Rig {
            skeleton,
            idle,
            walk: None,
            run: None,
            poses: Vec::new(),
            bone_to_node,
            phase,
        })
    }

    /// The same rig with walk and run clips for [`Rig::pose_blend`].
    pub fn with_locomotion(
        mut self,
        walk: Option<Arc<AnimationContainer>>,
        run: Option<Arc<AnimationContainer>>,
    ) -> Rig {
        self.walk = walk.filter(|w| !w.animations.is_empty());
        self.run = run.filter(|r| !r.animations.is_empty());
        self
    }

    /// The same rig with furniture poses ([`LocomotionPose::pose`]).
    pub fn with_poses(mut self, poses: Vec<Option<Arc<AnimationContainer>>>) -> Rig {
        self.poses = poses
            .into_iter()
            .map(|p| p.filter(|c| !c.animations.is_empty()))
            .collect();
        self
    }

    /// Whether the rig has a walk clip.
    pub fn has_locomotion(&self) -> bool {
        self.walk.is_some()
    }

    /// Node → root transforms of `nif` posed with the clips of `m` (see
    /// the module docs). A clip the rig lacks gives its weight to the
    /// idle.
    pub fn pose_blend(
        &self,
        nif: &Skeleton,
        m: &LocomotionPose,
        scratch: &mut PoseScratch,
        world: &mut Vec<Mat4>,
    ) {
        let Some(hk) = self.skeleton.skeletons.first() else {
            nif.world(&[], world);
            return;
        };
        let mut layers: [(Option<&AnimationContainer>, f64, f32); 3] = [
            (Some(&*self.idle), m.idle_time, m.weights[0]),
            (self.walk.as_deref(), m.walk_time, m.weights[1]),
            (self.run.as_deref(), m.run_time, m.weights[2]),
        ];
        // A furniture pose the rig has is played alone.
        if let Some((k, t)) = m.pose
            && let Some(Some(clip)) = self.poses.get(usize::from(k))
        {
            layers = [(Some(&**clip), t, 1.0), (None, 0.0, 0.0), (None, 0.0, 0.0)];
        }
        // Missing clips: their weight goes to the idle.
        for k in 1..3 {
            if layers[k].0.is_none() {
                layers[0].2 += layers[k].2;
                layers[k].2 = 0.0;
            }
        }
        let total: f32 = layers.iter().map(|l| l.2.max(0.0)).sum();
        if total <= 1e-6 {
            layers[0].2 = 1.0;
        }
        scratch.sum.clear();
        scratch.sum.resize(
            hk.bones.len(),
            (Vec3::ZERO, Vec3::ZERO, Quat::from_xyzw(0.0, 0.0, 0.0, 0.0)),
        );
        let identity = Binding::default();
        let mut weight_sum = 0.0f32;
        for (container, time, weight) in layers {
            let (Some(c), w) = (container, weight.max(0.0)) else {
                continue;
            };
            let Some(anim) = c.animations.first() else {
                continue;
            };
            if w <= 1e-4 {
                continue;
            }
            weight_sum += w;
            let binding = c.bindings.first().unwrap_or(&identity);
            hk.pose(
                anim,
                binding,
                wrap(time, anim.duration),
                &mut scratch.tracks,
                &mut scratch.bones,
            );
            for (acc, q) in scratch.sum.iter_mut().zip(&scratch.bones) {
                let r = Quat::from_array(q.rotation);
                // Same hemisphere as what is summed so far.
                let r = if acc.2.dot(r) < 0.0 { -r } else { r };
                acc.0 += Vec3::from(q.translation) * w;
                acc.1 += Vec3::from(q.scale) * w;
                acc.2 += r * w;
            }
        }
        scratch.local.clear();
        scratch.local.extend(nif.nodes.iter().map(|n| n.local));
        if weight_sum > 0.0 {
            let inv = 1.0 / weight_sum;
            for (bone, (t, s, r)) in scratch.sum.iter().enumerate() {
                let r = if r.length_squared() > 1e-12 {
                    r.normalize()
                } else {
                    Quat::IDENTITY
                };
                if let Some(Some(node)) = self.bone_to_node.get(bone)
                    && let Some(l) = scratch.local.get_mut(*node)
                {
                    *l = Mat4::from_scale_rotation_translation(*s * inv, r, *t * inv);
                }
            }
        }
        nif.world(&scratch.local, world);
    }

    /// Bones of the Havok skeleton that drive a NIF node.
    pub fn matched_bones(&self) -> usize {
        self.bone_to_node.iter().flatten().count()
    }

    /// Node → root transforms of `nif` posed at scene time `t` (seconds).
    pub fn pose(&self, nif: &Skeleton, t: f64, scratch: &mut PoseScratch, world: &mut Vec<Mat4>) {
        let (Some(hk), Some(anim)) = (
            self.skeleton.skeletons.first(),
            self.idle.animations.first(),
        ) else {
            nif.world(&[], world);
            return;
        };
        let identity = Binding::default();
        let binding = self.idle.bindings.first().unwrap_or(&identity);
        let at = if anim.duration > 0.0 {
            ((t + f64::from(self.phase)).rem_euclid(f64::from(anim.duration))) as f32
        } else {
            0.0
        };
        hk.pose(anim, binding, at, &mut scratch.tracks, &mut scratch.bones);
        scratch.local.clear();
        scratch.local.extend(nif.nodes.iter().map(|n| n.local));
        for (bone, q) in scratch.bones.iter().enumerate() {
            if let Some(Some(node)) = self.bone_to_node.get(bone)
                && let Some(l) = scratch.local.get_mut(*node)
            {
                *l = qs_to_mat4(q);
            }
        }
        nif.world(&scratch.local, world);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skin::SkeletonNode;
    use sky_hkx::writer::{encode_spline, write_container};
    use sky_hkx::{Bone, quant::RotationFormat};

    fn quat_z(a: f32) -> [f32; 4] {
        Quat::from_rotation_z(a).to_array()
    }

    /// A Havok skeleton "Root" → "Arm" and a one-second animation turning
    /// the arm a quarter turn about z.
    fn files() -> (Arc<AnimationContainer>, Arc<AnimationContainer>) {
        let reference = vec![
            QsTransform::IDENTITY,
            QsTransform {
                translation: [0.0, 0.0, 10.0],
                ..QsTransform::IDENTITY
            },
        ];
        let skel = sky_hkx::Skeleton {
            name: "Root".into(),
            bones: vec![
                Bone {
                    name: "Root".into(),
                    parent: None,
                    lock_translation: false,
                },
                Bone {
                    name: "Arm".into(),
                    parent: Some(0),
                    lock_translation: true,
                },
            ],
            reference_pose: reference.clone(),
        };
        let frames: Vec<Vec<QsTransform>> = (0..31)
            .map(|f| {
                let a = std::f32::consts::FRAC_PI_2 * f as f32 / 30.0;
                vec![
                    QsTransform::IDENTITY,
                    QsTransform {
                        // Locked: the translation is ignored.
                        translation: [5.0, 5.0, 5.0],
                        rotation: quat_z(a),
                        scale: [1.0; 3],
                    },
                ]
            })
            .collect();
        let enc = encode_spline(&frames, 1.0 / 30.0, 16, RotationFormat::ThreeComp48, 1);
        let skel_file = write_container(&[skel], &[], &[]);
        let anim_file = write_container(
            &[],
            &[enc],
            &[Binding {
                animation: Some(0),
                ..Binding::default()
            }],
        );
        (
            Arc::new(AnimationContainer::parse(&skel_file).unwrap()),
            Arc::new(AnimationContainer::parse(&anim_file).unwrap()),
        )
    }

    /// The NIF: a scene root above "root", "arm", and a "hand" the Havok
    /// skeleton does not have.
    fn nif() -> Skeleton {
        let node = |name: &str, parent, local| SkeletonNode {
            name: name.into(),
            parent,
            local,
        };
        Skeleton::from_nodes(vec![
            node("", None, Mat4::from_translation(Vec3::Z * 100.0)),
            node("root", Some(0), Mat4::IDENTITY),
            node("arm", Some(1), Mat4::from_translation(Vec3::Z * 10.0)),
            node("hand", Some(2), Mat4::from_translation(Vec3::X * 4.0)),
        ])
    }

    fn origin(m: Mat4) -> Vec3 {
        m.transform_point3(Vec3::ZERO)
    }

    #[test]
    fn idle_poses_the_matching_nodes_and_children_follow() {
        let (skel, idle) = files();
        let nif = nif();
        let mut rig = Rig::new(&nif, skel, idle, "actor").unwrap();
        assert_eq!(rig.matched_bones(), 2);
        rig.phase = 0.0;
        let (mut scratch, mut world) = (PoseScratch::default(), Vec::new());
        rig.pose(&nif, 0.0, &mut scratch, &mut world);
        assert!((origin(world[3]) - Vec3::new(4.0, 0.0, 110.0)).length() < 1e-3);
        // Half way: the arm turned 45 degrees, the hand with it; the arm
        // keeps its reference translation (locked).
        rig.pose(&nif, 0.5, &mut scratch, &mut world);
        assert!((origin(world[2]) - Vec3::new(0.0, 0.0, 110.0)).length() < 1e-3);
        let h = 4.0 * std::f32::consts::FRAC_1_SQRT_2;
        let hand = origin(world[3]);
        assert!((hand - Vec3::new(h, h, 110.0)).length() < 1e-2, "{hand}");
        // Looping: t = 1.25 is t = 0.25 of the next loop... of a 1 s idle.
        let mut again = Vec::new();
        rig.pose(&nif, 0.25, &mut scratch, &mut again);
        rig.pose(&nif, 1.25, &mut scratch, &mut world);
        assert!((origin(world[3]) - origin(again[3])).length() < 1e-4);
    }

    #[test]
    fn locomotion_blends_clips_by_weight() {
        let (skel, idle) = files();
        let nif = nif();
        // The idle file doubles as the walk clip, sampled at other times.
        let mut rig = Rig::new(&nif, skel, Arc::clone(&idle), "actor")
            .unwrap()
            .with_locomotion(Some(Arc::clone(&idle)), None);
        rig.phase = 0.0;
        assert!(rig.has_locomotion());
        let (mut scratch, mut world, mut want) = (PoseScratch::default(), Vec::new(), Vec::new());
        let pose = |idle_time, walk_time, weights| LocomotionPose {
            idle_time,
            walk_time,
            run_time: 0.0,
            weights,
            pose: None,
        };
        // All walk: the walk clip at its own time (wrapped).
        rig.pose_blend(
            &nif,
            &pose(0.0, 2.75, [0.0, 1.0, 0.0]),
            &mut scratch,
            &mut world,
        );
        rig.pose(&nif, 0.75, &mut scratch, &mut want);
        assert!((origin(world[3]) - origin(want[3])).length() < 1e-3);
        // Half 22.5° and half 67.5°: 45°.
        rig.pose_blend(
            &nif,
            &pose(0.25, 0.75, [0.5, 0.5, 0.0]),
            &mut scratch,
            &mut world,
        );
        let h = 4.0 * std::f32::consts::FRAC_1_SQRT_2;
        let hand = origin(world[3]);
        assert!((hand - Vec3::new(h, h, 110.0)).length() < 1e-2, "{hand}");
        // No run clip: its weight goes to the idle.
        rig.pose_blend(
            &nif,
            &pose(0.5, 0.0, [0.0, 0.0, 1.0]),
            &mut scratch,
            &mut world,
        );
        rig.pose(&nif, 0.5, &mut scratch, &mut want);
        assert!((origin(world[3]) - origin(want[3])).length() < 1e-3);
    }

    #[test]
    fn a_furniture_pose_plays_alone_when_the_rig_has_it() {
        let (skel, idle) = files();
        let nif = nif();
        // The idle file doubles as the pose clip.
        let mut rig = Rig::new(&nif, skel, Arc::clone(&idle), "actor")
            .unwrap()
            .with_poses(vec![None, Some(Arc::clone(&idle))]);
        rig.phase = 0.0;
        let (mut scratch, mut world, mut want) = (PoseScratch::default(), Vec::new(), Vec::new());
        let pose = |pose| LocomotionPose {
            idle_time: 0.0,
            walk_time: 0.0,
            run_time: 0.0,
            weights: [1.0, 0.0, 0.0],
            pose,
        };
        // Pose 1 at 0.5 s, whatever the idle's time.
        rig.pose_blend(&nif, &pose(Some((1, 0.5))), &mut scratch, &mut world);
        rig.pose(&nif, 0.5, &mut scratch, &mut want);
        assert!((origin(world[3]) - origin(want[3])).length() < 1e-3);
        // A pose not loaded (or not listed): the idle plays.
        for missing in [0, 7] {
            rig.pose_blend(&nif, &pose(Some((missing, 0.5))), &mut scratch, &mut world);
            rig.pose(&nif, 0.0, &mut scratch, &mut want);
            assert!((origin(world[3]) - origin(want[3])).length() < 1e-3);
        }
    }

    #[test]
    fn phases_are_deterministic_and_spread() {
        assert_eq!(phase("a", 9.0), phase("a", 9.0));
        let p: Vec<f32> = (0..50).map(|i| phase(&format!("ref{i}"), 9.0)).collect();
        assert!(p.iter().all(|&x| (0.0..9.0).contains(&x)));
        assert!(p.iter().any(|&x| x < 3.0) && p.iter().any(|&x| x > 6.0));
        assert_eq!(phase("a", 0.0), 0.0);
    }

    #[test]
    fn unrelated_skeletons_do_not_rig() {
        let (skel, idle) = files();
        let other = Skeleton::from_nodes(vec![SkeletonNode {
            name: "tail".into(),
            parent: None,
            local: Mat4::IDENTITY,
        }]);
        assert!(Rig::new(&other, Arc::clone(&skel), Arc::clone(&idle), "k").is_none());
        let empty = Arc::new(AnimationContainer::default());
        assert!(Rig::new(&nif(), skel, empty, "k").is_none());
    }
}

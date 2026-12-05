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
//! Unverified (viewer choices): the distance, the phase spread (a hash of the actor's
//! key over the idle's length; the original starts idles when the actor
//! loads and varies them through the behavior graph), playing only the
//! base idle (no idle variations, no behavior graph), and ignoring root
//! motion and float tracks.

use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};
use sky_hkx::{AnimationContainer, Binding, QsTransform};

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
}

/// An idle bound to one skeleton NIF.
#[derive(Debug, Clone)]
pub struct Rig {
    skeleton: Arc<AnimationContainer>,
    idle: Arc<AnimationContainer>,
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
            bone_to_node,
            phase,
        })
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

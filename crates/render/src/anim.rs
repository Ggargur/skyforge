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
//! last pose. Posing does not ask what the view holds: an actor behind
//! the camera but within the distance is still posed, and the box that
//! decides whether it is drawn comes from the pose. The clock is absolute
//! (scene time plus phase), so an actor coming back in range resumes
//! where the others are, without accumulated drift.
//!
//! # Behavior projects
//!
//! An actor's [`ActorAnimation`](crate::actor::ActorAnimation) names its
//! behavior project; the scene loads it ([`RigProject`], with
//! `sky_hkx::graph`) and from it the rig (the character's skeleton) and
//! the idle (the clip the graph plays at rest, third person).
//!
//! An actor the AI drives ([`crate::Scene::set_actor_motion`]) is posed
//! from the clips its behavior graph plays ([`crate::actor::ClipMix`]:
//! animations of the project at their times and weights) instead. Clips
//! load as they are first asked for; until one is resident its weight
//! goes to the others (to the idle when none is). Per bone the
//! translations and scales are the weighted mean and the rotations the
//! normalised weighted sum of the quaternions, each flipped into the
//! first one's hemisphere (nlerp). A clip that blends only some bones
//! (its [`ClipSample::mask`](sky_hkx::graph::ClipSample::mask)) weighs
//! each bone by its bone weight; a bone no clip weighs keeps its NIF
//! transform.
//!
//! An additive clip (its binding's blend hint is not 0: the body clips of
//! the human graphs) holds local deltas ([`Skeleton::pose_additive`](sky_hkx::Skeleton::pose_additive)).
//! The normal clips blend first; each additive one is then composed on
//! top at its [`Layer::raw_weight`] (translation added, scale multiplied,
//! rotation `base * slerp(identity, delta, weight)`), on the NIF
//! transform for a bone no normal clip weighs.
//!
//! A paired clip (a killmove, [`sky_hkx::paired`]) animates two
//! characters: its tracks are bound to the skeleton by name, the `2_`
//! ones for the second character (the victim: [`ClipMix::support`](crate::actor::ClipMix::support))
//! and the others for the first, the roots left out ([`Rig::blend_side`]).
//!
//! Unverified (viewer choices): the distance, the phase spread (a hash of the actor's
//! key over the idle's length; the original starts idles when the actor
//! loads), the plain weighted blend and the additive one (base, then delta), the
//! NIF transform for bones no clip weighs (the original may fill them
//! from the reference pose), and ignoring float tracks.

use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};
use sky_hkx::graph::{Instance, Project};
use sky_hkx::{AnimationContainer, Binding, QsTransform, paired};

use crate::skin::Skeleton;

/// A behavior project loaded for posing: the project and its idle.
#[derive(Debug, Clone)]
pub struct RigProject {
    /// Shared with the AI's graphs ([`Project::load_shared`]).
    pub project: Arc<Project>,
    /// The animation the graph plays at rest (third person), if any.
    pub idle: Option<u32>,
}

impl RigProject {
    /// Loads the project `path` with `read` (see `Project::load_shared`).
    pub fn load(path: &str, read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<RigProject, String> {
        let project = Project::load_shared(path, read).map_err(|e| e.to_string())?;
        let idle = rest_clip(&project);
        Ok(RigProject { project, idle })
    }

    /// VFS path of the idle.
    pub fn idle_path(&self) -> Option<String> {
        self.project.animation_path(self.idle?)
    }
}

/// The heaviest clip of a project's graph at rest: third person, or
/// first person for the first person project (its rig under
/// `_1stperson`).
pub fn rest_clip(p: &Project) -> Option<u32> {
    let mut a = Instance::new(p);
    let first = p.rig_path().to_ascii_lowercase().contains("_1stperson");
    a.set_named(p, "i1stPerson", f32::from(u8::from(first)));
    a.update(p, 0.0).first().map(|c| c.animation)
}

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
    /// Weighted sums of the blended clips per bone: translation, scale,
    /// rotation, weight.
    sum: Vec<(Vec3, Vec3, Quat, f32)>,
    /// What the additive layers add per bone: translation, scale and
    /// rotation deltas, composed layer after layer, and whether any did.
    add: Vec<(Vec3, Vec3, Quat, bool)>,
}

/// One clip to blend ([`Rig::blend`]).
#[derive(Debug, Clone, Copy)]
pub struct Layer<'a> {
    /// The clip (its first animation).
    pub clip: &'a AnimationContainer,
    /// Seconds into it (clamped to the clip).
    pub time: f32,
    pub weight: f32,
    /// The weight when the clip is additive (binding blend hint): the
    /// graph's weight before its blenders scaled the children down to a
    /// total of 1 ([`sky_hkx::graph::ClipSample::raw_weight`]); an
    /// additive clip takes no share of the normal blend.
    pub raw_weight: f32,
    /// The weight of each Havok bone ([`sky_hkx::graph::bone_weight`]);
    /// `None`: every bone at full weight.
    pub bones: Option<&'a [f32]>,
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

    /// Node → root transforms of `nif` posed with `layers` (see the
    /// module docs): each bone is the weighted blend of the layers that
    /// weigh it; a bone no layer weighs keeps its NIF transform (without
    /// a usable layer, the rest pose of the skeleton).
    pub fn blend(
        &self,
        nif: &Skeleton,
        layers: &[Layer<'_>],
        scratch: &mut PoseScratch,
        world: &mut Vec<Mat4>,
    ) {
        self.blend_side(nif, layers, false, scratch, world);
    }

    /// [`Rig::blend`] for an actor playing one side of a paired
    /// animation: a paired clip drives the bones its tracks name for the
    /// second character (`support`) or the first (see
    /// `sky_hkx::paired`); any other clip by its binding.
    pub fn blend_side(
        &self,
        nif: &Skeleton,
        layers: &[Layer<'_>],
        support: bool,
        scratch: &mut PoseScratch,
        world: &mut Vec<Mat4>,
    ) {
        let Some(hk) = self.skeleton.skeletons.first() else {
            nif.world(&[], world);
            return;
        };
        scratch.sum.clear();
        scratch.sum.resize(
            hk.bones.len(),
            (
                Vec3::ZERO,
                Vec3::ZERO,
                Quat::from_xyzw(0.0, 0.0, 0.0, 0.0),
                0.0,
            ),
        );
        scratch.add.clear();
        scratch.add.resize(
            hk.bones.len(),
            (Vec3::ZERO, Vec3::ONE, Quat::IDENTITY, false),
        );
        let identity = Binding::default();
        // The pose in `scratch.bones`: one clip under several bone weights
        // comes as several layers side by side, decoded once.
        let mut decoded: Option<(*const AnimationContainer, f32)> = None;
        for layer in layers {
            let Some(anim) = layer.clip.animations.first() else {
                continue;
            };
            // An additive clip (binding blend hint) holds deltas, not a pose.
            let additive = !paired::is_paired(anim)
                && layer
                    .clip
                    .bindings
                    .first()
                    .is_some_and(|b| b.blend_hint != 0);
            let w = if additive {
                layer.raw_weight
            } else {
                layer.weight
            }
            .max(0.0);
            if w <= 1e-4 {
                continue;
            }
            let time = layer.time.clamp(0.0, anim.duration.max(0.0));
            let key = (std::ptr::from_ref(layer.clip), time);
            if decoded != Some(key) {
                if paired::is_paired(anim) {
                    let map = paired::track_bones(anim, hk, support);
                    let bone = |t: usize| map.get(t).copied().flatten();
                    hk.pose_with(anim, &bone, time, &mut scratch.tracks, &mut scratch.bones);
                } else {
                    let binding = layer.clip.bindings.first().unwrap_or(&identity);
                    if additive {
                        hk.pose_additive(
                            anim,
                            binding,
                            time,
                            &mut scratch.tracks,
                            &mut scratch.bones,
                        );
                    } else {
                        hk.pose(anim, binding, time, &mut scratch.tracks, &mut scratch.bones);
                    }
                }
                decoded = Some(key);
            }
            for (bone, (acc, q)) in scratch.sum.iter_mut().zip(&scratch.bones).enumerate() {
                let w = match layer.bones {
                    Some(b) => w * sky_hkx::graph::bone_weight(b, bone).max(0.0),
                    None => w,
                };
                if w <= 0.0 {
                    continue;
                }
                let r = Quat::from_array(q.rotation);
                if additive {
                    // The delta scaled by the weight: a slerp from the
                    // identity (the shorter way) and a lerp of the
                    // translation and scale.
                    let a = &mut scratch.add[bone];
                    let r = if r.length_squared() > 1e-12 {
                        r.normalize()
                    } else {
                        Quat::IDENTITY
                    };
                    let r = if r.w < 0.0 { -r } else { r };
                    let w = w.min(1.0);
                    a.0 += Vec3::from(q.translation) * w;
                    a.1 *= Vec3::ONE.lerp(Vec3::from(q.scale), w);
                    a.2 = (a.2 * Quat::IDENTITY.slerp(r, w)).normalize();
                    a.3 = true;
                    continue;
                }
                // Same hemisphere as what is summed so far.
                let r = if acc.2.dot(r) < 0.0 { -r } else { r };
                acc.0 += Vec3::from(q.translation) * w;
                acc.1 += Vec3::from(q.scale) * w;
                acc.2 += r * w;
                acc.3 += w;
            }
        }
        scratch.local.clear();
        scratch.local.extend(nif.nodes.iter().map(|n| n.local));
        for (bone, (t, s, r, w)) in scratch.sum.iter().enumerate() {
            let add = scratch.add.get(bone).filter(|a| a.3);
            if *w <= 0.0 && add.is_none() {
                continue;
            }
            let Some(Some(node)) = self.bone_to_node.get(bone) else {
                continue;
            };
            let Some(l) = scratch.local.get_mut(*node) else {
                continue;
            };
            // The normal layers' blend; a bone only additive layers touch
            // starts from its NIF transform.
            let (mut t, mut s, mut r) = if *w > 0.0 {
                let inv = 1.0 / w;
                let r = if r.length_squared() > 1e-12 {
                    r.normalize()
                } else {
                    Quat::IDENTITY
                };
                (*t * inv, *s * inv, r)
            } else {
                let (s, r, t) = l.to_scale_rotation_translation();
                (t, s, r)
            };
            if let Some(a) = add {
                // Base then delta (TODO(unverified): the composition order
                // of Havok's additive blend, base rotation first).
                t += a.0;
                s *= a.1;
                r = (r * a.2).normalize();
            }
            *l = Mat4::from_scale_rotation_translation(s, r, t);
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
        let at = wrap(t + f64::from(self.phase), anim.duration);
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
pub(crate) mod tests {
    use super::*;
    use crate::skin::SkeletonNode;
    use sky_hkx::writer::{encode_spline, write_container};
    use sky_hkx::{Bone, quant::RotationFormat};

    fn quat_z(a: f32) -> [f32; 4] {
        Quat::from_rotation_z(a).to_array()
    }

    /// A Havok skeleton "Root" → "Arm" and a one-second animation turning
    /// the arm a quarter turn about z.
    pub(crate) fn files() -> (Arc<AnimationContainer>, Arc<AnimationContainer>) {
        files_hint(0)
    }

    /// [`files`] with the animation's binding blend hint set (1: additive).
    fn files_hint(blend_hint: i8) -> (Arc<AnimationContainer>, Arc<AnimationContainer>) {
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
                blend_hint,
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
    fn blends_clips_by_weight() {
        let (skel, idle) = files();
        let nif = nif();
        let mut rig = Rig::new(&nif, skel, Arc::clone(&idle), "actor").unwrap();
        rig.phase = 0.0;
        let (mut scratch, mut world, mut want) = (PoseScratch::default(), Vec::new(), Vec::new());
        // One clip at full weight: that clip at its time.
        rig.blend(&nif, &[layer(&idle, 0.75, 1.0)], &mut scratch, &mut world);
        rig.pose(&nif, 0.75, &mut scratch, &mut want);
        assert!((origin(world[3]) - origin(want[3])).length() < 1e-3);
        // Half 22.5° and half 67.5°: 45°.
        rig.blend(
            &nif,
            &[layer(&idle, 0.25, 0.5), layer(&idle, 0.75, 0.5)],
            &mut scratch,
            &mut world,
        );
        let h = 4.0 * std::f32::consts::FRAC_1_SQRT_2;
        let hand = origin(world[3]);
        assert!((hand - Vec3::new(h, h, 110.0)).length() < 1e-2, "{hand}");
        // Weights need not sum to one; times past the end hold the end.
        rig.blend(&nif, &[layer(&idle, 9.0, 3.0)], &mut scratch, &mut world);
        rig.pose(&nif, 0.9999, &mut scratch, &mut want);
        assert!((origin(world[3]) - origin(want[3])).length() < 1e-2);
        // Nothing to blend: the rest pose.
        rig.blend(&nif, &[layer(&idle, 0.5, 0.0)], &mut scratch, &mut world);
        nif.world(&[], &mut want);
        assert!((origin(world[3]) - origin(want[3])).length() < 1e-4);
    }

    fn layer(clip: &AnimationContainer, time: f32, weight: f32) -> Layer<'_> {
        Layer {
            clip,
            time,
            weight,
            raw_weight: weight,
            bones: None,
        }
    }

    /// A list of bone weights shorter than the rig leaves the bones past
    /// its end at the layer's weight; a bone listed as 0 takes none.
    #[test]
    fn bones_past_the_end_of_a_weight_list_weigh_one() {
        let (skel, idle) = files();
        let nif = nif();
        let mut rig = Rig::new(&nif, skel, Arc::clone(&idle), "actor").unwrap();
        rig.phase = 0.0;
        let (mut scratch, mut world, mut want) = (PoseScratch::default(), Vec::new(), Vec::new());
        // Bone 0 (the root) listed and off: the arm, past the end, is posed.
        let under = |bones| Layer {
            bones: Some(bones),
            ..layer(&idle, 0.75, 1.0)
        };
        rig.blend(&nif, &[under(&[0.0])], &mut scratch, &mut world);
        rig.pose(&nif, 0.75, &mut scratch, &mut want);
        assert!((origin(world[3]) - origin(want[3])).length() < 1e-3);
        // Listed and 0: the rest pose.
        rig.blend(&nif, &[under(&[0.0, 0.0])], &mut scratch, &mut world);
        nif.world(&[], &mut want);
        assert!((origin(world[3]) - origin(want[3])).length() < 1e-4);
    }

    /// Additive layers (binding blend hint 1) are deltas composed onto the
    /// normal blend, not poses blended with it.
    #[test]
    fn additive_layers_compose_onto_the_normal_blend() {
        let (skel, idle) = files();
        let (_, additive) = files_hint(1);
        let nif = nif();
        let rig = Rig::new(&nif, skel, Arc::clone(&idle), "actor").unwrap();
        let (mut scratch, mut world) = (PoseScratch::default(), Vec::new());
        let hand = |world: &[Mat4]| origin(world[3]);
        let at = |deg: f32| {
            let (s, c) = deg.to_radians().sin_cos();
            Vec3::new(4.0 * c, 4.0 * s, 110.0)
        };
        // Base 45 degrees (t = 0.5) plus a 90 degree delta at full weight:
        // 135 degrees. Blended as a pose it would be ~67.5.
        rig.blend(
            &nif,
            &[layer(&idle, 0.5, 1.0), layer(&additive, 1.0, 1.0)],
            &mut scratch,
            &mut world,
        );
        assert!(
            (hand(&world) - at(135.0)).length() < 1e-2,
            "{}",
            hand(&world)
        );
        // Half the weight, half the delta: 45 + 45.
        rig.blend(
            &nif,
            &[layer(&idle, 0.5, 1.0), layer(&additive, 1.0, 0.5)],
            &mut scratch,
            &mut world,
        );
        assert!(
            (hand(&world) - at(90.0)).length() < 1e-2,
            "{}",
            hand(&world)
        );
        // An additive layer is applied at its raw weight (not the share
        // it has among the layers): a quarter share, full delta.
        rig.blend(
            &nif,
            &[
                layer(&idle, 0.5, 0.75),
                Layer {
                    raw_weight: 1.0,
                    ..layer(&additive, 1.0, 0.25)
                },
            ],
            &mut scratch,
            &mut world,
        );
        assert!(
            (hand(&world) - at(135.0)).length() < 1e-2,
            "{}",
            hand(&world)
        );
        // The additive layer does not take weight from the normal ones:
        // a normal layer of any weight keeps its pose.
        rig.blend(
            &nif,
            &[layer(&idle, 0.5, 4.0), layer(&additive, 0.0, 1.0)],
            &mut scratch,
            &mut world,
        );
        assert!(
            (hand(&world) - at(45.0)).length() < 1e-2,
            "{}",
            hand(&world)
        );
        // Only additive: the delta on the NIF transform of the bone.
        rig.blend(
            &nif,
            &[layer(&additive, 1.0, 1.0)],
            &mut scratch,
            &mut world,
        );
        assert!(
            (hand(&world) - at(90.0)).length() < 1e-2,
            "{}",
            hand(&world)
        );
        // A weightless additive layer changes nothing.
        rig.blend(
            &nif,
            &[layer(&additive, 1.0, 0.0)],
            &mut scratch,
            &mut world,
        );
        let mut want = Vec::new();
        nif.world(&[], &mut want);
        assert!((hand(&world) - origin(want[3])).length() < 1e-4);
    }

    /// Layers over some bones: each bone blends only the layers that
    /// weigh it, so a layer over the arm alone turns the arm fully
    /// however heavy the layer over the rest.
    #[test]
    fn layers_blend_only_the_bones_they_weigh() {
        let (skel, idle) = files();
        let nif = nif();
        let rig = Rig::new(&nif, skel, Arc::clone(&idle), "actor").unwrap();
        let (mut scratch, mut world, mut want) = (PoseScratch::default(), Vec::new(), Vec::new());
        let root_only = [1.0, 0.0];
        let arm_only = [0.0, 1.0];
        rig.blend(
            &nif,
            &[
                Layer {
                    bones: Some(&root_only),
                    ..layer(&idle, 0.0, 5.0)
                },
                Layer {
                    bones: Some(&arm_only),
                    ..layer(&idle, 1.0, 1.0)
                },
            ],
            &mut scratch,
            &mut world,
        );
        rig.blend(&nif, &[layer(&idle, 1.0, 1.0)], &mut scratch, &mut want);
        assert!((origin(world[3]) - origin(want[3])).length() < 1e-3);
        // A bone no layer weighs keeps its NIF transform: the arm at
        // rest.
        rig.blend(
            &nif,
            &[Layer {
                bones: Some(&root_only),
                ..layer(&idle, 1.0, 1.0)
            }],
            &mut scratch,
            &mut world,
        );
        nif.world(&[], &mut want);
        assert!((origin(world[3]) - origin(want[3])).length() < 1e-4);
    }

    #[test]
    fn a_project_rests_on_its_idle() {
        use sky_hkx::behavior::{
            BehaviorGraph, CharacterData, Clip, ClipMode, Node, NodeKind, Variable, VariableType,
        };
        let clip = |name: &str| Node {
            class: "hkbClipGenerator".into(),
            name: name.into(),
            bindings: Vec::new(),
            kind: NodeKind::Clip(Clip {
                animation: format!("Animations\\{name}.hkx"),
                mode: ClipMode::Looping,
                playback_speed: 1.0,
                crop_start: 0.0,
                crop_end: 0.0,
                start_time: 0.0,
                enforced_duration: 0.0,
                time_fraction: 0.0,
                flags: 0,
                triggers: Vec::new(),
                payloads: Vec::new(),
            }),
        };
        // A selector on i1stPerson: first person (1, its initial value)
        // plays "First", third person "Idle".
        let graph = BehaviorGraph {
            character_properties: Vec::new(),
            name: "g".into(),
            root: Some(0),
            variables: vec![Variable {
                name: "i1stPerson".into(),
                kind: VariableType::Int32,
                initial: 1.0,
            }],
            events: Vec::new(),
            nodes: vec![
                Node {
                    class: "hkbManualSelectorGenerator".into(),
                    name: "sel".into(),
                    bindings: vec![sky_hkx::behavior::VariableBinding {
                        member: "selectedGeneratorIndex".into(),
                        variable: 0,
                        bit: -1,
                        property: false,
                    }],
                    kind: NodeKind::Selector {
                        generators: vec![Some(1), Some(2)],
                        selected: 0,
                    },
                },
                clip("Idle"),
                clip("First"),
            ],
        };
        let character = CharacterData {
            animations: vec![
                "Animations\\First.hkx".into(),
                "Animations\\Idle.hkx".into(),
            ],
            ..CharacterData::default()
        };
        let p = Project::new(character, vec![("b.hkx".into(), graph)]);
        assert_eq!(rest_clip(&p), Some(1));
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

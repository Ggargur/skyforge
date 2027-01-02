//! How high a clip holds the actor's pelvis above its root.
//!
//! The furniture clips differ in what they carry: a chair's sit idle
//! holds the body with the pelvis a hand's breadth above a seat 34 units
//! up, while the carriage driver's idle already holds it 134 up, on a
//! bench the cart's origin lies 132 below. Where the root goes
//! ([`sky_ai::furniture::MarkerUse::held_height`]) depends on which, so
//! the clip the graph plays is measured: the pelvis bone of the Havok
//! skeleton, posed by the clip, composed up to the root.
//!
//! Heights are kept per clip (a clip file is read and posed once), and
//! the skeletons per rig. The skeletons are read ahead of the frame
//! ([`PelvisHeights::warm`]); a clip the first time it is asked.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use glam::{Mat4, Quat, Vec3};
use sky_hkx::graph::{ClipSample, Project};
use sky_hkx::{AnimationContainer, QsTransform, Skeleton};

/// The pelvis bone of the human skeleton (lowercase).
const PELVIS: &str = "npc pelvis [pelv]";
/// How many times along a clip the pelvis is measured (a held clip
/// breathes a little; the height is the mean).
const SAMPLES: usize = 4;

/// Reads a file of the data (`meshes/...`) as Havok animation data.
pub type ClipFiles = Arc<dyn Fn(&str) -> Option<Arc<AnimationContainer>> + Send + Sync>;

#[derive(Default)]
struct Cache {
    /// The clips read for [`PelvisHeights::bone`].
    clips: HashMap<String, Option<Arc<AnimationContainer>>>,
    /// Skeletons by rig path.
    rigs: HashMap<String, Option<Arc<AnimationContainer>>>,
    /// Heights by rig path and clip path.
    heights: HashMap<(String, String), Option<f32>>,
}

/// The pelvis height of clips, measured once each.
#[derive(Clone)]
pub struct PelvisHeights {
    files: ClipFiles,
    cache: Arc<Mutex<Cache>>,
}

impl PelvisHeights {
    pub fn new(files: ClipFiles) -> PelvisHeights {
        PelvisHeights {
            files,
            cache: Arc::default(),
        }
    }

    /// Clips read from `vfs`.
    pub fn from_vfs(vfs: Arc<sky_vfs::Vfs>) -> PelvisHeights {
        PelvisHeights::new(Arc::new(move |path: &str| {
            let bytes = vfs.read(path).ok()?;
            AnimationContainer::parse(&bytes).ok().map(Arc::new)
        }))
    }

    /// Reads the skeleton of `project` now, so that measuring a clip on
    /// the frame does not.
    pub fn warm(&self, project: &Project) {
        self.rig(&project.rig_path());
    }

    fn rig(&self, path: &str) -> Option<Arc<AnimationContainer>> {
        if let Some(r) = self.cache.lock().ok()?.rigs.get(path) {
            return r.clone();
        }
        let rig = (self.files)(path);
        if let Ok(mut c) = self.cache.lock() {
            c.rigs.insert(path.to_owned(), rig.clone());
        }
        rig
    }

    /// How high the animation `animation` of `project` holds the pelvis
    /// above the root (game units); `None` when its files cannot be read
    /// or the skeleton has no pelvis.
    pub fn height(&self, project: &Project, animation: u32) -> Option<f32> {
        let rig_path = project.rig_path();
        let clip_path = project.animation_path(animation)?;
        let key = (rig_path.clone(), clip_path.clone());
        if let Some(h) = self.cache.lock().ok()?.heights.get(&key) {
            return *h;
        }
        let height = self.rig(&rig_path).and_then(|rig| {
            let clip = (self.files)(&clip_path)?;
            pelvis_height(&rig, &clip)
        });
        if let Ok(mut c) = self.cache.lock() {
            c.heights.insert(key, height);
        }
        height
    }
}

impl PelvisHeights {
    /// How high the pelvis is above the root at the end of the animation
    /// `animation` of `project`: where an enter clip leaves the body.
    pub fn end_height(&self, project: &Project, animation: u32) -> Option<f32> {
        let end = self.bone(project, animation, f32::MAX, PELVIS)?.w_axis.z;
        end.is_finite().then_some(end)
    }

    /// Where the bone `name` is, from the root, `time` seconds into the
    /// animation `animation` of `project` (the clips of a seat, kept once
    /// read).
    pub fn bone(&self, project: &Project, animation: u32, time: f32, name: &str) -> Option<Mat4> {
        let rig = self.rig(&project.rig_path())?;
        let hk = rig.skeletons.first()?;
        let bone = bone_index(hk, name)?;
        self.bone_on(hk, project, animation, time, bone, false)
    }

    /// How the bone `name` is turned in the skeleton's reference pose.
    pub fn rest(&self, project: &Project, name: &str) -> Option<Quat> {
        let rig = self.rig(&project.rig_path())?;
        let hk = rig.skeletons.first()?;
        let bone = bone_index(hk, name)?;
        let at = bone_at(&hk.bones, &hk.reference_pose, bone)?;
        Some(at.to_scale_rotation_translation().1)
    }

    /// Where the camera bone `name` (a bone without a parent) is in the
    /// pose the graph's `clips` blend to, as the renderer blends them:
    /// each clip by its weight and what its bone weights give the bone,
    /// additive clips left out. `None` when no clip weighs it.
    ///
    /// The clips' own translation counts, though the human skeleton locks
    /// the bone's: from its reference place every bench would be seen the
    /// same way, and the clips' place puts the enchanter within 3 units
    /// and half a degree of the view measured in UESP's picture
    /// File:SR-activity-Enchanting.jpg.
    pub fn camera_bone(
        &self,
        project: &Project,
        clips: &[ClipSample],
        name: &str,
    ) -> Option<(Vec3, Quat)> {
        let rig = self.rig(&project.rig_path())?;
        let hk = rig.skeletons.first()?;
        let bone = bone_index(hk, name)?;
        let posed = clips.iter().filter_map(|c| {
            let mask = c.mask.map_or(1.0, |m| {
                sky_hkx::graph::bone_weight(project.bone_weights(m), bone)
            });
            let weight = c.weight * mask;
            (weight > 0.0 && !project.is_additive(c.animation)).then(|| {
                let at = self.bone_on(hk, project, c.animation, c.time, bone, true)?;
                Some((weight, at))
            })?
        });
        blend(posed)
    }

    fn bone_on(
        &self,
        hk: &Skeleton,
        project: &Project,
        animation: u32,
        time: f32,
        bone: usize,
        unlocked: bool,
    ) -> Option<Mat4> {
        let path = project.animation_path(animation)?;
        let cached = self.cache.lock().ok()?.clips.get(&path).cloned();
        let clip = cached.unwrap_or_else(|| {
            let clip = (self.files)(&path);
            if let Ok(mut c) = self.cache.lock() {
                c.clips.insert(path, clip.clone());
            }
            clip
        })?;
        let anim = clip.animations.first()?;
        let identity = sky_hkx::Binding::default();
        let binding = clip.bindings.first().unwrap_or(&identity);
        let (mut tracks, mut pose) = (Vec::new(), Vec::new());
        let t = time.clamp(0.0, anim.duration.max(0.0));
        hk.pose(anim, binding, t, &mut tracks, &mut pose);
        // `tracks` holds what was sampled, locked or not.
        if unlocked && let Some(q) = (0..tracks.len()).find(|&i| binding.bone(i) == Some(bone)) {
            pose.get_mut(bone)?.translation = tracks[q].translation;
        }
        bone_at(&hk.bones, &pose, bone)
    }
}

fn bone_index(hk: &Skeleton, name: &str) -> Option<usize> {
    hk.bones
        .iter()
        .position(|b| b.name.eq_ignore_ascii_case(name))
}

/// The weighted mean of bone transforms: the place, and the rotation
/// summed in one hemisphere. `None` without a finite one of any weight.
fn blend(posed: impl Iterator<Item = (f32, Mat4)>) -> Option<(Vec3, Quat)> {
    let (mut at, mut turn, mut total) = (Vec3::ZERO, Quat::from_xyzw(0.0, 0.0, 0.0, 0.0), 0.0);
    for (w, m) in posed {
        let (_, r, t) = m.to_scale_rotation_translation();
        if !(w.is_finite() && t.is_finite() && r.is_finite()) {
            continue;
        }
        turn += if turn.dot(r) < 0.0 { -r } else { r } * w;
        at += t * w;
        total += w;
    }
    if turn.length_squared() <= 1e-12 {
        return None;
    }
    let turn = turn.normalize();
    let at = at / total;
    at.is_finite().then_some((at, turn))
}

/// The pelvis height of `clip` on the first skeleton of `rig`.
pub fn pelvis_height(rig: &AnimationContainer, clip: &AnimationContainer) -> Option<f32> {
    let hk = rig.skeletons.first()?;
    let anim = clip.animations.first()?;
    let pelvis = hk
        .bones
        .iter()
        .position(|b| b.name.eq_ignore_ascii_case(PELVIS))?;
    let identity = sky_hkx::Binding::default();
    let binding = clip.bindings.first().unwrap_or(&identity);
    let (mut tracks, mut pose) = (Vec::new(), Vec::new());
    let mut sum = 0.0;
    for k in 0..SAMPLES {
        let t = anim.duration.max(0.0) * k as f32 / SAMPLES as f32;
        hk.pose(anim, binding, t, &mut tracks, &mut pose);
        sum += bone_at(&hk.bones, &pose, pelvis)?.w_axis.z;
    }
    let mean = sum / SAMPLES as f32;
    mean.is_finite().then_some(mean)
}

/// `bone` relative to its skeleton's root in `pose` (each bone relative to
/// its parent).
fn bone_at(bones: &[sky_hkx::Bone], pose: &[QsTransform], bone: usize) -> Option<Mat4> {
    let mut m = Mat4::IDENTITY;
    let mut at = Some(bone);
    // Parents come before children: a longer chain is a cycle.
    for _ in 0..=bones.len() {
        let Some(i) = at else {
            return Some(m);
        };
        m = to_mat4(pose.get(i)?) * m;
        at = bones.get(i)?.parent;
    }
    None
}

fn to_mat4(q: &QsTransform) -> Mat4 {
    let r = Quat::from_array(q.rotation);
    let r = if r.length_squared() > 1e-12 {
        r.normalize()
    } else {
        Quat::IDENTITY
    };
    Mat4::from_scale_rotation_translation(Vec3::from(q.scale), r, Vec3::from(q.translation))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_hkx::classes::{Animation, AnimationData};
    use sky_hkx::{Binding, Bone};

    fn bone(name: &str, parent: Option<usize>) -> Bone {
        Bone {
            name: name.to_owned(),
            parent,
            lock_translation: false,
        }
    }

    fn at(x: f32, y: f32, z: f32) -> QsTransform {
        QsTransform {
            translation: [x, y, z],
            ..QsTransform::IDENTITY
        }
    }

    /// Root, a spine 40 above it and a pelvis 10 up and 5 back of that;
    /// the clip (two frames) moves the pelvis from 20 to 30 above the
    /// spine.
    fn rig(pelvis_parent: Option<usize>) -> (AnimationContainer, AnimationContainer) {
        let skeleton = Skeleton {
            name: "human".into(),
            bones: vec![
                bone("NPC Root [Root]", None),
                bone("NPC Spine [Spn0]", Some(0)),
                bone("NPC Pelvis [Pelv]", pelvis_parent),
            ],
            reference_pose: vec![at(0.0, 0.0, 0.0), at(0.0, 0.0, 40.0), at(0.0, -5.0, 10.0)],
        };
        let anim = Animation {
            duration: 1.0,
            transform_tracks: 3,
            float_tracks: 0,
            data: AnimationData::Interleaved {
                frames: 2,
                transforms: vec![
                    at(0.0, 0.0, 0.0),
                    at(0.0, 0.0, 40.0),
                    at(0.0, -5.0, 20.0),
                    at(0.0, 0.0, 0.0),
                    at(0.0, 0.0, 40.0),
                    at(0.0, -5.0, 30.0),
                ],
            },
            annotation_tracks: Vec::new(),
        };
        (
            AnimationContainer {
                skeletons: vec![skeleton],
                ..AnimationContainer::default()
            },
            AnimationContainer {
                animations: vec![anim],
                bindings: vec![Binding::default()],
                ..AnimationContainer::default()
            },
        )
    }

    /// The pelvis is the bones' offsets composed up to the root, the mean
    /// of the poses along the clip (four, at 0, 1/4, 1/2 and 3/4: 20, 22.5,
    /// 25 and 27.5 above the spine).
    #[test]
    fn the_pelvis_is_measured_up_the_chain_to_the_root() {
        let (skeleton, clip) = rig(Some(1));
        let h = pelvis_height(&skeleton, &clip).expect("height");
        assert!((h - (40.0 + 23.75)).abs() < 1e-3, "{h}");
    }

    /// The clips' places of a bone by weight, the rotations summed in one
    /// hemisphere; what weighs nothing or is not finite is left out.
    #[test]
    fn bone_places_blend_by_weight() {
        let at = |x: f32, turn: Quat| Mat4::from_rotation_translation(turn, Vec3::new(x, 0.0, 0.0));
        let quarter = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let posed = [
            (0.75, at(40.0, quarter)),
            (0.25, at(80.0, -quarter)),
            (0.5, at(f32::NAN, quarter)),
        ];
        let (place, turn) = blend(posed.into_iter()).expect("blended");
        assert!((place.x - 50.0).abs() < 1e-3, "{place}");
        assert!(turn.dot(quarter).abs() > 0.999, "{turn}");
        assert_eq!(blend(std::iter::empty()), None);
        assert_eq!(blend([(0.0, at(1.0, quarter))].into_iter()), None);
    }

    #[test]
    fn a_skeleton_without_a_pelvis_or_with_a_loop_has_no_height() {
        let (mut skeleton, clip) = rig(Some(1));
        skeleton.skeletons[0].bones[2].name = "Bip01 Hip".into();
        assert_eq!(pelvis_height(&skeleton, &clip), None);
        // The pelvis its own parent, and a parent that does not exist:
        // hostile files do not hang or panic the frame.
        for parent in [Some(2), Some(99)] {
            let (skeleton, clip) = rig(parent);
            assert_eq!(pelvis_height(&skeleton, &clip), None);
        }
        let (skeleton, _) = rig(Some(1));
        assert_eq!(
            pelvis_height(&skeleton, &AnimationContainer::default()),
            None
        );
        assert_eq!(
            pelvis_height(
                &AnimationContainer::default(),
                &AnimationContainer::default()
            ),
            None
        );
    }
}

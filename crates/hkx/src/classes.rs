//! The animation classes, read from a [`Packfile`].
//!
//! Member offsets are the 64-bit layout of Havok 2010.2 (8-byte pointers,
//! 16-byte `hkArray` = pointer, `i32` size, `i32` capacity and flags,
//! 16-byte `hkReferencedObject` base = vtable, `u16` memory size and
//! flags, `i16` reference count, padding):
//!
//! | class | members (offset) |
//! |---|---|
//! | `hkRootLevelContainer` | `namedVariants` 0 (name, class name, variant: 24 bytes each) |
//! | `hkaAnimationContainer` | `skeletons` 16, `animations` 32, `bindings` 48, `attachments` 64, `skins` 80 |
//! | `hkaSkeleton` | `name` 16, `parentIndices` 24 (`i16`), `bones` 40 (name pointer, `lockTranslation`: 16 bytes), `referencePose` 56 (`hkQsTransform`, 48 bytes), `referenceFloats` 72, `floatSlots` 88, `localFrames` 104 |
//! | `hkaAnimation` | `type` 16, `duration` 20, `numberOfTransformTracks` 24, `numberOfFloatTracks` 28, `extractedMotion` 32, `annotationTracks` 40 |
//! | `hkaAnnotationTrack` (24 bytes) | `trackName` 0, `annotations` 8 (`time` f32, `text` pointer at 8: 16 bytes each) |
//! | `hkaSplineCompressedAnimation` | `numFrames` 56, `numBlocks` 60, `maxFramesPerBlock` 64, `maskAndQuantizationSize` 68, `blockDuration` 72, `blockInverseDuration` 76, `frameDuration` 80, `blockOffsets` 88, `floatBlockOffsets` 104, `transformOffsets` 120, `floatOffsets` 136, `data` 152, `endian` 168 |
//! | `hkaInterleavedUncompressedAnimation` | `transforms` 56, `floats` 72 |
//! | `hkaAnimationBinding` | `originalSkeletonName` 16, `animation` 24, `transformTrackToBoneIndices` 32 (`i16`), `floatTrackToFloatSlotIndices` 48, `blendHint` 64 |
//!
//! `hkQsTransform` is three 16-byte vectors: translation (`w` unused),
//! rotation `[x, y, z, w]`, scale (`w` unused).
//!
//! The offsets follow from the member lists in the HKX tooling write-ups
//! (crate docs) and the alignment rules above; they were confirmed on the
//! vanilla files (every array pointer lands on a local fixup, every
//! skeleton's parent and bone counts agree).

use crate::error::{HkxError, Result};
use crate::packfile::{Packfile, field};
use crate::spline::{MAX_TRACKS, QsTransform, SplineAnimation, SplineParams};

/// Pointer, array and object sizes of the 64-bit layout.
const PTR: usize = 8;
const QS: usize = 48;

/// One bone of an [`Skeleton`].
#[derive(Debug, Clone, PartialEq)]
pub struct Bone {
    pub name: String,
    /// Index of the parent bone; `None` for roots.
    pub parent: Option<usize>,
    pub lock_translation: bool,
}

/// `hkaSkeleton`: bones (parents before children) and their reference
/// pose, each relative to its parent.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Skeleton {
    pub name: String,
    pub bones: Vec<Bone>,
    pub reference_pose: Vec<QsTransform>,
}

impl Skeleton {
    /// Every bone's local transform with `anim` at `t` seconds: the
    /// reference pose, overwritten by the tracks `binding` maps to bones.
    /// A bone with `lockTranslation` keeps its reference translation (the
    /// vanilla skeletons lock all but a handful of bones; without it the
    /// female idle, authored on male proportions, stretches the fingers).
    /// `tracks` is scratch space.
    pub fn pose(
        &self,
        anim: &Animation,
        binding: &Binding,
        t: f32,
        tracks: &mut Vec<QsTransform>,
        out: &mut Vec<QsTransform>,
    ) {
        self.pose_with(anim, &|track| binding.bone(track), t, tracks, out);
    }

    /// [`Skeleton::pose`] with the bone each track drives given by
    /// `bone` (a paired animation's tracks are bound by name, see
    /// [`crate::paired::track_bones`]).
    pub fn pose_with(
        &self,
        anim: &Animation,
        bone: &dyn Fn(usize) -> Option<usize>,
        t: f32,
        tracks: &mut Vec<QsTransform>,
        out: &mut Vec<QsTransform>,
    ) {
        self.pose_impl(anim, bone, t, false, tracks, out);
    }

    /// The deltas of an additive `anim` (`binding.blend_hint` 1) at `t`:
    /// every bone's local delta from the pose it is added to, the
    /// identity for a bone no track drives. A locked translation holds no
    /// delta (zero), as the reference translation of [`Skeleton::pose`]
    /// would be added twice.
    pub fn pose_additive(
        &self,
        anim: &Animation,
        binding: &Binding,
        t: f32,
        tracks: &mut Vec<QsTransform>,
        out: &mut Vec<QsTransform>,
    ) {
        self.pose_impl(anim, &|track| binding.bone(track), t, true, tracks, out);
    }

    fn pose_impl(
        &self,
        anim: &Animation,
        bone: &dyn Fn(usize) -> Option<usize>,
        t: f32,
        additive: bool,
        tracks: &mut Vec<QsTransform>,
        out: &mut Vec<QsTransform>,
    ) {
        out.clear();
        if additive {
            out.resize(self.reference_pose.len(), QsTransform::IDENTITY);
        } else {
            out.extend_from_slice(&self.reference_pose);
        }
        tracks.clear();
        tracks.resize(anim.transform_tracks, QsTransform::IDENTITY);
        anim.sample(t, tracks);
        for (track, q) in tracks.iter().enumerate() {
            let Some(bone) = bone(track) else {
                continue;
            };
            let (Some(o), Some(b)) = (out.get_mut(bone), self.bones.get(bone)) else {
                continue;
            };
            let translation = if b.lock_translation {
                if additive { [0.0; 3] } else { o.translation }
            } else {
                q.translation
            };
            *o = QsTransform { translation, ..*q };
        }
    }
}

/// `hkaAnimationBinding`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Binding {
    pub skeleton_name: Option<String>,
    /// Index into [`AnimationContainer::animations`].
    pub animation: Option<usize>,
    /// Bone of each transform track (empty: track `i` drives bone `i`).
    pub track_to_bone: Vec<i16>,
    /// 0 normal, 1 additive.
    pub blend_hint: i8,
}

impl Binding {
    /// The bone track `track` drives.
    pub fn bone(&self, track: usize) -> Option<usize> {
        if self.track_to_bone.is_empty() {
            return Some(track);
        }
        self.track_to_bone
            .get(track)
            .and_then(|&b| usize::try_from(b).ok())
    }
}

/// The decoded data of an animation.
#[derive(Debug, Clone, PartialEq)]
pub enum AnimationData {
    Spline(SplineAnimation),
    /// `hkaInterleavedUncompressedAnimation`: frame-major transforms.
    Interleaved {
        frames: usize,
        transforms: Vec<QsTransform>,
    },
}

/// One `hkaAnnotationTrack`: the name of the bone a transform track
/// drives (the vanilla files name every track) and its timed texts.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AnnotationTrack {
    pub name: String,
    /// `(seconds, text)`.
    pub annotations: Vec<(f32, String)>,
}

/// An animation: per-track local transforms over time.
#[derive(Debug, Clone, PartialEq)]
pub struct Animation {
    pub duration: f32,
    pub transform_tracks: usize,
    pub float_tracks: usize,
    pub data: AnimationData,
    /// One per track when the file names them (empty otherwise).
    pub annotation_tracks: Vec<AnnotationTrack>,
}

impl Animation {
    /// The transform track named `name` (case-insensitive), from the
    /// annotation tracks.
    pub fn track(&self, name: &str) -> Option<usize> {
        self.annotation_tracks
            .iter()
            .take(self.transform_tracks)
            .position(|t| t.name.eq_ignore_ascii_case(name))
    }
}

impl Animation {
    /// Every track's transform at `t` seconds (clamped to the animation)
    /// into `out[track]`.
    pub fn sample(&self, t: f32, out: &mut [QsTransform]) {
        match &self.data {
            AnimationData::Spline(s) => s.sample(t, out),
            AnimationData::Interleaved { frames, transforms } => {
                sample_interleaved(self, *frames, transforms, t, out);
            }
        }
    }
}

fn lerp_qs(a: &QsTransform, b: &QsTransform, f: f32) -> QsTransform {
    let l3 = |x: [f32; 3], y: [f32; 3]| [0, 1, 2].map(|i| x[i] + (y[i] - x[i]) * f);
    let d: f32 = a.rotation.iter().zip(&b.rotation).map(|(x, y)| x * y).sum();
    let s = if d < 0.0 { -1.0 } else { 1.0 };
    let q = [0, 1, 2, 3].map(|i| a.rotation[i] + (s * b.rotation[i] - a.rotation[i]) * f);
    let len = q.iter().map(|c| c * c).sum::<f32>().sqrt();
    QsTransform {
        translation: l3(a.translation, b.translation),
        rotation: if len > 1e-6 {
            q.map(|c| c / len)
        } else {
            a.rotation
        },
        scale: l3(a.scale, b.scale),
    }
}

fn sample_interleaved(
    anim: &Animation,
    frames: usize,
    transforms: &[QsTransform],
    t: f32,
    out: &mut [QsTransform],
) {
    let tracks = anim.transform_tracks;
    if frames == 0 || tracks == 0 {
        return;
    }
    let pos = if frames > 1 && anim.duration > 0.0 && t.is_finite() {
        (t / anim.duration).clamp(0.0, 1.0) * (frames - 1) as f32
    } else {
        0.0
    };
    let f0 = (pos as usize).min(frames - 1);
    let f1 = (f0 + 1).min(frames - 1);
    let frac = pos - f0 as f32;
    for (i, o) in out.iter_mut().enumerate().take(tracks) {
        if let (Some(a), Some(b)) = (
            transforms.get(f0 * tracks + i),
            transforms.get(f1 * tracks + i),
        ) {
            *o = lerp_qs(a, b, frac);
        }
    }
}

/// `hkaAnimationContainer`: what an animation or skeleton file holds.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AnimationContainer {
    pub skeletons: Vec<Skeleton>,
    pub animations: Vec<Animation>,
    pub bindings: Vec<Binding>,
}

/// Upper bound on bones per skeleton.
pub const MAX_BONES: u32 = 8192;

fn qs_at(pf: &Packfile<'_>, at: u32) -> Result<QsTransform> {
    let b = pf.bytes(at, QS, "hkQsTransform")?;
    let f = |i: usize| f32::from_le_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]]);
    Ok(QsTransform {
        translation: [f(0), f(1), f(2)],
        rotation: [f(4), f(5), f(6), f(7)],
        scale: [f(8), f(9), f(10)],
    })
}

/// The objects an array of pointers points to.
fn pointer_array(pf: &Packfile<'_>, at: u32, what: &'static str) -> Result<Vec<u32>> {
    let (start, n) = pf.array(at, PTR, what)?;
    (0..n)
        .map(|i| {
            let slot = field(start, i * PTR as u32)?;
            pf.ptr(slot)
                .ok_or(HkxError::BadPointer { what, offset: slot })
        })
        .collect()
}

fn read_skeleton(pf: &Packfile<'_>, at: u32) -> Result<Skeleton> {
    let name = pf.string(field(at, 16)?).unwrap_or_default();
    let (pstart, np) = pf.array(field(at, 24)?, 2, "parentIndices")?;
    let (bstart, nb) = pf.array(field(at, 40)?, 16, "bones")?;
    let (rstart, nr) = pf.array(field(at, 56)?, QS, "referencePose")?;
    if nb > MAX_BONES || np != nb || (nr != nb && nr != 0) {
        return Err(HkxError::Malformed(format!(
            "skeleton {name:?}: {nb} bones, {np} parents, {nr} reference transforms"
        )));
    }
    let mut bones = Vec::with_capacity(nb as usize);
    for i in 0..nb {
        let b = field(bstart, 16 * i)?;
        let parent = pf.i16(field(pstart, 2 * i)?, "parentIndices")?;
        // Parents come first; anything else is treated as a root.
        let parent = usize::try_from(parent).ok().filter(|&p| p < i as usize);
        bones.push(Bone {
            name: pf.string(b).unwrap_or_default(),
            parent,
            lock_translation: pf.u8(field(b, 8)?, "lockTranslation")? != 0,
        });
    }
    let reference_pose = if nr == 0 {
        vec![QsTransform::IDENTITY; nb as usize]
    } else {
        (0..nr)
            .map(|i| qs_at(pf, field(rstart, QS as u32 * i)?))
            .collect::<Result<_>>()?
    };
    Ok(Skeleton {
        name,
        bones,
        reference_pose,
    })
}

fn u32_array(pf: &Packfile<'_>, at: u32, what: &'static str) -> Result<Vec<u32>> {
    let (start, n) = pf.array(at, 4, what)?;
    (0..n).map(|i| pf.u32(field(start, 4 * i)?, what)).collect()
}

fn count(v: i32, what: &str) -> Result<usize> {
    usize::try_from(v).map_err(|_| HkxError::Animation(format!("{what} {v}")))
}

/// Reads one animation; `budget` is the decoding work (bytes of spline
/// data) the rest of the file may still spend (see
/// [`SplineAnimation::decode`]).
fn read_animation(
    pf: &Packfile<'_>,
    at: u32,
    class: &str,
    budget: &mut usize,
) -> Result<Animation> {
    let duration = pf.f32(field(at, 20)?, "duration")?;
    let transform_tracks = count(pf.i32(field(at, 24)?, "tracks")?, "transform tracks")?;
    let float_tracks = count(pf.i32(field(at, 28)?, "tracks")?, "float tracks")?;
    // Every class: a track costs at least a 4-byte mask (spline) or a
    // 48-byte transform (interleaved), so the counts are bounded by the
    // data before anything is sized by them (`Skeleton::pose` allocates
    // one transform per track).
    let fits = transform_tracks
        .checked_mul(4)
        .and_then(|n| n.checked_add(float_tracks))
        .is_some_and(|n| n <= pf.data_len());
    if transform_tracks > MAX_TRACKS || float_tracks > MAX_TRACKS || !fits {
        return Err(HkxError::Animation(format!(
            "{transform_tracks} transform and {float_tracks} float tracks"
        )));
    }
    let data = match class {
        "hkaSplineCompressedAnimation" => {
            let params = SplineParams {
                transform_tracks,
                float_tracks,
                num_frames: count(pf.i32(field(at, 56)?, "numFrames")?, "frames")?,
                num_blocks: count(pf.i32(field(at, 60)?, "numBlocks")?, "blocks")?,
                max_frames_per_block: count(
                    pf.i32(field(at, 64)?, "maxFramesPerBlock")?,
                    "frames",
                )?,
                mask_and_quantization_size: count(
                    pf.i32(field(at, 68)?, "maskSize")?,
                    "mask size",
                )?,
                block_duration: pf.f32(field(at, 72)?, "blockDuration")?,
                frame_duration: pf.f32(field(at, 80)?, "frameDuration")?,
                duration,
            };
            let offsets = u32_array(pf, field(at, 88)?, "blockOffsets")?;
            let (dstart, dlen) = pf.array(field(at, 152)?, 1, "data")?;
            let bytes = pf.bytes(dstart, dlen as usize, "data")?;
            AnimationData::Spline(SplineAnimation::decode(params, &offsets, bytes, budget)?)
        }
        "hkaInterleavedUncompressedAnimation" => {
            let (start, n) = pf.array(field(at, 56)?, QS, "transforms")?;
            let whole = match (n as usize).checked_rem(transform_tracks) {
                Some(r) => r == 0,
                None => n == 0,
            };
            if !whole {
                return Err(HkxError::Animation(format!(
                    "{n} transforms for {transform_tracks} tracks"
                )));
            }
            let transforms = (0..n)
                .map(|i| qs_at(pf, field(start, QS as u32 * i)?))
                .collect::<Result<Vec<_>>>()?;
            let frames = transforms.len().checked_div(transform_tracks).unwrap_or(0);
            AnimationData::Interleaved { frames, transforms }
        }
        other => return Err(HkxError::UnknownClass(other.to_owned())),
    };
    Ok(Animation {
        duration,
        transform_tracks,
        float_tracks,
        data,
        annotation_tracks: read_annotations(pf, field(at, 40)?)?,
    })
}

/// Upper bound on the annotations of one track.
const MAX_ANNOTATIONS: u32 = 4096;

fn read_annotations(pf: &Packfile<'_>, at: u32) -> Result<Vec<AnnotationTrack>> {
    let (start, n) = pf.array(at, 24, "annotationTracks")?;
    if n as usize > MAX_TRACKS {
        return Err(HkxError::Animation(format!("{n} annotation tracks")));
    }
    (0..n)
        .map(|i| {
            let t = field(start, 24 * i)?;
            let (astart, na) = pf.array(field(t, 8)?, 16, "annotations")?;
            if na > MAX_ANNOTATIONS {
                return Err(HkxError::Animation(format!("{na} annotations")));
            }
            let annotations = (0..na)
                .map(|j| {
                    let a = field(astart, 16 * j)?;
                    Ok((
                        pf.f32(a, "annotation")?,
                        pf.string(field(a, 8)?).unwrap_or_default(),
                    ))
                })
                .collect::<Result<_>>()?;
            Ok(AnnotationTrack {
                name: pf.string(t).unwrap_or_default(),
                annotations,
            })
        })
        .collect()
}

fn read_binding(pf: &Packfile<'_>, at: u32, animations: &[u32]) -> Result<Binding> {
    let (start, n) = pf.array(field(at, 32)?, 2, "transformTrackToBoneIndices")?;
    let track_to_bone = (0..n)
        .map(|i| pf.i16(field(start, 2 * i)?, "transformTrackToBoneIndices"))
        .collect::<Result<_>>()?;
    let animation = pf
        .ptr(field(at, 24)?)
        .and_then(|p| animations.iter().position(|&a| a == p));
    Ok(Binding {
        skeleton_name: pf.string(field(at, 16)?),
        animation,
        track_to_bone,
        blend_hint: pf.u8(field(at, 64)?, "blendHint")? as i8,
    })
}

impl AnimationContainer {
    /// Reads the `hkaAnimationContainer` of a packfile.
    pub fn read(pf: &Packfile<'_>) -> Result<AnimationContainer> {
        let at = pf
            .find("hkaAnimationContainer")
            .ok_or(HkxError::Missing("hkaAnimationContainer"))?;
        let skeletons = pointer_array(pf, field(at, 16)?, "skeletons")?
            .into_iter()
            .map(|s| read_skeleton(pf, s))
            .collect::<Result<_>>()?;
        let anim_ptrs = pointer_array(pf, field(at, 32)?, "animations")?;
        // One decoding budget for the whole file: animations sharing their
        // data cannot multiply the work.
        let mut budget = pf.data_len();
        let animations = anim_ptrs
            .iter()
            .map(|&a| {
                let class = pf.class_at(a).unwrap_or("");
                read_animation(pf, a, class, &mut budget)
            })
            .collect::<Result<_>>()?;
        let bindings = pointer_array(pf, field(at, 48)?, "bindings")?
            .into_iter()
            .map(|b| read_binding(pf, b, &anim_ptrs))
            .collect::<Result<_>>()?;
        Ok(AnimationContainer {
            skeletons,
            animations,
            bindings,
        })
    }

    /// Parses `bytes` as a packfile and reads its container.
    pub fn parse(bytes: &[u8]) -> Result<AnimationContainer> {
        AnimationContainer::read(&Packfile::parse(bytes)?)
    }
}

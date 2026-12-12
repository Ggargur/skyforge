//! Paired animations: one file animating two characters together (a
//! killmove, a mount, a feeding).
//!
//! A paired file (`paired_*.hkx`) is bound to a skeleton named
//! `PairedRoot` and names every track (its annotation tracks, see
//! [`crate::AnnotationTrack`]): `PairedRoot`, then the second character's
//! root `2_` and its bones, each name prefixed `2_` (`2_NPC Root [Root]`,
//! ...), then the first character's root `NPC` and its bones under their
//! own names. On the 309 vanilla paired files the first character is the
//! one who acts (the killer, the rider) and `2_` the one acted on (the
//! victim, the horse); the animation data's clip triggers agree: the
//! events meant for the second character carry the same `2_` prefix
//! (`2_KillActor`, `2_Decapitate`).
//!
//! The two roots place the characters: the second stands where `2_` is
//! relative to `NPC` ([`support_offset`]; `NPC` is the identity in every
//! vanilla file, `2_` holds still over the clip in all but a few). Each
//! character's graph plays its own side: its tracks are bound to its
//! skeleton by name ([`track_bones`]), the roots left out (the characters
//! are placed by the offset, not by the tracks).

use crate::classes::{Animation, Skeleton};
use crate::spline::QsTransform;

/// The prefix of the second character's tracks and events.
pub const SUPPORT_PREFIX: &str = "2_";
/// The second character's root track.
pub const SUPPORT_ROOT: &str = "2_";
/// The first character's root track.
pub const LEAD_ROOT: &str = "NPC";
/// The root of the pair.
pub const PAIRED_ROOT: &str = "PairedRoot";

/// Whether `anim` animates two characters (it has a `2_` root track).
pub fn is_paired(anim: &Animation) -> bool {
    anim.track(SUPPORT_ROOT).is_some()
}

/// Where the second character stands relative to the first: a
/// translation in the first one's frame (game units, +y ahead of it, +z
/// up) and a turn about +z (radians, counterclockwise seen from above).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Offset {
    pub translation: [f32; 3],
    pub yaw: f32,
}

fn conj(q: [f32; 4]) -> [f32; 4] {
    [-q[0], -q[1], -q[2], q[3]]
}

fn mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let [ax, ay, az, aw] = a;
    let [bx, by, bz, bw] = b;
    [
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}

fn rotate(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let p = mul(mul(q, [v[0], v[1], v[2], 0.0]), conj(q));
    [p[0], p[1], p[2]]
}

/// [`Offset`] of the second character at `t` seconds (`None` for an
/// animation that is not paired). The first character's root is the
/// identity when the file has no `NPC` track.
pub fn support_offset(anim: &Animation, t: f32) -> Option<Offset> {
    let support = anim.track(SUPPORT_ROOT)?;
    let mut tracks = vec![QsTransform::IDENTITY; anim.transform_tracks];
    anim.sample(t, &mut tracks);
    let s = *tracks.get(support)?;
    let lead = anim
        .track(LEAD_ROOT)
        .and_then(|i| tracks.get(i).copied())
        .unwrap_or(QsTransform::IDENTITY);
    let inv = conj(lead.rotation);
    let d = [0, 1, 2].map(|i| s.translation[i] - lead.translation[i]);
    let translation = rotate(inv, d);
    // The turn of the second's +y in the first's frame.
    let ahead = rotate(mul(inv, s.rotation), [0.0, 1.0, 0.0]);
    let yaw = ahead[1].atan2(ahead[0]) - std::f32::consts::FRAC_PI_2;
    let yaw = (yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
    Some(Offset { translation, yaw })
}

/// The bone of `skeleton` each track of the paired `anim` drives for
/// one character: the second's (`support`: the tracks named `2_<bone>`)
/// or the first's (the tracks named `<bone>` without the prefix). The
/// roots (`PairedRoot`, `2_`, `NPC`) drive nothing. Names match
/// case-insensitively.
pub fn track_bones(anim: &Animation, skeleton: &Skeleton, support: bool) -> Vec<Option<usize>> {
    let bones: std::collections::HashMap<String, usize> = skeleton
        .bones
        .iter()
        .enumerate()
        .map(|(i, b)| (b.name.to_ascii_lowercase(), i))
        .collect();
    (0..anim.transform_tracks)
        .map(|i| {
            let name = anim.annotation_tracks.get(i)?.name.to_ascii_lowercase();
            if [PAIRED_ROOT, SUPPORT_ROOT, LEAD_ROOT]
                .iter()
                .any(|r| name.eq_ignore_ascii_case(r))
            {
                return None;
            }
            let own = match name.strip_prefix(SUPPORT_PREFIX) {
                Some(rest) if support => rest,
                None if !support => name.as_str(),
                _ => return None,
            };
            bones.get(own).copied()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classes::{AnimationContainer, AnnotationTrack, Bone};
    use crate::writer::{EncodedAnimation, write_named};

    fn named(names: &[&str]) -> Vec<AnnotationTrack> {
        names
            .iter()
            .map(|n| AnnotationTrack {
                name: (*n).to_owned(),
                annotations: Vec::new(),
            })
            .collect()
    }

    /// A one-frame pair: the second character 60 units ahead of the
    /// first, turned to face it; each with a root and a "Head".
    fn pair() -> Animation {
        let at = |t: [f32; 3], rotation: [f32; 4]| QsTransform {
            translation: t,
            rotation,
            scale: [1.0; 3],
        };
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let frame = vec![
            QsTransform::IDENTITY,
            at([0.0, 60.0, 0.0], [0.0, 0.0, 1.0, 0.0]),
            at([0.0, 0.0, 5.0], [0.0, 0.0, 0.0, 1.0]),
            at([1.0, 2.0, 3.0], [0.0, 0.0, half, half]),
            QsTransform::IDENTITY,
            at([0.0, 0.0, 7.0], [0.0, 0.0, 0.0, 1.0]),
            at([4.0, 5.0, 6.0], [half, 0.0, 0.0, half]),
        ];
        let mut transforms = frame.clone();
        transforms.extend(frame);
        let anim = EncodedAnimation::Interleaved {
            duration: 1.0,
            tracks: 7,
            transforms,
        };
        let names = named(&[
            "PairedRoot",
            "2_",
            "2_NPC Root [Root]",
            "2_Head",
            "NPC",
            "NPC Root [Root]",
            "Head",
        ]);
        let bytes = write_named(&[], &[(anim, names)], &[]);
        let c = AnimationContainer::parse(&bytes).unwrap();
        c.animations.into_iter().next().unwrap()
    }

    fn skeleton() -> Skeleton {
        let bone = |name: &str, parent| Bone {
            name: name.into(),
            parent,
            lock_translation: false,
        };
        Skeleton {
            name: "NPC Root [Root]".into(),
            bones: vec![bone("NPC Root [Root]", None), bone("HEAD", Some(0))],
            reference_pose: vec![QsTransform::IDENTITY; 2],
        }
    }

    #[test]
    fn the_track_names_are_read() {
        let a = pair();
        assert_eq!(a.annotation_tracks.len(), 7);
        assert_eq!(a.track("2_head"), Some(3));
        assert!(is_paired(&a));
    }

    #[test]
    fn the_second_stands_ahead_of_the_first_facing_it() {
        let o = support_offset(&pair(), 0.0).unwrap();
        assert!((o.translation[1] - 60.0).abs() < 1e-3, "{o:?}");
        assert!(o.translation[0].abs() < 1e-3 && o.translation[2].abs() < 1e-3);
        assert!((o.yaw.abs() - std::f32::consts::PI).abs() < 1e-3, "{o:?}");
    }

    #[test]
    fn each_side_binds_its_own_tracks_by_name() {
        let (a, s) = (pair(), skeleton());
        assert_eq!(
            track_bones(&a, &s, true),
            vec![None, None, Some(0), Some(1), None, None, None]
        );
        assert_eq!(
            track_bones(&a, &s, false),
            vec![None, None, None, None, None, Some(0), Some(1)]
        );
        // The victim's head turns with its own track, not the killer's.
        let (mut tracks, mut out) = (Vec::new(), Vec::new());
        let map = track_bones(&a, &s, true);
        s.pose_with(&a, &|t| map[t], 0.0, &mut tracks, &mut out);
        assert_eq!(out[1].translation, [1.0, 2.0, 3.0]);
        let map = track_bones(&a, &s, false);
        s.pose_with(&a, &|t| map[t], 0.0, &mut tracks, &mut out);
        assert_eq!(out[1].translation, [4.0, 5.0, 6.0]);
    }
}

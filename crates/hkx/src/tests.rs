//! Round trips through synthetic packfiles built by [`crate::writer`].

use crate::classes::{AnimationContainer, AnimationData, Binding, Bone, Skeleton};
use crate::error::HkxError;
use crate::packfile::Packfile;
use crate::quant::RotationFormat;
use crate::spline::QsTransform;
use crate::spline::SplineAnimation;
use crate::writer::{
    EncodedAnimation, EncodedSpline, encode_spline, write_animations, write_container,
};

fn quat_axis(axis: [f32; 3], angle: f32) -> [f32; 4] {
    let (s, c) = (angle * 0.5).sin_cos();
    [axis[0] * s, axis[1] * s, axis[2] * s, c]
}

fn skeleton() -> Skeleton {
    let names = [
        "NPC Root [Root]",
        "NPC Pelvis [Pelv]",
        "NPC Spine [Spn0]",
        "NPC L Thigh [LThg]",
    ];
    let parents = [None, Some(0), Some(1), Some(1)];
    Skeleton {
        name: "NPC Root [Root]".into(),
        bones: names
            .iter()
            .zip(parents)
            .map(|(n, p)| Bone {
                name: (*n).into(),
                parent: p,
                lock_translation: p.is_some(),
            })
            .collect(),
        reference_pose: (0..4)
            .map(|i| QsTransform {
                translation: [0.0, 1.5 * i as f32, 10.0 * i as f32],
                rotation: quat_axis([0.0, 0.0, 1.0], 0.1 * i as f32),
                scale: [1.0; 3],
            })
            .collect(),
    }
}

/// The known pose of track `t` at frame `f`: a swaying pelvis, a
/// rotating spine, a static thigh and an untouched root.
fn pose(f: usize, t: usize) -> QsTransform {
    let x = f as f32 / 10.0;
    match t {
        0 => QsTransform::IDENTITY,
        1 => QsTransform {
            translation: [x.sin() * 3.0, 0.0, 68.0 + x.cos()],
            rotation: quat_axis([1.0, 0.0, 0.0], 0.3 * x.sin()),
            scale: [1.0; 3],
        },
        2 => QsTransform {
            translation: [0.0, 0.0, 8.5],
            rotation: quat_axis([0.0, 0.6, 0.8], x * 0.7 - 1.0),
            scale: [1.0; 3],
        },
        _ => QsTransform {
            translation: [-7.0, 0.5, -3.0],
            rotation: quat_axis([0.0, 1.0, 0.0], 2.5),
            scale: [1.0, 1.0, 1.0],
        },
    }
}

fn frames(n: usize) -> Vec<Vec<QsTransform>> {
    (0..n)
        .map(|f| (0..4).map(|t| pose(f, t)).collect())
        .collect()
}

fn file(anim: &EncodedSpline, track_to_bone: Vec<i16>) -> Vec<u8> {
    write_container(
        &[skeleton()],
        std::slice::from_ref(anim),
        &[Binding {
            skeleton_name: Some("NPC Root [Root]".into()),
            animation: Some(0),
            track_to_bone,
            blend_hint: 0,
        }],
    )
}

fn assert_qs(a: &QsTransform, b: &QsTransform, tol: f32, what: &str) {
    for i in 0..3 {
        assert!(
            (a.translation[i] - b.translation[i]).abs() < 2e-4,
            "{what}: {a:?} vs {b:?}"
        );
        assert!(
            (a.scale[i] - b.scale[i]).abs() < tol,
            "{what}: {a:?} vs {b:?}"
        );
    }
    let d: f32 = a.rotation.iter().zip(&b.rotation).map(|(x, y)| x * y).sum();
    assert!(1.0 - d.abs() < tol, "{what}: {a:?} vs {b:?} (dot {d})");
}

#[test]
fn packfile_sections_and_fixups_parse() {
    let enc = encode_spline(&frames(30), 1.0 / 30.0, 16, RotationFormat::ThreeComp48, 1);
    let bytes = file(&enc, vec![]);
    let pf = Packfile::parse(&bytes).unwrap();
    assert_eq!(pf.version, "hk_2010.2.0-r1");
    assert_eq!(pf.contents, 0);
    let classes: Vec<_> = pf.objects().iter().map(|o| o.class.as_str()).collect();
    assert_eq!(
        classes,
        [
            "hkRootLevelContainer",
            "hkaAnimationContainer",
            "hkaSkeleton",
            "hkaSplineCompressedAnimation",
            "hkaAnimationBinding"
        ]
    );
    // The root's variant names its class and points at the container.
    let (variants, n) = pf.array(0, 24, "namedVariants").unwrap();
    assert_eq!(n, 1);
    assert_eq!(
        pf.string(variants + 8).as_deref(),
        Some("hkaAnimationContainer")
    );
    assert_eq!(pf.ptr(variants + 16), pf.find("hkaAnimationContainer"));
}

#[test]
fn skeleton_round_trips() {
    let enc = encode_spline(&frames(2), 0.1, 16, RotationFormat::ThreeComp40, 1);
    let c = AnimationContainer::parse(&file(&enc, vec![])).unwrap();
    assert_eq!(c.skeletons, [skeleton()]);
    assert_eq!(
        c.bindings[0].skeleton_name.as_deref(),
        Some("NPC Root [Root]")
    );
    assert_eq!(c.bindings[0].animation, Some(0));
}

/// Encode 47 frames in blocks of 16 (three full blocks sharing their
/// boundary frames, one short one), decode, and sample every frame.
#[test]
fn spline_animation_reproduces_its_frames() {
    let fr = frames(47);
    for (rot, tol) in [
        (RotationFormat::ThreeComp48, 1e-6),
        (RotationFormat::ThreeComp40, 2e-5),
        (RotationFormat::Polar32, 2e-4),
        (RotationFormat::Uncompressed, 1e-6),
    ] {
        let enc = encode_spline(&fr, 1.0 / 30.0, 16, rot, 1);
        assert_eq!(enc.params.num_blocks, 4);
        let c = AnimationContainer::parse(&file(&enc, vec![])).unwrap();
        let a = &c.animations[0];
        assert_eq!(a.transform_tracks, 4);
        assert!((a.duration - 46.0 / 30.0).abs() < 1e-6);
        let mut out = vec![QsTransform::IDENTITY; 4];
        for (f, want) in fr.iter().enumerate() {
            a.sample(f as f32 / 30.0, &mut out);
            for t in 0..4 {
                assert_qs(
                    &out[t],
                    &want[t],
                    tol,
                    &format!("{rot:?} frame {f} track {t}"),
                );
            }
        }
        // Between frames a degree-1 spline interpolates linearly.
        a.sample(10.5 / 30.0, &mut out);
        let mid = (fr[10][1].translation[0] + fr[11][1].translation[0]) / 2.0;
        assert!((out[1].translation[0] - mid).abs() < 1e-3);
    }
}

/// Cubic channels: the decode equals the B-spline of the same control
/// points, so the file layout and the evaluator agree.
#[test]
fn cubic_spline_channels_decode() {
    let fr = frames(20);
    let enc = encode_spline(&fr, 0.05, 20, RotationFormat::ThreeComp48, 3);
    let c = AnimationContainer::parse(&file(&enc, vec![])).unwrap();
    let AnimationData::Spline(s) = &c.animations[0].data else {
        panic!("spline expected");
    };
    let track = &s.blocks[0][1];
    let crate::spline::Channel::Spline(sp) = &track.translation else {
        panic!("translation spline expected");
    };
    assert_eq!(sp.degree, 3);
    assert_eq!(sp.points.len(), 20);
    assert_eq!(sp.knots.len(), 24);
    // Clamped: the ends interpolate the first and last frames.
    let mut out = vec![QsTransform::IDENTITY; 4];
    c.animations[0].sample(0.0, &mut out);
    assert_qs(&out[1], &fr[0][1], 1e-5, "start");
    c.animations[0].sample(19.0 * 0.05, &mut out);
    assert_qs(&out[1], &fr[19][1], 1e-5, "end");
    // Static tracks are exact everywhere.
    c.animations[0].sample(0.33, &mut out);
    assert_qs(&out[3], &fr[0][3], 1e-6, "static");
    assert_eq!(out[0], QsTransform::IDENTITY);
}

#[test]
fn binding_maps_tracks_to_bones() {
    let enc = encode_spline(&frames(3), 0.1, 16, RotationFormat::ThreeComp48, 1);
    let c = AnimationContainer::parse(&file(&enc, vec![0, 1, 3, 2])).unwrap();
    let b = &c.bindings[0];
    assert_eq!(b.bone(2), Some(3));
    assert_eq!(b.bone(4), None);
    assert_eq!(crate::Binding::default().bone(7), Some(7), "identity");
}

#[test]
fn hostile_inputs_fail_cleanly() {
    let enc = encode_spline(&frames(47), 1.0 / 30.0, 16, RotationFormat::ThreeComp40, 3);
    let bytes = file(&enc, vec![]);
    // Every truncation and many single-byte corruptions: errors, no
    // panics, no runaway allocation.
    for n in (0..bytes.len()).step_by(7) {
        let _ = AnimationContainer::parse(&bytes[..n]);
    }
    for i in 0..bytes.len() {
        for v in [0x00, 0xFF, 0x7F, 0x80] {
            let mut b = bytes.clone();
            b[i] = v;
            if let Ok(c) = AnimationContainer::parse(&b) {
                let mut out = vec![QsTransform::IDENTITY; 8];
                for a in &c.animations {
                    for k in 0..5 {
                        a.sample(k as f32 * 0.4 - 0.2, &mut out);
                    }
                }
            }
        }
    }
    assert!(matches!(
        AnimationContainer::parse(b"junk"),
        Err(HkxError::Truncated { .. })
    ));
    let mut wrong = bytes.clone();
    wrong[16] = 4;
    assert!(matches!(
        AnimationContainer::parse(&wrong),
        Err(HkxError::Unsupported(_))
    ));
}

#[test]
fn pose_keeps_locked_translations_and_unbound_bones() {
    let fr = frames(10);
    let enc = encode_spline(&fr, 0.1, 16, RotationFormat::ThreeComp48, 1);
    // Tracks 0..3 drive bones 0, 1, 2; track 3 drives nothing, so bone 3
    // keeps its reference pose.
    let c = AnimationContainer::parse(&file(&enc, vec![0, 1, 2, -1])).unwrap();
    let s = &c.skeletons[0];
    let (mut scratch, mut pose) = (Vec::new(), Vec::new());
    s.pose(
        &c.animations[0],
        &c.bindings[0],
        0.3,
        &mut scratch,
        &mut pose,
    );
    assert_eq!(pose.len(), 4);
    // Bone 0 is unlocked: the track's translation.
    assert_qs(&pose[0], &fr[3][0], 1e-6, "root");
    // Bone 1 is locked: the track's rotation, the reference translation.
    assert_eq!(pose[1].translation, s.reference_pose[1].translation);
    let d: f32 = pose[1]
        .rotation
        .iter()
        .zip(&fr[3][1].rotation)
        .map(|(a, b)| a * b)
        .sum();
    assert!(1.0 - d.abs() < 1e-6);
    assert_eq!(pose[3], s.reference_pose[3]);
}

/// The `__data__` section: absolute start and the absolute bounds of its
/// local, global and virtual fixup tables.
fn data_tables(bytes: &[u8]) -> (usize, [(usize, usize); 3]) {
    let h = 64 + 2 * 48;
    let u = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    let start = u(h + 20);
    let o = [u(h + 24), u(h + 28), u(h + 32), u(h + 36)];
    (
        start,
        [
            (start + o[0], start + o[1]),
            (start + o[1], start + o[2]),
            (start + o[2], start + o[3]),
        ],
    )
}

/// Regression: fixup sources and targets near `u32::MAX` used to
/// overflow member offsets (a panic in debug builds). Every field of
/// every fixup set to such values must give an error, never a panic.
#[test]
fn fixups_out_of_range_are_rejected() {
    let enc = encode_spline(&frames(20), 0.1, 16, RotationFormat::ThreeComp40, 1);
    let bytes = file(&enc, vec![0, 1, 2, 3]);
    let (_, tables) = data_tables(&bytes);
    let data_len = Packfile::parse(&bytes).unwrap().data_len() as u32;
    let mut tried = 0;
    for (k, (lo, hi)) in tables.into_iter().enumerate() {
        let entry = if k == 0 { 8 } else { 12 };
        for e in (lo..hi).step_by(entry) {
            if bytes[e..e + 4] == [0xFF; 4] {
                continue; // padding
            }
            for field in (0..entry).step_by(4) {
                if k > 0 && field == 4 {
                    continue; // the section index
                }
                for v in [
                    u32::MAX - 1,
                    u32::MAX - 8,
                    u32::MAX - 100,
                    0x8000_0000,
                    data_len,
                ] {
                    let mut b = bytes.clone();
                    b[e + field..e + field + 4].copy_from_slice(&v.to_le_bytes());
                    tried += 1;
                    match Packfile::parse(&b) {
                        Err(HkxError::Malformed(_)) => {}
                        Err(e) => panic!("{e}"),
                        Ok(_) if k == 2 && field == 8 => {} // a class name offset
                        Ok(_) => panic!("fixup field {field} = {v:#x} accepted"),
                    }
                    let _ = AnimationContainer::parse(&b);
                }
            }
        }
    }
    assert!(tried > 100);
}

/// Patches the `i32` at member `offset` of the first object of `class`.
fn patch(bytes: &[u8], class: &str, offset: u32, v: i32) -> Vec<u8> {
    let (start, _) = data_tables(bytes);
    let at = Packfile::parse(bytes).unwrap().find(class).unwrap() + offset;
    let mut b = bytes.to_vec();
    let at = start + at as usize;
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    b
}

/// Track counts are capped for every animation class before anything is
/// sized by them (`Skeleton::pose` allocates one transform per track).
#[test]
fn huge_track_counts_are_rejected_for_every_class() {
    let enc = encode_spline(&frames(10), 0.1, 16, RotationFormat::ThreeComp48, 1);
    let inter = EncodedAnimation::Interleaved {
        duration: 0.9,
        tracks: 4,
        transforms: frames(10).concat(),
    };
    for (class, bytes) in [
        ("hkaSplineCompressedAnimation", file(&enc, vec![])),
        (
            "hkaInterleavedUncompressedAnimation",
            write_animations(&[skeleton()], &[inter], &[]),
        ),
    ] {
        assert!(AnimationContainer::parse(&bytes).is_ok());
        for (offset, v) in [
            (24, i32::MAX),
            (24, 1 << 26),
            (24, 5000),
            (28, i32::MAX),
            (24, -1),
        ] {
            let b = patch(&bytes, class, offset, v);
            assert!(
                matches!(AnimationContainer::parse(&b), Err(HkxError::Animation(_))),
                "{class}: tracks at {offset} = {v}"
            );
        }
    }
}

#[test]
fn interleaved_animation_samples_its_frames() {
    let fr = frames(10);
    let inter = EncodedAnimation::Interleaved {
        duration: 0.9,
        tracks: 4,
        transforms: fr.concat(),
    };
    let c = AnimationContainer::parse(&write_animations(&[skeleton()], &[inter], &[])).unwrap();
    let a = &c.animations[0];
    assert!(matches!(
        a.data,
        AnimationData::Interleaved { frames: 10, .. }
    ));
    let mut out = vec![QsTransform::IDENTITY; 4];
    for (f, want) in fr.iter().enumerate() {
        a.sample(f as f32 * 0.1, &mut out);
        for t in 0..4 {
            assert_qs(&out[t], &want[t], 1e-6, &format!("frame {f} track {t}"));
        }
    }
    // Half way between frames 2 and 3: translations interpolate linearly.
    a.sample(0.25, &mut out);
    let mid = (fr[2][1].translation[0] + fr[3][1].translation[0]) / 2.0;
    assert!((out[1].translation[0] - mid).abs() < 1e-5);
    // Transforms that are not a whole number of frames are rejected.
    let bad = EncodedAnimation::Interleaved {
        duration: 0.9,
        tracks: 3,
        transforms: fr.concat(),
    };
    let r = AnimationContainer::parse(&write_animations(&[], &[bad], &[]));
    assert!(matches!(r, Err(HkxError::Animation(_))));
}

/// The decoding budget is shared by every animation of a file: data
/// decoded twice (shared blocks or arrays) runs out of it.
#[test]
fn decode_budget_is_shared() {
    let enc = encode_spline(&frames(47), 1.0 / 30.0, 16, RotationFormat::ThreeComp40, 1);
    let mut budget = enc.data.len();
    assert!(
        SplineAnimation::decode(enc.params, &enc.block_offsets, &enc.data, &mut budget).is_ok()
    );
    assert!(budget < enc.data.len() / 8, "{budget} left");
    let again = SplineAnimation::decode(enc.params, &enc.block_offsets, &enc.data, &mut budget);
    assert!(matches!(again, Err(HkxError::Animation(_))));
    // Every block pointing at the first block's bytes.
    let same = vec![enc.block_offsets[0]; enc.block_offsets.len()];
    let mut budget = enc.data.len() / 2;
    assert!(SplineAnimation::decode(enc.params, &same, &enc.data, &mut budget).is_err());
}

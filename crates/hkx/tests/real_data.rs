//! Checks against the vanilla data; never run in CI:
//! `SKYRIM_DATA=... cargo test -p sky-hkx --release --test real_data -- --ignored --nocapture`

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use sky_hkx::{AnimationContainer, AnimationData, HkxError, Packfile, QsTransform};
use sky_nif::{NiNode, Nif};
use sky_vfs::Vfs;

fn vfs() -> Vfs {
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    Vfs::builder()
        .archive(data.join("Skyrim - Meshes0.bsa"))
        .archive(data.join("Skyrim - Meshes1.bsa"))
        .archive(data.join("Skyrim - Animations.bsa"))
        .build()
        .expect("vfs")
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn parses_every_vanilla_hkx() {
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    let vfs = Vfs::builder()
        .archive(data.join("Skyrim - Animations.bsa"))
        .build()
        .expect("vfs");
    let paths: Vec<String> = vfs
        .list("")
        .filter(|p| p.ends_with(".hkx"))
        .map(str::to_owned)
        .collect();
    let (mut animations, mut skeletons, mut behaviors, mut failed) = (0, 0, 0, 0);
    let mut unknown: BTreeMap<String, usize> = BTreeMap::new();
    let mut classes: BTreeMap<String, usize> = BTreeMap::new();
    let mut errors: BTreeMap<String, usize> = BTreeMap::new();
    let mut decode = Vec::new();
    let mut misaligned_blocks = 0;
    // Animations using each rotation format (RotationFormat::bits order).
    let mut formats = [0usize; 6];
    for p in &paths {
        let bytes = vfs.read(p).expect("read");
        let pf = match Packfile::parse(&bytes) {
            Ok(pf) => pf,
            Err(e) => {
                failed += 1;
                *errors
                    .entry(format!("{e}").chars().take(60).collect())
                    .or_default() += 1;
                continue;
            }
        };
        for o in pf.objects() {
            *classes.entry(o.class.clone()).or_default() += 1;
        }
        if pf.find("hkaAnimationContainer").is_none() {
            behaviors += 1;
            continue;
        }
        let t = Instant::now();
        match AnimationContainer::read(&pf) {
            Ok(c) => {
                let dt = t.elapsed();
                skeletons += c.skeletons.len();
                if !c.animations.is_empty() {
                    animations += c.animations.len();
                    decode.push((dt, p.clone()));
                }
                for a in &c.animations {
                    if let AnimationData::Spline(s) = &a.data {
                        for (f, n) in formats.iter_mut().enumerate() {
                            *n += usize::from(s.rotation_formats & (1 << f) != 0);
                        }
                    }
                    if let AnimationData::Spline(s) = &a.data
                        && s.params.float_tracks == 0
                    {
                        // Each block's data ends where the next starts
                        // (up to the 16-byte block alignment).
                        for w in s.block_spans.windows(2) {
                            if !(w[0].1 <= w[1].0 && w[1].0 - w[0].1 < 16) {
                                misaligned_blocks += 1;
                            }
                        }
                    }
                }
            }
            Err(HkxError::UnknownClass(c)) => {
                *unknown.entry(c).or_default() += 1;
            }
            Err(e) => {
                failed += 1;
                if failed <= 10 {
                    println!("  {p}: {e}");
                }
                *errors
                    .entry(format!("{e}").chars().take(60).collect())
                    .or_default() += 1;
            }
        }
    }
    decode.sort();
    let total: Duration = decode.iter().map(|d| d.0).sum();
    println!(
        "{} files: {animations} animations, {skeletons} skeletons, {behaviors} without an animation container, {failed} failed, unknown animation classes {unknown:?}",
        paths.len()
    );
    println!("errors: {errors:?}");
    println!("classes: {classes:?}");
    if let Some(last) = decode.last() {
        println!(
            "decode per animation file: mean {:?}, median {:?}, max {:?} ({})",
            total / decode.len() as u32,
            decode[decode.len() / 2].0,
            last.0,
            last.1
        );
    }
    println!("blocks not ending where the next starts: {misaligned_blocks}");
    println!(
        "animations by rotation format [polar32, 40, 48, 24, straight16, uncompressed]: {formats:?}"
    );
    assert_eq!(failed, 0);
    assert_eq!(misaligned_blocks, 0);
}

/// NIF skeleton: node name -> local translation and rotation rows.
fn nif_skeleton(bytes: &[u8]) -> HashMap<String, ([f32; 3], [[f32; 3]; 3])> {
    let nif = Nif::parse(bytes).expect("nif");
    let mut out = HashMap::new();
    for v in nif.walk() {
        if let Some(n) = nif.get::<NiNode>(v.index)
            && let Some(name) = n.av.name()
        {
            let t = n.av.transform;
            out.entry(name.to_owned())
                .or_insert((t.translation, t.rotation));
        }
    }
    out
}

/// Rotation matrix rows of `[x, y, z, w]` (column vectors).
fn quat_rows(q: [f32; 4]) -> [[f32; 3]; 3] {
    let [x, y, z, w] = q;
    [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - z * w),
            2.0 * (x * z + y * w),
        ],
        [
            2.0 * (x * y + z * w),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - x * w),
        ],
        [
            2.0 * (x * z - y * w),
            2.0 * (y * z + x * w),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ]
}

fn len(v: [f32; 3]) -> f32 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn idle_decodes_against_the_skeleton() {
    let vfs = vfs();
    for (skel, nif, idle) in [
        (
            "meshes/actors/character/character assets/skeleton.hkx",
            "meshes/actors/character/character assets/skeleton.nif",
            "meshes/actors/character/animations/male/mt_idle.hkx",
        ),
        (
            "meshes/actors/character/character assets female/skeleton_female.hkx",
            "meshes/actors/character/character assets female/skeleton_female.nif",
            "meshes/actors/character/animations/female/mt_idle.hkx",
        ),
    ] {
        let sk = AnimationContainer::parse(&vfs.read(skel).expect("skeleton")).expect("parse");
        let s = &sk.skeletons[0];
        let t = Instant::now();
        let anim_file = AnimationContainer::parse(&vfs.read(idle).expect("idle")).expect("idle");
        let dt = t.elapsed();
        let a = &anim_file.animations[0];
        let b = &anim_file.bindings[0];
        let nif = nif_skeleton(&vfs.read(nif).expect("nif"));
        println!(
            "{idle}: {} bones, {} tracks, {:.2}s, decoded in {dt:?}, binding {:?} of {} bones",
            s.bones.len(),
            a.transform_tracks,
            a.duration,
            b.skeleton_name,
            b.track_to_bone.len()
        );
        if let AnimationData::Spline(sp) = &a.data {
            println!("  {:?}", sp.params);
        }
        // Reference pose: same bone lengths as the NIF skeleton.
        let mut matched = 0;
        let mut missing = Vec::new();
        for (bone, rp) in s.bones.iter().zip(&s.reference_pose) {
            if !nif.contains_key(&bone.name) {
                missing.push(bone.name.as_str());
            }
            if let Some(&(nt, nr)) = nif.get(&bone.name) {
                matched += 1;
                // Same rotation: the NIF's rows are the rows of the
                // quaternion's matrix (column-vector convention).
                let qr = quat_rows(rp.rotation);
                for r in 0..3 {
                    for c in 0..3 {
                        assert!(
                            (qr[r][c] - nr[r][c]).abs() < 1e-3,
                            "{}: quat {qr:?} nif {nr:?}",
                            bone.name
                        );
                    }
                }
                assert!(
                    (len(rp.translation) - len(nt)).abs() < 0.01,
                    "{}: hkx {:?} nif {nt:?}",
                    bone.name,
                    rp.translation
                );
            }
        }
        let locked: Vec<&str> = s
            .bones
            .iter()
            .filter(|b| b.lock_translation)
            .map(|b| b.name.as_str())
            .collect();
        println!("  {} bones with locked translation", locked.len());
        println!(
            "  {matched} of {} bones in the NIF; not in it: {missing:?}",
            s.bones.len()
        );
        assert!(matched * 10 >= s.bones.len() * 9);
        // The idle over its whole length: unit rotations; the raw tracks
        // keep the reference limb lengths (male: authored on this
        // skeleton), and the posed skeleton keeps them for every locked
        // bone (female: authored on male proportions, see `Skeleton::pose`).
        let mut out = vec![QsTransform::IDENTITY; a.transform_tracks];
        let (mut pose, mut scratch) = (Vec::new(), Vec::new());
        let mut worst: f32 = 0.0;
        let mut worst_bone = String::new();
        let mut worst_posed: f32 = 0.0;
        let steps = 200;
        let mut sampling = Duration::ZERO;
        for k in 0..=steps {
            let at = a.duration * k as f32 / steps as f32;
            let t = Instant::now();
            s.pose(a, b, at, &mut scratch, &mut pose);
            sampling += t.elapsed();
            a.sample(at, &mut out);
            for (track, q) in out.iter().enumerate() {
                let l: f32 = q.rotation.iter().map(|c| c * c).sum();
                assert!((l - 1.0).abs() < 1e-3, "track {track}: {q:?}");
                let Some(bone) = b.bone(track) else { continue };
                // Limbs, spine, neck, head and fingers; the COM sways and
                // helper bones (pauldrons, camera, weapon) slide.
                let name = &s.bones[bone].name;
                let limb = [
                    "Thigh", "Calf", "Foot", "Toe", "UpperArm", "Forearm", "Hand", "Finger",
                    "Spine", "Neck", "Head", "Clavicle", "Pelvis",
                ];
                if !limb.iter().any(|l| name.contains(l)) || name.contains("Twist") {
                    continue;
                }
                let rl = len(s.reference_pose[bone].translation);
                let d = (len(q.translation) - rl).abs();
                if d > worst {
                    worst = d;
                    worst_bone = name.clone();
                }
            }
            for (bone, q) in s.bones.iter().zip(&pose) {
                if let (true, Some(&(nt, _))) = (bone.lock_translation, nif.get(&bone.name)) {
                    worst_posed = worst_posed.max((len(q.translation) - len(nt)).abs());
                }
            }
        }
        let per = sampling / (steps + 1);
        println!(
            "  posed in {per:?} per frame; raw tracks: worst limb length change {worst:.4} ({worst_bone}); posed: {worst_posed:.4}"
        );
        // The idle loops: its last pose is its first.
        let mut first = vec![QsTransform::IDENTITY; a.transform_tracks];
        a.sample(0.0, &mut first);
        a.sample(a.duration, &mut out);
        for (x, y) in first.iter().zip(&out) {
            let d: f32 = x.rotation.iter().zip(&y.rotation).map(|(p, q)| p * q).sum();
            assert!(1.0 - d.abs() < 1e-4, "{x:?} vs {y:?}");
        }
        assert!(
            worst_posed < 0.01,
            "posed bone lengths change by {worst_posed}"
        );
        if idle.contains("/male/") {
            assert!(worst < 0.01, "bone lengths change by {worst}");
        }
    }
}

//! Additive clips of the vanilla human graphs on the real data (the
//! standing graph plays `mt_idle_skinny` and friends, whose binding blend
//! hint is additive; blended as poses they T-posed every actor).
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game --release \
//!     --test additive_real -- --ignored --nocapture
//! ```

use std::path::PathBuf;
use std::sync::Arc;

use glam::{Mat4, Vec3};
use sky_game::animation::{Animator, vfs_projects};
use sky_hkx::AnimationContainer;
use sky_hkx::graph::ClipSample;
use sky_render::anim::{PoseScratch, Rig};
use sky_render::skin::Skeleton;
use sky_vfs::Vfs;

const DT: f32 = 1.0 / 30.0;

fn vfs() -> Option<Arc<Vfs>> {
    let data = PathBuf::from(std::env::var_os("SKYRIM_DATA")?);
    Some(Arc::new(
        Vfs::builder()
            .archive(data.join("Skyrim - Meshes0.bsa"))
            .archive(data.join("Skyrim - Meshes1.bsa"))
            .archive(data.join("Skyrim - Animations.bsa"))
            .build()
            .expect("vfs"),
    ))
}

/// A standing actor of `project` posed for `seconds`: the clips and the
/// node → root transforms of its skeleton NIF, blending with `keep`
/// deciding which layers (by the clip's blend hint) are used.
fn stand(
    vfs: &Arc<Vfs>,
    project: &str,
    skeleton: &str,
    body_weight: f32,
    keep: impl Fn(bool) -> bool,
) -> (Vec<Layer>, Skeleton, Vec<Mat4>, Animator) {
    let proj = vfs_projects(Arc::clone(vfs))(project).expect("project");
    let mut a = Animator::new(Arc::clone(&proj), 0.0);
    a.set_body_weight(body_weight);
    for _ in 0..(3.0 / DT) as usize {
        a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    }
    let read = |p: &str| vfs.read(p).ok().map(|b| b.to_vec());
    let nif = Skeleton::from_nif_bytes(&read(skeleton).expect("skeleton nif")).expect("nif");
    let rig = Arc::new(
        AnimationContainer::parse(&read(&proj.rig_path()).expect("rig")).expect("rig hkx"),
    );
    let clips: Vec<(Arc<AnimationContainer>, ClipSample)> = a
        .clips()
        .iter()
        .map(|c| {
            let path = proj.animation_path(c.animation).expect("clip path");
            let hkx = read(&path).unwrap_or_else(|| panic!("{path}"));
            (Arc::new(AnimationContainer::parse(&hkx).expect("clip")), *c)
        })
        .collect();
    let additive = |c: &AnimationContainer| c.bindings.first().is_some_and(|b| b.blend_hint != 0);
    let info = clips
        .iter()
        .map(|(c, s)| Layer {
            additive: additive(c),
            raw_weight: s.raw_weight,
        })
        .collect();
    let first = Arc::clone(&clips.first().expect("a clip plays").0);
    let rig = Rig::new(&nif, rig, first, "x").expect("rig binds");
    let layers: Vec<sky_render::anim::Layer<'_>> = clips
        .iter()
        .filter(|(c, _)| keep(additive(c)))
        .map(|(c, s)| sky_render::anim::Layer {
            clip: c,
            time: s.time,
            weight: s.weight,
            raw_weight: s.raw_weight,
            bones: s.mask.map(|k| proj.bone_weights(k)),
        })
        .collect();
    let mut world = Vec::new();
    rig.blend(&nif, &layers, &mut PoseScratch::default(), &mut world);
    (info, nif, world, a)
}

/// What the graph plays of a clip.
struct Layer {
    additive: bool,
    raw_weight: f32,
}

fn at(nif: &Skeleton, world: &[Mat4], name: &str) -> Vec3 {
    world[nif.index[name]].transform_point3(Vec3::ZERO)
}

const CASES: [(&str, &str); 2] = [
    (
        "meshes/actors/character/defaultmale.hkx",
        "meshes/actors/character/character assets/skeleton.nif",
    ),
    (
        "meshes/actors/character/defaultfemale.hkx",
        "meshes/actors/character/character assets female/skeleton_female.nif",
    ),
];

const UPPER: &str = "npc l upperarm [luar]";
const HAND: &str = "npc l hand [lhnd]";

/// The body build reaches the graph: `weapAdj` is the weight, and the
/// graph's expressions turn it into the weights of the skinny (0 to 0.5)
/// and muscular (0.5 to 1) clips.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_body_weight_picks_the_additive_body_clips() {
    let Some(vfs) = vfs() else { return };
    for (project, skeleton) in CASES {
        for (weight, skinny, muscular) in [(0.0, 1.0, 0.0), (0.5, 0.5, 0.5), (1.0, 0.0, 1.0)] {
            let (layers, _, _, a) = stand(&vfs, project, skeleton, weight, |_| true);
            let var = |n: &str| a.variable(n).unwrap_or(-1.0);
            assert!(
                (var("weapAdj") - weight / 2.0).abs() < 1e-6,
                "{project} {weight}"
            );
            assert!(
                (var("bodyMorphWeight") - skinny).abs() < 1e-4,
                "{project} {weight}: {}",
                var("bodyMorphWeight")
            );
            assert!(
                (var("bodyMorphMuscular") - muscular).abs() < 1e-4,
                "{project} {weight}: {}",
                var("bodyMorphMuscular")
            );
            let on = layers.iter().filter(|l| l.additive).count();
            eprintln!("{project} weight {weight}: {on} additive layers");
        }
    }
}

/// A standing actor is not in the bind pose (arms down, not out), the
/// additive clips adjust the pose a little (deltas on the normal clips'
/// blend) instead of replacing it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn standing_actors_are_posed_with_the_additive_clips_as_deltas() {
    let Some(vfs) = vfs() else { return };
    for (project, skeleton) in CASES {
        for weight in [0.0, 0.5, 1.0] {
            let (layers, nif, world, _) = stand(&vfs, project, skeleton, weight, |_| true);
            let (_, _, plain, _) = stand(&vfs, project, skeleton, weight, |additive| !additive);
            let additive: Vec<_> = layers.iter().filter(|l| l.additive).collect();
            let (up, hand) = (at(&nif, &world, UPPER), at(&nif, &world, HAND));
            eprintln!(
                "{project} {weight}: upper {up} hand {hand}, {} additive",
                additive.len()
            );
            // Arms down: the hand well below the shoulder (a T-pose has
            // it level with it).
            assert!(up.z - hand.z > 25.0, "{project} {weight}: {up} {hand}");
            // The additive clips change the pose by a little...
            let moved = hand.distance(at(&nif, &plain, HAND));
            assert!(moved < 6.0, "{project} {weight}: moved {moved}");
            if additive.is_empty() {
                assert!(moved < 1e-4, "{project} {weight}: {moved}");
            } else {
                // ...at the weight the graph gave them, not a share.
                assert!(moved > 0.05, "{project} {weight}: {moved}");
                assert!(additive.iter().all(|l| l.raw_weight > 0.45));
            }
        }
    }
}

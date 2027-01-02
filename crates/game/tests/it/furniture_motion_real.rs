//! Every enter and exit clip the idle tree picks, for the furniture of
//! the load order and the graphs of its races, moves the root within
//! `MAX_ROOT_OFFSET`: past it the actor would not be placed by the clip.
//! One in a hurry gets out of each that has a quick exit.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it furniture_motion_real:: -- --ignored --nocapture
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use glam::Vec3;
use sky_ai::furniture::{MarkerUse, Side};
use sky_game::animation::{Animator, MAX_ROOT_OFFSET, PoseEvents, vfs_projects};
use sky_game::furniture::{FurnitureRecord, vfs_markers};
use sky_game::idles::{FurnitureAsk, IdleTree, project_behavior};
use sky_loadorder::GlobalFormId;
use sky_world::World;
use sky_world::actors::{ActorRecords, Form};

const DT: f32 = 1.0 / 30.0;

/// The `MODL` of a base object, as a `meshes/` path.
fn model(world: &World<'_>, base: GlobalFormId) -> Option<String> {
    let record = world.record(base)?.ok()?;
    let sub = record
        .subrecords()
        .ok()?
        .filter_map(Result::ok)
        .find(|s| &s.signature.0 == b"MODL")?;
    let path = sky_records::field::text(sub.data);
    Some(sky_vfs::normalize_path(&format!("meshes/{path}")))
}

/// How far the root motion of any clip playing goes from where the
/// placement starts: an enter is placed back from its clip's end.
fn reach(a: &Animator, entering: bool) -> (f32, u32) {
    let p = a.project();
    let mut far = (0.0_f32, 0);
    for c in a.clips() {
        let Some(m) = p.motion(c.animation) else {
            continue;
        };
        let end = m
            .translations
            .last()
            .map_or(Vec3::ZERO, |k| Vec3::from(k.1));
        let from = if entering { end } else { Vec3::ZERO };
        for k in m.translations.iter().map(|k| Vec3::from(k.1)) {
            let d = k.distance(from);
            if d > far.0 {
                far = (d, c.animation);
            }
        }
    }
    far
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn no_furniture_clip_goes_past_the_root_motion_limit() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let setup =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("load");
    let world = &setup.world;
    let tree = IdleTree::read(world);
    let markers = vfs_markers(Arc::clone(&setup.vfs));
    let projects = vfs_projects(Arc::clone(&setup.vfs));

    // Each kind of furniture once: what the idle tree can tell apart.
    let mut furniture = BTreeSet::new();
    for base in world.ids_with_signature(*b"FURN") {
        let (Some(path), Some(record)) = (model(world, base), FurnitureRecord::read(world, base))
        else {
            continue;
        };
        let bedroll = path.contains("bedroll");
        for m in record.markers(&markers(&path)) {
            let Some(kind) = MarkerUse::from_animation_type(m.animation_type) else {
                continue;
            };
            for side in [Side::Front, Side::Behind, Side::Right, Side::Left, Side::Up] {
                if m.entry_bits & side.bit() != 0 {
                    let mut keywords = record.keywords.clone();
                    keywords.sort();
                    furniture.insert((keywords, kind.animation_type(), side.bit(), bedroll));
                }
            }
        }
    }
    let graphs: BTreeSet<String> = world
        .ids_with_signature(*b"RACE")
        .into_iter()
        .filter_map(|id| match ActorRecords::form(&**world, id) {
            Some(Form::Race(r)) => Some(r.behaviors),
            _ => None,
        })
        .flatten()
        .flatten()
        .collect();

    let mut played = BTreeSet::new();
    let mut farthest: BTreeMap<String, f32> = BTreeMap::new();
    let mut hurried = BTreeSet::new();
    let actor = GlobalFormId::new(0, 0x19DF0);
    for path in &graphs {
        let Some(project) = projects(path) else {
            continue;
        };
        let behavior = project_behavior(&project);
        for (keywords, anim_type, entry, bedroll) in &furniture {
            let ask = FurnitureAsk {
                actor_keywords: Vec::new(),
                actor,
                furniture: GlobalFormId::new(0, 0x800),
                keywords: keywords.clone(),
                anim_type: *anim_type,
                entry: *entry,
                child: false,
            };
            let Some((enter, exit)) = tree.furniture_events(&behavior, &ask) else {
                continue;
            };
            if !played.insert((path.clone(), enter.clone(), exit.clone())) {
                continue;
            }
            let kind = MarkerUse::from_animation_type(*anim_type).expect("a marker use");
            let pose = Some((kind, Side::from_entry_bits(*entry), *bedroll));
            let mut a = Animator::new(Arc::clone(&project), 0.0);
            a.update(Vec3::X * -100.0, 0.0, 0.0, None, DT);
            a.set_pose_events(Some(PoseEvents {
                quick_exit: None,
                enter: enter.clone(),
                exit: exit.clone(),
                instant: None,
            }));
            // People's quick exit, where the tree has one: a coffin's
            // is the bed's, which only a bed's states take.
            let quick_exit = tree
                .quick_exit(&behavior, &ask)
                .filter(|_| behavior.starts_with("actors/character/"));
            if let Some(quick) = quick_exit {
                let mut b = Animator::new(Arc::clone(&project), 0.0);
                b.update(Vec3::X * -100.0, 0.0, 0.0, None, DT);
                b.set_pose_events(Some(PoseEvents {
                    quick_exit: Some(quick),
                    enter: enter.clone(),
                    exit: exit.clone(),
                    instant: None,
                }));
                for _ in 0..(15.0 / DT) as usize {
                    b.update(Vec3::ZERO, 0.0, 0.0, pose, DT);
                }
                b.hurry();
                for _ in 0..(8.0 / DT) as usize {
                    b.update(Vec3::ZERO, 0.0, 0.0, None, DT);
                }
                assert!(!b.busy(), "{path} {enter}: {:?}", b.states());
                hurried.insert(enter.clone());
            }
            for (held, entering) in [(pose, true), (None, false)] {
                for _ in 0..(15.0 / DT) as usize {
                    a.update(Vec3::ZERO, 0.0, 0.0, held, DT);
                    let (far, animation) = reach(&a, entering);
                    if far > 0.0 {
                        let clip = a.project().animation_path(animation).unwrap_or_default();
                        let most = farthest.entry(clip.to_ascii_lowercase()).or_default();
                        *most = most.max(far);
                    }
                }
            }
        }
    }
    let mut far: Vec<(&String, &f32)> = farthest.iter().filter(|(_, d)| **d > 200.0).collect();
    far.sort_by(|a, b| b.1.total_cmp(a.1));
    eprintln!(
        "{} graphs, {} event pairs, {} clips; past 200 units: {far:#?}",
        graphs.len(),
        played.len(),
        farthest.len()
    );
    for enter in ["IdleCoffinEnter", "IdleAltarEnter", "IdleChairFrontEnter"] {
        assert!(hurried.contains(enter), "{enter} was not hurried");
    }
    for clip in ["idletelvannitower_floatup", "idletelvannitower_floatdown"] {
        assert!(
            far.iter().any(|(c, d)| c.contains(clip) && **d > 2000.0),
            "{clip} was not reached"
        );
    }
    assert!(
        farthest.values().all(|d| *d <= MAX_ROOT_OFFSET),
        "past the limit: {far:#?}"
    );
}

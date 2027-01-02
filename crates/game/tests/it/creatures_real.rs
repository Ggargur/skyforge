//! Every vanilla race's behavior project played by the animator, as the
//! AI drives it (standing, walking, turning); never run in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it creatures_real:: -- --ignored --nocapture`

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use glam::{Quat, Vec3};
use sky_game::animation::{Animator, vfs_projects};
use sky_hkx::AnimationContainer;
use sky_hkx::behavior::NodeKind;
use sky_hkx::graph::Project;
use sky_records::{Race, RecordView};
use sky_vfs::Vfs;

const DT: f32 = 1.0 / 30.0;

struct Data {
    vfs: Arc<Vfs>,
    /// Behavior project path → the races that use it.
    projects: BTreeMap<String, Vec<String>>,
}

fn data() -> Option<Data> {
    let dir = PathBuf::from(std::env::var_os("SKYRIM_DATA")?);
    let sources = sky_game::load::Sources::from_data(&dir, None, None).expect("sources");
    let world = sources.open_world().expect("world");
    let vfs = Arc::new(sources.build_vfs().expect("vfs"));
    let mut projects: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for id in world.ids_with_signature(*b"RACE") {
        let race = world.with_record(id, |_, body| {
            let r = Race::decode(body, false).ok()?;
            let behavior = r.behavior(false)?;
            let skeleton = r.skeleton(false)?;
            (!skeleton.to_ascii_lowercase().contains("_1stperson")).then(|| {
                (
                    r.edid.to_string(),
                    format!(
                        "meshes/{}",
                        behavior.replace('\\', "/").to_ascii_lowercase()
                    ),
                )
            })
        });
        if let Some(Ok(Some((edid, path)))) = race {
            projects.entry(path).or_default().push(edid);
        }
    }
    Some(Data { vfs, projects })
}

/// The pose of the heaviest clip differs from the rig's reference pose
/// (by more than a degree at some bone).
fn moves_off_rest(vfs: &Vfs, p: &Project, a: &Animator) -> Result<f32, String> {
    let rig = vfs
        .read(&p.rig_path())
        .map_err(|e| format!("rig {}: {e}", p.rig_path()))?;
    let rig = AnimationContainer::parse(&rig).map_err(|e| e.to_string())?;
    let skel = rig.skeletons.first().ok_or("no skeleton")?;
    let mut worst = 0.0f32;
    for c in a.clips() {
        let path = p.animation_path(c.animation).ok_or("no path")?;
        let bytes = vfs.read(&path).map_err(|e| format!("{path}: {e}"))?;
        let anim = AnimationContainer::parse(&bytes).map_err(|e| format!("{path}: {e}"))?;
        let (Some(clip), Some(binding)) = (anim.animations.first(), anim.bindings.first()) else {
            continue;
        };
        let (mut tracks, mut bones) = (Vec::new(), Vec::new());
        skel.pose(clip, binding, c.time, &mut tracks, &mut bones);
        for (b, r) in bones.iter().zip(&skel.reference_pose) {
            let q = Quat::from_array(b.rotation).normalize();
            let r = Quat::from_array(r.rotation).normalize();
            worst = worst.max(q.angle_between(r).to_degrees());
        }
    }
    Ok(worst)
}

fn top(p: &Project, a: &Animator) -> String {
    a.clips()
        .first()
        .and_then(|c| p.animation_path(c.animation))
        .map(|s| s.rsplit('/').next().unwrap_or_default().to_owned())
        .unwrap_or_else(|| "(nothing)".into())
}

/// The animations the graph plays (at some weight).
fn playing(a: &Animator) -> BTreeSet<u32> {
    a.clips()
        .iter()
        .filter(|c| c.weight > 0.01)
        .map(|c| c.animation)
        .collect()
}

/// Whether some state machine of the project changes state on `event`.
fn takes(p: &Project, event: &str) -> bool {
    p.graphs.iter().any(|g| {
        g.nodes.iter().any(|n| {
            let NodeKind::StateMachine(m) = &n.kind else {
                return false;
            };
            m.wildcard
                .iter()
                .chain(m.states.iter().flat_map(|s| &s.transitions))
                .any(|t| {
                    usize::try_from(t.event)
                        .ok()
                        .and_then(|e| g.events.get(e))
                        .is_some_and(|e| e.eq_ignore_ascii_case(event))
                })
        })
    })
}

/// Projects not checked: the witchlight is a light with no bone of its
/// own to move (its clips are all at rest).
const NOT_ANIMATED: &[&str] = &["witchlight"];

/// Every vanilla race's project loads, idles off its rest pose, and walks,
/// turns and stands again with clips of their own.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_creature_idles_walks_and_turns() {
    let Some(d) = data() else { return };
    let projects = vfs_projects(Arc::clone(&d.vfs));
    let mut failures = Vec::new();
    for (path, races) in &d.projects {
        let Some(p) = projects(path) else {
            failures.push(format!("{path}: does not load ({races:?})"));
            continue;
        };
        let still = NOT_ANIMATED.iter().any(|n| path.contains(n));
        let mut a = Animator::new(Arc::clone(&p), 0.0);
        for _ in 0..60 {
            a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
        }
        let (idle, idling) = (top(&p, &a), playing(&a));
        let rest = moves_off_rest(&d.vfs, &p, &a);
        // Walk along +x, facing +x.
        let speed = 100.0;
        let mut feet = Vec3::ZERO;
        for _ in 0..90 {
            feet.x += speed * DT;
            a.update(feet, 0.0, speed, None, DT);
        }
        let (walk, walking) = (top(&p, &a), playing(&a));
        let walk_rest = moves_off_rest(&d.vfs, &p, &a);
        // Stand, then turn left in place.
        for _ in 0..30 {
            a.update(feet, 0.0, 0.0, None, DT);
        }
        let mut yaw = 0.0;
        for _ in 0..20 {
            yaw += 2.0 * DT;
            a.update(feet, yaw, 0.0, None, DT);
        }
        let (turn, turning) = (top(&p, &a), playing(&a));
        for _ in 0..90 {
            a.update(feet, yaw, 0.0, None, DT);
        }
        let (back, standing) = (top(&p, &a), playing(&a));
        println!(
            "{path}: idle {idle} ({rest:.0?}°), walk {walk} ({walk_rest:.0?}°), turn {turn}, back {back}"
        );
        if still {
            continue;
        }
        match rest {
            Ok(r) if r > 1.0 => {}
            r => failures.push(format!("{path}: idle {idle} at rest ({r:?})")),
        }
        if walking.is_subset(&idling) {
            failures.push(format!(
                "{path}: walks in its idle {idle}: {:?}",
                a.states()
            ));
        }
        // Floaters and swimmers (the storm atronach, the ice wraith, the
        // slaughterfish...) have no turn states: they turn in their idle.
        if takes(&p, "turnLeft") && turning.is_subset(&idling) {
            failures.push(format!("{path}: turns in its idle {idle}"));
        }
        if standing.is_disjoint(&idling) {
            failures.push(format!("{path}: stands again in {back}, not {idle}"));
        }
    }
    println!(
        "{} projects; failures:\n{}",
        d.projects.len(),
        failures.join("\n")
    );
    assert!(failures.is_empty(), "{} failures", failures.len());
}

struct NoQueries;
impl sky_conditions::Queries for NoQueries {}

/// Idles of markers that loop and that `IdleStop` does not end: who
/// leaves the marker walks, and does not glide along asleep. One struck
/// down in its idle is not stood up.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn who_leaves_an_idle_marker_gets_up_and_walks() {
    let Some(d) = data() else { return };
    let dir = PathBuf::from(std::env::var_os("SKYRIM_DATA").expect("set"));
    let sources = sky_game::load::Sources::from_data(&dir, None, None).expect("sources");
    let tree = sky_game::idles::IdleTree::read(&sources.open_world().expect("world"));
    let projects = vfs_projects(Arc::clone(&d.vfs));
    let who = sky_conditions::Subjects::default();
    for (graph, idle) in [
        ("scrib", "IdleSleepStart"),
        ("hmdaedra", "readStart"),
        ("defaultmale", "IdleWounded_01"),
        ("defaultmale", "OffsetArmsCrossedStart"),
        ("defaultmale", "idleLooseSweepingStart"),
    ] {
        let path = d.projects.keys().find(|k| k.contains(graph));
        let p = projects(path.expect(graph)).expect(graph);
        let walk = |a: &mut Animator| {
            (0..120).for_each(|i| a.update(Vec3::X * i as f32 * 3.0, 0.0, 90.0, None, DT));
        };
        let new = || Animator::new(Arc::clone(&p), 0.0);
        let (mut a, mut free) = (new(), new());
        assert!(a.would_take(idle) && a.send_event(idle), "{graph} {idle}");
        (0..60).for_each(|_| a.update(Vec3::ZERO, 0.0, 0.0, None, DT));
        let stop = tree.stop_event(&a, who, &mut NoQueries);
        a.play(stop.expect(idle));
        walk(&mut a);
        walk(&mut free);
        assert_eq!(a.states(), free.states(), "{graph} {idle} {stop:?}");
        if graph == "defaultmale" {
            for down in ["bleedOutStart", "Ragdoll", "staggerStart"] {
                let mut a = new();
                assert!(a.send_event(idle) && a.send_event(down), "{idle} {down}");
                let stop = tree.stop_event(&a, who, &mut NoQueries);
                assert_eq!(stop, None, "{idle} {down}");
            }
        }
    }
}

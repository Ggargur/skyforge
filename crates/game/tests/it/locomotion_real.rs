//! Locomotion on the vanilla graphs: how far the actor's speed is from
//! the speed of the feet's root motion (foot slide) with the AI's gait
//! speed and with the animation's pace, and the modifiers the vanilla
//! graphs run; never run in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it locomotion_real:: -- --ignored --nocapture`

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use glam::Vec3;
use sky_game::animation::{Animator, vfs_projects};
use sky_game::root_motion;
use sky_hkx::behavior::{BehaviorGraph, ModifierKind, NodeKind};
use sky_hkx::graph::{Assignment, Project};
use sky_records::RecordView;
use sky_vfs::Vfs;

const DT: f32 = 1.0 / 30.0;
/// The AI's gait speeds of every actor: `NPC_Default_MT`'s forward walk
/// and run.
const WALK: f32 = 80.1;
const RUN: f32 = 370.0;

fn vfs() -> Option<Arc<Vfs>> {
    let data = PathBuf::from(std::env::var_os("SKYRIM_DATA")?);
    let sources = sky_game::load::Sources::from_data(&data, None, None).expect("sources");
    Some(Arc::new(sources.build_vfs().expect("vfs")))
}

/// How fast the pose the graph plays moves its root forward over the
/// last frame (units per second): each clip's root displacement since
/// `prev`, weighted by the clip's weight on the root bone as the pose
/// blends it: the same quantity as [`Animator::pace`], measured here from
/// the clips the animator reports.
fn root_speed(p: &Project, a: &Animator, prev: &mut HashMap<u32, f32>, dt: f32) -> f32 {
    let (mut sum, mut weight) = (0.0, 0.0);
    let mut now = HashMap::new();
    for c in a.clips() {
        now.insert(c.animation, c.time);
        let (Some(m), Some(&b)) = (p.motion(c.animation), prev.get(&c.animation)) else {
            continue;
        };
        let step = if c.time >= b {
            root_motion::sample(m, c.time).relative_to(root_motion::sample(m, b))
        } else {
            root_motion::total(m)
                .relative_to(root_motion::sample(m, b))
                .then(root_motion::sample(m, c.time))
        };
        let root = c
            .mask
            .map_or(1.0, |m| sky_hkx::graph::bone_weight(p.bone_weights(m), 0));
        sum += c.weight * root * step.at.y / dt;
        weight += c.weight * root;
    }
    *prev = now;
    if weight > 0.0 { sum / weight } else { 0.0 }
}

/// Mean foot slide (units per second) of an actor asked to move at
/// `command` for `seconds` from a standstill: the actor's speed against
/// the root speed of its clips. `by_pace`: the actor moves at the
/// animator's pace (one update late, as the game does), else at
/// `command`.
fn slide(project: &Arc<Project>, command: f32, seconds: f32, by_pace: bool) -> (f32, f32) {
    let mut a = Animator::new(Arc::clone(project), 0.0);
    let mut feet = Vec3::ZERO;
    let mut prev = HashMap::new();
    let mut pace = None;
    let (mut total, mut speed_sum, mut n) = (0.0, 0.0, 0);
    for i in 0..(seconds / DT) as usize {
        let speed = if by_pace {
            // As the AI takes it: a correction of the gait's speed.
            let (lo, hi) = sky_ai::actor::PACE_SLACK;
            pace.map_or(command, |p: f32| p.clamp(command * lo, command * hi))
        } else {
            command
        };
        feet.x += speed * DT;
        a.update(feet, 0.0, command, None, DT);
        pace = a.pace();
        let root = root_speed(project, &a, &mut prev, DT);
        // The first two seconds: the graph standing up into its walk.
        if i as f32 * DT > 0.0 {
            total += (speed - root).abs();
            speed_sum += speed;
            n += 1;
        }
    }
    (total / n as f32, speed_sum / n as f32)
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn feet_slide_less_when_the_animation_moves_the_actor() {
    let Some(vfs) = vfs() else { return };
    let load = vfs_projects(Arc::clone(&vfs));
    // The gaits of each (the human's `NPC_Default_MT`, the wolf's
    // `Wolf_Default_MT`).
    for (name, path, walk, run, must_improve) in [
        (
            "human",
            "meshes/actors/character/defaultmale.hkx",
            WALK,
            RUN,
            false,
        ),
        (
            "wolf",
            "meshes/actors/canine/wolfproject.hkx",
            74.54,
            555.56,
            true,
        ),
    ] {
        let p = load(path).expect(name);
        for (gait, command) in [("walk", walk), ("run", run)] {
            let (before, v0) = slide(&p, command, 8.0, false);
            let (after, v1) = slide(&p, command, 8.0, true);
            println!(
                "{name:6} {gait:4} asked {command:6.1}: slide before {before:6.1}, after {after:6.1} u/s (mean speed {v0:.0} -> {v1:.0})"
            );
            assert!(after <= before + 1.0, "{name} {gait}: {after} vs {before}");
            // The speed stays near the gait's.
            let (lo, hi) = sky_ai::actor::PACE_SLACK;
            assert!(
                v1 >= command * lo - 1.0 && v1 <= command * hi + 1.0,
                "{name} {gait}: {v1}"
            );
            if must_improve {
                // The wolf's clips are not the human's pace: the
                // correction brings the feet closer, not onto the ground.
                assert!(after < before, "{name} {gait}: {after} vs {before}");
            } else {
                assert!(after < 12.0, "{name} {gait}: {after}");
            }
        }
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_walk_s_pace_is_what_its_root_moves() {
    let Some(vfs) = vfs() else { return };
    let p = vfs_projects(vfs)("meshes/actors/character/defaultmale.hkx").expect("human");
    // Steady state: the pace the animator tells is the root speed
    // measured between frames, weighted by each clip's root weight.
    for command in [WALK, RUN] {
        let mut a = Animator::new(Arc::clone(&p), 0.0);
        let mut prev = HashMap::new();
        let (mut pace_sum, mut root_sum, mut n) = (0.0, 0.0, 0);
        for i in 0..(10.0 / DT) as usize {
            a.update(Vec3::new(i as f32, 0.0, 0.0), 0.0, command, None, DT);
            let root = root_speed(&p, &a, &mut prev, DT);
            if i as f32 * DT > 4.0 {
                pace_sum += a.pace().expect("a walking actor has a pace");
                root_sum += root;
                n += 1;
            }
        }
        let (pace, root) = (pace_sum / n as f32, root_sum / n as f32);
        println!("asked {command}: pace {pace:.1}, root {root:.1}");
        assert!((pace - root).abs() < root * 0.02 + 1.0, "{pace} vs {root}");
    }
    // Standing, there is none.
    let mut a = Animator::new(p, 0.0);
    a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    assert_eq!(a.pace(), None);
}

/// Every `name = expression` of every vanilla expression modifier
/// compiles, and an actor's graph runs them.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_vanilla_assignment_compiles() {
    let Some(vfs) = vfs() else { return };
    let mut classes: BTreeMap<String, usize> = BTreeMap::new();
    let (mut assigns, mut events, mut bad) = (0, 0, Vec::new());
    for path in vfs
        .list("meshes/actors/")
        .map(String::from)
        .collect::<Vec<_>>()
    {
        let l = path.to_ascii_lowercase();
        if !l.contains("/behaviors/") || !l.ends_with(".hkx") {
            continue;
        }
        let Ok(bytes) = vfs.read(&l) else { continue };
        let Ok(g) = BehaviorGraph::parse(&bytes) else {
            continue;
        };
        let var = |s: &str| g.variable(s).map(|i| i as u16);
        for n in &g.nodes {
            if let NodeKind::Modifier(m) = &n.kind {
                *classes.entry(n.class.clone()).or_default() += 1;
                if let ModifierKind::Expressions { expressions } = &m.kind {
                    for (text, _) in expressions {
                        if Assignment::parse(text, &var).is_some() {
                            assigns += 1;
                        } else if text.contains(" if") {
                            events += 1;
                        } else {
                            bad.push(format!("{l}: {text}"));
                        }
                    }
                }
            }
        }
    }
    println!("{classes:#?}\nassignments {assigns}, event expressions {events}");
    bad.sort();
    bad.dedup();
    for b in &bad {
        println!("not compiled: {b}");
    }
    assert!(assigns > 300, "{assigns}");
    assert!(
        bad.len() <= 8,
        "{} expressions of neither form: {bad:?}",
        bad.len()
    );
}

/// The quadruped graphs pace their turn clips by the turn rate
/// (`turnSpeedMult = fabs(TurnDelta/90)` in each turn state); the human
/// graph has no such expression.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_wolf_graph_paces_its_turns_by_the_turn_rate() {
    let Some(vfs) = vfs() else { return };
    let p = vfs_projects(vfs)("meshes/actors/canine/wolfproject.hkx").expect("wolf");
    let mut seen = Vec::new();
    for degrees_per_second in [45.0f32, 90.0, 180.0] {
        let mut a = Animator::new(Arc::clone(&p), 0.0);
        let mut yaw = 0.0f32;
        let mut peak = 0.0f32;
        for _ in 0..(2.0 / DT) as usize {
            yaw += degrees_per_second.to_radians() * DT;
            a.update(Vec3::ZERO, yaw, 0.0, None, DT);
            peak = peak.max(a.variable("turnSpeedMult").expect("turnSpeedMult"));
        }
        println!("turning {degrees_per_second} deg/s: turnSpeedMult peak {peak:.3}");
        seen.push(peak);
    }
    assert!(seen.iter().all(|v| v.is_finite() && *v > 0.0), "{seen:?}");
    assert!(seen[0] < seen[1] && seen[1] < seen[2], "{seen:?}");
}

/// A race by editor ID.
fn race_named(world: &sky_world::World<'_>, edid: &str) -> sky_loadorder::GlobalFormId {
    world
        .ids_with_signature(*b"RACE")
        .into_iter()
        .find(|&id| {
            matches!(
                world.with_record(id, |_, body| {
                    sky_records::Race::decode(body, false).is_ok_and(|r| r.edid == edid)
                }),
                Some(Ok(true))
            )
        })
        .unwrap_or_else(|| panic!("no race {edid}"))
}

/// Creatures turn at their movement types' rates (`MOVT` `SPED`), not at
/// one rate for all: half a turn on the spot takes a giant on its default
/// type 2 seconds at its running rate, a wolf less than one.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn races_turn_at_the_rates_of_the_records() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let sources = sky_game::load::Sources::from_data(&dir, None, None).expect("sources");
    let world = sources.open_world().expect("world");
    let player = sky_game::physics::movement(&world);
    let speeds = sky_game::physics::RaceSpeeds::read(&world);
    let of = |edid: &str| speeds.movement(&world, race_named(&world, edid), player);
    // Degrees a second: on the spot walking, running, and while running.
    let degrees = |m: sky_physics::Movement| {
        let t = m.turn;
        [t.standing_walk, t.standing_run, t.moving_run].map(|r| r.to_degrees().round())
    };
    let rates = |edid: &str| degrees(of(edid).default);
    let combat = |edid: &str| degrees(of(edid).modes.combat.expect("combat type"));
    assert_eq!(degrees(player), [180.0; 3]);
    assert_eq!(rates("NordRace"), [180.0; 3]);
    assert_eq!(rates("GiantRace"), [45.0, 90.0, 90.0]);
    assert_eq!(combat("GiantRace"), [45.0, 120.0, 120.0]);
    assert_eq!(rates("MammothRace"), [45.0; 3]);
    assert_eq!(rates("BearBrownRace"), [120.0, 180.0, 360.0]);
    assert_eq!(rates("WolfRace"), [180.0, 270.0, 360.0]);
    let half_turn = |edid: &str| std::f32::consts::PI / of(edid).default.turn.standing_run;
    assert!((half_turn("GiantRace") - 2.0).abs() < 0.01);
    assert!(half_turn("WolfRace") < 1.0);
}

/// Creatures move at their own movement types' speeds, and what the
/// animation tells the AI is a correction of them: a wolf's run, with
/// the clips' pace as the AI takes it, is no slower than the player's
/// (the wolf's own type runs it at 556, the clips' root moves at 211).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_wolf_runs_no_slower_than_the_player() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let sources = sky_game::load::Sources::from_data(&dir, None, None).expect("sources");
    let world = sources.open_world().expect("world");
    let vfs = Arc::new(sources.build_vfs().expect("vfs"));
    let player = sky_game::physics::movement(&world);
    let speeds = sky_game::physics::RaceSpeeds::read(&world);
    let of = |edid: &str| speeds.of(&world, race_named(&world, edid), player);
    // The movement types of the records.
    let (wolf, dog, bear, giant, nord) = (
        of("WolfRace"),
        of("DogRace"),
        of("BearBrownRace"),
        of("GiantRace"),
        of("NordRace"),
    );
    println!(
        "run: player {:.0}, wolf {:.0}, dog {:.0}, bear {:.0}, giant {:.0}",
        player.run.forward, wolf.run.forward, dog.run.forward, bear.run.forward, giant.run.forward
    );
    assert!((wolf.run.forward - 555.56).abs() < 0.1, "{wolf:?}");
    assert!((wolf.walk.forward - 74.54).abs() < 0.1, "{wolf:?}");
    assert!((dog.run.forward - 500.14).abs() < 0.1, "{dog:?}");
    assert!((bear.run.forward - 638.07).abs() < 0.1, "{bear:?}");
    assert!((giant.walk.forward - 61.84).abs() < 0.1, "{giant:?}");
    // A giant walks at GiantDefault_MT's 62 and chases at
    // GiantCombatRun_MT's 415, but only while it fights.
    assert!((giant.run.forward - 61.84).abs() < 0.1, "{giant:?}");
    let chase = speeds
        .movement(&world, race_named(&world, "GiantRace"), player)
        .modes
        .combat
        .expect("a giant's combat type");
    assert!((chase.run.forward - 415.0).abs() < 1.0, "{chase:?}");
    assert!(chase.run.forward > player.run.forward, "{chase:?}");
    // Types whose names are not their race's.
    let run_of = |edid: &str| of(edid).run.forward;
    assert!((run_of("MudcrabRace") - 146.0).abs() < 0.5);
    assert!((run_of("FrostbiteSpiderRace") - 300.0).abs() < 0.5);
    // The sphere's own run type is SphereRanged_MT; it rolls at
    // SphereCombat_MT's 384 only in a fight.
    assert!((run_of("DwarvenSphereRace") - 192.0).abs() < 0.5);
    let sphere = speeds.movement(&world, race_named(&world, "DwarvenSphereRace"), player);
    let roll = sphere.modes.combat.expect("a sphere's combat type");
    assert!((roll.run.forward - 384.0).abs() < 0.5, "{roll:?}");
    assert!((run_of("DwarvenCenturionRace") - 192.0).abs() < 0.5);
    assert_eq!(nord, player, "the people keep NPC_Default_MT");
    // The wolf's graph asked its run speed, and the pace the AI follows.
    let p = vfs_projects(vfs)("meshes/actors/canine/wolfproject.hkx").expect("wolf");
    let mut a = Animator::new(Arc::clone(&p), 0.0);
    let (lo, hi) = sky_ai::actor::PACE_SLACK;
    let mut feet = Vec3::ZERO;
    let mut pace_sum = 0.0;
    let mut n = 0;
    let gait = wolf.run.forward;
    for i in 0..(10.0 / DT) as usize {
        feet.x += gait * DT;
        a.update(feet, 0.0, gait, None, DT);
        if i as f32 * DT > 4.0 {
            let pace = a.pace().expect("a running wolf has a pace");
            pace_sum += pace.clamp(gait * lo, gait * hi);
            n += 1;
        }
    }
    let speed = pace_sum / n as f32;
    println!(
        "wolf run: moved at {speed:.0} (the player runs {:.0})",
        player.run.forward
    );
    assert!(speed >= player.run.forward, "{speed}");
    assert!(speed >= gait * lo - 0.5, "{speed}");
}

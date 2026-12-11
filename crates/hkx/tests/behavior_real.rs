//! Behavior graphs of the vanilla data; never run in CI:
//! `SKYRIM_DATA=... cargo test -p sky-hkx --release --test behavior_real -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use sky_hkx::behavior::{BehaviorGraph, NodeKind};
use sky_hkx::graph::{Expr, Instance, Project};
use sky_hkx::{AnimationContainer, Packfile};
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
fn every_vanilla_behavior_graph_reads() {
    let vfs = vfs();
    let paths: Vec<String> = vfs
        .list("")
        .filter(|p| p.ends_with(".hkx"))
        .map(str::to_owned)
        .collect();
    let (mut graphs, mut nodes, mut failed) = (0, 0, Vec::new());
    let mut classes: BTreeMap<String, usize> = BTreeMap::new();
    let mut conditions: BTreeMap<String, usize> = BTreeMap::new();
    let t = Instant::now();
    for p in &paths {
        let bytes = vfs.read(p).expect("read");
        let Ok(pf) = Packfile::parse(&bytes) else {
            continue;
        };
        if pf.find("hkbBehaviorGraph").is_none() {
            continue;
        }
        match BehaviorGraph::read(&pf) {
            Ok(g) => {
                graphs += 1;
                nodes += g.nodes.len();
                for n in &g.nodes {
                    if matches!(n.kind, NodeKind::Other) {
                        *classes.entry(n.class.clone()).or_default() += 1;
                    }
                    if let NodeKind::StateMachine(sm) = &n.kind {
                        for t in sm
                            .states
                            .iter()
                            .flat_map(|s| &s.transitions)
                            .chain(&sm.wildcard)
                        {
                            if let Some(c) = &t.condition {
                                *conditions.entry(c.clone()).or_default() += 1;
                            }
                        }
                    }
                }
            }
            Err(e) => failed.push(format!("{p}: {e}")),
        }
    }
    println!(
        "{graphs} graphs, {nodes} generators in {:.0?}; unread generator classes: {classes:?}",
        t.elapsed()
    );
    let any = |_: &str| Some(0);
    let bad: Vec<&String> = conditions
        .keys()
        .filter(|c| Expr::parse(c, &any).is_none())
        .collect();
    println!(
        "{} distinct conditions, unparsed: {bad:?}",
        conditions.len()
    );
    assert!(failed.is_empty(), "{failed:#?}");
    assert!(graphs > 300, "{graphs}");
    // One vanilla condition is not an expression ("x > .3 , < .7"): it
    // never holds.
    assert!(bad.len() <= 1, "{bad:?}");
}

fn load(vfs: &Vfs, path: &str) -> Project {
    let read = |p: &str| vfs.read(p).ok().map(|b| b.to_vec());
    let t = Instant::now();
    let p = Project::load(path, &read).expect("project");
    println!(
        "{path}: {} graphs, {} variables, {} events, {} animations, loaded in {:.0?}",
        p.graphs.len(),
        p.variables.len(),
        p.events.len(),
        p.character.animations.len(),
        t.elapsed()
    );
    p
}

/// The heaviest clip's file name and weight.
/// The heaviest pose: its animation and weight (summed over the samples
/// of that animation at that time: one clip under several bone weights
/// comes as several samples).
fn top(p: &Project, a: &Instance) -> (String, f32) {
    let c = a.clips().first().expect("a clip plays");
    let name = p.character.animations[c.animation as usize]
        .rsplit('\\')
        .next()
        .unwrap()
        .to_ascii_lowercase();
    let weight = a
        .clips()
        .iter()
        .filter(|o| o.animation == c.animation && (o.time - c.time).abs() < 1e-4)
        .map(|o| o.weight)
        .sum::<f32>();
    (name, (weight * 1e4).round() / 1e4)
}

fn run(p: &Project, a: &mut Instance, seconds: f32) {
    let steps = (seconds / 0.05).ceil() as usize;
    for _ in 0..steps {
        a.update(p, 0.05);
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_human_project_walks_runs_turns_and_sits() {
    let vfs = vfs();
    for (path, sex) in [
        ("meshes/actors/character/defaultmale.hkx", "male"),
        ("meshes/actors/character/defaultfemale.hkx", "female"),
    ] {
        let p = load(&vfs, path);
        assert!(p.graphs.len() >= 10, "{}", p.graphs.len());
        assert_eq!(p.bad_conditions, 0);
        let rig = p.rig_path();
        assert!(vfs.read(&rig).is_ok(), "{rig}");
        let walk = p
            .animation(&format!("Animations\\{sex}\\MT_WalkForward.hkx"))
            .expect("walk");
        let w = p.animation_path(walk).unwrap();
        assert!(vfs.read(&w).is_ok(), "{w}");
        // The walk's length and root speed from the animation data; the
        // graph places the walk at the same speed in its speed blend.
        let m = p.motion(walk).expect("walk motion");
        println!(
            "walk {w}: {:.3} s, {:.2} units/s",
            p.length(walk),
            m.speed()
        );
        assert!(p.length(walk) > 0.5);
        assert!((m.speed() - 82.45).abs() < 1.0, "{}", m.speed());

        let mut a = Instance::new(&p);
        // The root behavior starts in first person (i1stPerson 1).
        a.set_named(&p, "i1stPerson", 0.0);
        run(&p, &mut a, 1.0);
        println!("{sex} standing: {:?}", a.active_states(&p));
        assert_eq!(top(&p, &a).0, "mt_idle.hkx");

        a.set_named(&p, "Speed", 82.45);
        a.set_named(&p, "SpeedSampled", 82.45);
        assert!(a.send_named(&p, "moveStart"));
        run(&p, &mut a, 1.0);
        println!("{sex} walking: {:?} {:?}", top(&p, &a), a.active_states(&p));
        assert_eq!(top(&p, &a), ("mt_walkforward.hkx".into(), 1.0));
        // Its samples' bone weights together weigh every bone the walk
        // moves (a bone none weighs would keep its NIF transform), but the
        // camera's (no sample weighs `Camera3rd [Cam3]` or `Camera
        // Control`; nothing is skinned to them).
        let walk_file = AnimationContainer::parse(&vfs.read(&w).unwrap()).unwrap();
        let rig_file = AnimationContainer::parse(&vfs.read(&rig).unwrap()).unwrap();
        let bones = &rig_file.skeletons[0].bones;
        let binding = &walk_file.bindings[0];
        let samples: Vec<_> = a.clips().iter().filter(|c| c.animation == walk).collect();
        println!(
            "{sex} walk: {} samples, masks {:?}",
            samples.len(),
            samples.iter().map(|c| c.mask).collect::<Vec<_>>()
        );
        let missed: Vec<&str> = (0..walk_file.animations[0].transform_tracks)
            .filter_map(|t| binding.bone(t))
            .filter(|&bone| {
                samples.iter().all(|c| {
                    c.mask
                        .is_some_and(|m| p.bone_weights(m).get(bone).is_none_or(|w| *w <= 0.0))
                })
            })
            .map(|bone| bones[bone].name.as_str())
            .filter(|name| !name.starts_with("Camera"))
            .collect();
        assert!(
            missed.is_empty(),
            "bones the walk moves but no sample weighs: {missed:?}"
        );
        // The walk plays at its own pace at its own speed, a little
        // slower below it.
        for (speed, rate) in [(82.45, 1.0), (75.0, 75.0 / 82.45)] {
            a.set_named(&p, "Speed", speed);
            a.set_named(&p, "SpeedSampled", speed);
            run(&p, &mut a, 0.5);
            let t0 = a.clips()[0].time;
            a.update(&p, 0.1);
            let advanced = (a.clips()[0].time - t0).rem_euclid(p.length(walk));
            println!(
                "{sex} walk at {speed}: {advanced:.3} s per 0.1 s, {:?}",
                a.clips()
            );
            assert!((advanced - 0.1 * rate).abs() < 0.02, "{advanced}");
        }
        a.set_named(&p, "SpeedSampled", 351.0);
        run(&p, &mut a, 0.5);
        assert_eq!(top(&p, &a).0, "mt_runforward.hkx");
        a.set_named(&p, "SpeedSampled", 82.45);
        a.set_named(&p, "Direction", 0.25);
        run(&p, &mut a, 0.5);
        println!("{sex} walking right: {:?}", a.clips());
        assert_eq!(top(&p, &a).0, "mt_walkright.hkx");
        a.set_named(&p, "Direction", 0.0);
        a.set_named(&p, "Speed", 0.0);
        a.set_named(&p, "SpeedSampled", 0.0);
        assert!(a.send_named(&p, "moveStop"));
        run(&p, &mut a, 1.0);
        assert_eq!(top(&p, &a).0, "mt_idle.hkx");

        // Turning in place.
        a.set_named(&p, "TurnDelta", -60.0);
        assert!(a.send_named(&p, "turnRight"));
        run(&p, &mut a, 0.5);
        println!("{sex} turning: {:?} {:?}", top(&p, &a), a.active_states(&p));
        assert_eq!(top(&p, &a).0, "mt_turnright60.hkx");
        a.send_named(&p, "turnStop");
        run(&p, &mut a, 0.5);
        assert_eq!(top(&p, &a).0, "mt_idle.hkx");

        // A chair: enter, sit, exit, stand.
        assert!(a.send_named(&p, "IdleChairFrontEnter"));
        run(&p, &mut a, 0.2);
        println!(
            "{sex} sitting down: {:?} {:?}",
            top(&p, &a),
            a.active_states(&p)
        );
        assert!(
            top(&p, &a).0.starts_with("chair_frontenter"),
            "{:?}",
            top(&p, &a)
        );
        run(&p, &mut a, 4.0);
        println!("{sex} seated: {:?} {:?}", top(&p, &a), a.active_states(&p));
        assert!(top(&p, &a).0.starts_with("chair_idle"), "{:?}", top(&p, &a));
        assert!(a.send_named(&p, "IdleChairFrontExit"));
        run(&p, &mut a, 0.2);
        assert!(
            top(&p, &a).0.starts_with("chair_frontexit"),
            "{:?}",
            top(&p, &a)
        );
        run(&p, &mut a, 4.0);
        println!(
            "{sex} up again: {:?} {:?}",
            top(&p, &a),
            a.active_states(&p)
        );
        assert_eq!(top(&p, &a).0, "mt_idle.hkx");

        // A bed.
        assert!(a.send_named(&p, "IdleBedLeftEnterStart"));
        run(&p, &mut a, 8.0);
        println!("{sex} in bed: {:?} {:?}", top(&p, &a), a.active_states(&p));
        assert_eq!(top(&p, &a).0, "bed_leftsleep.hkx");
        a.send_named(&p, "IdleBedExitStart");
        run(&p, &mut a, 10.0);
        assert_eq!(top(&p, &a).0, "mt_idle.hkx");

        // Cost of one update of a walking actor.
        a.set_named(&p, "Speed", 120.0);
        a.set_named(&p, "SpeedSampled", 120.0);
        a.send_named(&p, "moveStart");
        run(&p, &mut a, 1.0);
        let n = 20_000;
        let t = Instant::now();
        for _ in 0..n {
            a.update(&p, 1.0 / 60.0);
        }
        println!(
            "{sex}: {:.2} us per update, {} clips: {:?}",
            t.elapsed().as_secs_f64() * 1e6 / f64::from(n),
            a.clips().len(),
            a.clips()
        );
    }
}

/// The single animation data file reads; its `defaultmale` section is
/// compared with the separate `defaultmale` files (they differ).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_single_animation_data_file_matches_the_separate_files() {
    use sky_hkx::animdata::{parse_motion, parse_project, single_file_project};
    let vfs = vfs();
    let text = |p: &str| String::from_utf8_lossy(&vfs.read(p).expect(p)).into_owned();
    let single = text("meshes/animationdatasinglefile.txt");
    let t = Instant::now();
    let (clips, motion) = single_file_project(&single, "DefaultMale")
        .expect("reads")
        .expect("listed");
    println!("defaultmale's section found in {:.0?}", t.elapsed());
    let own = parse_project(&text("meshes/animationdata/defaultmale.txt")).unwrap();
    let own_motion = parse_motion(&text(
        "meshes/animationdata/boundanims/anims_defaultmale.txt",
    ))
    .unwrap();
    let by_name = own.by_name();
    let same = clips
        .clips
        .iter()
        .filter(|c| {
            by_name
                .get(&c.name.to_ascii_lowercase())
                .map(|&i| &own.clips[i])
                == Some(*c)
        })
        .count();
    let same_motion = motion
        .iter()
        .filter(|(id, m)| own_motion.get(id) == Some(*m))
        .count();
    println!(
        "single: {} files, {} clips, {} motions; own: {} files, {} clips, {} motions; {same} clips and {same_motion} motions the same",
        clips.files.len(),
        clips.clips.len(),
        motion.len(),
        own.files.len(),
        own.clips.len(),
        own_motion.len()
    );
    // The last project and a DLC creature read too.
    for name in ["VampireBruteProject", "WoodenBow", "BenthicLurkerProject"] {
        let (c, m) = single_file_project(&single, name).unwrap().expect(name);
        println!("{name}: {} clips, {} motions", c.clips.len(), m.len());
        assert!(name == "WoodenBow" || !m.is_empty(), "{name}");
    }
}

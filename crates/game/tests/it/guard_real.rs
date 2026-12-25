//! The raised guard over walking legs, on the vanilla graphs; never run in
//! CI: `SKYRIM_DATA=... cargo test -p sky-game --test it guard_real::
//! -- --ignored --nocapture`

use std::path::PathBuf;
use std::sync::Arc;

use glam::Vec3;
use sky_game::animation::{Animator, vfs_projects};
use sky_game::player_graph::{Hands, PlayerAct, PlayerFrame, PlayerGraph};
use sky_hkx::AnimationContainer;
use sky_hkx::graph::{ClipSample, Project, bone_weight};
use sky_world::actors::FIRST_PERSON_BEHAVIOR;

const DT: f32 = 1.0 / 30.0;

/// A project with the indices of the bone its walk shows on and of its
/// rig's left forearm. The legs in third person; in first person the guard
/// takes the legs too, which nothing draws, and leaves the lower body the
/// root and the camera (`ExcludeRoot+Cam+CamCtrl+Look`).
fn project(path: &str, lower: &str) -> Option<(Arc<Project>, [usize; 2])> {
    let data = PathBuf::from(std::env::var_os("SKYRIM_DATA")?);
    let sources = sky_game::load::Sources::from_data(&data, None, None).expect("sources");
    let vfs = Arc::new(sources.build_vfs().expect("vfs"));
    let p = vfs_projects(Arc::clone(&vfs))(path).expect(path);
    let rig = vfs.read(&p.rig_path()).expect("rig");
    let rig = AnimationContainer::parse(&rig).expect("skeleton");
    let bone = |name: &str| {
        let bones = &rig.skeletons[0].bones;
        bones
            .iter()
            .position(|b| b.name.contains(name))
            .expect(name)
    };
    let at = [bone(lower), bone("[LLar]")];
    Some((p, at))
}

/// The files that weigh the bone `at`, heaviest first.
fn on_bone(clips: &[ClipSample], p: &Project, at: usize) -> Vec<String> {
    let mut clips: Vec<(f32, String)> = (clips.iter())
        .filter_map(|c| {
            let w = c.weight * c.mask.map_or(1.0, |m| bone_weight(p.bone_weights(m), at));
            let path = p.animation_path(c.animation)?.to_ascii_lowercase();
            let file = path.rsplit('/').next()?.to_owned();
            (w > 1e-3).then_some((w, file))
        })
        .collect();
    clips.sort_by(|a, b| b.0.total_cmp(&a.0));
    clips.into_iter().map(|(_, f)| f).collect()
}

/// Runs the player's graph `seconds`, at `speed` along +y (backwards when
/// negative, the player facing +y).
fn go(g: &mut PlayerGraph, f: &mut PlayerFrame, speed: f32, seconds: f32) {
    for _ in 0..(seconds / DT).round() as usize {
        f.feet.y += speed * DT;
        f.speed = speed.abs();
        g.update(f, DT);
        g.take_root_motion();
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_legs_walk_under_a_raised_guard_in_both_views() {
    let (Some(third), Some(first)) = (
        project("meshes/actors/character/defaultmale.hkx", "[LThg]"),
        project(FIRST_PERSON_BEHAVIOR, "[Cam1]"),
    ) else {
        return;
    };
    for ((p, [lower, forearm]), third_person) in [(third, true), (first, false)] {
        // IronSword 00012EB7 and ArmorIronShield 00012EB6: hand types 1, 10.
        let armed = || {
            let mut g = if third_person {
                PlayerGraph::new(Arc::clone(&p))
            } else {
                PlayerGraph::first_person(Arc::clone(&p))
            };
            let mut f = PlayerFrame {
                grounded: true,
                yaw: std::f32::consts::FRAC_PI_2,
                drawn: Some(Hands { right: 1, left: 10 }),
                ..PlayerFrame::default()
            };
            go(&mut g, &mut f, 0.0, 3.0);
            (g, f)
        };
        let walks = |g: &PlayerGraph| {
            let legs = on_bone(g.clips(), &p, lower);
            (
                legs.first()
                    .is_some_and(|c| c.contains("walk") || c.contains("run")),
                legs,
            )
        };
        let guards = |g: &PlayerGraph| {
            let arm = on_bone(g.clips(), &p, forearm);
            (
                arm.first().is_some_and(|c| c.contains("shd_blockidle")),
                arm,
            )
        };
        for speed in [80.0, -80.0] {
            for block_first in [true, false] {
                let (mut g, mut f) = armed();
                let case =
                    format!("third {third_person}, speed {speed}, block first {block_first}");
                if block_first {
                    g.act(PlayerAct::Block(true));
                    go(&mut g, &mut f, 0.0, 1.0);
                    go(&mut g, &mut f, speed, 1.5);
                } else {
                    go(&mut g, &mut f, speed, 1.0);
                    g.act(PlayerAct::Block(true));
                    go(&mut g, &mut f, speed, 1.5);
                }
                let ((legs, l), (arm, a)) = (walks(&g), guards(&g));
                println!("{case}: legs {l:?} arm {a:?}");
                assert!(legs && arm, "{case}: legs {l:?} arm {a:?}");
                // Stopped, still guarding, the legs stand; let go, the
                // guard comes down.
                go(&mut g, &mut f, 0.0, 1.5);
                let ((legs, l), (arm, a)) = (walks(&g), guards(&g));
                assert!(!legs && arm, "{case}, stood: legs {l:?} arm {a:?}");
                go(&mut g, &mut f, speed, 1.0);
                g.act(PlayerAct::Block(false));
                go(&mut g, &mut f, speed, 1.5);
                let ((legs, l), (arm, a)) = (walks(&g), guards(&g));
                assert!(legs && !arm, "{case}, let go: legs {l:?} arm {a:?}");
            }
        }
        // Sneaking and sprinting with the guard up.
        for (sneaking, sprinting, speed) in [(true, false, 80.0), (false, true, 500.0)] {
            let (mut g, mut f) = armed();
            g.act(PlayerAct::Block(true));
            go(&mut g, &mut f, 80.0, 1.0);
            (f.sneaking, f.sprinting) = (sneaking, sprinting);
            go(&mut g, &mut f, speed, 1.5);
            let (l, a) = (
                on_bone(g.clips(), &p, lower),
                on_bone(g.clips(), &p, forearm),
            );
            let case = format!("third {third_person}, sneak {sneaking}: {l:?} {a:?}");
            let gait = if sneaking { "sneak" } else { "run" };
            assert!(l.first().is_some_and(|c| c.contains(gait)), "{case}");
            assert!(
                a.first().is_some_and(|c| c == "shd_blockidle.hkx"),
                "{case}"
            );
        }
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_bash_on_the_move_leaves_the_legs_walking_and_the_guard_up() {
    let Some((p, [lower, forearm])) = project("meshes/actors/character/defaultmale.hkx", "[LThg]")
    else {
        return;
    };
    let mut g = PlayerGraph::new(Arc::clone(&p));
    let mut f = PlayerFrame {
        grounded: true,
        yaw: std::f32::consts::FRAC_PI_2,
        drawn: Some(Hands { right: 1, left: 10 }),
        ..PlayerFrame::default()
    };
    go(&mut g, &mut f, 0.0, 3.0);
    g.act(PlayerAct::Block(true));
    go(&mut g, &mut f, 80.0, 1.5);
    g.act(PlayerAct::Bash);
    // The bash takes the whole body, the legs too, as the graph has it.
    go(&mut g, &mut f, 80.0, 0.2);
    let arm = on_bone(g.clips(), &p, forearm);
    assert!(arm.first().is_some_and(|c| c.contains("bash")), "{arm:?}");
    // Over, the guard is still up and the legs walk again.
    go(&mut g, &mut f, 80.0, 1.3);
    let (l, a) = (
        on_bone(g.clips(), &p, lower),
        on_bone(g.clips(), &p, forearm),
    );
    assert!(l.first().is_some_and(|c| c.contains("walk")), "{l:?} {a:?}");
    assert!(a.first().is_some_and(|c| c == "shd_blockidle.hkx"), "{a:?}");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_npc_walks_under_its_raised_guard() {
    let Some((p, [lower, forearm])) = project("meshes/actors/character/defaultmale.hkx", "[LThg]")
    else {
        return;
    };
    let mut a = Animator::new(Arc::clone(&p), 0.0);
    let mut feet = Vec3::ZERO;
    let mut walk = |a: &mut Animator, speed: f32, seconds: f32| {
        for _ in 0..(seconds / DT).round() as usize {
            feet.x += speed * DT;
            a.update(feet, 0.0, speed, None, DT);
            a.take_root_motion();
        }
        (
            on_bone(a.clips(), &p, lower),
            on_bone(a.clips(), &p, forearm),
        )
    };
    a.set_variable("iRightHandType", 1.0);
    a.set_variable("iLeftHandType", 10.0);
    a.send_event("weapEquip");
    walk(&mut a, 0.0, 3.0);
    a.set_variable("iWantBlock", 1.0);
    a.send_event("blockStart");
    walk(&mut a, 0.0, 1.0);
    for (speed, gait) in [(80.0, "walk"), (0.0, "blockidle")] {
        let (l, arm) = walk(&mut a, speed, 1.5);
        assert!(
            l.first().is_some_and(|c| c.contains(gait)),
            "{speed}: {l:?}"
        );
        assert!(
            arm.first().is_some_and(|c| c == "shd_blockidle.hkx"),
            "{speed}: {arm:?}"
        );
    }
}

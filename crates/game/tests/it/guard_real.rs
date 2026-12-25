//! The raised guard over walking legs, on the vanilla graphs; never run in
//! CI: `SKYRIM_DATA=... cargo test -p sky-game --test it guard_real::
//! -- --ignored --nocapture`

use std::path::PathBuf;
use std::sync::Arc;

use sky_game::animation::vfs_projects;
use sky_game::player_graph::{Hands, PlayerAct, PlayerFrame, PlayerGraph};
use sky_hkx::AnimationContainer;
use sky_hkx::graph::{Project, bone_weight};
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
fn on_bone(g: &PlayerGraph, p: &Project, at: usize) -> Vec<String> {
    let mut clips: Vec<(f32, String)> = (g.clips().iter())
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
            let legs = on_bone(g, &p, lower);
            (
                legs.first()
                    .is_some_and(|c| c.contains("walk") || c.contains("run")),
                legs,
            )
        };
        let guards = |g: &PlayerGraph| {
            let arm = on_bone(g, &p, forearm);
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
            let (l, a) = (on_bone(&g, &p, lower), on_bone(&g, &p, forearm));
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

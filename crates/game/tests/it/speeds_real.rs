//! The player's speed by what its body does, on the vanilla graphs and
//! movement types; never run in CI: `SKYRIM_DATA=... cargo test -p
//! sky-game --test it speeds_real:: -- --ignored --nocapture`

use std::path::PathBuf;
use std::sync::Arc;

use sky_game::animation::vfs_projects;
use sky_game::physics::{RaceSpeeds, movement};
use sky_game::player_graph::{Hands, PlayerAct, PlayerFrame, PlayerGraph};
use sky_game::combat::Swing;
use sky_world::World;

const DT: f32 = 1.0 / 30.0;

/// Runs forward `seconds` at the pace the graph's state gives, which is
/// told back to the graph as the session does; the runs seen, in order.
fn run(g: &mut PlayerGraph, f: &mut PlayerFrame, seconds: f32) -> Vec<f32> {
    let mut seen = Vec::new();
    for _ in 0..(seconds / DT).round() as usize {
        let speed = g.gait_speeds().expect("a state with a type").1.forward;
        f.feet.y += speed * DT;
        f.speed = speed;
        g.update(f, DT);
        g.take_root_motion();
        let now = g.gait_speeds().expect("a state with a type").1.forward;
        if seen.last() != Some(&now) {
            seen.push(now);
        }
    }
    seen
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_bow_the_guard_a_swing_and_sneaking_set_the_player_s_pace() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let world = World::open(&dir, &["Skyrim.esm", "Update.esm"]).expect("world");
    let sources = sky_game::load::Sources::from_data(&dir, None, None).expect("sources");
    let vfs = Arc::new(sources.build_vfs().expect("vfs"));
    let p = vfs_projects(vfs)("meshes/actors/character/defaultmale.hkx").expect("male");
    let speeds = RaceSpeeds::read(&world).states(&p, movement(&world));
    let graph = |hands: Option<Hands>| {
        let mut g = PlayerGraph::new(Arc::clone(&p));
        g.set_state_speeds(speeds.clone());
        let mut f = PlayerFrame {
            grounded: true,
            yaw: std::f32::consts::FRAC_PI_2,
            drawn: hands,
            ..PlayerFrame::default()
        };
        run(&mut g, &mut f, 3.0);
        assert_eq!(g.gait_speeds().unwrap().1.forward, 370.0, "{hands:?}");
        (g, f)
    };
    let pace = |g: &PlayerGraph| g.gait_speeds().unwrap().1.forward;
    let bow = Some(Hands { right: 7, left: 7 });
    let shield = Some(Hands { right: 1, left: 10 });
    let two_handed = Some(Hands { right: 5, left: 5 });
    let spell = Some(Hands { right: 9, left: 0 });

    // LongBow 0003B562: hand type 7.
    let (mut g, mut f) = graph(bow);
    g.act(PlayerAct::BowDraw { crossbow: false });
    run(&mut g, &mut f, 2.0);
    assert_eq!(pace(&g), 135.0, "bow drawn: {:?}", g.states());
    assert_eq!(g.gait_speeds().unwrap().0.forward, 120.0, "walking");
    g.act(PlayerAct::BowRelease);
    run(&mut g, &mut f, 3.0);
    assert_eq!(pace(&g), 370.0, "loosed: {:?}", g.states());

    let (mut g, mut f) = graph(shield);
    g.act(PlayerAct::Block(true));
    let seen = run(&mut g, &mut f, 2.0);
    assert_eq!(seen, [81.0], "guard up: {:?}", g.states());
    g.act(PlayerAct::Block(false));
    run(&mut g, &mut f, 2.0);
    assert_eq!(pace(&g), 370.0, "guard down: {:?}", g.states());

    for (hands, swung) in [(shield, 288.0), (two_handed, 180.3)] {
        let (mut g, mut f) = graph(hands);
        g.act(PlayerAct::Attack {
            swing: Swing::Right,
            power: false,
        });
        let seen = run(&mut g, &mut f, 0.3);
        assert!((pace(&g) - swung).abs() < 0.5, "{hands:?}: {seen:?} {:?}", g.states());
        run(&mut g, &mut f, 3.0);
        assert_eq!(pace(&g), 370.0, "swung: {:?}", g.states());
    }

    // Sneaking, whatever the hands hold; then on its feet again.
    for hands in [None, shield, two_handed, bow, spell] {
        let (mut g, mut f) = graph(hands);
        f.sneaking = true;
        run(&mut g, &mut f, 2.0);
        assert_eq!(pace(&g), 222.0, "sneaking {hands:?}: {:?}", g.states());
        assert!((g.gait_speeds().unwrap().0.forward - 47.2).abs() < 0.1);
        // Standing still, crouched all the same.
        f.speed = 0.0;
        for _ in 0..60 {
            g.update(&f, DT);
        }
        assert_eq!(pace(&g), 222.0, "crouched still {hands:?}: {:?}", g.states());
        f.sneaking = false;
        run(&mut g, &mut f, 2.0);
        assert_eq!(pace(&g), 370.0, "stood up {hands:?}: {:?}", g.states());
    }

    // Sneaking with the bow drawn, and with the guard up.
    for (hands, act, want) in [
        (bow, PlayerAct::BowDraw { crossbow: false }, None),
        (shield, PlayerAct::Block(true), Some(81.0)),
    ] {
        let (mut g, mut f) = graph(hands);
        f.sneaking = true;
        run(&mut g, &mut f, 2.0);
        g.act(act);
        let seen = run(&mut g, &mut f, 2.0);
        println!("sneaking {hands:?} {act:?}: {seen:?} {:?}", g.states());
        if let Some(w) = want {
            assert_eq!(pace(&g), w);
        }
    }
}

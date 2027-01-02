//! Breath and drowning ([`sky_runtime::breath`]), without the game.

use crate::common::{game_scripts, library, social};
use sky_papyrus::{MemoryLog, MemorySource};
use sky_runtime::Runtime;

fn booted() -> Runtime {
    let mut src = MemorySource::default();
    for s in library().iter().chain(game_scripts().iter()) {
        src.insert(s.name(), s.build());
    }
    let mut rt = Runtime::new(
        crate::common::world_of(vec![("Social.esm", social::plugin())]),
        src,
        MemoryLog::default(),
    );
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    rt
}

fn health(rt: &Runtime) -> f32 {
    rt.actor_value(rt.player(), "Health").expect("health")
}

#[test]
fn the_breath_runs_out_and_then_the_player_drowns() {
    let mut rt = booted();
    let full = health(&rt);
    // 10 seconds and 60 times 0.2.
    for _ in 0..21 {
        assert!(!rt.breathe(1.0, true));
    }
    assert_eq!(health(&rt), full);
    assert!(!rt.breathe(1.0, true));
    assert!(rt.breathe(1.0, true));
    assert!((health(&rt) - full * 0.92).abs() < 1e-3, "{}", health(&rt));
    assert!((rt.breath_held() - 22.0).abs() < 1e-3);
    // The head out: a whole breath again, at once.
    assert!(!rt.breathe(0.1, false));
    assert_eq!(rt.breath_held(), 0.0);
    // Held long enough it kills.
    for _ in 0..600 {
        rt.breathe(0.1, true);
    }
    assert!(rt.is_dead(rt.player()));
    assert_eq!(rt.breath_held(), 0.0);
}

#[test]
fn water_breathing_holds_while_the_value_does() {
    let mut rt = booted();
    let player = rt.player();
    rt.breathe(30.0, true);
    rt.set_actor_value(player, "WaterBreathing", 1.0);
    let before = health(&rt);
    for _ in 0..100 {
        assert!(!rt.breathe(1.0, true));
    }
    assert_eq!((health(&rt), rt.breath_held()), (before, 0.0));
    rt.set_actor_value(player, "WaterBreathing", 0.0);
    rt.breathe(1.0, true);
    assert_eq!(rt.breath_held(), 1.0);
}

#[test]
fn a_ghost_keeps_its_health_under_water() {
    let mut rt = booted();
    rt.set_ghost(rt.player(), true);
    let full = health(&rt);
    for _ in 0..100 {
        rt.breathe(1.0, true);
    }
    assert_eq!(health(&rt), full);
}

#[test]
fn breath_takes_no_hostile_time_and_is_saved() {
    let mut rt = booted();
    for dt in [f32::NAN, f32::INFINITY, -5.0, 0.0] {
        rt.breathe(dt, true);
        assert_eq!(rt.breath_held(), 0.0, "{dt}");
    }
    rt.breathe(12.5, true);
    let snap = rt.snapshot();
    assert_eq!(snap.breath, 12.5);
    let mut other = booted();
    other.restore(&snap);
    assert_eq!(other.breath_held(), 12.5);
    let mut hostile = snap;
    hostile.breath = f32::NAN;
    other.restore(&hostile);
    assert_eq!(other.breath_held(), 0.0);
}

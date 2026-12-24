//! Falling damage ([`sky_runtime::fall`]), without the game.

use crate::common::{game_scripts, library, social};
use sky_papyrus::{MemoryLog, MemorySource};
use sky_runtime::Runtime;
use sky_runtime::actor_values::HitOutcome;
use sky_runtime::fall::FallRule;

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
fn the_rule_takes_the_height_over_the_least_and_nothing_else() {
    let rule = FallRule {
        min: 600.0,
        mult: 0.1,
        exponent: 1.45,
    };
    assert_eq!(rule.damage(600.0), 0.0);
    assert!((rule.damage(1000.0) - 40.0f32.powf(1.45)).abs() < 0.01);
    for height in [f32::NAN, f32::INFINITY, -1.0e30, 0.0] {
        assert_eq!(rule.damage(height), 0.0, "{height}");
    }
    assert!(rule.damage(1.0e30).is_finite());
    let odd = FallRule {
        min: 0.0,
        mult: 1.0e30,
        exponent: 0.0,
    };
    assert!(odd.damage(1.0e30).is_finite());
}

#[test]
fn a_fall_hurts_and_kills_the_player() {
    let mut rt = booted();
    let player = rt.player();
    let full = health(&rt);
    assert_eq!(rt.fall(player, 500.0, 1.0), None);
    assert_eq!(health(&rt), full);
    // 700: 10 to the power 1.45.
    rt.fall(player, 700.0, 1.0).expect("hurt");
    assert!((full - health(&rt) - 10.0f32.powf(1.45)).abs() < 0.01);
    // Half of it on an easy difficulty, nothing for no number.
    let left = health(&rt);
    rt.fall(player, 700.0, 0.5).expect("hurt");
    assert!((left - health(&rt) - 10.0f32.powf(1.45) / 2.0).abs() < 0.01);
    assert_eq!(rt.fall(player, 5000.0, f32::NAN), None);
    assert_eq!(rt.fall(player, 5000.0, 1.0), Some(HitOutcome::Killed));
    assert_eq!(rt.fall(player, 5000.0, 1.0), Some(HitOutcome::Ignored));
}

#[test]
fn a_ghost_keeps_its_health_in_a_fall() {
    let mut rt = booted();
    let player = rt.player();
    let full = health(&rt);
    rt.set_ghost(player, true);
    rt.fall(player, 5000.0, 1.0);
    assert_eq!(health(&rt), full);
}

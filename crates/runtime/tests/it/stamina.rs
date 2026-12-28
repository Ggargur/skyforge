//! What stamina costs and when it comes back (`sky_runtime::actor_values`),
//! without the game.

use crate::common::{game_scripts, library, social};
use sky_papyrus::{MemoryLog, MemorySource};
use sky_runtime::Runtime;

/// A started game whose player regenerates 5% of 100 stamina a second.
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
    let player = rt.player();
    rt.set_actor_value(player, "Stamina", 100.0);
    rt.set_actor_value(player, "StaminaRate", 5.0);
    rt
}

fn stamina(rt: &Runtime) -> f32 {
    rt.actor_value(rt.player(), "Stamina").expect("stamina")
}

/// Seconds a sprint with `weight` worn takes from full to nothing.
fn sprint_lasts(rt: &mut Runtime, weight: f32) -> f32 {
    let player = rt.player();
    rt.restore_actor_value(player, "Stamina", f32::MAX);
    let mut frames = 0;
    while stamina(rt) > 0.0 && frames < 10_000 {
        rt.sprint(player, weight, 0.01);
        rt.regenerate(0.01);
        frames += 1;
    }
    frames as f32 * 0.01
}

/// 7 a second, 2% more a unit of worn weight, nothing coming back
/// meanwhile (UESP "Skyrim:Stamina").
#[test]
fn a_sprint_lasts_by_the_worn_weight() {
    let mut rt = booted();
    for (weight, seconds) in [
        (0.0, 100.0 / 7.0),
        (50.0, 100.0 / 14.0),
        (-5.0, 100.0 / 7.0),
    ] {
        let lasted = sprint_lasts(&mut rt, weight);
        assert!((lasted - seconds).abs() < 0.05, "{weight}: {lasted}");
    }
    let player = rt.player();
    for hostile in [f32::NAN, f32::INFINITY, 1e30] {
        rt.sprint(player, hostile, hostile);
        assert!(stamina(&rt).is_finite() && stamina(&rt) >= 0.0);
    }
}

/// What an action lacks is the time it would take to come back, 5 s at
/// most; an amount restored ends it (UESP "Skyrim:Stamina").
#[test]
fn what_stamina_lacks_delays_its_return() {
    let mut rt = booted();
    let player = rt.player();
    // Enough for it: no pause.
    assert_eq!(rt.spend_stamina(player, 80.0), 80.0);
    rt.regenerate(1.0);
    assert_eq!(stamina(&rt), 25.0);
    // 15 short at 5 a second: 3 s.
    assert_eq!(rt.spend_stamina(player, 40.0), 25.0);
    rt.regenerate(2.9);
    assert_eq!(stamina(&rt), 0.0);
    rt.regenerate(1.1);
    assert!((stamina(&rt) - 5.0).abs() < 1e-3, "{}", stamina(&rt));
    // Far short: 5 s and no more.
    rt.spend_stamina(player, 1000.0);
    rt.regenerate(5.0);
    assert_eq!(stamina(&rt), 0.0);
    rt.regenerate(1.0);
    assert!(stamina(&rt) > 0.0);
    // Saved, and restored over a game without it.
    rt.spend_stamina(player, 1000.0);
    let saved = rt.snapshot();
    rt.restore_actor_value(player, "Stamina", 10.0);
    rt.regenerate(1.0);
    assert!((stamina(&rt) - 15.0).abs() < 1e-3, "{}", stamina(&rt));
    rt.restore(&saved);
    rt.regenerate(4.0);
    assert_eq!(stamina(&rt), 0.0);
    rt.regenerate(2.0);
    assert!(stamina(&rt) > 0.0);
}

/// Somebody fighting the player puts its stamina on the combat rate
/// (`fCombatStaminaRegenRateMult` 0.35); a block costs a quarter of the
/// blow (CK wiki "Category:Settings").
#[test]
fn in_combat_stamina_comes_back_slower_and_a_block_costs() {
    let mut rt = booted();
    let player = rt.player();
    rt.block_stamina(player, 60.0);
    assert_eq!(stamina(&rt), 85.0);
    let foe = sky_loadorder::GlobalFormId::new(0, 0x900);
    rt.set_combat_target(foe, Some(player));
    rt.regenerate(1.0);
    assert!((stamina(&rt) - 86.75).abs() < 1e-3, "{}", stamina(&rt));
    rt.set_combat_target(foe, None);
    rt.regenerate(1.0);
    assert!((stamina(&rt) - 91.75).abs() < 1e-3, "{}", stamina(&rt));
}

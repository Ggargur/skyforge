//! Character progression over `sky_world::barter_fixture` (a load order
//! without `AVIF` or the progression settings: the masters' values):
//! skill ups give experience, level-ups take the player's choice and
//! give a perk point, the level reaches leveled things, a vendor's own
//! Speech does not change prices, and it all survives a save.
use crate::common;

use std::sync::Arc;

use common::{game_scripts, library};
use sky_papyrus::{MemoryLog, MemorySource};
use sky_runtime::Runtime;
use sky_runtime::barter::SPEECH;
use sky_runtime::progression::Attribute;
use sky_world::World;
use sky_world::barter_fixture::*;

fn world() -> Arc<World<'static>> {
    common::world_of(vec![("Barter.esm", barter_plugin())])
}

fn runtime() -> Runtime {
    runtime_on(world())
}

fn runtime_on(world: Arc<World<'static>>) -> Runtime {
    let mut src = MemorySource::default();
    for s in library().iter().chain(game_scripts().iter()) {
        src.insert(s.name(), s.build());
    }
    let mut rt = Runtime::new(world, src, MemoryLog::default());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    rt.take_messages();
    let me = rt.player();
    rt.set_actor_value(me, SPEECH, 15.0);
    rt
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
fn skill_ups_give_experience_and_fill_the_level_meter() {
    let mut rt = runtime();
    let me = rt.player();
    assert_eq!(rt.player_level(), 1);
    // Speech 15 to 17: 16 + 17 = 33 experience (fXPPerSkillRank 1), of
    // the 75 + 1 × 25 = 100 level 2 costs.
    rt.raise_skill_to(me, SPEECH, 17.0);
    assert!(close(rt.player_xp(), 33.0), "{}", rt.player_xp());
    assert!(close(rt.level_meter(), 0.33));
    // One notification for the raise: the level reached, and the meter
    // from where it was to where it is.
    let ups = rt.take_skill_ups();
    assert_eq!(ups.len(), 1);
    assert_eq!(ups[0].level, 17);
    assert_eq!(ups[0].player_level, 1);
    assert!(close(ups[0].meter.0, 0.0) && close(ups[0].meter.1, 0.33));
    assert!(!rt.level_up_ready());
    // Speech 17 to 24: 18 + … + 24 = 147; 180 in all, past 100.
    rt.raise_skill_to(me, SPEECH, 24.0);
    assert!(rt.level_up_ready());
    let last = rt.take_skill_ups().pop().expect("ups");
    assert!(last.meter.0 < 1.0 && last.meter.1 >= 1.0, "{last:?}");
    // The journal's stats count the nine skill levels.
    assert_eq!(rt.query_stat("Skill Increases"), 9);
    assert_eq!(rt.query_stat("Level Increases"), 0);
}

#[test]
fn a_level_up_takes_the_players_choice_and_gives_a_perk_point() {
    let mut rt = runtime();
    let me = rt.player();
    // Nothing waiting: nothing happens.
    assert!(!rt.level_up(Attribute::Health));
    rt.add_player_xp(100.0 + 125.0 + 10.0);
    let health = rt.actor_value_max(me, "health").expect("health");
    let carry = rt.actor_value(me, "carryweight").unwrap_or(0.0);
    assert!(rt.level_up(Attribute::Health));
    assert_eq!(rt.player_level(), 2);
    assert_eq!(rt.perk_points(), 1);
    assert!(close(
        rt.actor_value_max(me, "health").unwrap(),
        health + 10.0
    ));
    // Level 3 costs 75 + 2 × 25 = 125: still one waiting.
    assert!(rt.level_up_ready());
    let stamina = rt.actor_value_max(me, "stamina").expect("stamina");
    assert!(rt.level_up(Attribute::Stamina));
    assert_eq!((rt.player_level(), rt.perk_points()), (3, 2));
    assert!(close(
        rt.actor_value_max(me, "stamina").unwrap(),
        stamina + 10.0
    ));
    assert!(close(
        rt.actor_value(me, "carryweight").unwrap(),
        carry + 5.0
    ));
    assert!(close(rt.player_xp(), 10.0));
    assert!(!rt.level_up_ready());
    assert_eq!(rt.query_stat("Level Increases"), 2);
}

#[test]
fn the_vendors_own_speech_does_not_change_prices() {
    let mut rt = runtime();
    rt.add_to_faction(bid(MERCHANT_REF), bid(MERCHANT_FACTION));
    let v = rt.vendor_of(bid(MERCHANT_REF)).expect("a vendor");
    rt.set_actor_value(bid(MERCHANT_REF), SPEECH, 15.0);
    let low = rt.barter_prices(&v);
    rt.set_actor_value(bid(MERCHANT_REF), SPEECH, 100.0);
    assert_eq!(rt.barter_prices(&v), low);
    // The player's does.
    let me = rt.player();
    rt.set_actor_value(me, SPEECH, 100.0);
    assert!(rt.barter_prices(&v).buy < low.buy);
}

#[test]
fn the_level_reaches_the_world_and_survives_a_save() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    let me = rt.player();
    rt.set_player_level(9);
    rt.add_player_xp(42.0);
    rt.set_perk_points(3);
    assert_eq!(w.leveling().player_level(), 9);
    // A leveled reference keeps the level it was first made at.
    assert_eq!(w.reference_level(bid(MERCHANT_REF)), 9);
    rt.set_player_level(12);
    assert_eq!(w.reference_level(bid(MERCHANT_REF)), 9);
    let snap = rt.snapshot();
    assert_eq!(snap.progression.level, 12);
    assert_eq!(snap.progression.perk_points, 3);
    assert_eq!(
        snap.progression.locks.references.get(&bid(MERCHANT_REF)),
        Some(&9)
    );
    let w2 = world();
    let mut back = runtime_on(w2.clone());
    assert_eq!(back.player_level(), 1);
    back.restore(&snap);
    assert_eq!(back.player_level(), 12);
    assert!(close(back.player_xp(), 42.0));
    assert_eq!(back.perk_points(), 3);
    assert_eq!(w2.leveling().player_level(), 1, "held until it attaches");
    back.attach_leveling();
    assert_eq!(w2.leveling().player_level(), 12);
    assert_eq!(w2.reference_level(bid(MERCHANT_REF)), 9);
    assert_eq!(back.snapshot().progression, snap.progression);
    // The player's own level is its level, not a kept one.
    assert_eq!(back.actor_level(me), Some(12));
}

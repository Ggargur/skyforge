//! Living actors thrown to the ground (`sky_runtime::ragdoll`): who can
//! be, how long they are down, what ends it, and what a save keeps.
use crate::common;

use common::social::*;
use common::*;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, ObjRef, Value};
use sky_runtime::{Runtime, form_handle};

fn booted() -> (Runtime, MemoryLog) {
    let (mut rt, log) = runtime_over(world_of(vec![("Social.esm", common::social::plugin())]));
    rt.start_new_game().expect("startup");
    (rt, log)
}

fn obj(id: GlobalFormId, class: &str) -> ObjRef {
    ObjRef::new(form_handle(id), class)
}

#[test]
fn only_a_living_enabled_actor_can_be_thrown_down_once() {
    let (mut rt, _) = booted();
    let (player, npc, chest) = (rt.player(), gid(GUARD), gid(CHEST));
    assert!(
        !rt.ragdoll_actor(player, None),
        "the player is pushed by its body"
    );
    assert!(!rt.ragdoll_actor(chest, None), "not an actor");
    assert!(!rt.is_fallen(npc));
    assert!(rt.ragdoll_actor(npc, Some(player)));
    assert!(rt.is_ragdolled(npc) && rt.is_fallen(npc));
    assert_eq!(rt.ragdolled(), vec![npc]);
    assert!(!rt.is_dead(npc), "alive, only down");
    assert!(!rt.ragdoll_actor(npc, None), "down already");
    // The game is told to draw it again.
    assert!(rt.take_changed_references().contains(&npc));
}

#[test]
fn a_corpse_is_not_thrown_down() {
    let (mut rt, _) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    assert!(rt.kill(npc, Some(player)));
    assert!(!rt.ragdoll_actor(npc, None), "a corpse lies already");
    assert!(rt.is_fallen(npc), "dead is fallen too");
    assert!(!rt.is_ragdolled(npc));
}

#[test]
fn time_passes_for_those_down_and_getting_up_gives_back_their_foe() {
    let (mut rt, _) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    assert!(rt.ragdoll_actor(npc, Some(player)));
    assert!(
        rt.tick_ragdolls(0.5)
            .iter()
            .all(|&(_, t)| (t - 0.5).abs() < 1e-6)
    );
    let ages = rt.tick_ragdolls(1.0);
    assert_eq!(ages.len(), 1);
    assert_eq!(ages[0].0, npc);
    assert!((ages[0].1 - 1.5).abs() < 1e-6);
    // A time that is no number counts for nothing.
    assert!((rt.tick_ragdolls(f32::NAN)[0].1 - 1.5).abs() < 1e-6);
    rt.take_changed_references();
    assert_eq!(rt.end_ragdoll(npc), Some(Some(player)));
    assert!(!rt.is_fallen(npc));
    assert!(
        rt.take_changed_references().contains(&npc),
        "drawn upright again"
    );
    assert_eq!(rt.end_ragdoll(npc), None, "up already");
    assert!(rt.tick_ragdolls(1.0).is_empty());
    // It may be thrown down again, with no foe, and never its own.
    assert!(rt.ragdoll_actor(npc, Some(npc)));
    assert_eq!(rt.end_ragdoll(npc), Some(None));
}

#[test]
fn dying_or_being_disabled_while_down_ends_it_with_no_getting_up() {
    let (mut rt, _) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    // Killed where it lies: a corpse, not down.
    assert!(rt.ragdoll_actor(npc, Some(player)));
    assert!(rt.kill(npc, Some(player)));
    assert!(!rt.is_ragdolled(npc));
    assert!(rt.is_fallen(npc));
    assert!(rt.tick_ragdolls(1.0).is_empty());
    // Disabled while down: no longer down at the next tick.
    let (mut rt, _) = booted();
    assert!(rt.ragdoll_actor(npc, None));
    call(
        &mut rt,
        obj(npc, "ObjectReference"),
        "Disable",
        vec![Value::Bool(false)],
    );
    assert!(rt.tick_ragdolls(1.0).is_empty());
    assert!(!rt.is_ragdolled(npc));
}

/// Who is down is not in a save: whoever lay on the ground when it was
/// saved stands in the loaded game, and a runtime restored over another
/// forgets who was down in it.
#[test]
fn a_save_keeps_nobody_down() {
    let (mut rt, _) = booted();
    let npc = gid(GUARD);
    assert!(rt.ragdoll_actor(npc, None));
    let snap = rt.snapshot();
    let (mut fresh, _) = booted();
    fresh.restore(&snap);
    assert!(!fresh.is_ragdolled(npc) && !fresh.is_fallen(npc));
    // Down in the runtime a save is loaded over: not any more.
    let (mut over, _) = booted();
    assert!(over.ragdoll_actor(npc, None));
    over.restore(&snap);
    assert!(!over.is_ragdolled(npc));
    assert!(rt.is_ragdolled(npc), "the original goes on");
}

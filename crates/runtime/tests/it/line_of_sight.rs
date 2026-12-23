//! Line of sight: `RegisterForLOS` and its single forms, `HasLOS`, and the
//! host that answers them.
use crate::common;

use common::*;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::{Runtime, form_handle, summarize_log};

fn booted() -> (Runtime, sky_papyrus::MemoryLog) {
    let (mut rt, log) = runtime_over(world_of(vec![("Test.esm", plugin())]));
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    rt.take_messages();
    // The host is there.
    assert!(rt.sight_asks(4).is_empty());
    (rt, log)
}

fn obj(local: u32, class: &str) -> ObjRef {
    ObjRef::new(form_handle(gid(local)), class)
}

fn actor(local: u32) -> Value {
    Value::Object(obj(local, "Actor"))
}

fn player(rt: &Runtime) -> Value {
    Value::Object(ObjRef::new(form_handle(rt.player()), "Actor"))
}

/// The lever's script registers `function` for the player seeing the boss.
fn register(rt: &mut Runtime, function: &str) {
    let viewer = player(rt);
    call(
        rt,
        obj(LEVER, "LeverScript"),
        function,
        vec![viewer, actor(BOSS)],
    );
}

/// The host answers every ask with `seen`: the handlers queued.
fn answer(rt: &mut Runtime, seen: bool) -> usize {
    rt.sight_asks(4)
        .into_iter()
        .map(|(v, t)| rt.sight_result(v, t, Some(seen)))
        .sum()
}

#[test]
fn a_registration_answers_at_once_and_then_on_each_change() {
    let (mut rt, _) = booted();
    register(&mut rt, "RegisterForLOS");
    assert_eq!(rt.sight_asks(4), [(rt.player(), gid(BOSS))]);
    assert_eq!(answer(&mut rt, false), 1, "the loss at once");
    assert_eq!(answer(&mut rt, false), 0);
    assert_eq!(answer(&mut rt, true), 1);
    assert_eq!(answer(&mut rt, true), 0);
    assert_eq!(answer(&mut rt, false), 1);
    let viewer = player(&rt);
    call(
        &mut rt,
        obj(LEVER, "LeverScript"),
        "UnregisterForLOS",
        vec![viewer, actor(BOSS)],
    );
    assert!(rt.sight_asks(4).is_empty());
}

#[test]
fn the_single_forms_fire_once_for_their_own_side() {
    let (mut rt, _) = booted();
    register(&mut rt, "RegisterForSingleLOSGain");
    assert_eq!(answer(&mut rt, false), 0);
    assert_eq!(answer(&mut rt, true), 1);
    assert!(rt.sight_asks(4).is_empty(), "gone");
    register(&mut rt, "RegisterForSingleLOSLost");
    assert_eq!(answer(&mut rt, true), 0);
    assert_eq!(answer(&mut rt, false), 1);
    assert!(rt.sight_asks(4).is_empty());
}

#[test]
fn a_viewer_that_is_not_the_player_looks_only_at_actors() {
    let (mut rt, _) = booted();
    call(
        &mut rt,
        obj(LEVER, "LeverScript"),
        "RegisterForLOS",
        vec![actor(BOSS), Value::Object(obj(LEVER, "ObjectReference"))],
    );
    assert!(rt.sight_asks(4).is_empty());
}

#[test]
fn many_registrations_take_turns() {
    let (mut rt, _) = booted();
    for target in [BOSS, LEVER] {
        let viewer = player(&rt);
        call(
            &mut rt,
            obj(LEVER, "LeverScript"),
            "RegisterForLOS",
            vec![viewer, Value::Object(obj(target, "ObjectReference"))],
        );
    }
    let first = rt.sight_asks(1);
    let second = rt.sight_asks(1);
    assert_ne!(first, second);
    assert_eq!(rt.sight_asks(1), first);
}

#[test]
fn has_los_waits_for_the_hosts_answer() {
    let (mut rt, log) = booted();
    let viewer = player(&rt);
    let Value::Object(viewer) = viewer else {
        unreachable!()
    };
    rt.vm_mut().call_method(viewer, "HasLOS", vec![actor(BOSS)]);
    rt.run_ops(100_000);
    assert_eq!(rt.sight_asks(4), [(rt.player(), gid(BOSS))]);
    // A save ends the wait: a loaded game's script gets false.
    let snapshot = rt.snapshot();
    assert_eq!(snapshot.sight.waiting.len(), 1);
    rt.sight_result(rt.player(), gid(BOSS), None);
    assert!(rt.sight_asks(4).is_empty());
    assert_eq!(summarize_log(&log.entries()).errors, 0);
}

#[test]
fn has_los_returns_what_the_host_saw() {
    let (mut rt, _) = booted();
    for seen in [true, false] {
        let Value::Object(viewer) = player(&rt) else {
            unreachable!()
        };
        let id = rt.vm_mut().call_method(viewer, "HasLOS", vec![actor(BOSS)]);
        rt.run_ops(100_000);
        answer(&mut rt, seen);
        rt.run_ops(100_000);
        let got = rt.vm_mut().take_result(id);
        assert!(
            matches!(got, Some(Value::Bool(b)) if b == seen),
            "{seen}: {got:?}"
        );
    }
}

#[test]
fn a_registration_is_saved_with_what_it_last_saw() {
    let (mut rt, _) = booted();
    register(&mut rt, "RegisterForLOS");
    assert_eq!(answer(&mut rt, true), 1);
    let snapshot = rt.snapshot();
    assert_eq!(snapshot.sight.registrations.len(), 1);
    assert_eq!(snapshot.sight.check(), Ok(()));
    let (mut other, _) = booted();
    other.restore(&snapshot);
    assert_eq!(other.snapshot().sight, snapshot.sight);
    // Still seen: nothing new to say.
    assert_eq!(answer(&mut other, true), 0);
    assert_eq!(answer(&mut other, false), 1);
    // A load over a game with registrations leaves none of them.
    let (mut none, _) = booted();
    let empty = none.snapshot();
    other.restore(&empty);
    assert!(other.sight_asks(4).is_empty());
}

#[test]
fn a_load_over_a_running_game_ends_the_has_los_wait_with_false() {
    let (mut rt, _) = booted();
    let Value::Object(viewer) = player(&rt) else {
        unreachable!()
    };
    let id = rt.vm_mut().call_method(viewer, "HasLOS", vec![actor(BOSS)]);
    rt.run_ops(100_000);
    let save = rt.snapshot();
    rt.restore(&save);
    rt.run_ops(100_000);
    assert!(matches!(
        rt.vm_mut().take_result(id),
        Some(Value::Bool(false))
    ));
    assert!(rt.sight_asks(4).is_empty());
}

#[test]
fn what_is_deleted_takes_its_registrations_with_it() {
    let (mut rt, _) = booted();
    let made = call(
        &mut rt,
        obj(LEVER, "ObjectReference"),
        "PlaceAtMe",
        vec![Value::Object(obj(BOSS_NPC, "ActorBase"))],
    );
    let Value::Object(made) = made else {
        panic!("placed {made:?}")
    };
    let viewer = player(&rt);
    call(
        &mut rt,
        obj(LEVER, "LeverScript"),
        "RegisterForLOS",
        vec![viewer, Value::Object(made)],
    );
    let (_, target) = rt.sight_asks(4)[0];
    assert!(rt.delete_reference(target));
    assert!(rt.sight_asks(4).is_empty());
}

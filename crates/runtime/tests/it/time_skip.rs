//! Time passing at once: game-time registrations held until it is over,
//! and the sleep events.
use crate::common;

use common::*;
use std::time::Duration;

use sky_papyrus::{ObjRef, Value};
use sky_runtime::{Message, Runtime, form_handle};

fn traces(rt: &mut Runtime) -> Vec<String> {
    rt.take_messages()
        .into_iter()
        .filter_map(|m| match m {
            Message::Trace { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

fn lever() -> ObjRef {
    ObjRef::new(form_handle(gid(LEVER)), "LeverScript")
}

fn booted() -> Runtime {
    let (mut rt, _) = runtime();
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    rt.take_messages();
    rt
}

fn pass(rt: &mut Runtime, hours: f64) {
    rt.advance_time(Duration::ZERO, true, hours);
    rt.run_ops(100_000);
}

#[test]
fn game_updates_wait_for_the_time_to_pass_and_fire_once() {
    let mut rt = booted();
    call(
        &mut rt,
        lever(),
        "RegisterForUpdateGameTime",
        vec![Value::Float(1.0)],
    );
    rt.hold_game_updates(true);
    for _ in 0..8 {
        pass(&mut rt, 1.0);
    }
    assert!(traces(&mut rt).is_empty(), "nothing during the wait");
    rt.hold_game_updates(false);
    rt.run_ops(100_000);
    assert_eq!(traces(&mut rt), ["lever game time"], "once for eight hours");
    // The next interval counts from then.
    pass(&mut rt, 0.5);
    assert!(traces(&mut rt).is_empty());
    pass(&mut rt, 0.6);
    assert_eq!(traces(&mut rt), ["lever game time"]);
}

#[test]
fn a_single_update_fires_once_and_a_save_during_the_wait_keeps_it() {
    let mut rt = booted();
    call(
        &mut rt,
        lever(),
        "RegisterForSingleUpdateGameTime",
        vec![Value::Float(2.0)],
    );
    rt.hold_game_updates(true);
    pass(&mut rt, 5.0);
    let snap = rt.snapshot();
    let mut back = booted();
    back.restore(&snap);
    back.run_ops(100_000);
    // Restored paused until its cell loads.
    back.reference_loaded(gid(LEVER));
    back.run_ops(100_000);
    assert!(
        traces(&mut back).contains(&"lever game time".to_owned()),
        "due after the load"
    );
    rt.hold_game_updates(false);
    rt.run_ops(100_000);
    assert_eq!(traces(&mut rt), ["lever game time"]);
    pass(&mut rt, 5.0);
    assert!(traces(&mut rt).is_empty(), "single updates fire once");
}

#[test]
fn registered_scripts_get_the_sleep_events_across_a_save() {
    let mut rt = booted();
    assert_eq!(rt.send_sleep_start(1.0, 1.5), 0, "nobody registered");
    call(&mut rt, lever(), "RegisterForSleep", vec![]);
    let snap = rt.snapshot();
    let mut back = booted();
    back.restore(&snap);
    back.run_ops(100_000);
    back.take_messages();
    assert_eq!(back.send_sleep_start(1.0, 1.5), 1);
    back.run_ops(100_000);
    assert_eq!(traces(&mut back), ["sleep start"]);
    assert_eq!(back.send_sleep_stop(false), 1);
    back.run_ops(100_000);
    assert_eq!(traces(&mut back), ["sleep stop"]);
    call(&mut back, lever(), "UnregisterForSleep", vec![]);
    assert_eq!(back.send_sleep_stop(false), 0);
}

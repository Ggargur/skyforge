//! Time passing at once: game-time registrations held until it is over,
//! and the sleep events.
use crate::common;

use common::*;
use std::time::Duration;

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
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

#[test]
fn the_players_current_location_is_that_of_the_cell_the_host_names() {
    const INN_LOC: u32 = 0x800;
    const INN_CELL: u32 = 0x801;
    let mut inn = tes4(1, 0, &["Test.esm"], None);
    let body = sub(b"EDID", &zstr("InnLoc"));
    inn.extend(group(
        *b"LCTN",
        0,
        &record(b"LCTN", 0, 0x0100_0000 | INN_LOC, &body),
    ));
    let body = [
        sub(b"EDID", &zstr("InnCell")),
        sub(b"XLCN", &(0x0100_0000 | INN_LOC).to_le_bytes()),
    ]
    .concat();
    let cell = record(b"CELL", 0, 0x0100_0000 | INN_CELL, &body);
    let block = group(1i32.to_le_bytes(), 3, &cell);
    inn.extend(group(*b"CELL", 0, &group(1i32.to_le_bytes(), 2, &block)));
    let (mut rt, _) = runtime_over(world_of(vec![("Test.esm", plugin()), ("Inn.esm", inn)]));
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);

    let player = ObjRef::new(form_handle(rt.player()), "Actor");
    let at = |rt: &mut Runtime| match call(rt, player.clone(), "GetCurrentLocation", vec![]) {
        Value::Object(o) => Some(o.handle),
        _ => None,
    };
    assert_eq!(at(&mut rt), None, "no cell told yet");
    rt.set_player_cell(Some(GlobalFormId::new(1, INN_CELL)));
    assert_eq!(
        at(&mut rt),
        Some(form_handle(GlobalFormId::new(1, INN_LOC)))
    );
    rt.set_player_cell(Some(gid(0x900)));
    assert_eq!(at(&mut rt), None, "a cell with no location");
}

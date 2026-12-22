//! Map markers: the natives, discovery and what a load restores, over the
//! synthetic `marker_fixture`.

use crate::common::{self, call};

use sky_papyrus::{ObjRef, Value};
use sky_runtime::{Runtime, form_handle};
use sky_world::marker_fixture::*;

fn booted() -> Runtime {
    let (mut rt, _) = common::runtime_over(marker_world().expect("world"));
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    rt
}

fn marker(id: u32) -> ObjRef {
    ObjRef::new(form_handle(gid(id)), "ObjectReference")
}

fn flags(rt: &mut Runtime, id: u32) -> (bool, bool) {
    let read = |rt: &mut Runtime, f: &str| match call(rt, marker(id), f, vec![]) {
        Value::Bool(b) => b,
        other => panic!("{other:?}"),
    };
    (
        read(rt, "IsMapMarkerVisible"),
        read(rt, "CanFastTravelToMarker"),
    )
}

fn discovered(rt: &Runtime) -> i32 {
    rt.query_stat("Locations Discovered")
}

#[test]
fn scripts_put_markers_on_the_map_and_open_travel() {
    let mut rt = booted();
    assert_eq!(flags(&mut rt, TOWN), (true, false));
    assert_eq!(flags(&mut rt, CAVE), (false, false));
    assert_eq!(flags(&mut rt, CITY), (true, true));
    assert_eq!(flags(&mut rt, ROCK), (false, false));

    call(&mut rt, marker(CAVE), "AddToMap", vec![Value::Bool(false)]);
    assert_eq!(flags(&mut rt, CAVE), (true, false));
    call(&mut rt, marker(CAVE), "AddToMap", vec![Value::Bool(true)]);
    assert_eq!(flags(&mut rt, CAVE), (true, true));
    call(
        &mut rt,
        marker(CITY),
        "EnableFastTravel",
        vec![Value::Bool(false)],
    );
    assert_eq!(flags(&mut rt, CITY), (true, false));
    // Not a discovery, and nothing for a reference that is no marker.
    call(&mut rt, marker(ROCK), "AddToMap", vec![Value::Bool(true)]);
    assert_eq!(flags(&mut rt, ROCK), (false, false));
    assert_eq!(discovered(&rt), 0);
    assert_eq!(
        rt.snapshot().markers.entries,
        [(gid(CAVE), 3), (gid(CITY), 1)]
    );
}

#[test]
fn a_marker_is_discovered_once_and_stays_so_after_a_load() {
    let mut rt = booted();
    assert!(rt.discover_map_marker(gid(TOWN), 1));
    assert!(!rt.discover_map_marker(gid(TOWN), 1));
    assert!(!rt.discover_map_marker(gid(CITY), 3), "open already");
    assert!(!rt.discover_map_marker(gid(RUIN), 0), "disabled");
    assert_eq!(discovered(&rt), 1);
    assert_eq!(rt.map_marker_flags(gid(TOWN), 1), 3);
    assert_eq!(
        rt.map_marker_states([(gid(TOWN), 1), (gid(RUIN), 0), (gid(CAVE), 0)]),
        [Some(3), None, Some(0)]
    );

    let snap = rt.snapshot();
    let mut fresh = booted();
    assert!(fresh.discover_map_marker(gid(CAVE), 0));
    fresh.restore(&snap);
    assert_eq!(fresh.map_marker_flags(gid(CAVE), 0), 0, "the old session's");
    assert!(!fresh.discover_map_marker(gid(TOWN), 1));
    assert_eq!(discovered(&fresh), 1);
}

#[test]
fn scripts_turn_fast_travel_off_ask_for_it_and_a_load_remembers_the_switch() {
    let mut rt = booted();
    let game = |rt: &mut Runtime, f: &str, args| common::call_static(rt, "Game", f, args);
    let enabled = |rt: &mut Runtime| game(rt, "IsFastTravelEnabled", vec![]);
    assert!(matches!(enabled(&mut rt), Value::Bool(true)));
    game(&mut rt, "EnableFastTravel", vec![Value::Bool(false)]);
    assert!(matches!(enabled(&mut rt), Value::Bool(false)));
    assert!(!rt.fast_travel_enabled());

    let snap = rt.snapshot();
    let mut fresh = booted();
    assert!(fresh.fast_travel_enabled());
    fresh.restore(&snap);
    assert!(!fresh.fast_travel_enabled());

    assert_eq!(rt.take_fast_travel(), None);
    game(&mut rt, "FastTravel", vec![Value::Object(marker(CITY))]);
    assert_eq!(rt.take_fast_travel(), Some(gid(CITY)));
    assert_eq!(rt.take_fast_travel(), None);
}

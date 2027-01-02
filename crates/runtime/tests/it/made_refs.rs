//! References made at play: their scripts at once, and `Delete`.

use std::sync::Arc;
use std::time::Duration;

use crate::common::{self, *};
use sky_papyrus::testutil::{Func, Script};
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_runtime::{AnimationGraph, Runtime, form_handle};

#[test]
fn a_script_can_use_what_it_just_placed_as_its_script_type() {
    let spawner = Script::new("Spawner").func(
        "",
        "Spawn",
        Func::new("LeverScript")
            .global()
            .params(&[("at", "ObjectReference"), ("what", "Form")])
            .locals(&[("::ref", "ObjectReference"), ("::cast", "LeverScript")])
            .code(
                "CallMethod PlaceAtMe at ::ref what 1 false false\n\
                 Cast ::cast ::ref\n\
                 Return ::cast",
            ),
    );
    let world: Arc<_> = common::world();
    let mut src = MemorySource::default();
    for s in (library().iter().chain(game_scripts().iter())).chain([&spawner]) {
        src.insert(s.name(), s.build());
    }
    let log = MemoryLog::default();
    let mut rt = Runtime::new(world, src, log.clone());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    let object = |id, class: &str| Value::Object(ObjRef::new(form_handle(gid(id)), class));
    let got = call_static(
        &mut rt,
        "Spawner",
        "Spawn",
        vec![
            object(MARKER, "ObjectReference"),
            object(LEVER_BASE, "Activator"),
        ],
    );
    assert!(
        matches!(got, Value::Object(_)),
        "`PlaceAtMe(lever) as LeverScript` is {got:?}; log: {}",
        log.text()
    );
}

#[test]
fn a_deleted_reference_leaves_no_script_instance_behind() {
    let (mut rt, _) = runtime();
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    let made = rt
        .place_at(gid(LEVER_BASE), gid(MARKER), 1)
        .expect("placed");
    rt.reference_loaded(made);
    rt.run_ops(1_000_000);
    let kept = |rt: &mut Runtime| {
        let vm = rt.snapshot().vm;
        vm.objects
            .iter()
            .find(|o| o.handle == form_handle(made))
            .map_or(0, |o| o.instances.len())
    };
    assert_eq!(kept(&mut rt), 1, "the lever has its script");
    // A script's `Delete`: gone at once, as nothing holds it.
    let lever = ObjRef::new(form_handle(made), "ObjectReference");
    call(&mut rt, lever, "Delete", vec![]);
    rt.run_ops(1_000_000);
    assert_eq!(kept(&mut rt), 0, "its script instance is still saved");
    assert_eq!(rt.deleted_waiting(), 0);
    assert!(rt.position(made).is_none(), "its state is still kept");
}

#[test]
fn a_deleted_reference_stays_while_it_waits_for_animation_events() {
    let (mut rt, _) = runtime();
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    let made = rt
        .place_at(gid(LEVER_BASE), gid(MARKER), 1)
        .expect("placed");
    rt.reference_loaded(made);
    rt.run_ops(1_000_000);
    let graph = AnimationGraph::new(["FootLeft"]);
    rt.set_animation_graph(gid(BOSS), Some(Arc::new(graph)));
    let lever = || ObjRef::new(form_handle(made), "LeverScript");
    let boss = Value::Object(ObjRef::new(form_handle(gid(BOSS)), "Actor"));
    let event = vec![boss, Value::from("FootLeft")];
    let got = call(&mut rt, lever(), "RegisterForAnimationEvent", event);
    assert!(matches!(got, Value::Bool(true)), "{got:?}");
    call(&mut rt, lever(), "Delete", vec![]);
    assert_eq!(rt.deleted_waiting(), 1);
    assert!(rt.position(made).is_some());
    // The sender's graph goes, and the registration with it.
    rt.set_animation_graph(gid(BOSS), None);
    rt.run_ops(1_000_000);
    rt.advance_time(Duration::from_secs(1), false, 0.0);
    rt.run_ops(1_000_000);
    assert_eq!(rt.deleted_waiting(), 0);
    assert!(rt.position(made).is_none());
}

//! Animation events: scripts register for a graph's events and get
//! `OnAnimationEvent`; the natives that send events to a graph queue
//! requests for the host.
use crate::common;

use std::sync::Arc;

use common::*;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::{AnimationGraph, AnimationRequest, Message, Runtime, form_handle, summarize_log};

const IDLE: u32 = 0x0100_0800;

fn idle_plugin() -> Vec<u8> {
    let mut f = tes4(0, 0, &["Test.esm"], None);
    let idle = [
        sub(b"EDID", &zstr("IdleWave")),
        sub(b"ENAM", &zstr("IdleWaveStart")),
    ]
    .concat();
    f.extend(group(*b"IDLE", 0, &record(b"IDLE", 0, IDLE, &idle)));
    f
}

fn booted() -> (Runtime, sky_papyrus::MemoryLog) {
    let world = world_of(vec![("Test.esm", plugin()), ("Idles.esp", idle_plugin())]);
    let (mut rt, log) = runtime_over(world);
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    traces(&mut rt);
    (rt, log)
}

fn traces(rt: &mut Runtime) -> Vec<String> {
    rt.take_messages()
        .into_iter()
        .filter_map(|m| match m {
            Message::Trace { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

fn obj(local: u32, class: &str) -> ObjRef {
    ObjRef::new(form_handle(gid(local)), class)
}

fn lever() -> ObjRef {
    obj(LEVER, "LeverScript")
}

fn boss() -> Value {
    Value::Object(obj(BOSS, "Actor"))
}

fn graph(events: &[&str]) -> Option<Arc<AnimationGraph>> {
    Some(Arc::new(AnimationGraph::new(events.iter().copied())))
}

fn register(rt: &mut Runtime, who: ObjRef, event: &str) -> Value {
    call(
        rt,
        who,
        "RegisterForAnimationEvent",
        vec![boss(), Value::from(event)],
    )
}

#[test]
fn a_registered_script_gets_the_events_in_order() {
    let (mut rt, log) = booted();
    // No graph yet: the registration fails.
    assert!(matches!(
        register(&mut rt, lever(), "FootLeft"),
        Value::Bool(false)
    ));
    rt.set_animation_graph(gid(BOSS), graph(&["FootLeft", "FootRight", "weaponSwing"]));
    // Not an event of the graph.
    assert!(matches!(
        register(&mut rt, lever(), "NotAnEvent"),
        Value::Bool(false)
    ));
    assert!(!rt.wants_animation_events(gid(BOSS)));
    for e in ["weaponswing", "FootLeft"] {
        assert!(matches!(register(&mut rt, lever(), e), Value::Bool(true)));
    }
    assert!(rt.wants_animation_events(gid(BOSS)));
    // Other references' events and unregistered ones reach nobody.
    assert_eq!(rt.animation_events(gid(LEVER), ["FootLeft"]), 0);
    let n = rt.animation_events(gid(BOSS), ["FootRight", "FootLeft", "weaponSwing"]);
    assert_eq!(n, 2);
    rt.run_ops(1_000_000);
    let boss_id = gid(BOSS).0 as i32;
    assert_eq!(
        traces(&mut rt),
        [
            format!("anim {boss_id} FootLeft"),
            format!("anim {boss_id} weaponSwing")
        ]
    );
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());
}

#[test]
fn events_go_only_to_the_script_that_registered() {
    let (mut rt, _log) = booted();
    rt.set_animation_graph(gid(BOSS), graph(&["FootLeft"]));
    // RefExtra on the same reference registers: LeverScript must not hear
    // it (and RefExtra has no handler, so nothing is traced).
    assert!(matches!(
        register(&mut rt, obj(LEVER, "RefExtra"), "FootLeft"),
        Value::Bool(true)
    ));
    rt.animation_events(gid(BOSS), ["FootLeft"]);
    rt.run_ops(1_000_000);
    assert!(traces(&mut rt).is_empty());
}

#[test]
fn unregistering_and_unloading_end_the_events() {
    let (mut rt, _log) = booted();
    rt.set_animation_graph(gid(BOSS), graph(&["FootLeft", "FootRight"]));
    register(&mut rt, lever(), "FootLeft");
    register(&mut rt, lever(), "FootRight");
    call(
        &mut rt,
        lever(),
        "UnregisterForAnimationEvent",
        vec![boss(), Value::from("footleft")],
    );
    rt.animation_events(gid(BOSS), ["FootLeft", "FootRight"]);
    rt.run_ops(1_000_000);
    let boss_id = gid(BOSS).0 as i32;
    assert_eq!(traces(&mut rt), [format!("anim {boss_id} FootRight")]);
    // The 3D goes: the registration is lost, and the owner told.
    assert_eq!(rt.set_animation_graph(gid(BOSS), None), 1);
    rt.run_ops(1_000_000);
    assert_eq!(
        traces(&mut rt),
        [format!("unregistered {boss_id} FootRight")]
    );
    rt.set_animation_graph(gid(BOSS), graph(&["FootLeft", "FootRight"]));
    rt.animation_events(gid(BOSS), ["FootRight"]);
    rt.run_ops(1_000_000);
    assert!(traces(&mut rt).is_empty());
}

#[test]
fn scripts_send_events_to_graphs() {
    let (mut rt, log) = booted();
    rt.set_animation_graph(gid(BOSS), graph(&["IdleWaveStart", "attackStart"]));
    call_static(
        &mut rt,
        "Debug",
        "SendAnimationEvent",
        vec![boss(), Value::from("attackStart")],
    );
    // Without the event, or without a graph, nothing goes.
    call_static(
        &mut rt,
        "Debug",
        "SendAnimationEvent",
        vec![boss(), Value::from("nope")],
    );
    let played = call(
        &mut rt,
        obj(BOSS, "Actor"),
        "PlayAnimation",
        vec![Value::from("attackStart")],
    );
    assert!(matches!(played, Value::Bool(true)));
    let none = call(
        &mut rt,
        obj(LEVER, "ObjectReference"),
        "PlayAnimation",
        vec![Value::from("attackStart")],
    );
    assert!(matches!(none, Value::Bool(false)));
    let idle = Value::Object(ObjRef::new(
        form_handle(GlobalFormId::new(1, IDLE & 0xFF_FFFF)),
        "Idle",
    ));
    let waved = call(&mut rt, obj(BOSS, "Actor"), "PlayIdle", vec![idle]);
    assert!(matches!(waved, Value::Bool(true)));
    let ev = |e: &str| AnimationRequest::Event {
        reference: gid(BOSS),
        event: e.into(),
    };
    assert_eq!(
        rt.take_animation_requests(),
        [ev("attackStart"), ev("attackStart"), ev("IdleWaveStart")]
    );
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());
}

#[test]
fn play_animation_and_wait_returns_when_the_graph_raises_the_event() {
    let (mut rt, _log) = booted();
    rt.set_animation_graph(gid(BOSS), graph(&["attackStart", "attackStop"]));
    let wait = |rt: &mut Runtime| {
        let id = rt.vm_mut().call_method(
            obj(BOSS, "Actor"),
            "PlayAnimationAndWait",
            vec![Value::from("attackStart"), Value::from("attackStop")],
        );
        rt.run_ops(1_000_000);
        id
    };
    let id = wait(&mut rt);
    assert!(rt.vm_mut().take_result(id).is_none(), "still waiting");
    assert!(rt.wants_animation_events(gid(BOSS)));
    rt.animation_events(gid(BOSS), ["attackStart"]);
    rt.run_ops(1_000_000);
    assert!(rt.vm_mut().take_result(id).is_none(), "not that one");
    rt.animation_events(gid(BOSS), ["AttackStop"]);
    rt.run_ops(1_000_000);
    assert!(matches!(
        rt.vm_mut().take_result(id),
        Some(Value::Bool(true))
    ));
    // The graph goes while it waits: false.
    let id = wait(&mut rt);
    rt.set_animation_graph(gid(BOSS), None);
    rt.run_ops(1_000_000);
    assert!(matches!(
        rt.vm_mut().take_result(id),
        Some(Value::Bool(false))
    ));
}

/// A bear trap's script: it sends `Trigger01` and then waits for the graph
/// to raise `Trans01`, and only then stops striking.
#[test]
fn wait_for_an_animation_event_sends_nothing_and_returns_when_it_is_raised() {
    let (mut rt, _log) = booted();
    rt.set_animation_graph(gid(BOSS), graph(&["Trigger01", "Trans01"]));
    let wait = |rt: &mut Runtime, event: &str| {
        let id = rt.vm_mut().call_method(
            obj(BOSS, "Actor"),
            "WaitForAnimationEvent",
            vec![Value::from(event)],
        );
        rt.run_ops(1_000_000);
        id
    };
    let result = |rt: &mut Runtime, id| {
        rt.run_ops(1_000_000);
        rt.vm_mut().take_result(id)
    };
    let id = wait(&mut rt, "Trans01");
    assert!(result(&mut rt, id).is_none(), "still waiting");
    assert!(rt.take_animation_requests().is_empty());
    assert!(rt.wants_animation_events(gid(BOSS)));
    rt.animation_events(gid(BOSS), ["TRANS01"]);
    assert!(matches!(result(&mut rt, id), Some(Value::Bool(true))));
    // The graph goes while it waits, the event is not one of it, or there
    // is no graph: false.
    let id = wait(&mut rt, "Trans01");
    rt.set_animation_graph(gid(BOSS), None);
    assert!(matches!(result(&mut rt, id), Some(Value::Bool(false))));
    let id = wait(&mut rt, "Trans01");
    assert!(matches!(result(&mut rt, id), Some(Value::Bool(false))));
    rt.set_animation_graph(gid(BOSS), graph(&["Trans01"]));
    let id = wait(&mut rt, "Done");
    assert!(matches!(result(&mut rt, id), Some(Value::Bool(false))));
    // A load ends it too.
    let id = wait(&mut rt, "Trans01");
    let snap = rt.snapshot();
    assert_eq!(snap.anim_waiting.len(), 1);
    rt.restore(&snap);
    assert!(!rt.wants_animation_events(gid(BOSS)));
    assert!(matches!(result(&mut rt, id), Some(Value::Bool(false))));
}

/// The player has a second graph, the first person's: its events end waits,
/// and a registration still hears an event both raise once.
#[test]
fn a_second_graph_s_events_end_waits_and_no_registration_hears_them_twice() {
    let (mut rt, log) = booted();
    rt.set_animation_graph(gid(BOSS), graph(&["FootLeft", "FadeOut"]));
    let heard = register(&mut rt, lever(), "FootLeft");
    assert!(matches!(heard, Value::Bool(true)));
    let call = |rt: &mut Runtime, name: &str, args: &[&str]| {
        let args = args.iter().map(|a| Value::from(*a)).collect();
        let id = rt.vm_mut().call_method(obj(BOSS, "Actor"), name, args);
        rt.run_ops(1_000_000);
        id
    };
    let result = |rt: &mut Runtime, id| {
        rt.run_ops(1_000_000);
        rt.vm_mut().take_result(id)
    };
    traces(&mut rt);
    let fade = call(&mut rt, "WaitForAnimationEvent", &["FadeOut"]);
    rt.animation_events(gid(BOSS), ["FootLeft"]);
    rt.second_graph_events(gid(BOSS), ["FootLeft", "FADEOUT"]);
    assert!(matches!(result(&mut rt, fade), Some(Value::Bool(true))));
    let heard = traces(&mut rt);
    assert_eq!(heard.len(), 1, "{heard:?} {}", log.text());

    // Without that graph, `WaitForAnimationEvent` would hang on what it
    // alone raises: false. `PlayAnimationAndWait` is left waiting.
    let fade = call(&mut rt, "WaitForAnimationEvent", &["FadeOut"]);
    let play = call(&mut rt, "PlayAnimationAndWait", &["FootLeft", "FadeOut"]);
    rt.end_event_waits(gid(BOSS));
    assert!(matches!(result(&mut rt, fade), Some(Value::Bool(false))));
    assert!(result(&mut rt, play).is_none());
    rt.second_graph_events(gid(BOSS), ["FadeOut"]);
    assert!(matches!(result(&mut rt, play), Some(Value::Bool(true))));
}

#[test]
fn a_load_ends_a_play_animation_and_wait_with_false() {
    let (mut rt, _log) = booted();
    rt.set_animation_graph(gid(BOSS), graph(&["attackStart", "attackStop"]));
    let id = rt.vm_mut().call_method(
        obj(BOSS, "Actor"),
        "PlayAnimationAndWait",
        vec![Value::from("attackStart"), Value::from("attackStop")],
    );
    rt.run_ops(1_000_000);
    let snap = rt.snapshot();
    assert_eq!(snap.anim_waiting.len(), 1);
    rt.restore(&snap);
    // Nothing waits any more: the host's new graph starts over.
    assert!(!rt.wants_animation_events(gid(BOSS)));
    rt.run_ops(1_000_000);
    assert!(matches!(
        rt.vm_mut().take_result(id),
        Some(Value::Bool(false))
    ));
    // The stack let go of its instance: the reference's scripts run again.
    rt.set_animation_graph(gid(BOSS), graph(&["attackStart", "attackStop"]));
    let again = rt.vm_mut().call_method(
        obj(BOSS, "Actor"),
        "PlayAnimationAndWait",
        vec![Value::from("attackStart"), Value::from("attackStop")],
    );
    rt.run_ops(1_000_000);
    rt.animation_events(gid(BOSS), ["attackStop"]);
    rt.run_ops(1_000_000);
    assert!(matches!(
        rt.vm_mut().take_result(again),
        Some(Value::Bool(true))
    ));
}

/// The executioner's block: the script makes others dependents of the
/// victim and plays the idle on the victim alone.
#[test]
fn an_idle_played_on_an_actor_reaches_its_dependents_and_their_parts_are_kept() {
    let (mut rt, log) = booted();
    let (me, other) = (gid(BOSS), gid(BARE_LEVER));
    for who in [me, other] {
        rt.set_animation_graph(who, graph(&["IdleWaveStart"]));
    }
    let lever = Value::Object(obj(BARE_LEVER, "ObjectReference"));
    let added =
        |rt: &mut Runtime, name: &str| call(rt, obj(BOSS, "Actor"), name, vec![lever.clone()]);
    let wave = |rt: &mut Runtime| {
        let idle = Value::Object(ObjRef::new(
            form_handle(GlobalFormId::new(1, IDLE & 0xFF_FFFF)),
            "Idle",
        ));
        call(rt, obj(BOSS, "Actor"), "PlayIdle", vec![idle]);
        rt.take_animation_requests()
            .into_iter()
            .map(|r| match r {
                AnimationRequest::Event { reference, .. } => reference,
            })
            .collect::<Vec<_>>()
    };
    let name = "AddDependentAnimatedObjectReference";
    assert!(matches!(added(&mut rt, name), Value::Bool(true)));
    assert_eq!(wave(&mut rt), [other, me]);
    for who in [me, other] {
        assert_eq!(rt.held_idle(who).as_deref(), Some("IdleWaveStart"));
    }

    // Saved and loaded, the parts stay and the dependents do not.
    let snap = rt.snapshot();
    rt.restore(&snap);
    assert_eq!(rt.held_idle(other).as_deref(), Some("IdleWaveStart"));
    for who in [me, other] {
        rt.set_animation_graph(who, graph(&["IdleWaveStart"]));
    }
    assert_eq!(wave(&mut rt), [me]);

    // Left its furniture, or the one that leads died: over.
    rt.drop_held_idle(me);
    assert_eq!(rt.held_idle(me), None);
    assert!(matches!(added(&mut rt, name), Value::Bool(true)));
    wave(&mut rt);
    assert!(rt.kill_outright(me, None));
    for who in [me, other] {
        assert_eq!(rt.held_idle(who), None);
    }
    assert!(rt.snapshot().held_idles.is_empty());

    let name = "RemoveDependentAnimatedObjectReference";
    assert!(matches!(added(&mut rt, name), Value::Bool(false)));
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());
}

#[test]
fn registrations_are_kept_in_a_save_until_the_graph_goes() {
    let (mut rt, _log) = booted();
    rt.set_animation_graph(gid(BOSS), graph(&["FootLeft"]));
    register(&mut rt, lever(), "FootLeft");
    let snap = rt.snapshot();
    assert_eq!(snap.anim_registrations.len(), 1);
    let (mut rt, _log) = booted();
    rt.restore(&snap);
    // The graph the host reads again does not have to be asked anew.
    assert!(rt.wants_animation_events(gid(BOSS)));
    rt.set_animation_graph(gid(BOSS), graph(&["FootLeft"]));
    assert_eq!(rt.animation_events(gid(BOSS), ["footleft"]), 1);
    rt.run_ops(1_000_000);
    let boss_id = gid(BOSS).0 as i32;
    assert_eq!(traces(&mut rt), [format!("anim {boss_id} footleft")]);
    // Restored over itself, it is there once.
    rt.restore(&snap);
    assert_eq!(rt.snapshot().anim_registrations, snap.anim_registrations);
    rt.set_animation_graph(gid(BOSS), graph(&["FootLeft"]));
    assert_eq!(rt.set_animation_graph(gid(BOSS), None), 1);
    assert!(rt.snapshot().anim_registrations.is_empty());
}

/// An object's graph has its events taken apart from the actors', and a
/// wait on a graph that came to rest ends with false.
#[test]
fn an_objects_requests_are_taken_apart_and_its_waits_end_at_rest() {
    let (mut rt, _log) = booted();
    let (actor, lever) = (gid(BOSS), gid(BARE_LEVER));
    rt.set_animation_graph(actor, graph(&["go"]));
    rt.set_animation_graph(lever, graph(&["pull", "pulled"]));
    call_static(
        &mut rt,
        "Debug",
        "SendAnimationEvent",
        vec![boss(), Value::from("go")],
    );
    let wait = rt.vm_mut().call_method(
        obj(BARE_LEVER, "ObjectReference"),
        "PlayAnimationAndWait",
        vec![Value::from("pull"), Value::from("pulled")],
    );
    rt.run_ops(1_000_000);
    let to = |reference, event: &str| AnimationRequest::Event {
        reference,
        event: event.into(),
    };
    assert_eq!(
        rt.take_animation_requests_where(|r| r == lever),
        [to(lever, "pull")]
    );
    assert_eq!(rt.take_animation_requests(), [to(actor, "go")]);
    assert!(rt.vm_mut().take_result(wait).is_none());
    rt.end_animation_waits(lever);
    rt.run_ops(1_000_000);
    assert!(matches!(
        rt.vm_mut().take_result(wait),
        Some(Value::Bool(false))
    ));
}

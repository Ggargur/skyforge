//! `Actor.SetVehicle`: the tie, its end and a save.
use crate::common;

use common::*;

use sky_papyrus::{ObjRef, Value};
use sky_runtime::{AnimationGraph, AnimationRequest, Runtime, form_handle};
use std::sync::Arc;

fn set(rt: &mut Runtime, rider: u32, vehicle: Option<u32>) {
    let object = |id| ObjRef::new(form_handle(gid(id)), "Actor");
    let to = vehicle.map_or(Value::None, |v| Value::Object(object(v)));
    rt.vm_mut()
        .call_method(object(rider), "SetVehicle", vec![to]);
    rt.run_ops(10_000);
}

#[test]
fn set_vehicle_ties_an_actor_until_it_is_let_go_and_is_saved() {
    let (mut rt, _log) = common::social::runtime();
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    let (rider, cart) = (common::social::GUARD, common::social::PLAIN_DOOR);

    set(&mut rt, rider, Some(cart));
    assert_eq!(rt.riders(), [(gid(rider), gid(cart))]);
    // A vehicle cannot ride its own rider.
    set(&mut rt, cart, Some(rider));
    assert_eq!(rt.riders().len(), 1);

    let snap = rt.snapshot();
    let (mut loaded, _log) = common::social::runtime();
    loaded.restore(&snap);
    assert_eq!(loaded.vehicle_of(gid(rider)), Some(gid(cart)));

    // `None` and the actor itself both let it go.
    for none in [None, Some(rider)] {
        set(&mut rt, rider, Some(cart));
        set(&mut rt, rider, none);
        assert_eq!(rt.vehicle_of(gid(rider)), None);
    }
}

/// The events the graph of `rider` was told by a load, once it has one.
fn replayed(rt: &mut Runtime, rider: u32) -> Vec<String> {
    // No graph yet: kept for later.
    rt.replay_cart_idle(gid(rider));
    assert_eq!(rt.take_animation_requests(), []);
    let graph = AnimationGraph::new(["IdleCartDriverIdle", "IdleWave"]);
    rt.set_animation_graph(gid(rider), Some(Arc::new(graph)));
    rt.replay_cart_idle(gid(rider));
    rt.replay_cart_idle(gid(rider));
    let told = rt.take_animation_requests();
    told.into_iter()
        .map(|AnimationRequest::Event { event, .. }| event)
        .collect()
}

#[test]
fn a_riders_cart_idle_is_saved_and_told_again_once() {
    let (mut rt, _log) = common::social::runtime();
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    let (rider, cart) = (common::social::GUARD, common::social::PLAIN_DOOR);
    let tell = |rt: &mut Runtime, event: &str| {
        let who = Value::Object(ObjRef::new(form_handle(gid(rider)), "Actor"));
        rt.vm_mut()
            .call_static("Debug", "SendAnimationEvent", vec![who, event.into()])
            .expect("called");
        rt.run_ops(10_000);
    };
    // Told on foot: not a rider's.
    tell(&mut rt, "IdleCartDriverIdle");
    assert!(rt.snapshot().cart_idles.is_empty());

    set(&mut rt, rider, Some(cart));
    tell(&mut rt, "IdleCartDriverIdle");
    // Another idle does not take its place.
    tell(&mut rt, "IdleWave");
    let snap = rt.snapshot();
    assert_eq!(snap.cart_idles, [(gid(rider), "IdleCartDriverIdle".into())]);
    let (mut loaded, _log) = common::social::runtime();
    loaded.restore(&snap);
    assert_eq!(replayed(&mut loaded, rider), ["IdleCartDriverIdle"]);

    // Let go, the idle goes with the tie.
    set(&mut rt, rider, None);
    assert!(rt.snapshot().cart_idles.is_empty());
}

#[test]
fn a_reset_parts_a_rider_from_its_cart_idle_too() {
    let (mut rt, _log) = common::social::runtime();
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    let (rider, cart) = (common::social::GUARD, common::social::PLAIN_DOOR);
    let who = || ObjRef::new(form_handle(gid(rider)), "Actor");
    set(&mut rt, rider, Some(cart));
    let args = vec![Value::Object(who()), "IdleCartDriverIdle".into()];
    rt.vm_mut()
        .call_static("Debug", "SendAnimationEvent", args)
        .expect("called");
    rt.run_ops(10_000);
    assert_eq!(rt.snapshot().cart_idles.len(), 1);

    rt.vm_mut().call_method(who(), "Reset", vec![Value::None]);
    rt.run_ops(10_000);
    let snap = rt.snapshot();
    assert_eq!((snap.riders, snap.cart_idles), (vec![], vec![]));
}

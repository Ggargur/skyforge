//! `Actor.SetVehicle`: the tie, its end and a save.
use crate::common;

use common::*;

use sky_papyrus::{ObjRef, Value};
use sky_runtime::{Runtime, form_handle};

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

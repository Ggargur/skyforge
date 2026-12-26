//! Issue #514: Alduin's patrol away from Helgen is flown to its end, whose
//! fragment sets `MQ102` 17 and so sends him off.

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::{Runtime, form_handle};
use sky_world::CellSpace;

use super::common::Headless;
use super::common::real::{Place, start};

const MQ102: GlobalFormId = GlobalFormId(0x0004_E50D);
/// Where `MQ101` leaves him, at the head of the patrol's chain.
const FROM: GlobalFormId = GlobalFormId(0x000B_ECD1);
/// `MQ102AlduinEscapeToSkuldafn`, which follows the patrol, orbits there.
const SKULDAFN: GlobalFormId = GlobalFormId(0x0002_78DD);

fn rt(r: &mut Headless) -> &mut Runtime {
    r.session.runtime_mut().expect("scripts")
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn alduin_flies_to_the_end_of_his_patrol_and_leaves() {
    // The player stays by Helgen: where the patrol ends is not loaded.
    let at = Vec3::new(14_900.0, -74_000.0, 6_000.0);
    let Some(mut r) = start(Place::Spot("Tamriel", at), |c| c.fly = true) else {
        return;
    };
    assert!(rt(&mut r).start_quest(MQ102));
    r.wait(30);
    let alduin = rt(&mut r).alias_ref(MQ102, 20).expect("Alduin");
    let object = |id| ObjRef::new(form_handle(id), "ObjectReference");
    let runtime = rt(&mut r);
    let enable = vec![Value::Bool(false)];
    runtime
        .vm_mut()
        .call_method(object(alduin), "Enable", enable);
    let mut to = vec![Value::Object(object(FROM))];
    to.extend([0.0; 3].map(Value::Float));
    to.push(Value::Bool(true));
    runtime.vm_mut().call_method(object(alduin), "MoveTo", to);
    runtime.run_ops(1_000_000);
    let set = |r: &mut Headless| {
        let quest = rt(r).quest(MQ102);
        quest.is_some_and(|q| q.stages_done.contains(&17))
    };
    // A minute and a half of flight; three at most.
    for _ in 0..180 {
        r.wait(30);
        if set(&mut r) {
            break;
        }
    }
    assert!(set(&mut r), "the patrol's end fragment ran");
    r.wait(120);
    let cell = rt(&mut r).parent_cell(alduin).expect("somewhere");
    let space = rt(&mut r).world().cell_space(cell);
    assert!(
        matches!(space, Some(CellSpace::Exterior { world, .. }) if world == SKULDAFN),
        "gone: {space:?}"
    );
    let ai = r.session.ai().expect("ai");
    assert!(ai.driver.ai.actor(alduin).is_none(), "and flies no more");
}

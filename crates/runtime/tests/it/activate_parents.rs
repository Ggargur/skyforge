//! Activate parents (`XAPR`, `XAPD`): a lever opens its gate.
use crate::common;

use common::*;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_runtime::Runtime;

const DOOR: u32 = 0x800;
const LEVER: u32 = 0x901;
const GATE: u32 = 0x902;
const BEYOND: u32 = 0x903;
const SLOW: u32 = 0x904;

/// A cell of doors: the lever's gate (parents only) opens the one beyond
/// it, which in turn is a parent of the lever (a loop), and a slow one
/// waits a second.
fn booted() -> Runtime {
    let mut f = tes4(0x1, 0, &[], None);
    let door = sub(b"EDID", &zstr("AnyDoor"));
    f.extend(group(*b"DOOR", 0, &record(b"DOOR", 0, DOOR, &door)));
    let placed = |id: u32, parents: &[(u32, f32)], only: bool| {
        let mut b = sub(b"NAME", &DOOR.to_le_bytes());
        for &(p, delay) in parents {
            b.extend(sub(
                b"XAPR",
                &[p.to_le_bytes(), delay.to_le_bytes()].concat(),
            ));
        }
        if only {
            b.extend(sub(b"XAPD", &[1]));
        }
        b.extend(sub(b"DATA", &[0; 24]));
        record(b"REFR", 0x400, id, &b)
    };
    let refs = [
        placed(LEVER, &[(BEYOND, 0.0)], false),
        placed(GATE, &[(LEVER, 0.0)], true),
        placed(BEYOND, &[(GATE, 0.0)], false),
        placed(SLOW, &[(LEVER, 1.0)], false),
    ]
    .concat();
    let label = 0x900u32.to_le_bytes();
    let mut contents = record(b"CELL", 0, 0x900, &sub(b"EDID", &zstr("Gates")));
    contents.extend(group(label, 6, &group(label, 8, &refs)));
    let subblock = group(0i32.to_le_bytes(), 3, &contents);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    runtime_over(world_of(vec![("Gates.esm", f)])).0
}

fn open(rt: &mut Runtime, id: u32) -> bool {
    let id = sky_loadorder::GlobalFormId::new(0, id);
    rt.reference_info(id)
        .is_some_and(|i| matches!(i.open_state, 1 | 2))
}

#[test]
fn activating_a_parent_activates_its_children_once_each() {
    let mut rt = booted();
    let id = |l| sky_loadorder::GlobalFormId::new(0, l);
    let player = rt.player();
    // Parents only: not for the player's hand.
    rt.activate(id(GATE), Some(player));
    assert!(!open(&mut rt, GATE));
    rt.activate(id(LEVER), Some(player));
    assert!(open(&mut rt, LEVER) && open(&mut rt, GATE));
    assert!(open(&mut rt, BEYOND), "the child's own child");
    assert!(!open(&mut rt, SLOW), "delays are not done yet");
}

#[test]
fn a_script_activates_a_parents_only_reference() {
    let mut rt = booted();
    let gate = sky_runtime::form_handle(sky_loadorder::GlobalFormId::new(0, GATE));
    let gate = sky_papyrus::ObjRef::new(gate, "ObjectReference");
    call(&mut rt, gate, "Activate", vec![sky_papyrus::Value::None]);
    rt.run_ops(1_000_000);
    assert!(open(&mut rt, GATE) && open(&mut rt, BEYOND));
}

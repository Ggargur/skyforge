//! Activate parents (`XAPR`, `XAPD`): a lever opens its gate.
use crate::common;

use std::time::Duration;

use common::*;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_papyrus::testutil::{Func, Script};
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_runtime::{DefaultAction, Runtime, form_handle};

const DOOR: u32 = 0x800;
const LEVER: u32 = 0x901;
const GATE: u32 = 0x902;
const BEYOND: u32 = 0x903;
const SLOW: u32 = 0x904;
/// A child of the lever in another cell.
const FAR: u32 = 0x905;
/// Actors: a child of the lever, and one the lever alone activates.
const SLEEPER: u32 = 0x906;
const HIDDEN: u32 = 0x907;
/// A trigger volume, and an actor it alone activates.
const VOLUME: u32 = 0x908;
const MANNEQUIN: u32 = 0x909;
const CHAIR: u32 = 0x90A;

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
    let far = 0x910u32.to_le_bytes();
    contents.extend(record(b"CELL", 0, 0x910, &sub(b"EDID", &zstr("Far"))));
    let mut there = placed(FAR, &[(LEVER, 0.0)], false);
    let mut chair = sub(b"NAME", &0x803u32.to_le_bytes());
    chair.extend(sub(b"DATA", &[0; 24]));
    there.extend(record(b"REFR", 0x400, CHAIR, &chair));
    contents.extend(group(far, 6, &group(far, 8, &there)));
    let subblock = group(0i32.to_le_bytes(), 3, &contents);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    let npc = record(b"NPC_", 0, 0x801, &sub(b"ACBS", &[0; 24]));
    f.extend(group(*b"NPC_", 0, &npc));
    f.extend(group(*b"ACTI", 0, &record(b"ACTI", 0, 0x802, &[])));
    f.extend(group(*b"FURN", 0, &record(b"FURN", 0, 0x803, &[])));
    let mut volume = sub(b"NAME", &0x802u32.to_le_bytes());
    let mut xprm = [64f32; 7].map(f32::to_le_bytes).concat();
    xprm.extend(1u32.to_le_bytes());
    volume.extend(sub(b"XPRM", &xprm));
    volume.extend(sub(b"DATA", &[0; 24]));
    let actor = |id: u32, parent: u32, only: bool| {
        let parent = [parent.to_le_bytes(), 0f32.to_le_bytes()].concat();
        let mut b = sub(b"VMAD", &vmad(&[("Sleeper", vec![])]));
        b.extend(sub(b"NAME", &0x801u32.to_le_bytes()));
        b.extend(sub(b"XAPR", &parent));
        if only {
            b.extend(sub(b"XAPD", &[1]));
        }
        b.extend(sub(b"DATA", &[0; 24]));
        record(b"ACHR", 0x400, id, &b)
    };
    let sleepers = [
        actor(SLEEPER, LEVER, false),
        actor(HIDDEN, LEVER, true),
        record(b"REFR", 0x400, VOLUME, &volume),
        actor(MANNEQUIN, VOLUME, true),
    ]
    .concat();
    let room = 0x920u32.to_le_bytes();
    let mut contents = record(b"CELL", 0, 0x920, &sub(b"EDID", &zstr("Crypt")));
    contents.extend(group(room, 6, &group(room, 8, &sleepers)));
    let subblock = group(0i32.to_le_bytes(), 3, &contents);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    let world = world_of(vec![("Gates.esm", f)]);
    let mut src = MemorySource::default();
    let sleeper = Script::new("Sleeper")
        .extends("Actor")
        .var("woken", "Int", "0")
        .func("", "OnActivate", activated());
    for s in library().iter().chain([&sleeper]) {
        src.insert(s.name(), s.build());
    }
    Runtime::new(world, src, MemoryLog::default())
}

fn activated() -> Func {
    Func::new("None")
        .params(&[("who", "ObjectReference")])
        .code("IAdd woken woken 1")
}

fn woken(rt: &Runtime, id: u32) -> i32 {
    match rt
        .vm()
        .get_variable(form_handle(gid(id)), "Sleeper", "woken")
    {
        Some(Value::Int(n)) => n,
        other => panic!("{id:X}: {other:?}"),
    }
}

#[test]
fn a_parent_activates_actors_and_a_living_hidden_one_nobody_else_does() {
    let mut rt = booted();
    for id in [SLEEPER, HIDDEN] {
        rt.reference_loaded(gid(id));
    }
    let player = rt.player();
    // Not by hand while it lives; its parent reaches it.
    let direct = rt.activate(gid(HIDDEN), Some(player));
    assert_eq!((direct.handlers, direct.action), (0, DefaultAction::None));
    rt.activate(gid(LEVER), Some(player));
    rt.run_ops(100_000);
    assert_eq!((woken(&rt, SLEEPER), woken(&rt, HIDDEN)), (1, 1));
    // Its body is searched.
    assert!(rt.kill_outright(gid(HIDDEN), Some(player)));
    rt.run_ops(100_000);
    let body = rt.activate(gid(HIDDEN), Some(player));
    assert_eq!(body.action, DefaultAction::Container);
}

#[test]
fn an_actor_answers_for_the_trigger_volume_that_alone_activates_it() {
    let mut rt = booted();
    rt.reference_loaded(gid(MANNEQUIN));
    let player = rt.player();
    // The crosshair does not see the volume.
    rt.activate(gid(MANNEQUIN), Some(player));
    rt.run_ops(100_000);
    assert_eq!(woken(&rt, MANNEQUIN), 1);
    rt.activate(gid(VOLUME), Some(player));
    rt.run_ops(100_000);
    assert_eq!(woken(&rt, MANNEQUIN), 2);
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
    assert!(open(&mut rt, FAR), "a child in another cell");
    assert!(!open(&mut rt, SLOW), "that one waits");
}

fn pass(rt: &mut Runtime, seconds: f32, menu: bool) {
    rt.advance_time(Duration::from_secs_f32(seconds), menu, 0.0);
    rt.run_ops(100_000);
}

#[test]
fn a_delayed_child_is_activated_after_its_delay_outside_menus() {
    let mut rt = booted();
    rt.activate(gid(LEVER), None);
    pass(&mut rt, 0.5, false);
    pass(&mut rt, 10.0, true);
    assert!(!open(&mut rt, SLOW), "half its delay has passed");
    // What waits is saved, with what is left of the wait.
    let snap = rt.snapshot();
    assert_eq!(snap.delayed_activations, [(gid(SLOW), gid(LEVER), 0.5)]);
    let mut loaded = booted();
    // Over a game with a wait of its own, which goes.
    loaded.activate(gid(LEVER), None);
    loaded.restore(&snap);
    pass(&mut loaded, 0.4, false);
    assert!(!open(&mut loaded, SLOW));
    pass(&mut loaded, 0.2, false);
    assert!(open(&mut loaded, SLOW));
    assert!(loaded.snapshot().delayed_activations.is_empty());
    pass(&mut rt, 0.6, false);
    assert!(open(&mut rt, SLOW));
}

#[test]
fn waits_are_bounded_and_a_time_that_is_none_is_dropped() {
    let mut rt = booted();
    for _ in 0..sky_runtime::MAX_DELAYED + 10 {
        rt.activate(gid(LEVER), None);
    }
    let mut snap = rt.snapshot();
    assert_eq!(snap.delayed_activations.len(), sky_runtime::MAX_DELAYED);
    for (d, bad) in snap
        .delayed_activations
        .iter_mut()
        .zip([f32::NAN, -1.0, f32::INFINITY])
    {
        d.2 = bad;
    }
    rt.restore(&snap);
    let kept = rt.snapshot().delayed_activations.len();
    assert_eq!(kept, sky_runtime::MAX_DELAYED - 3);
}

#[test]
fn an_objects_state_is_kept_until_it_is_back_as_it_started() {
    let mut rt = booted();
    assert_eq!(rt.object_state(gid(GATE)), None);
    rt.keep_object_state(gid(GATE), vec![(7, 2), (9, 0)]);
    let snap = rt.snapshot();
    let mut loaded = booted();
    loaded.keep_object_state(gid(LEVER), vec![(1, 1)]);
    loaded.restore(&snap);
    assert_eq!(loaded.object_state(gid(GATE)), Some(vec![(7, 2), (9, 0)]));
    assert_eq!(loaded.object_state(gid(LEVER)), None, "the other game's");
    // A machine twice, or more than a graph has, is kept for nobody.
    loaded.keep_object_state(gid(GATE), vec![(7, 2), (7, 3)]);
    assert_eq!(loaded.object_state(gid(GATE)), None);
    loaded.keep_object_state(gid(GATE), vec![(7, 2)]);
    loaded.keep_object_state(gid(GATE), Vec::new());
    assert_eq!(loaded.object_state(gid(GATE)), None);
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

fn gid(l: u32) -> sky_loadorder::GlobalFormId {
    sky_loadorder::GlobalFormId::new(0, l)
}

fn reference(id: u32) -> ObjRef {
    ObjRef::new(sky_runtime::form_handle(gid(id)), "ObjectReference")
}

fn block(rt: &mut Runtime, id: u32, on: bool) {
    call(rt, reference(id), "BlockActivation", vec![Value::Bool(on)]);
}

#[test]
fn a_blocked_parent_keeps_its_child_until_its_script_activates_it() {
    let mut rt = booted();
    let player = rt.player();
    block(&mut rt, LEVER, true);
    rt.activate(gid(LEVER), Some(player));
    assert!(!open(&mut rt, GATE), "the block holds the child too");
    // `Activate(self, true)`: the default processing, block or not.
    call(
        &mut rt,
        reference(LEVER),
        "Activate",
        vec![Value::None, Value::Bool(true)],
    );
    assert!(open(&mut rt, GATE) && open(&mut rt, BEYOND));
}

#[test]
fn a_script_that_unblocks_activates_and_blocks_again_activates_the_child_once() {
    let mut rt = booted();
    block(&mut rt, LEVER, true);
    // All three in one slice, as a `tripwire` script runs them.
    let vm = rt.vm_mut();
    vm.call_method(
        reference(LEVER),
        "BlockActivation",
        vec![Value::Bool(false)],
    );
    vm.call_method(reference(LEVER), "Activate", vec![Value::None]);
    vm.call_method(reference(LEVER), "BlockActivation", vec![Value::Bool(true)]);
    rt.run_ops(1_000_000);
    assert!(open(&mut rt, LEVER) && open(&mut rt, GATE));
}

#[test]
fn a_block_set_after_the_call_does_not_hold_it_back() {
    let mut rt = booted();
    let vm = rt.vm_mut();
    vm.call_method(reference(LEVER), "Activate", vec![Value::None]);
    vm.call_method(reference(LEVER), "BlockActivation", vec![Value::Bool(true)]);
    rt.run_ops(1_000_000);
    assert!(open(&mut rt, LEVER) && open(&mut rt, GATE));
}

#[test]
fn a_blocked_link_passes_nothing_on() {
    let mut rt = booted();
    let player = rt.player();
    block(&mut rt, GATE, true);
    rt.activate(gid(LEVER), Some(player));
    assert!(open(&mut rt, LEVER));
    assert!(!open(&mut rt, GATE) && !open(&mut rt, BEYOND));
}

#[test]
fn a_locked_parent_activates_its_child_once_it_has_opened() {
    let mut rt = booted();
    let player = rt.player();
    call(&mut rt, reference(LEVER), "Lock", vec![Value::Bool(true)]);
    rt.activate(gid(LEVER), Some(player));
    assert!(!open(&mut rt, GATE), "a refused try");
    call(&mut rt, reference(LEVER), "Lock", vec![Value::Bool(false)]);
    rt.activate(gid(LEVER), Some(player));
    assert!(open(&mut rt, GATE), "once, so the gate does not end shut");
}

/// Furniture somebody else activates is for them to use: the host takes
/// it once. The player's is in what `activate` returns, and a blocked
/// chair seats nobody.
#[test]
fn furniture_activated_by_an_actor_is_handed_to_the_host() {
    let mut rt = booted();
    let (chair, sleeper) = (gid(CHAIR), gid(SLEEPER));
    assert!(rt.take_furniture_uses().is_empty());
    let a = rt.activate(chair, Some(sleeper));
    assert_eq!(a.action, DefaultAction::UseFurniture);
    let player = rt.player();
    rt.activate(chair, Some(player));
    rt.activate(chair, None);
    assert_eq!(rt.take_furniture_uses(), [(sleeper, chair)]);
    assert!(rt.take_furniture_uses().is_empty());
}

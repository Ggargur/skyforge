//! References of non-persistent cells: scripts attach when the cell loads,
//! events follow the cell, state survives an unload, and what scripts
//! changed is reported to the caller.
use crate::common;

use common::*;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_papyrus::testutil::{Func, Script};
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_runtime::{Message, Runtime, form_handle, summarize_log};
use std::time::Duration;

const BASE: u32 = 0x802;
const WATCHED: u32 = 0xA01;
const PLAIN: u32 = 0xA02;
const CHILD: u32 = 0xA03;
const DELETED: u32 = 0xA04;
const OFF: u32 = 0xA09;
const AWAY: u32 = 0xA0A;
const CELL: u32 = 0x900;
const OTHER_CELL: u32 = 0x901;
const DISABLED: u32 = 0x800;
const FLAG_DELETED: u32 = 0x20;

fn plugin() -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    let mut glob = sub(b"EDID", &zstr("Counter"));
    glob.extend(sub(b"FNAM", b"f"));
    glob.extend(sub(b"FLTV", &1.0f32.to_le_bytes()));
    f.extend(group(*b"GLOB", 0, &record(b"GLOB", 0, 0x800, &glob)));
    f.extend(group(
        *b"STAT",
        0,
        &record(b"STAT", 0, BASE, &sub(b"EDID", &zstr("Thing"))),
    ));
    let watch = || Some(vmad(&[("CellWatch", vec![])]));
    // Non-persistent references of an exterior-like cell.
    let refs = [
        placed(b"REFR", WATCHED, 0, BASE, [1.0, 2.0, 3.0], None, watch()),
        placed(b"REFR", PLAIN, DISABLED, BASE, [0.0; 3], None, None),
        placed(b"REFR", CHILD, 0, BASE, [0.0; 3], Some((PLAIN, 0)), None),
        placed(
            b"REFR",
            DELETED,
            FLAG_DELETED,
            BASE,
            [0.0; 3],
            None,
            watch(),
        ),
        placed(b"REFR", OFF, DISABLED, BASE, [0.0; 3], None, watch()),
    ]
    .concat();
    let label = 0x900u32.to_le_bytes();
    let mut contents = record(b"CELL", 0, 0x900, &sub(b"EDID", &zstr("Cell")));
    contents.extend(group(label, 6, &group(label, 9, &refs)));
    let subblock = group(0i32.to_le_bytes(), 3, &contents);
    // A second cell, with a reference a script can move to.
    let away = placed(b"REFR", AWAY, 0, BASE, [0.0; 3], None, None);
    let mut other = record(b"CELL", 0, OTHER_CELL, &sub(b"EDID", &zstr("Other")));
    let label = OTHER_CELL.to_le_bytes();
    other.extend(group(label, 6, &group(label, 9, &away)));
    let subblock = [subblock, group(1i32.to_le_bytes(), 3, &other)].concat();
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    f
}

/// Traces `<prefix> <count>` where the count of loads so far is kept in a
/// script variable, to show that state survives unloads.
fn cell_watch() -> Script {
    let say = |text: &str| event(&trace(text));
    Script::new("CellWatch")
        .extends("ObjectReference")
        .var("::loads", "Int", "0")
        .var("::spins", "Int", "0")
        // A loop that waits zero seconds each round, as polling scripts do.
        .func(
            "",
            "Spin",
            event("IAdd ::spins ::spins 1\nCallStatic Utility Wait ::NoneVar 0.0\nJmp -2"),
        )
        .func(
            "",
            "OnInit",
            event(&format!(
                "{}\nCallMethod RegisterForUpdate self ::NoneVar 1.0",
                trace("init")
            )),
        )
        .func("", "OnCellAttach", say("cell attach"))
        .func("", "OnCellDetach", say("cell detach"))
        .func("", "OnCellLoad", say("cell load"))
        .func("", "OnUnload", say("unload"))
        .func("", "OnUpdate", say("update"))
        .func(
            "",
            "OnActivate",
            event(&trace("activate")).params(&[("a", "ObjectReference")]),
        )
        .func(
            "",
            "OnLoad",
            Func::new("None")
                .locals(&[("::NoneVar", "None"), ("s", "String")])
                .code(
                    "IAdd ::loads ::loads 1\nCast s ::loads\nStrCat s \"load \" s\n\
                     CallStatic Debug Trace ::NoneVar s 0",
                ),
        )
}

fn runtime() -> (Runtime, MemoryLog) {
    let world = world_of(vec![("Cells.esm", plugin())]);
    let mut src = MemorySource::default();
    let utility = Script::new("Utility").func(
        "",
        "Wait",
        Func::new("None")
            .params(&[("f", "Float")])
            .native()
            .global(),
    );
    for s in library()
        .iter()
        .filter(|s| s.name() != "Utility")
        .chain([cell_watch(), utility].iter())
    {
        src.insert(s.name(), s.build());
    }
    let log = MemoryLog::default();
    let mut rt = Runtime::new(world, src, log.clone());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    rt.take_messages();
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

fn reference(local: u32) -> ObjRef {
    ObjRef::new(form_handle(gid(local)), "ObjectReference")
}

#[test]
fn loading_a_reference_attaches_its_scripts_and_sends_events_in_order() {
    let (mut rt, log) = runtime();
    // Startup only attaches persistent references.
    assert!(!rt.attached_handles().contains(&form_handle(gid(WATCHED))));
    let r = rt.reference_loaded(gid(WATCHED));
    assert_eq!((r.newly_attached, r.handlers), (1, 2));
    assert!(rt.is_reference_loaded(gid(WATCHED)));
    rt.run_ops(1_000_000);
    assert_eq!(traces(&mut rt), ["init", "cell attach", "load 1"]);
    // Loading it again changes nothing.
    assert_eq!(rt.reference_loaded(gid(WATCHED)), Default::default());
    rt.run_ops(1_000_000);
    assert!(traces(&mut rt).is_empty());
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());
}

#[test]
fn unloading_keeps_the_script_state_and_a_reload_does_not_run_oninit_again() {
    let (mut rt, _log) = runtime();
    rt.reference_loaded(gid(WATCHED));
    rt.run_ops(1_000_000);
    rt.take_messages();
    assert_eq!(rt.reference_unloaded(gid(WATCHED)), 2);
    assert!(!rt.is_reference_loaded(gid(WATCHED)));
    rt.run_ops(1_000_000);
    assert_eq!(traces(&mut rt), ["cell detach", "unload"]);
    // Unloading twice does nothing.
    assert_eq!(rt.reference_unloaded(gid(WATCHED)), 0);
    // Back again: no OnInit, the counter kept its value.
    let r = rt.reference_loaded(gid(WATCHED));
    assert_eq!((r.newly_attached, r.handlers), (0, 2));
    rt.run_ops(1_000_000);
    assert_eq!(traces(&mut rt), ["cell attach", "load 2"]);
}

#[test]
fn update_registrations_pause_while_the_reference_is_unloaded() {
    let (mut rt, _log) = runtime();
    rt.reference_loaded(gid(WATCHED));
    rt.run_ops(1_000_000);
    rt.take_messages();
    rt.advance_time(Duration::from_millis(1500), false, 0.0);
    rt.run_ops(1_000_000);
    assert!(traces(&mut rt).contains(&"update".to_owned()));
    rt.reference_unloaded(gid(WATCHED));
    rt.run_ops(1_000_000);
    rt.take_messages();
    rt.advance_time(Duration::from_secs(10), false, 0.0);
    rt.run_ops(1_000_000);
    assert!(traces(&mut rt).is_empty(), "updates fired while unloaded");
    // Loaded again, the registration is still there and fires.
    rt.reference_loaded(gid(WATCHED));
    rt.run_ops(1_000_000);
    assert!(traces(&mut rt).contains(&"update".to_owned()));
}

#[test]
fn references_without_scripts_and_deleted_ones_attach_nothing() {
    let (mut rt, _log) = runtime();
    assert_eq!(rt.reference_loaded(gid(PLAIN)), Default::default());
    assert_eq!(rt.reference_loaded(gid(DELETED)), Default::default());
    assert!(!rt.is_reference_loaded(gid(DELETED)));
    assert!(!rt.attached_handles().contains(&form_handle(gid(DELETED))));
    rt.run_ops(1_000_000);
    assert!(traces(&mut rt).is_empty());
}

#[test]
fn script_changes_are_reported_once_and_only_when_something_changed() {
    let (mut rt, _log) = runtime();
    assert!(rt.take_changed_references().is_empty());
    call(
        &mut rt,
        reference(PLAIN),
        "Enable",
        vec![Value::Bool(false)],
    );
    assert_eq!(rt.take_changed_references(), [gid(PLAIN)]);
    assert!(!rt.is_disabled(gid(PLAIN)));
    // Enabling an enabled reference is not a change.
    call(
        &mut rt,
        reference(PLAIN),
        "Enable",
        vec![Value::Bool(false)],
    );
    assert!(rt.take_changed_references().is_empty());
    call(
        &mut rt,
        reference(PLAIN),
        "Disable",
        vec![Value::Bool(false)],
    );
    call(
        &mut rt,
        reference(WATCHED),
        "Disable",
        vec![Value::Bool(false)],
    );
    call(
        &mut rt,
        reference(WATCHED),
        "Enable",
        vec![Value::Bool(false)],
    );
    let changes = rt.enable_changes();
    assert_eq!((changes.flips, changes.references), (4, 2));
    // A child with an enable parent ignores its own Enable/Disable.
    rt.take_changed_references();
    call(
        &mut rt,
        reference(CHILD),
        "Disable",
        vec![Value::Bool(false)],
    );
    assert!(rt.take_changed_references().is_empty());
    // Moving and turning count, to the same place does not.
    call(
        &mut rt,
        reference(WATCHED),
        "SetPosition",
        vec![Value::Float(1.0), Value::Float(2.0), Value::Float(3.0)],
    );
    assert!(rt.take_changed_references().is_empty());
    call(
        &mut rt,
        reference(WATCHED),
        "SetPosition",
        vec![Value::Float(9.0), Value::Float(2.0), Value::Float(3.0)],
    );
    call(
        &mut rt,
        reference(PLAIN),
        "SetAngle",
        vec![Value::Float(0.0), Value::Float(0.0), Value::Float(45.0)],
    );
    assert_eq!(rt.take_changed_references(), [gid(WATCHED), gid(PLAIN)]);
    let p = rt.placement(gid(WATCHED)).expect("placed");
    assert_eq!(p.position, [9.0, 2.0, 3.0]);
    let a = rt.placement(gid(PLAIN)).expect("placed").angle;
    assert!((a[2] - std::f32::consts::FRAC_PI_4).abs() < 1e-5);
}

#[test]
fn activation_sends_onactivate_to_the_reference() {
    let (mut rt, _log) = runtime();
    rt.reference_loaded(gid(WATCHED));
    rt.run_ops(1_000_000);
    rt.take_messages();
    let player = rt.player();
    assert_eq!(rt.activate(gid(WATCHED), Some(player)).handlers, 1);
    // Also without an activator, and on a reference nobody listens to.
    assert_eq!(rt.activate(gid(WATCHED), None).handlers, 1);
    assert_eq!(rt.activate(gid(PLAIN), Some(player)).handlers, 0);
    rt.run_ops(1_000_000);
    assert_eq!(traces(&mut rt), ["activate", "activate"]);
}

#[test]
fn the_host_sets_globals_and_the_player_placement() {
    let (mut rt, _log) = runtime();
    let g = gid(0x800);
    assert_eq!(rt.global(g), Some(1.0));
    assert!(rt.set_global(g, 7.5));
    assert_eq!(rt.global(g), Some(7.5));
    assert!(!rt.set_global(gid(BASE), 1.0), "not a global");
    rt.set_player_placement([5.0, 6.0, 7.0], [0.0, 0.0, 1.0]);
    let player = rt.player();
    let p = rt.placement(player).expect("player");
    assert_eq!((p.position, p.angle), ([5.0, 6.0, 7.0], [0.0, 0.0, 1.0]));
    // The player moving is not a script change.
    assert!(rt.take_changed_references().is_empty());
}

/// The game builds the runtime on a worker thread and runs it on the main
/// thread; that needs `Send`, with no locks around the VM.
#[test]
fn the_runtime_can_move_between_threads() {
    fn send<T: Send>() {}
    send::<Runtime>();
}

/// `Utility.Wait(0)` ends at the next update, not at the next slice: a
/// polling loop must not spin through the whole frame budget.
#[test]
fn a_zero_wait_resumes_on_the_next_update_not_within_the_same_one() {
    let (mut rt, _log) = runtime();
    rt.reference_loaded(gid(WATCHED));
    rt.run_ops(1_000_000);
    let handle = form_handle(gid(WATCHED));
    let spins = |rt: &Runtime| {
        rt.vm()
            .get_variable(handle, "CellWatch", "::spins")
            .map(|v| v.to_int())
    };
    rt.vm_mut()
        .call_method(ObjRef::new(handle, "CellWatch"), "Spin", vec![]);
    rt.run_ops(1_000_000);
    assert_eq!(spins(&rt), Some(1));
    rt.run_ops(1_000_000);
    assert_eq!(spins(&rt), Some(2));
    rt.update(Duration::from_millis(5));
    assert_eq!(spins(&rt), Some(3));
}

/// A disabled reference has no 3D, so `OnLoad` waits until a script enables
/// it, and `OnUnload` follows a script disabling it.
#[test]
fn onload_needs_the_reference_enabled() {
    let (mut rt, log) = runtime();
    let r = rt.reference_loaded(gid(OFF));
    assert_eq!((r.newly_attached, r.handlers), (1, 1));
    rt.run_ops(1_000_000);
    assert_eq!(traces(&mut rt), ["init", "cell attach"]);
    call(&mut rt, reference(OFF), "Enable", vec![Value::Bool(false)]);
    assert_eq!(traces(&mut rt), ["load 1"]);
    call(&mut rt, reference(OFF), "Disable", vec![Value::Bool(false)]);
    assert_eq!(traces(&mut rt), ["unload"]);
    call(&mut rt, reference(OFF), "Enable", vec![Value::Bool(false)]);
    assert_eq!(traces(&mut rt), ["load 2"]);
    // Unloading while enabled sends both; while disabled only the detach.
    assert_eq!(rt.reference_unloaded(gid(OFF)), 2);
    rt.run_ops(1_000_000);
    assert_eq!(traces(&mut rt), ["cell detach", "unload"]);
    rt.reference_loaded(gid(OFF));
    rt.run_ops(1_000_000);
    assert_eq!(traces(&mut rt), ["cell attach", "load 3"]);
    call(&mut rt, reference(OFF), "Disable", vec![Value::Bool(false)]);
    traces(&mut rt);
    assert_eq!(rt.reference_unloaded(gid(OFF)), 1);
    rt.run_ops(1_000_000);
    assert_eq!(traces(&mut rt), ["cell detach"]);
    // A flip while the cell is not loaded sends nothing.
    call(&mut rt, reference(OFF), "Enable", vec![Value::Bool(false)]);
    assert!(traces(&mut rt).is_empty());
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());
}

/// `OnCellLoad` is the host's to send, when the reference's whole cell is
/// in: once per attach, disabled references included.
#[test]
fn oncellload_follows_the_load_events_once_per_attach() {
    let (mut rt, log) = runtime();
    assert_eq!(rt.reference_cell_loaded(gid(WATCHED)), 0, "not loaded");
    rt.reference_loaded(gid(WATCHED));
    assert_eq!(rt.reference_cell_loaded(gid(WATCHED)), 1);
    assert_eq!(rt.reference_cell_loaded(gid(WATCHED)), 0, "once");
    rt.run_ops(1_000_000);
    assert_eq!(
        traces(&mut rt),
        ["init", "cell attach", "load 1", "cell load"]
    );
    rt.reference_loaded(gid(OFF));
    assert_eq!(rt.reference_cell_loaded(gid(OFF)), 1);
    // Detached and attached again: sent again.
    rt.reference_unloaded(gid(WATCHED));
    assert_eq!(rt.reference_cell_loaded(gid(WATCHED)), 0);
    rt.reference_loaded(gid(WATCHED));
    assert_eq!(rt.reference_cell_loaded(gid(WATCHED)), 1);
    // A load of a save attaches everything anew, a pending one included.
    let save = rt.snapshot();
    rt.restore(&save);
    assert_eq!(rt.reference_cell_loaded(gid(WATCHED)), 0);
    rt.reference_loaded(gid(WATCHED));
    assert_eq!(rt.reference_cell_loaded(gid(WATCHED)), 1);
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());
}

#[test]
fn is3dloaded_is_true_for_an_enabled_reference_of_a_shown_cell() {
    let (mut rt, _log) = runtime();
    let is = |rt: &mut Runtime, r| {
        let v = call(rt, reference(r), "Is3DLoaded", vec![]);
        matches!(v, Value::Bool(true))
    };
    assert!(!is(&mut rt, WATCHED));
    rt.reference_loaded(gid(WATCHED));
    rt.reference_loaded(gid(OFF));
    assert!(is(&mut rt, WATCHED));
    assert!(!is(&mut rt, OFF), "disabled");
    call(&mut rt, reference(OFF), "Enable", vec![Value::Bool(false)]);
    assert!(is(&mut rt, OFF));
    rt.reference_unloaded(gid(WATCHED));
    assert!(!is(&mut rt, WATCHED));
    let player = rt.player();
    let me = ObjRef::new(form_handle(player), "ObjectReference");
    let v = call(&mut rt, me, "Is3DLoaded", vec![]);
    assert!(matches!(v, Value::Bool(true)));
}

/// A script moving the player is a trip for the host to make.
#[test]
fn moveto_on_the_player_queues_a_teleport_to_the_target() {
    let (mut rt, _log) = runtime();
    let me = ObjRef::new(form_handle(rt.player()), "ObjectReference");
    let args = |to| {
        vec![
            Value::Object(reference(to)),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(10.0),
            Value::Bool(true),
        ]
    };
    call(&mut rt, reference(PLAIN), "MoveTo", args(WATCHED));
    assert_eq!(rt.take_player_teleport(), None, "not the player");
    call(&mut rt, me, "MoveTo", args(WATCHED));
    // A save before the host takes it keeps the trip.
    let save = rt.snapshot();
    rt.restore(&save);
    let t = rt.take_player_teleport().expect("a trip");
    assert_eq!(t.destination, gid(CELL));
    assert_eq!(t.position, [1.0, 2.0, 13.0]);
    assert_eq!(rt.take_player_teleport(), None);
}

/// A reference a script moved is where it was moved to: its 3D is there
/// while that cell is shown, not while the one it came from is.
#[test]
fn is3dloaded_follows_a_moved_reference() {
    let (mut rt, _log) = runtime();
    let is = |rt: &mut Runtime| {
        let v = call(rt, reference(WATCHED), "Is3DLoaded", vec![]);
        matches!(v, Value::Bool(true))
    };
    rt.cell_shown(gid(CELL));
    rt.reference_loaded(gid(WATCHED));
    let to = vec![
        Value::Object(reference(AWAY)),
        Value::Float(0.0),
        Value::Float(0.0),
        Value::Float(0.0),
        Value::Bool(true),
    ];
    call(&mut rt, reference(WATCHED), "MoveTo", to);
    assert!(!is(&mut rt), "moved to a cell that is not shown");
    rt.cell_shown(gid(OTHER_CELL));
    assert!(is(&mut rt));
    rt.cell_hidden(gid(OTHER_CELL), &[]);
    assert!(!is(&mut rt));
}

/// The target's own cell may be behind it: the trip goes to the cell it
/// stands in now.
#[test]
fn moveto_on_the_player_follows_a_target_that_was_moved() {
    let (mut rt, _log) = runtime();
    let to = |r| {
        let mut args = vec![Value::Object(r)];
        args.extend([Value::Float(0.0), Value::Float(0.0), Value::Float(0.0)]);
        args.push(Value::Bool(true));
        args
    };
    let me = ObjRef::new(form_handle(rt.player()), "ObjectReference");
    call(&mut rt, reference(WATCHED), "MoveTo", to(reference(AWAY)));
    call(&mut rt, me.clone(), "MoveTo", to(reference(WATCHED)));
    let t = rt.take_player_teleport().expect("a trip");
    assert_eq!(t.destination, gid(OTHER_CELL));
    // To the player itself: the cell the host says it is in.
    rt.set_player_cell(Some(gid(CELL)));
    call(&mut rt, me.clone(), "MoveTo", to(me));
    let t = rt.take_player_teleport().expect("a trip");
    assert_eq!(t.destination, gid(CELL));
}

/// A marker left where the player stands (`PlaceAtMe`, `MoveTo`) is in the
/// cell the host says the player is in: a later trip to it goes there.
#[test]
fn moveto_on_the_player_goes_back_to_a_marker_left_at_it() {
    let (mut rt, _log) = runtime();
    let to = |r| {
        let mut args = vec![Value::Object(r)];
        args.extend([Value::Float(0.0), Value::Float(0.0), Value::Float(0.0)]);
        args.push(Value::Bool(true));
        args
    };
    let me = ObjRef::new(form_handle(rt.player()), "ObjectReference");
    rt.set_player_cell(Some(gid(OTHER_CELL)));
    let args = vec![
        Value::Object(ObjRef::new(form_handle(gid(BASE)), "Form")),
        Value::Int(1),
        Value::Bool(false),
        Value::Bool(false),
    ];
    let Value::Object(placed) = call(&mut rt, me.clone(), "PlaceAtMe", args) else {
        panic!("nothing placed");
    };
    call(&mut rt, reference(WATCHED), "MoveTo", to(me.clone()));
    // The player walks through a door.
    rt.set_player_cell(Some(gid(CELL)));
    for marker in [placed, reference(WATCHED)] {
        call(&mut rt, me.clone(), "MoveTo", to(marker));
        let t = rt.take_player_teleport().expect("a trip");
        assert_eq!(t.destination, gid(OTHER_CELL));
    }
}

//! Default activation processing: doors open and close, load doors give a
//! teleport, locks and `BlockActivation` refuse, containers, actors and
//! items report what the original would do. Over the door fixture of
//! `sky_world::testutil` plus a small plugin with a scripted door.
mod common;

use std::sync::Arc;

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::testutil::{Func, Script};
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_runtime::crime::CrimeEvent;
use sky_runtime::{DefaultAction, Message, Runtime, Teleport, form_handle};
use sky_world::World;
use sky_world::testutil::{self as doors, doors_plugin, world_of};

/// `Watch.esp`, mastered on `Doors.esm`: a room with a swing door whose
/// script traces its events.
const WATCHED_DOOR: u32 = 0x0100_0A00;

fn watch_plugin() -> Vec<u8> {
    let mut f = tes4(0, 0, &["Doors.esm"], None);
    let door = common::placed(
        b"REFR",
        WATCHED_DOOR,
        0,
        doors::SWING_DOOR_BASE,
        [0.0; 3],
        None,
        Some(common::vmad(&[("DoorWatch", vec![])])),
    );
    let label = 0x0100_0900u32.to_le_bytes();
    let mut cell = record(
        b"CELL",
        0,
        0x0100_0900,
        &[sub(b"EDID", &zstr("WatchRoom")), sub(b"DATA", &[1, 0])].concat(),
    );
    cell.extend(group(label, 6, &group(label, 9, &door)));
    let subblock = group(0i32.to_le_bytes(), 3, &cell);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    // A crime faction whose (exterior) jail marker is the town's inn door:
    // its `XTEL` leads into the inn, as vanilla's prison markers lead
    // into the jail.
    f.extend(group(
        *b"FACT",
        0,
        &sky_world::perk_fixture::crime_faction(
            WATCH_FACTION,
            "CrimeFactionWatch",
            0,
            Some(doors::TOWN_INN_DOOR),
        ),
    ));
    f
}

/// `Watch.esp`'s crime faction.
const WATCH_FACTION: u32 = 0x0100_0B00;

fn watched() -> GlobalFormId {
    GlobalFormId::new(1, 0xA00)
}

/// An event handler `(a: ObjectReference)` that traces `text`.
fn traced(text: &str) -> Func {
    Func::new("None")
        .params(&[("a", "ObjectReference")])
        .locals(&[("::NoneVar", "None")])
        .code(&common::trace(text))
}

fn runtime() -> (Runtime, MemoryLog) {
    let world: Arc<World<'static>> = world_of(vec![
        ("Doors.esm", doors_plugin()),
        ("Watch.esp", watch_plugin()),
    ])
    .expect("world");
    let mut src = MemorySource::default();
    let watch = Script::new("DoorWatch")
        .extends("ObjectReference")
        .func("", "OnActivate", traced("activate"))
        .func("", "OnOpen", traced("open"))
        .func("", "OnClose", traced("close"))
        .func("", "OnTriggerEnter", traced("enter"))
        .func("", "OnTriggerLeave", traced("leave"));
    for s in common::library()
        .iter()
        .chain(common::game_scripts().iter())
        .chain(std::iter::once(&watch))
    {
        src.insert(s.name(), s.build());
    }
    let log = MemoryLog::default();
    let mut rt = Runtime::new(world, src, log.clone());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    (rt, log)
}

fn d(local: u32) -> GlobalFormId {
    doors::gid(local)
}

fn obj(id: GlobalFormId) -> ObjRef {
    ObjRef::new(form_handle(id), "ObjectReference")
}

fn call(rt: &mut Runtime, id: GlobalFormId, name: &str, args: Vec<Value>) -> Value {
    common::call(rt, obj(id), name, args)
}

fn traces(rt: &mut Runtime) -> Vec<String> {
    rt.run_ops(1_000_000);
    rt.take_messages()
        .into_iter()
        .filter_map(|m| match m {
            Message::Trace { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

fn open_state(rt: &Runtime, id: GlobalFormId) -> i32 {
    rt.reference_info(id).expect("reference").open_state
}

fn player_value(rt: &Runtime) -> Value {
    Value::Object(obj(rt.player()))
}

#[test]
fn a_door_swings_open_and_shut_and_tells_its_scripts() {
    let (mut rt, log) = runtime();
    rt.reference_loaded(watched());
    traces(&mut rt);
    let player = rt.player();
    assert_eq!(open_state(&rt, watched()), 3, "doors start closed");
    let a = rt.activate(watched(), Some(player));
    assert_eq!(a.action, DefaultAction::Opened);
    assert_eq!(a.handlers, 1, "OnActivate");
    assert_eq!(open_state(&rt, watched()), 1);
    assert_eq!(traces(&mut rt), ["activate", "open"]);
    let a = rt.activate(watched(), Some(player));
    assert_eq!(a.action, DefaultAction::Closed);
    assert_eq!(open_state(&rt, watched()), 3);
    assert_eq!(traces(&mut rt), ["activate", "close"]);
    assert!(log.entries().is_empty(), "{}", log.text());
}

#[test]
fn jail_goes_through_the_jail_markers_link_into_the_jail() {
    let (mut rt, _) = runtime();
    let faction = GlobalFormId::new(1, WATCH_FACTION & 0xFF_FFFF);
    rt.send_player_to_jail(faction);
    let (position, rotation) = doors::INN_ARRIVAL;
    assert_eq!(
        rt.take_crime_events(),
        vec![CrimeEvent::Jailed {
            faction,
            marker: Some(d(doors::TOWN_INN_DOOR)),
            arrival: Some(Teleport {
                door: d(doors::TOWN_INN_DOOR),
                destination: d(doors::INN_FRONT_DOOR),
                position,
                rotation,
            }),
        }]
    );
}

#[test]
fn a_load_door_gives_its_teleport_and_stays_shut() {
    let (mut rt, _) = runtime();
    let player = rt.player();
    let a = rt.activate(d(doors::INN_FRONT_DOOR), Some(player));
    let (pos, rot) = doors::TOWN_ARRIVAL;
    assert_eq!(
        a.action,
        DefaultAction::Teleport(Teleport {
            door: d(doors::INN_FRONT_DOOR),
            destination: d(doors::TOWN_INN_DOOR),
            position: pos,
            rotation: rot,
        })
    );
    assert_eq!(open_state(&rt, d(doors::INN_FRONT_DOOR)), 3);
    // The key path returns the teleport; nothing is queued for later.
    assert!(rt.take_player_teleport().is_none());
}

#[test]
fn a_locked_door_refuses_until_unlocked() {
    let (mut rt, _) = runtime();
    let player = rt.player();
    let door = d(doors::INN_CELLAR_DOOR);
    let a = rt.activate(door, Some(player));
    assert_eq!(
        a.action,
        DefaultAction::Locked {
            level: doors::CELLAR_LOCK_LEVEL
        }
    );
    call(
        &mut rt,
        door,
        "Lock",
        vec![Value::Bool(false), Value::Bool(false)],
    );
    assert!(matches!(
        rt.activate(door, Some(player)).action,
        DefaultAction::Teleport(t) if t.destination == d(doors::CELLAR_DOOR)
    ));
    // Locking any door or container makes it refuse.
    call(
        &mut rt,
        d(doors::INN_CHEST),
        "Lock",
        vec![Value::Bool(true), Value::Bool(false)],
    );
    assert_eq!(
        rt.activate(d(doors::INN_CHEST), Some(player)).action,
        DefaultAction::Locked { level: 0 }
    );
}

#[test]
fn blocked_activation_only_sends_on_activate() {
    let (mut rt, _) = runtime();
    rt.reference_loaded(watched());
    traces(&mut rt);
    let player = rt.player();
    call(
        &mut rt,
        watched(),
        "BlockActivation",
        vec![Value::Bool(true)],
    );
    assert!(rt.reference_info(watched()).unwrap().activation_blocked);
    let a = rt.activate(watched(), Some(player));
    assert_eq!(a.action, DefaultAction::Blocked);
    assert_eq!(a.handlers, 1);
    assert_eq!(open_state(&rt, watched()), 3);
    assert_eq!(traces(&mut rt), ["activate"]);
    // A script doing the default processing itself bypasses the block and
    // sends no OnActivate.
    let pv = player_value(&rt);
    call(&mut rt, watched(), "Activate", vec![pv, Value::Bool(true)]);
    assert_eq!(open_state(&rt, watched()), 1);
    assert_eq!(traces(&mut rt), ["open"]);
}

#[test]
fn other_objects_report_their_default() {
    let (mut rt, _) = runtime();
    let player = rt.player();
    let mut act = |id: u32| rt.activate(d(id), Some(player)).action;
    assert_eq!(act(doors::INN_CHEST), DefaultAction::Container);
    assert_eq!(act(doors::INNKEEPER), DefaultAction::Talk);
    assert_eq!(act(doors::INN_BOTTLE), DefaultAction::PickUp);
    assert_eq!(act(doors::INN_WALL), DefaultAction::None);
    assert_eq!(act(0xFFF), DefaultAction::None, "no such reference");
}

#[test]
fn a_script_activating_a_load_door_for_the_player_queues_the_teleport() {
    let (mut rt, _) = runtime();
    let pv = player_value(&rt);
    call(
        &mut rt,
        d(doors::TOWN_INN_DOOR),
        "Activate",
        vec![pv, Value::Bool(false)],
    );
    rt.run_ops(1_000_000);
    let t = rt.take_player_teleport().expect("queued");
    assert_eq!(t.destination, d(doors::INN_FRONT_DOOR));
    assert_eq!(t.position, doors::INN_ARRIVAL.0);
    assert!(rt.take_player_teleport().is_none());
    // Another activator (an NPC) does not move the player.
    let npc = Value::Object(obj(d(doors::INNKEEPER)));
    call(
        &mut rt,
        d(doors::TOWN_INN_DOOR),
        "Activate",
        vec![npc, Value::Bool(false)],
    );
    rt.run_ops(1_000_000);
    assert!(rt.take_player_teleport().is_none());
}

#[test]
fn a_non_player_through_a_load_door_is_logged_as_unsupported() {
    let (mut rt, log) = runtime();
    let npc = Value::Object(obj(d(doors::INNKEEPER)));
    call(
        &mut rt,
        d(doors::TOWN_INN_DOOR),
        "Activate",
        vec![npc, Value::Bool(false)],
    );
    rt.run_ops(1_000_000);
    assert!(rt.take_player_teleport().is_none());
    assert!(
        log.text().contains("not supported"),
        "expected a warning: {}",
        log.text()
    );
}

#[test]
fn the_player_teleport_queue_is_bounded() {
    let (mut rt, _) = runtime();
    for _ in 0..(sky_runtime::MAX_QUEUED_TELEPORTS + 5) {
        let pv = player_value(&rt);
        call(
            &mut rt,
            d(doors::TOWN_INN_DOOR),
            "Activate",
            vec![pv, Value::Bool(false)],
        );
    }
    rt.run_ops(1_000_000);
    let mut n = 0;
    while rt.take_player_teleport().is_some() {
        n += 1;
    }
    assert_eq!(n, sky_runtime::MAX_QUEUED_TELEPORTS);
}

#[test]
fn open_state_changes_are_journaled_for_the_host() {
    let (mut rt, _) = runtime();
    rt.reference_loaded(watched());
    assert!(rt.take_open_changes().is_empty());
    let player = rt.player();
    rt.activate(watched(), Some(player));
    assert_eq!(rt.take_open_changes(), [(watched(), 1)]);
    assert!(rt.take_open_changes().is_empty(), "taken once");
    rt.activate(watched(), Some(player));
    assert_eq!(rt.take_open_changes(), [(watched(), 3)]);
    call(&mut rt, watched(), "SetOpen", vec![Value::Bool(true)]);
    assert_eq!(rt.take_open_changes(), [(watched(), 1)]);
    // A load door that stays shut changes nothing.
    rt.activate(d(doors::INN_FRONT_DOOR), Some(player));
    assert!(rt.take_open_changes().is_empty());
}

#[test]
fn triggers_tell_the_references_scripts_who_entered_and_left() {
    let (mut rt, _) = runtime();
    rt.reference_loaded(watched());
    traces(&mut rt);
    let player = rt.player();
    assert_eq!(rt.send_trigger(watched(), true, Some(player)), 1);
    assert_eq!(traces(&mut rt), ["enter"]);
    assert_eq!(rt.send_trigger(watched(), false, Some(player)), 1);
    assert_eq!(traces(&mut rt), ["leave"]);
    // A reference without scripts has no handlers.
    assert_eq!(
        rt.send_trigger(d(doors::INN_FRONT_DOOR), true, Some(player)),
        0
    );
}

#[test]
fn the_host_moves_simulated_references_silently() {
    let (mut rt, _) = runtime();
    rt.reference_loaded(watched());
    assert!(rt.set_reference_placement(watched(), [1.0, 2.0, 3.0], [0.1, 0.2, 0.3]));
    let p = rt.placement(watched()).expect("reference");
    assert_eq!((p.position, p.angle), ([1.0, 2.0, 3.0], [0.1, 0.2, 0.3]));
    assert_eq!(rt.position(watched()), Some([1.0, 2.0, 3.0]));
    assert!(rt.take_changed_references().is_empty());
    assert!(!rt.set_reference_placement(GlobalFormId::new(9, 9), [0.0; 3], [0.0; 3]));
}

/// A reference knows the cell it is in: its record's, then where
/// `MoveTo` takes it (the target's cell, in another space too) or the
/// host moves it (an actor its AI sent elsewhere). `GetParentCell`
/// answers.
#[test]
fn a_reference_is_in_its_records_cell_until_moved_to_another() {
    let (mut rt, log) = runtime();
    let keeper = d(doors::INNKEEPER);
    let parent = |rt: &mut Runtime| match call(rt, keeper, "GetParentCell", vec![]) {
        Value::Object(o) => Some(o.handle),
        _ => None,
    };
    assert_eq!(rt.parent_cell(keeper), Some(d(doors::INN)));
    assert_eq!(parent(&mut rt), Some(form_handle(d(doors::INN))));
    rt.take_changed_references();
    // MoveTo the town's door: into its grid cell, in the town.
    let door = Value::Object(obj(d(doors::TOWN_INN_DOOR)));
    let at = |x: f32| Value::Float(x);
    call(
        &mut rt,
        keeper,
        "MoveTo",
        vec![door, at(0.0), at(0.0), at(0.0), Value::Bool(true)],
    );
    let town = d(doors::TOWN_CELL);
    assert_eq!(rt.parent_cell(keeper), Some(town));
    assert_eq!(parent(&mut rt), Some(form_handle(town)));
    assert_eq!(rt.position(keeper), rt.position(d(doors::TOWN_INN_DOOR)));
    assert_eq!(rt.take_changed_references(), [keeper], "a script move");
    // The host moves it back into the inn, silently.
    let inn = d(doors::INN);
    assert!(rt.set_reference_location(keeper, [1.0, 2.0, 3.0], [0.0; 3], inn));
    assert_eq!(rt.parent_cell(keeper), Some(inn));
    assert_eq!(rt.position(keeper), Some([1.0, 2.0, 3.0]));
    assert!(rt.take_changed_references().is_empty());
    // Not a reference.
    assert_eq!(rt.parent_cell(inn), None);
    assert!(log.entries().is_empty(), "{}", log.text());
}

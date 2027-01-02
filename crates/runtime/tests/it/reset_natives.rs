//! `ObjectReference.Reset` (`sky_runtime::reset_natives`), by the kinds of
//! call the game's scripts make: a trap that resets itself in `OnReset`, a
//! dead actor brought back, at home or at a target, and a container. And a
//! "No Respawn" actor through its cell's reset. And `Cell.Reset`: when
//! the flagged cell resets, through a save, in a zone that never does, and
//! what a quest alias holds staying through a reset.
use std::sync::Arc;
use std::time::Duration;

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::testutil::Script;
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_runtime::{Runtime, form_handle};
use sky_world::World;

use crate::common::{call, dnam, event, gid, library, placed, vmad, world_of};

const MARKER: u32 = 0x800;
const COIN: u32 = 0x830;
const BANDIT: u32 = 0x840;
const FACTION: u32 = 0x850;
const BOX: u32 = 0x860;
const CELL: u32 = 0x900;
const TRAP: u32 = 0xA00;
const POST: u32 = 0xA01;
const SOLDIER: u32 = 0xA02;
const CORPSE: u32 = 0xA03;
const CHEST: u32 = 0xA04;
/// "No Respawn".
const HERMIT: u32 = 0xA05;
/// A second interior, in a zone that never resets.
const VAULT: u32 = 0x901;
const NEVER: u32 = 0x870;
const GUARD: u32 = 0xA06;
/// A placed coin, for a quest alias to hold.
const PRIZE: u32 = 0xA07;
const QUEST: u32 = 0xD00;

const HOME: [f32; 3] = [10.0, 20.0, 0.0];
const AWAY: [f32; 3] = [500.0, 0.0, 0.0];

fn cell(id: u32, zone: Option<u32>, children: &[u8]) -> Vec<u8> {
    let label = id.to_le_bytes();
    let mut head = [sub(b"EDID", &zstr("C")), sub(b"DATA", &[1, 0])].concat();
    if let Some(z) = zone {
        head.extend(sub(b"XEZN", &z.to_le_bytes()));
    }
    let mut out = record(b"CELL", 0, id, &head);
    out.extend(group(label, 6, &group(label, 9, children)));
    out
}

fn plugin() -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    let one = |sig: &[u8; 4], id, body: Vec<u8>| group(*sig, 0, &record(sig, 0, id, &body));
    f.extend(one(b"STAT", MARKER, sub(b"EDID", &zstr("Marker"))));
    let coin = [sub(b"EDID", &zstr("Coin")), sub(b"DATA", &[0; 8])].concat();
    f.extend(one(b"MISC", COIN, coin));
    // A container that does not respawn, with three coins.
    let mut item = COIN.to_le_bytes().to_vec();
    item.extend(3i32.to_le_bytes());
    let chest = [
        sub(b"EDID", &zstr("Box")),
        sub(b"COCT", &1u32.to_le_bytes()),
        sub(b"CNTO", &item),
        sub(b"DATA", &[0; 5]),
    ];
    f.extend(one(b"CONT", BOX, chest.concat()));
    // `ACBS` flags: 0x08 respawn.
    let mut acbs = 0x08u32.to_le_bytes().to_vec();
    acbs.resize(24, 0);
    f.extend(one(b"NPC_", BANDIT, sub(b"ACBS", &acbs)));
    f.extend(one(b"FACT", FACTION, sub(b"EDID", &zstr("Guards"))));
    let at = |id, pos, vm| placed(b"REFR", id, 0, MARKER, pos, None, vm);
    let actor = |id, flags| placed(b"ACHR", id, flags, BANDIT, HOME, None, None);
    let yard = [
        at(TRAP, HOME, Some(vmad(&[("Trap", vec![])]))),
        at(POST, AWAY, None),
        actor(SOLDIER, 0),
        // 0x200: starts dead.
        actor(CORPSE, 0x200),
        placed(b"REFR", CHEST, 0, BOX, HOME, None, None),
        actor(HERMIT, 0x4000_0000),
        placed(b"REFR", PRIZE, 0, COIN, HOME, None, None),
    ];
    // `ECZN` `DATA`: flag 0x01 never resets.
    let mut zone = [0u8; 12];
    zone[10] = 0x01;
    f.extend(one(b"ECZN", NEVER, sub(b"DATA", &zone)));
    let alias = [
        sub(b"ALST", &0u32.to_le_bytes()),
        sub(b"ALID", &zstr("Prize")),
        sub(b"FNAM", &0x2u32.to_le_bytes()),
        sub(b"ALED", &[]),
    ];
    let quest = [
        sub(b"EDID", &zstr("Q")),
        sub(b"DNAM", &dnam(0)),
        alias.concat(),
    ];
    f.extend(one(b"QUST", QUEST, quest.concat()));
    let cells = [
        cell(CELL, None, &yard.concat()),
        cell(VAULT, Some(NEVER), &actor(GUARD, 0)),
    ]
    .concat();
    let block = group(0i32.to_le_bytes(), 3, &cells);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &block)));
    f
}

/// What the shipped traps do: reset themselves in `OnReset` and go on.
fn trap() -> Script {
    Script::new("Trap")
        .extends("ObjectReference")
        .var("resets", "Int", "0")
        .var("ran_on", "Int", "0")
        .func(
            "",
            "OnReset",
            event(
                "IAdd resets resets 1\n\
                 CallMethod Reset self ::NoneVar None\n\
                 IAdd ran_on ran_on 1",
            ),
        )
}

fn world() -> Arc<World<'static>> {
    world_of(vec![("Natives.esm", plugin())])
}

fn runtime(world: Arc<World<'static>>) -> Runtime {
    let mut src = MemorySource::default();
    for s in library().iter().chain([trap()].iter()) {
        src.insert(s.name(), s.build());
    }
    let mut rt = Runtime::new(world, src, MemoryLog::default());
    rt.start_new_game().expect("startup");
    rt.run_ops(100_000);
    rt
}

const YARD: [u32; 6] = [TRAP, POST, SOLDIER, CORPSE, CHEST, HERMIT];

fn show(rt: &mut Runtime, cell: u32, refs: &[u32]) {
    rt.cell_shown(gid(cell));
    for &r in refs {
        rt.reference_loaded(gid(r));
    }
    rt.run_ops(100_000);
}

fn hide(rt: &mut Runtime, cell: u32, refs: &[u32]) {
    let ids: Vec<GlobalFormId> = refs.iter().map(|&r| gid(r)).collect();
    for &r in &ids {
        rt.reference_unloaded(r);
    }
    rt.cell_hidden(gid(cell), &ids);
}

fn pass(rt: &mut Runtime, hours: f64) {
    rt.advance_time(Duration::from_millis(16), false, hours);
    rt.run_ops(100_000);
}

fn object(id: u32, class: &str) -> ObjRef {
    ObjRef::new(form_handle(gid(id)), class)
}

fn reset(rt: &mut Runtime, id: u32, target: Option<u32>) {
    let target = target.map_or(Value::None, |t| Value::Object(object(t, "ObjectReference")));
    call(rt, object(id, "Actor"), "Reset", vec![target]);
}

fn position(rt: &Runtime, id: u32) -> [f32; 3] {
    rt.placement(gid(id)).expect("placed").position
}

fn count(rt: &Runtime, name: &str) -> i32 {
    match rt.vm().get_variable(form_handle(gid(TRAP)), "Trap", name) {
        Some(Value::Int(n)) => n,
        other => panic!("{name}: {other:?}"),
    }
}

#[test]
fn a_trap_that_resets_itself_in_on_reset_runs_to_its_end_once() {
    let w = world();
    let mut rt = runtime(w.clone());
    show(&mut rt, CELL, &YARD);
    hide(&mut rt, CELL, &YARD);
    pass(&mut rt, 1000.0);
    w.cell_assembled(gid(CELL));
    pass(&mut rt, 0.0);
    show(&mut rt, CELL, &YARD);
    for _ in 0..3 {
        pass(&mut rt, 0.0);
    }
    // No second `OnReset`, and the handler went on after the call, with
    // the variables it had.
    assert_eq!((count(&rt, "resets"), count(&rt, "ran_on")), (1, 1));
}

#[test]
fn a_dead_actor_is_brought_back_to_its_editor_place() {
    let mut rt = runtime(world());
    show(&mut rt, CELL, &YARD);
    let (soldier, faction) = (object(SOLDIER, "Actor"), object(FACTION, "Faction"));
    call(
        &mut rt,
        soldier.clone(),
        "AddToFaction",
        vec![Value::Object(faction.clone())],
    );
    rt.set_reference_placement(gid(SOLDIER), AWAY, [0.0; 3]);
    assert!(rt.kill(gid(SOLDIER), None));
    reset(&mut rt, SOLDIER, None);
    assert!(!rt.is_dead(gid(SOLDIER)));
    assert_eq!(position(&rt, SOLDIER), HOME);
    assert!(rt.actor_value(gid(SOLDIER), "health") > Some(0.0));
    // Factions are not reset.
    let member = call(
        &mut rt,
        soldier,
        "IsInFaction",
        vec![Value::Object(faction)],
    );
    assert!(matches!(member, Value::Bool(true)));
    // One placed dead is dead again.
    let corpse = object(CORPSE, "Actor");
    call(&mut rt, corpse.clone(), "Resurrect", vec![]);
    reset(&mut rt, CORPSE, None);
    assert!(rt.is_dead(gid(CORPSE)));
}

#[test]
fn a_loaded_reference_goes_to_the_target_and_one_that_is_not_goes_home() {
    let mut rt = runtime(world());
    show(&mut rt, CELL, &YARD);
    // A disabled one stays disabled.
    call(
        &mut rt,
        object(SOLDIER, "Actor"),
        "Disable",
        vec![Value::Bool(false)],
    );
    reset(&mut rt, SOLDIER, Some(POST));
    assert_eq!(position(&rt, SOLDIER), AWAY);
    assert!(rt.is_disabled(gid(SOLDIER)));
    hide(&mut rt, CELL, &YARD);
    reset(&mut rt, SOLDIER, Some(POST));
    assert_eq!(
        position(&rt, SOLDIER),
        HOME,
        "not loaded: the target is left"
    );
}

#[test]
fn a_container_is_filled_anew_though_it_does_not_respawn() {
    let mut rt = runtime(world());
    show(&mut rt, CELL, &YARD);
    let take = |rt: &mut Runtime| {
        let args = vec![
            Value::Object(object(COIN, "Form")),
            Value::Int(2),
            Value::Bool(true),
            Value::None,
        ];
        call(rt, object(CHEST, "ObjectReference"), "RemoveItem", args);
    };
    take(&mut rt);
    assert_eq!(rt.item_count(gid(CHEST), gid(COIN)), 1);
    let chest = object(CHEST, "ObjectReference");
    let args = vec![Value::Bool(true), Value::Bool(false)];
    call(&mut rt, chest.clone(), "Lock", args);
    reset(&mut rt, CHEST, None);
    let locked = call(&mut rt, chest, "IsLocked", vec![]);
    assert!(matches!(locked, Value::Bool(false)));
    assert_eq!(rt.item_count(gid(CHEST), gid(COIN)), 3);
}

#[test]
fn a_cell_reset_leaves_a_dead_actor_flagged_no_respawn() {
    let w = world();
    let mut rt = runtime(w.clone());
    show(&mut rt, CELL, &YARD);
    assert!(rt.kill(gid(SOLDIER), None));
    assert!(rt.kill(gid(HERMIT), None));
    hide(&mut rt, CELL, &YARD);
    pass(&mut rt, 1000.0);
    w.cell_assembled(gid(CELL));
    show(&mut rt, CELL, &YARD);
    assert!(!rt.is_dead(gid(SOLDIER)));
    assert!(rt.is_dead(gid(HERMIT)));
}

fn reset_cell(rt: &mut Runtime, cell: u32) {
    call(rt, object(cell, "Cell"), "Reset", vec![]);
}

/// The host assembles `cell` anew and the next frame follows.
fn assemble(rt: &mut Runtime, w: &World<'_>, cell: u32) {
    w.cell_assembled(gid(cell));
    pass(rt, 0.0);
}

#[test]
fn a_flagged_cell_resets_the_next_time_it_is_entered() {
    let w = world();
    let mut rt = runtime(w.clone());
    show(&mut rt, CELL, &YARD);
    assert!(rt.kill(gid(SOLDIER), None));
    // Flagged with the player in it: it waits until he has left.
    reset_cell(&mut rt, CELL);
    assemble(&mut rt, &w, CELL);
    assert!(rt.is_dead(gid(SOLDIER)));
    hide(&mut rt, CELL, &YARD);
    assert!(rt.is_dead(gid(SOLDIER)), "not before he comes back");
    assemble(&mut rt, &w, CELL);
    assert!(!rt.is_dead(gid(SOLDIER)));
    // Once.
    show(&mut rt, CELL, &YARD);
    assert!(rt.kill(gid(SOLDIER), None));
    hide(&mut rt, CELL, &YARD);
    assemble(&mut rt, &w, CELL);
    assert!(rt.is_dead(gid(SOLDIER)));
}

#[test]
fn a_zone_that_never_resets_does_when_a_script_says_so() {
    let w = world();
    let mut rt = runtime(w.clone());
    show(&mut rt, VAULT, &[GUARD]);
    assert!(rt.kill(gid(GUARD), None));
    hide(&mut rt, VAULT, &[GUARD]);
    pass(&mut rt, 1000.0);
    assemble(&mut rt, &w, VAULT);
    assert!(rt.is_dead(gid(GUARD)), "by itself it never does");
    reset_cell(&mut rt, VAULT);
    assemble(&mut rt, &w, VAULT);
    assert!(!rt.is_dead(gid(GUARD)));
}

/// A save keeps the flag, and whether the player was in the cell.
#[test]
fn a_flag_lasts_through_a_save() {
    for inside in [false, true] {
        let w = world();
        let mut rt = runtime(w.clone());
        show(&mut rt, VAULT, &[GUARD]);
        assert!(rt.kill(gid(GUARD), None));
        if !inside {
            hide(&mut rt, VAULT, &[GUARD]);
        }
        reset_cell(&mut rt, VAULT);
        let snap = rt.snapshot();
        assert_eq!(snap.resets.flagged, [(gid(VAULT), inside)]);
        let w = world();
        let mut rt = runtime(w.clone());
        rt.restore(&snap);
        rt.attach_leveling();
        assemble(&mut rt, &w, VAULT);
        assert_eq!(rt.is_dead(gid(GUARD)), inside);
        if inside {
            show(&mut rt, VAULT, &[GUARD]);
            hide(&mut rt, VAULT, &[GUARD]);
            assemble(&mut rt, &w, VAULT);
            assert!(!rt.is_dead(gid(GUARD)));
        }
        assert!(rt.snapshot().resets.flagged.is_empty());
    }
}

#[test]
fn what_a_quest_alias_holds_stays_through_a_reset() {
    let mut rt = runtime(world());
    show(&mut rt, CELL, &YARD);
    let quest = object(QUEST, "Quest");
    call(&mut rt, quest.clone(), "Start", vec![]);
    rt.run_ops(100_000);
    let slot = call(&mut rt, quest, "GetAlias", vec![Value::Int(0)]);
    let Value::Object(slot) = slot else {
        panic!("no alias: {slot:?}");
    };
    let prize = Value::Object(object(PRIZE, "ObjectReference"));
    call(&mut rt, slot, "ForceRefTo", vec![prize.clone()]);
    let chest = object(CHEST, "ObjectReference");
    let args = vec![prize, Value::Int(1), Value::Bool(true)];
    call(&mut rt, chest.clone(), "AddItem", args);
    assert_eq!(rt.item_count(gid(CHEST), gid(COIN)), 4);
    // The record's three, and the alias's one.
    reset(&mut rt, CHEST, None);
    assert_eq!(rt.item_count(gid(CHEST), gid(COIN)), 4);
    // Taken out, it is not put back.
    let args = vec![
        Value::Object(object(COIN, "Form")),
        Value::Int(4),
        Value::Bool(true),
        Value::None,
    ];
    call(&mut rt, chest, "RemoveItem", args);
    reset(&mut rt, CHEST, None);
    assert_eq!(rt.item_count(gid(CHEST), gid(COIN)), 3);
}

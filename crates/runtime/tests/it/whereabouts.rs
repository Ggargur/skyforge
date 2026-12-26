//! "Where is someone" answers for the cell he is in now, and the editor
//! location is that of the cell he was placed in (#514).

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_papyrus::testutil::Script;
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_records::quest::QUEST_ALLOW_REPEATED_STAGES;
use sky_runtime::{Message, Runtime, form_handle};

use crate::common::*;

pub(crate) const QUEST: u32 = 0xD10;
pub(crate) const WORLD: u32 = 0xE00;
const PERSISTENT_CELL: u32 = 0xE01;
/// Grid cell (0, 0), with a location of its own.
pub(crate) const FARM: u32 = 0xE02;
/// Grid cell (1, 0), with none: the worldspace's.
const FIELD: u32 = 0xE03;
/// An interior with a location.
pub(crate) const HOUSE: u32 = 0xE04;
/// An interior whose `XLCN` names no location.
const SHED: u32 = 0xE05;
const NAIL: u32 = 0xE33;
pub(crate) const WORLD_LOC: u32 = 0xE10;
pub(crate) const FARM_LOC: u32 = 0xE11;
pub(crate) const HOUSE_LOC: u32 = 0xE12;
/// The location the man persists with.
const PERSIST_LOC: u32 = 0xE13;
const PERSISTENT: u32 = 0x400;
const NPC: u32 = 0xE20;
const THING: u32 = 0xE21;
/// A persistent actor of the worldspace, standing in the farm's cell.
pub(crate) const MAN: u32 = 0xE30;
/// A thing in the field, and one in the house.
const STONE: u32 = 0xE31;
const CUP: u32 = 0xE32;

fn cell(id: u32, flags: u32, extra: &[Vec<u8>], refs: &[u8], kind: i32) -> Vec<u8> {
    let mut out = record(b"CELL", flags, id, &extra.concat());
    let label = id.to_le_bytes();
    out.extend(group(label, 6, &group(label, kind, refs)));
    out
}

fn location(id: u32) -> Vec<u8> {
    sub(b"XLCN", &u32s(id))
}

fn grid(x: i32, y: i32) -> Vec<u8> {
    sub(
        b"XCLC",
        &[x.to_le_bytes(), y.to_le_bytes(), [0; 4]].concat(),
    )
}

pub(crate) fn plugin() -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    let locs: Vec<u8> = [WORLD_LOC, FARM_LOC, HOUSE_LOC, PERSIST_LOC]
        .iter()
        .flat_map(|&l| record(b"LCTN", 0, l, &[]))
        .collect();
    f.extend(group(*b"LCTN", 0, &locs));
    f.extend(group(*b"NPC_", 0, &record(b"NPC_", 0, NPC, &[])));
    f.extend(group(*b"MISC", 0, &record(b"MISC", 0, THING, &[])));

    // Stage items, in order: each traces its letter when true.
    let letters = ["A", "B", "C", "D", "E", "F", "G", "H"];
    let vmad = quest_vmad(
        &[("QF_Where", vec![])],
        "QF_Where",
        &letters
            .iter()
            .enumerate()
            .map(|(i, l)| (10, i as i32, *l))
            .collect::<Vec<_>>(),
        QUEST,
        &[],
    );
    // Run on the man.
    let on = |function, p1| ctda_on(0, 1.0, function, p1, 0, 2, MAN, -1);
    let conditions = [
        on(67, FARM),
        on(67, HOUSE),
        on(359, FARM_LOC),
        on(359, HOUSE_LOC),
        on(310, WORLD),
        on(32, CUP),
        on(359, WORLD_LOC),
        on(359, PERSIST_LOC),
    ];
    // Filled by whoever is in the location he persists with.
    let persists = [
        sub(b"ALST", &u32s(0)),
        sub(b"ALID", &zstr("Persists")),
        sub(b"FNAM", &u32s(0)),
        ctda(0, 1.0, 359, PERSIST_LOC, 0),
        sub(b"ALED", &[]),
    ]
    .concat();
    let mut quest = [
        sub(b"EDID", &zstr("Where")),
        sub(b"VMAD", &vmad),
        sub(b"DNAM", &dnam(QUEST_ALLOW_REPEATED_STAGES)),
        sub(b"INDX", &indx(10, 0)),
    ]
    .concat();
    for c in conditions {
        quest.extend(sub(b"QSDT", &[0]));
        quest.extend(c);
    }
    quest.extend(persists);
    f.extend(group(*b"QUST", 0, &record(b"QUST", 0, QUEST, &quest)));

    let at = |sig, id, base, x: f32, extra: Vec<u8>| {
        let data: Vec<u8> = [x, 100.0, 0.0, 0.0, 0.0, 0.0]
            .iter()
            .flat_map(|v: &f32| v.to_le_bytes())
            .collect();
        let body = [sub(b"NAME", &u32s(base)), sub(b"DATA", &data), extra].concat();
        record(sig, PERSISTENT, id, &body)
    };
    let man = at(b"ACHR", MAN, NPC, 100.0, location(PERSIST_LOC));
    let persistent = cell(PERSISTENT_CELL, PERSISTENT, &[], &man, 8);
    let farm = cell(FARM, 0, &[grid(0, 0), location(FARM_LOC)], &[], 9);
    let stone = at(b"REFR", STONE, THING, 4200.0, Vec::new());
    let field = cell(FIELD, 0, &[grid(1, 0)], &stone, 8);
    let blocks = group([0; 4], 4, &group([0; 4], 5, &[farm, field].concat()));
    let mut world = record(b"WRLD", 0, WORLD, &location(WORLD_LOC));
    world.extend(group(
        WORLD.to_le_bytes(),
        1,
        &[persistent, blocks].concat(),
    ));
    f.extend(group(*b"WRLD", 0, &world));

    let cup = at(b"REFR", CUP, THING, 0.0, Vec::new());
    let house = cell(HOUSE, 0, &[location(HOUSE_LOC)], &cup, 8);
    let nail = at(b"REFR", NAIL, THING, 0.0, location(HOUSE_LOC));
    let shed = cell(SHED, 0, &[location(NPC)], &nail, 8);
    let subblock = group(0i32.to_le_bytes(), 3, &[house, shed].concat());
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    f
}

fn booted() -> (Runtime, MemoryLog) {
    let mut script = Script::new("QF_Where").extends("Quest");
    for l in ["A", "B", "C", "D", "E", "F", "G", "H"] {
        script = script.func("", l, event(&trace(l)));
    }
    let mut src = MemorySource::default();
    for s in library().iter().chain([&script]) {
        src.insert(s.name(), s.build());
    }
    let log = MemoryLog::default();
    let world = world_of(vec![("Test.esm", plugin())]);
    let mut rt = Runtime::new(world, src, log.clone());
    assert!(rt.start_quest(gid(QUEST)));
    rt.run_ops(100_000);
    rt.take_messages();
    (rt, log)
}

/// The letters of the conditions that are true of the man.
fn asked(rt: &mut Runtime) -> String {
    assert!(rt.set_stage(gid(QUEST), 10));
    rt.run_ops(100_000);
    rt.take_messages()
        .into_iter()
        .filter_map(|m| match m {
            Message::Trace { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

fn location_of(rt: &mut Runtime, id: u32, name: &str) -> Option<u32> {
    let obj = ObjRef::new(form_handle(gid(id)), "ObjectReference");
    match call(rt, obj, name, vec![]) {
        Value::Object(o) => [WORLD_LOC, FARM_LOC, HOUSE_LOC, PERSIST_LOC, FARM, HOUSE]
            .into_iter()
            .find(|&l| form_handle(gid(l)) == o.handle),
        _ => None,
    }
}

#[test]
fn conditions_ask_where_a_reference_is_now() {
    let (mut rt, _) = booted();
    // Persistent in the worldspace: in the grid cell under him.
    assert_eq!(asked(&mut rt), "ACE");
    assert_eq!(location_of(&mut rt, MAN, "GetParentCell"), Some(FARM));
    // The simulation takes him into the house.
    assert!(rt.set_reference_location(gid(MAN), [0.0; 3], [0.0; 3], gid(HOUSE)));
    assert_eq!(asked(&mut rt), "BDF");
    assert_eq!(
        location_of(&mut rt, MAN, "GetCurrentLocation"),
        Some(HOUSE_LOC)
    );
    // And out again, on to the field, which has no location of its own.
    assert!(rt.set_reference_location(gid(MAN), [4200.0, 0.0, 0.0], [0.0; 3], gid(FARM)));
    assert_eq!(asked(&mut rt), "EG");
    assert_eq!(
        location_of(&mut rt, MAN, "GetCurrentLocation"),
        Some(WORLD_LOC)
    );
}

#[test]
fn a_reference_in_an_inventory_is_in_no_cell() {
    let (mut rt, log) = booted();
    assert_eq!(location_of(&mut rt, CUP, "GetParentCell"), Some(HOUSE));
    let man = ObjRef::new(form_handle(gid(MAN)), "ObjectReference");
    let cup = ObjRef::new(form_handle(gid(CUP)), "ObjectReference");
    let args = vec![Value::Object(cup), Value::Int(1), false.into()];
    call(&mut rt, man, "AddItem", args);
    assert_eq!(
        location_of(&mut rt, CUP, "GetParentCell"),
        None,
        "{}",
        log.text()
    );
    assert_eq!(location_of(&mut rt, CUP, "GetCurrentLocation"), None);
}

#[test]
fn the_editor_location_is_that_of_the_cell_placed_in() {
    let (mut rt, _) = booted();
    let editor = |rt: &mut Runtime, id| location_of(rt, id, "GetEditorLocation");
    // Not the location the man persists with.
    assert_eq!(editor(&mut rt, MAN), Some(FARM_LOC));
    // A cell without one: the worldspace's.
    assert_eq!(editor(&mut rt, STONE), Some(WORLD_LOC));
    assert_eq!(editor(&mut rt, CUP), Some(HOUSE_LOC));
    // An XLCN that names no location gives none.
    assert_eq!(editor(&mut rt, NAIL), None);
    // Moving him leaves it where it was.
    assert!(rt.set_reference_location(gid(MAN), [0.0; 3], [0.0; 3], gid(HOUSE)));
    assert_eq!(editor(&mut rt, MAN), Some(FARM_LOC));
}

#[test]
fn an_alias_fill_also_takes_the_persist_location() {
    // CK wiki "GetInCurrentLoc": filling an alias, the location a
    // reference persists with counts beside the one it is in.
    let (mut rt, _) = booted();
    assert_eq!(rt.alias_ref(gid(QUEST), 0), Some(gid(MAN)));
    // Asked outside a fill, only where he is counts.
    assert!(!asked(&mut rt).contains('H'));
    assert_eq!(
        location_of(&mut rt, MAN, "GetCurrentLocation"),
        Some(FARM_LOC)
    );
}

#[test]
fn hostile_positions_do_not_panic() {
    let (mut rt, _) = booted();
    for at in [f32::NAN, f32::INFINITY, -1e30] {
        assert!(rt.set_reference_placement(gid(MAN), [at, at, at], [0.0; 3]));
        asked(&mut rt);
        location_of(&mut rt, MAN, "GetCurrentLocation");
    }
    // Before the host names a cell the player is nowhere.
    let player = rt.player();
    rt.set_player_cell(None);
    let obj = ObjRef::new(form_handle(player), "ObjectReference");
    assert!(matches!(
        call(&mut rt, obj, "GetCurrentLocation", vec![]),
        Value::None
    ));
}

#[test]
fn a_save_keeps_where_someone_was_taken() {
    let (mut rt, _) = booted();
    assert!(rt.set_reference_location(gid(MAN), [0.0; 3], [0.0; 3], gid(HOUSE)));
    asked(&mut rt);
    let saved = rt.snapshot();
    let (mut loaded, _) = booted();
    loaded.restore(&saved);
    assert_eq!(asked(&mut loaded), "BDF");
}

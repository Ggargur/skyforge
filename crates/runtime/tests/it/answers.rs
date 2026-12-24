//! The answers quests ask for (`GetRefTypeAliveCount`, `GetGoldValue`,
//! `ResetHealthAndLimbs`), over synthetic plugins.
use crate::common;

use common::*;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_runtime::{Runtime, form_handle};
use sky_world::item_fixture::*;

const LOC: u32 = 0x800;
const OTHER: u32 = 0x801;
const TYPE: u32 = 0x810;
const BASE: u32 = 0x820;
/// In the location's `LCSR` list: alive, and disabled at the start.
const LISTED: u32 = 0xA01;
const DISABLED: u32 = 0xA02;
/// Not in the list, but persistent with the ref type and editor location.
const UNLISTED: u32 = 0xA03;
/// The same ref type, another editor location.
const ELSEWHERE: u32 = 0xA04;

fn words(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn location_plugin() -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    let special = |r: u32| [words(&[TYPE, r, 0x900]), vec![0; 4]].concat();
    let lctn = |id: u32, subs: Vec<u8>| {
        let body = [sub(b"EDID", &zstr(&format!("Loc{id:X}"))), subs].concat();
        record(b"LCTN", 0, id, &body)
    };
    f.extend(group(
        *b"LCRT",
        0,
        &record(b"LCRT", 0, TYPE, &sub(b"EDID", &zstr("Guard"))),
    ));
    let listed = sub(b"LCSR", &[special(LISTED), special(DISABLED)].concat());
    f.extend(group(
        *b"LCTN",
        0,
        &[lctn(LOC, listed), lctn(OTHER, Vec::new())].concat(),
    ));
    let actor = |id: u32, flags: u32, location: u32| {
        let body = [
            sub(b"NAME", &words(&[BASE])),
            sub(b"XLRT", &words(&[TYPE])),
            sub(b"XLRL", &words(&[location])),
            sub(b"DATA", &[0; 24]),
        ];
        record(b"ACHR", flags, id, &body.concat())
    };
    let refs = [
        actor(LISTED, 0x400, LOC),
        actor(DISABLED, 0xC00, LOC),
        actor(UNLISTED, 0x400, LOC),
        actor(ELSEWHERE, 0x400, OTHER),
    ]
    .concat();
    let cell = record(b"CELL", 0, 0x900, &sub(b"DATA", &[1, 0]));
    let children = group(words(&[0x900]).try_into().expect("label"), 6, &{
        group(words(&[0x900]).try_into().expect("label"), 8, &refs)
    });
    let block = group([0; 4], 2, &group([0; 4], 3, &[cell, children].concat()));
    f.extend(group(*b"CELL", 0, &block));
    f
}

fn runtime(plugin: (&str, Vec<u8>)) -> Runtime {
    let world = common::world_of(vec![plugin]);
    let mut src = MemorySource::default();
    for s in library() {
        src.insert(s.name(), s.build());
    }
    let mut rt = Runtime::new(world, src, MemoryLog::default());
    rt.start_new_game().expect("startup");
    rt.run_ops(100_000);
    rt
}

fn obj(id: GlobalFormId, class: &str) -> ObjRef {
    ObjRef::new(form_handle(id), class)
}

fn int(v: Value) -> i32 {
    match v {
        Value::Int(n) => n,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_locations_alive_references_of_a_type_are_counted() {
    let mut rt = runtime(("Loc.esm", location_plugin()));
    let id = |l| GlobalFormId::new(0, l);
    let count = |rt: &mut Runtime, location: u32| {
        let t = Value::Object(obj(id(TYPE), "LocationRefType"));
        let at = obj(id(location), "Location");
        int(call(rt, at, "GetRefTypeAliveCount", vec![t]))
    };
    assert_eq!(count(&mut rt, LOC), 2, "listed and unlisted");
    assert_eq!(count(&mut rt, OTHER), 1);
    rt.set_disabled(id(DISABLED), false);
    assert_eq!(count(&mut rt, LOC), 3);
    call(&mut rt, obj(id(LISTED), "Actor"), "Kill", vec![Value::None]);
    assert_eq!(count(&mut rt, LOC), 2, "a dead one is not");
}

#[test]
fn a_form_or_a_reference_has_the_value_of_its_item_or_minus_one() {
    let mut rt = runtime(("Items.esm", items_plugin_with(&[])));
    let gold = |rt: &mut Runtime, id: u32, class: &str| {
        int(call(rt, obj(iid(id), class), "GetGoldValue", Vec::new()))
    };
    let value = |rt: &Runtime, id: u32| rt.item_info(iid(id)).expect("item").value;
    assert_eq!(gold(&mut rt, BOOK, "Form"), 30);
    let sword = value(&rt, SWORD);
    assert_eq!(
        gold(&mut rt, ROOM_SWORD, "ObjectReference"),
        sword,
        "its base"
    );
    assert_eq!(gold(&mut rt, ROOM, "Form"), -1);
}

#[test]
fn reset_health_and_limbs_heals_the_living_only() {
    let mut rt = runtime(("Items.esm", items_plugin_with(&[])));
    let actor = obj(iid(ROOM_NPC), "Actor");
    let args = |v: f32| vec![Value::String("Health".into()), Value::Float(v)];
    call(&mut rt, actor.clone(), "SetActorValue", args(100.0));
    call(&mut rt, actor.clone(), "DamageActorValue", args(60.0));
    let health = |rt: &Runtime| rt.actor_value(iid(ROOM_NPC), "Health").expect("health");
    assert_eq!(health(&rt), 40.0);
    call(&mut rt, actor.clone(), "ResetHealthAndLimbs", Vec::new());
    assert_eq!(health(&rt), 100.0);
    call(&mut rt, actor.clone(), "Kill", vec![Value::None]);
    call(&mut rt, actor, "ResetHealthAndLimbs", Vec::new());
    assert!(rt.is_dead(iid(ROOM_NPC)));
}

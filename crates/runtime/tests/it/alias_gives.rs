//! A quest alias gives its items to the reference placed in it, once, and
//! makes one item of a leveled list (#514).

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_runtime::{Runtime, form_handle};

use crate::common::*;

const KEY: u32 = 0x810;
const CHEST_BASE: u32 = 0x811;
const GUARD_BASE: u32 = 0x812;
const COIN: u32 = 0x813;
const COINS: u32 = 0x814;
const NONE_LIST: u32 = 0x815;
const MARKER_BASE: u32 = 0x816;
/// Not playable, as the bow a follower is given.
const HIDDEN: u32 = 0x817;
const CHEST: u32 = 0xA10;
const GUARD: u32 = 0xA11;
const OTHER: u32 = 0xA12;
const MARKER: u32 = 0xA13;
const QUEST: u32 = 0xD30;
/// A quest that refuses to start.
const REFUSED: u32 = 0xD31;

fn form(local: u32) -> GlobalFormId {
    gid(local)
}

fn cnto(item: u32, n: i32) -> Vec<u8> {
    sub(b"CNTO", &[item.to_le_bytes(), n.to_le_bytes()].concat())
}

fn giving(id: u32, fill: &[u8; 4], target: u32, items: &[Vec<u8>], extra: &[u8]) -> Vec<u8> {
    [
        sub(b"ALST", &u32s(id)),
        sub(b"ALID", &zstr("A")),
        sub(b"FNAM", &u32s(0x2)),
        sub(fill, &u32s(target)),
        extra.to_vec(),
        items.concat(),
        sub(b"ALED", &[]),
    ]
    .concat()
}

/// A leveled list of `count` of `item`, never nothing.
fn list(id: u32, chance_none: u8, item: u32, count: u16) -> Vec<u8> {
    let entry = [
        1u16.to_le_bytes(),
        [0; 2],
        (item as u16).to_le_bytes(),
        [0; 2],
        count.to_le_bytes(),
        [0; 2],
    ]
    .concat();
    let body = [
        sub(b"EDID", &zstr("L")),
        sub(b"LVLD", &[chance_none]),
        sub(b"LVLF", &[0]),
        sub(b"LLCT", &[1]),
        sub(b"LVLO", &entry),
    ]
    .concat();
    record(b"LVLI", 0, id, &body)
}

fn booted() -> Runtime {
    // 0 the guard (a key and a list of coins), forced into 1; 2 the chest;
    // 3 a marker, which holds nothing; 4 a list made in the chest; 5 a
    // list that rolls nothing, made at it.
    let made =
        |id: u32, list: u32, how: u32| giving(id, b"ALCO", list, &[], &sub(b"ALCA", &u32s(how)));
    let quest = [
        sub(b"EDID", &zstr("Gives")),
        sub(b"DNAM", &dnam(0)),
        giving(
            0,
            b"ALFR",
            GUARD,
            &[cnto(KEY, 1), cnto(COINS, 2), cnto(NONE_LIST, 1)],
            &sub(b"ALFI", &u32s(1)),
        ),
        giving(1, b"ALFR", 0, &[cnto(COIN, 1)], &[]),
        giving(
            2,
            b"ALFR",
            CHEST,
            &[cnto(KEY, 2), cnto(COIN, -1), cnto(HIDDEN, 1)],
            &[],
        ),
        giving(3, b"ALFR", MARKER, &[cnto(KEY, 1)], &[]),
        made(4, COINS, 0x8000_0002),
        made(5, NONE_LIST, 0x0000_0002),
    ]
    .concat();
    let refused = [
        sub(b"EDID", &zstr("Refused")),
        sub(b"DNAM", &dnam(0)),
        giving(0, b"ALFR", OTHER, &[cnto(KEY, 1)], &[]),
        alias(1, "Nothing", b"ALFR", 0),
    ]
    .concat();
    let named = |sig: &[u8; 4], id| record(sig, 0, id, &sub(b"EDID", &zstr("X")));
    let mut file = tes4(1, 0, &[], None);
    file.extend(group(*b"MISC", 0, &named(b"MISC", KEY)));
    file.extend(group(*b"MISC", 0, &named(b"MISC", COIN)));
    file.extend(group(
        *b"LVLI",
        0,
        &[list(COINS, 0, COIN, 3), list(NONE_LIST, 100, COIN, 1)].concat(),
    ));
    let hidden = record(b"ARMO", 0x4, HIDDEN, &sub(b"EDID", &zstr("X")));
    file.extend(group(*b"ARMO", 0, &hidden));
    file.extend(group(*b"CONT", 0, &named(b"CONT", CHEST_BASE)));
    file.extend(group(*b"STAT", 0, &named(b"STAT", MARKER_BASE)));
    file.extend(group(*b"NPC_", 0, &named(b"NPC_", GUARD_BASE)));
    let at = |sig: &[u8; 4], id, base| placed(sig, id, 0x400, base, [0.0; 3], None, None);
    let refs = [
        at(b"REFR", CHEST, CHEST_BASE),
        at(b"ACHR", GUARD, GUARD_BASE),
        at(b"ACHR", OTHER, GUARD_BASE),
        at(b"REFR", MARKER, MARKER_BASE),
    ]
    .concat();
    let cell = [
        record(b"CELL", 0, TEST_CELL, &sub(b"DATA", &[1, 0])),
        group(
            TEST_CELL.to_le_bytes(),
            6,
            &group(TEST_CELL.to_le_bytes(), 8, &refs),
        ),
    ]
    .concat();
    let block = group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cell));
    file.extend(group(*b"CELL", 0, &block));
    file.extend(group(
        *b"QUST",
        0,
        &[
            record(b"QUST", 0, QUEST, &quest),
            record(b"QUST", 0, REFUSED, &refused),
        ]
        .concat(),
    ));
    let mut src = MemorySource::default();
    for s in library() {
        src.insert(s.name(), s.build());
    }
    let world = world_of(vec![("Test.esm", file)]);
    Runtime::new(world, src, MemoryLog::default())
}

fn started() -> Runtime {
    let mut rt = booted();
    assert!(rt.start_quest(gid(QUEST)));
    rt.run_ops(100_000);
    rt
}

fn has(rt: &Runtime, who: u32, what: u32) -> u32 {
    rt.item_count(form(who), form(what))
}

fn on_alias(rt: &mut Runtime, id: i32, function: &str, args: Vec<Value>) {
    let quest = ObjRef::new(form_handle(gid(QUEST)), "Quest");
    let Value::Object(a) = call(rt, quest, "GetAlias", vec![Value::Int(id)]) else {
        panic!("no alias");
    };
    call(rt, a, function, args);
}

fn force(rt: &mut Runtime, id: i32, who: u32) {
    let r = ObjRef::new(form_handle(gid(who)), "ObjectReference");
    on_alias(rt, id, "ForceRefTo", vec![Value::Object(r)]);
}

#[test]
fn whoever_fills_an_alias_gets_its_items() {
    let rt = started();
    assert_eq!(has(&rt, GUARD, KEY), 1);
    // Two rolls of three coins, one more from the alias it is forced into.
    assert_eq!(has(&rt, GUARD, COIN), 7);
    assert_eq!(has(&rt, GUARD, COINS), 0, "rolled");
    assert_eq!(has(&rt, CHEST, KEY), 2);
    assert_eq!(has(&rt, CHEST, HIDDEN), 1, "not playable, given too");
    assert!(!rt.item_info(form(HIDDEN)).expect("an item").playable);
    assert_eq!(has(&rt, MARKER, KEY), 0, "holds nothing");
}

#[test]
fn a_leveled_list_is_made_as_an_item_it_rolls() {
    let mut rt = started();
    let made = rt.alias_ref(gid(QUEST), 4).expect("made");
    assert!(rt.is_held(made));
    // In the chest: the three coins it stands for.
    assert_eq!(has(&rt, CHEST, COIN), 3);
    let player = rt.player();
    assert_eq!(rt.transfer(form(CHEST), player, form(COIN), 3), 3);
    assert_eq!(rt.drop_item(player, form(COIN), 1), Some(made));
    assert_eq!(rt.alias_ref(gid(QUEST), 5), None, "it rolled nothing");
}

#[test]
fn the_same_reference_is_given_once_while_it_stays() {
    let mut rt = started();
    let player = rt.player();
    assert_eq!(rt.transfer(form(GUARD), player, form(KEY), 1), 1);
    force(&mut rt, 0, GUARD);
    assert_eq!(has(&rt, GUARD, KEY), 0);
    // Another one in its place is given.
    force(&mut rt, 0, OTHER);
    assert_eq!(has(&rt, OTHER, KEY), 1);
    // Leaving and coming back is a new placement.
    on_alias(&mut rt, 0, "Clear", Vec::new());
    force(&mut rt, 0, OTHER);
    assert_eq!(has(&rt, OTHER, KEY), 2);
}

#[test]
fn a_load_gives_nothing_again_and_an_older_save_gives_what_is_missing() {
    let mut rt = started();
    let player = rt.player();
    assert_eq!(rt.transfer(form(GUARD), player, form(KEY), 1), 1);
    let mut snap = rt.snapshot();
    let mut copy = booted();
    copy.restore(&snap);
    assert_eq!(has(&copy, GUARD, KEY), 0, "taken stays taken");
    assert_eq!(has(&copy, CHEST, KEY), 2);
    // Over a running game too.
    copy.restore(&snap);
    assert_eq!(has(&copy, CHEST, KEY), 2);
    assert_eq!(copy.snapshot().aliases_gave, snap.aliases_gave);
    // From before this was kept: the port had given none of it.
    snap.aliases_gave.clear();
    snap.inventories.retain(|i| i.holder != form(GUARD));
    let mut old = booted();
    old.restore(&snap);
    assert_eq!(has(&old, GUARD, KEY), 1, "no key is missing");
    assert_eq!(has(&old, CHEST, KEY), 2, "what it has is not given twice");
    let again = old.snapshot();
    old.restore(&again);
    assert_eq!(has(&old, GUARD, KEY), 1);
}

#[test]
fn a_reset_keeps_what_the_alias_gave_and_a_refusal_gives_nothing() {
    let mut rt = started();
    let player = rt.player();
    assert!(!rt.start_quest(gid(REFUSED)));
    assert_eq!(has(&rt, OTHER, KEY), 0);
    assert_eq!(rt.transfer(form(CHEST), player, form(KEY), 1), 1);
    let chest = ObjRef::new(form_handle(gid(CHEST)), "ObjectReference");
    call(&mut rt, chest.clone(), "Reset", vec![Value::None]);
    assert_eq!(has(&rt, CHEST, KEY), 1, "the one still there");
    // What was rolled is remembered, not rolled again at another level.
    let coins = has(&rt, GUARD, COIN);
    rt.set_player_level(40);
    let guard = ObjRef::new(form_handle(gid(GUARD)), "ObjectReference");
    call(&mut rt, guard, "Reset", vec![Value::None]);
    assert_eq!(has(&rt, GUARD, COIN), coins);
    rt.add_item(form(CHEST), form(COIN), 9);
    call(&mut rt, chest, "Reset", vec![Value::None]);
    assert_eq!(has(&rt, CHEST, KEY), 1);
    // Only the quest's own reference stays, as one item (a stack picked up
    // is kept the same way).
    assert_eq!(has(&rt, CHEST, COIN), 1);
}

#[test]
fn a_reset_does_not_bring_back_one_of_a_form_both_held_and_given() {
    let mut rt = started();
    let player = rt.player();
    // The chest holds a reference of coins and is given one more.
    force(&mut rt, 1, CHEST);
    assert_eq!(has(&rt, CHEST, COIN), 4);
    assert_eq!(rt.transfer(form(CHEST), player, form(COIN), 3), 3);
    let chest = ObjRef::new(form_handle(gid(CHEST)), "ObjectReference");
    call(&mut rt, chest, "Reset", vec![Value::None]);
    assert_eq!(has(&rt, CHEST, COIN), 1, "the one still there");
}

#[test]
fn a_damaged_save_that_names_an_alias_twice_writes_its_gift_once() {
    let mut rt = started();
    let mut snap = rt.snapshot();
    let twice = snap.aliases.clone();
    snap.aliases.extend(twice);
    let mut copy = booted();
    copy.restore(&snap);
    let given: Vec<_> = copy.snapshot().aliases_gave;
    let mut names: Vec<_> = given.iter().map(|g| (g.quest, g.alias)).collect();
    names.dedup();
    assert_eq!(names.len(), given.len());
}

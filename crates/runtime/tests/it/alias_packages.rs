//! The packages quest aliases give their actors: the order between quests,
//! and how they come and go with the alias, the quest and a save.
use crate::common;

use std::sync::Arc;

use common::*;
use sky_conditions::Cond;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_runtime::{Runtime, form_handle};
use sky_world::World;

const BASE: u32 = 0x802;
const ACTOR: u32 = 0xA01;
const OTHER: u32 = 0xA02;
const LOW: u32 = 0xD00;
const HIGH: u32 = 0xD01;

/// An alias forced to `reference` with `packages`.
fn with_packages(id: u32, reference: u32, packages: &[u32]) -> Vec<u8> {
    let mut a = alias(id, "A", b"ALFR", reference);
    a.truncate(a.len() - sub(b"ALED", &[]).len());
    for p in packages {
        a.extend(sub(b"ALPC", &p.to_le_bytes()));
    }
    a.extend(sub(b"ALED", &[]));
    a
}

fn quest(id: u32, priority: u8, aliases: &[Vec<u8>]) -> Vec<u8> {
    let mut data = dnam(sky_records::quest::QUEST_START_GAME_ENABLED);
    data[2] = priority;
    let mut body = [sub(b"EDID", &zstr("Q")), sub(b"DNAM", &data)].concat();
    body.extend(aliases.concat());
    record(b"QUST", 0, id, &body)
}

const BLUE: u32 = 0xF01;
const RED: u32 = 0xF02;
const TRUCE: u32 = 0xF03;
const PEACE: u32 = 0xD02;
const WAR: u32 = 0xD03;
const FIGHT: u32 = 0xD04;
const CROWD: u32 = 0xF04;
const BRAWL: u32 = 0xF05;
const NPC: u32 = 0x803;
const ARCHER: u32 = 0xA03;

/// A faction regarding `other` with `reaction` (`XNAM`).
fn faction(id: u32, other: u32, reaction: u32) -> Vec<u8> {
    let xnam = [other.to_le_bytes(), [0; 4], reaction.to_le_bytes()].concat();
    record(b"FACT", 0, id, &sub(b"XNAM", &xnam))
}

/// An alias forced to `reference` in `factions`.
fn in_factions(id: u32, reference: u32, factions: &[u32]) -> Vec<u8> {
    let mut a = alias(id, "F", b"ALFR", reference);
    a.truncate(a.len() - sub(b"ALED", &[]).len());
    for f in factions {
        a.extend(sub(b"ALFC", &f.to_le_bytes()));
    }
    a.extend(sub(b"ALED", &[]));
    a
}

fn plugin() -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    f.extend(group(
        *b"STAT",
        0,
        &record(b"STAT", 0, BASE, &sub(b"EDID", &zstr("Thing"))),
    ));
    // A man of the red side who is in the truce by his own record.
    let in_record = [RED, TRUCE].map(|f| sub(b"SNAM", &[f.to_le_bytes(), [0; 4]].concat()));
    f.extend(group(
        *b"NPC_",
        0,
        &record(b"NPC_", 0, NPC, &in_record.concat()),
    ));
    let quests = [
        quest(LOW, 10, &[with_packages(0, ACTOR, &[0x901, 0x902])]),
        quest(HIGH, 90, &[with_packages(3, ACTOR, &[0x903])]),
    ];
    let sides = [
        in_factions(0, ACTOR, &[BLUE, CROWD]),
        in_factions(1, OTHER, &[RED, CROWD]),
    ];
    let truce = [
        in_factions(0, ACTOR, &[TRUCE]),
        in_factions(1, OTHER, &[TRUCE]),
    ];
    let brawl = [(0, ACTOR), (1, OTHER)].map(|(i, r)| in_factions(i, r, &[BRAWL]));
    let more = [
        quest(WAR, 0, &sides),
        quest(PEACE, 0, &truce),
        quest(FIGHT, 0, &brawl),
    ];
    let factions = [
        faction(BLUE, RED, 1),
        faction(RED, BLUE, 1),
        faction(TRUCE, TRUCE, 3),
        faction(CROWD, 0, 0),
        faction(BRAWL, BRAWL, 1),
    ];
    f.extend(group(*b"FACT", 0, &factions.concat()));
    f.extend(group(
        *b"QUST",
        0,
        &[quests.concat(), more.concat()].concat(),
    ));
    let refs = [ACTOR, OTHER]
        .map(|id| placed(b"REFR", id, 0x400, BASE, [0.0; 3], None, None))
        .concat();
    let refs = [
        refs,
        placed(b"ACHR", ARCHER, 0x400, NPC, [0.0; 3], None, None),
    ]
    .concat();
    let label = 0x900u32.to_le_bytes();
    let mut contents = record(b"CELL", 0, 0x900, &sub(b"EDID", &zstr("Cell")));
    contents.extend(group(label, 6, &group(label, 8, &refs)));
    let subblock = group(0i32.to_le_bytes(), 3, &contents);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    f
}

fn runtime(world: Arc<World<'static>>) -> Runtime {
    let mut src = MemorySource::default();
    for s in &library() {
        src.insert(s.name(), s.build());
    }
    Runtime::new(world, src, MemoryLog::default())
}

fn start() -> (Arc<World<'static>>, Runtime) {
    let world = world_of(vec![("Test.esm", plugin())]);
    let mut rt = runtime(world.clone());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    (world, rt)
}

fn list(rt: &Runtime, actor: u32) -> Vec<u32> {
    rt.alias_packages(gid(actor))
        .iter()
        .map(|p| p.package.local_id())
        .collect()
}

fn quest_ref(id: u32) -> ObjRef {
    ObjRef::new(form_handle(gid(id)), "Quest")
}

fn alias_call(rt: &mut Runtime, quest: u32, id: i32, name: &str, args: Vec<Value>) {
    let q = quest_ref(quest);
    let Value::Object(a) = call(rt, q, "GetAlias", vec![Value::Int(id)]) else {
        panic!("no alias");
    };
    call(rt, a, name, args);
}

fn form(id: u32) -> Value {
    Value::Object(ObjRef::new(form_handle(gid(id)), "ObjectReference"))
}

#[test]
fn the_higher_quest_priority_comes_first_in_alpc_order() {
    let (_, mut rt) = start();
    assert_eq!(list(&rt, ACTOR), [0x903, 0x901, 0x902]);
    assert!(list(&rt, OTHER).is_empty());
    assert!(rt.take_alias_package_changes().contains(&gid(ACTOR)));
    assert!(rt.take_alias_package_changes().is_empty());
}

#[test]
fn they_come_and_go_with_the_alias_and_the_quest() {
    let (_, mut rt) = start();
    rt.take_alias_package_changes();
    alias_call(&mut rt, HIGH, 3, "Clear", vec![]);
    assert_eq!(list(&rt, ACTOR), [0x901, 0x902]);
    assert_eq!(rt.take_alias_package_changes(), [gid(ACTOR)]);

    let other = form(OTHER);
    alias_call(&mut rt, LOW, 0, "ForceRefTo", vec![other]);
    assert!(list(&rt, ACTOR).is_empty());
    assert_eq!(list(&rt, OTHER), [0x901, 0x902]);
    assert_eq!(rt.take_alias_package_changes(), [gid(ACTOR), gid(OTHER)]);

    let low = quest_ref(LOW);
    call(&mut rt, low.clone(), "Stop", vec![]);
    assert!(list(&rt, OTHER).is_empty());
    assert!(rt.take_alias_package_changes().contains(&gid(OTHER)));
    call(&mut rt, low, "Start", vec![]);
    assert_eq!(list(&rt, ACTOR), [0x901, 0x902], "refilled on the start");
    assert!(rt.take_alias_package_changes().contains(&gid(ACTOR)));
}

#[test]
fn a_host_that_knows_nothing_asks_for_every_holder() {
    let (_, mut rt) = start();
    rt.take_alias_package_changes();
    let holders = rt.alias_holders();
    assert!(holders.contains(&gid(ACTOR)) && holders.is_sorted());
    let other = form(OTHER);
    alias_call(&mut rt, HIGH, 3, "ForceRefTo", vec![other]);
    assert!(rt.alias_holders().contains(&gid(OTHER)));
}

#[test]
fn a_save_keeps_them_and_tells_the_new_session() {
    let (world, mut rt) = start();
    let other = form(OTHER);
    alias_call(&mut rt, HIGH, 3, "ForceRefTo", vec![other]);
    let snap = rt.snapshot();
    let mut loaded = runtime(world);
    loaded.restore(&snap);
    assert_eq!(list(&loaded, ACTOR), [0x901, 0x902]);
    assert_eq!(list(&loaded, OTHER), [0x903]);
    let changed = loaded.take_alias_package_changes();
    assert!(changed.contains(&gid(ACTOR)) && changed.contains(&gid(OTHER)));
}

/// A load restores both, whatever else the save holds: the trip a script
/// gave the player and the host has not made yet, and the aliases.
#[test]
fn one_save_holds_a_pending_player_trip_and_the_alias_packages() {
    let (world, mut rt) = start();
    let other = form(OTHER);
    alias_call(&mut rt, HIGH, 3, "ForceRefTo", vec![other]);
    let me = ObjRef::new(form_handle(rt.player()), "ObjectReference");
    let mut to = vec![form(ACTOR)];
    to.extend([Value::Float(0.0), Value::Float(0.0), Value::Float(0.0)]);
    to.push(Value::Bool(true));
    call(&mut rt, me, "MoveTo", to);

    let snap = rt.snapshot();
    let mut loaded = runtime(world);
    loaded.restore(&snap);
    let trip = loaded.take_player_teleport().expect("a trip");
    assert_eq!(trip.destination, gid(0x900));
    assert_eq!(loaded.take_player_teleport(), None);
    assert_eq!(list(&loaded, ACTOR), [0x901, 0x902]);
    assert_eq!(list(&loaded, OTHER), [0x903]);
    let changed = loaded.take_alias_package_changes();
    assert!(changed.contains(&gid(ACTOR)) && changed.contains(&gid(OTHER)));
}

#[test]
fn package_conditions_see_the_quest_and_its_aliases() {
    let (_, rt) = start();
    // GetIsAliasRef (566) of alias 3.
    let bytes = ctda(0, 1.0, 566, 3, 0);
    let condition = sky_records::Condition::decode(&bytes[6..]).unwrap();
    let is_alias = Cond::resolve(&condition, |_| None);
    let run =
        |quest| rt.package_conditions_pass(quest, gid(ACTOR), std::slice::from_ref(&is_alias));
    assert!(run(Some(gid(HIGH))));
    assert!(!run(None));
}

/// Alias factions decide who fights whom, and a truce a quest's aliases
/// give stands over the sides while the quest runs. A shared faction that
/// says nothing of itself is no truce, and one that is its own enemy sets
/// its members on each other.
#[test]
fn alias_factions_count_and_their_truce_wins() {
    let (_, mut rt) = start();
    let (neutral, enemy, friend) = (0, 1, 3);
    let regard = |rt: &Runtime| rt.actor_reaction(gid(ACTOR), gid(OTHER));
    assert_eq!(regard(&rt), friend);
    call(&mut rt, quest_ref(FIGHT), "Stop", Vec::new());
    call(&mut rt, quest_ref(PEACE), "Stop", Vec::new());
    assert_eq!(regard(&rt), enemy);
    call(&mut rt, quest_ref(WAR), "Stop", Vec::new());
    assert_eq!(regard(&rt), neutral);
    call(&mut rt, quest_ref(FIGHT), "Start", Vec::new());
    assert_eq!(regard(&rt), enemy);
}

/// The opening's archers hold the truce faction themselves, its
/// prisoners get it from their aliases: the truce stands all the same.
#[test]
fn a_truce_an_alias_gives_holds_with_one_who_is_in_it_already() {
    let (_, mut rt) = start();
    let (enemy, friend) = (1, 3);
    let both = |rt: &Runtime| {
        (
            rt.actor_reaction(gid(ACTOR), gid(ARCHER)),
            rt.actor_reaction(gid(ARCHER), gid(ACTOR)),
        )
    };
    call(&mut rt, quest_ref(FIGHT), "Stop", Vec::new());
    assert_eq!(both(&rt), (friend, friend));
    // Without the alias's truce the sides are at it.
    call(&mut rt, quest_ref(PEACE), "Stop", Vec::new());
    assert_eq!(both(&rt), (enemy, enemy));
}

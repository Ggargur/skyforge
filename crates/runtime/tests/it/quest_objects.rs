//! What an alias with the flag Quest Object holds is the quest's while it
//! holds it (#514).

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_papyrus::testutil::Script;
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_runtime::{Runtime, form_handle};

use crate::common::*;

const ITEM: u32 = 0x810;
const CHEST_BASE: u32 = 0x811;
const GUARD_BASE: u32 = 0x812;
const CHEST: u32 = 0xA10;
const GUARD: u32 = 0xA11;
const OTHER_CHEST: u32 = 0xA12;
const QUEST: u32 = 0xD20;

/// `FNAM` Quest Object.
const OBJECT: u32 = 0x4;

/// Aliases: 0 the chest (a Quest Object, so it takes this quest's), 1 an
/// item made in the guard (a Quest Object), 2 the guard.
fn booted() -> Runtime {
    let made = [
        sub(b"ALST", &u32s(1)),
        sub(b"ALID", &zstr("Claw")),
        sub(b"FNAM", &u32s(OBJECT)),
        sub(b"ALCO", &u32s(ITEM)),
        sub(b"ALCA", &u32s(0x8000_0002)),
        sub(b"ALED", &[]),
    ]
    .concat();
    let quest = [
        sub(b"EDID", &zstr("Claws")),
        sub(b"DNAM", &dnam(0)),
        alias_with(0, "Chest", OBJECT, b"ALFR", CHEST),
        alias(2, "Guard", b"ALFR", GUARD),
        made,
    ]
    .concat();
    let named = |sig: &[u8; 4], id| record(sig, 0, id, &sub(b"EDID", &zstr("X")));
    let mut file = tes4(1, 0, &[], None);
    let mut weight = u32s(10);
    weight.extend_from_slice(&5f32.to_le_bytes());
    file.extend(group(
        *b"MISC",
        0,
        &record(
            b"MISC",
            0,
            ITEM,
            &[sub(b"EDID", &zstr("Claw")), sub(b"DATA", &weight)].concat(),
        ),
    ));
    file.extend(group(*b"CONT", 0, &named(b"CONT", CHEST_BASE)));
    file.extend(group(*b"NPC_", 0, &named(b"NPC_", GUARD_BASE)));
    let at = |sig: &[u8; 4], id, base, x| placed(sig, id, 0x400, base, [x, 0.0, 0.0], None, None);
    let refs = [
        at(b"REFR", CHEST, CHEST_BASE, 10.0),
        at(b"ACHR", GUARD, GUARD_BASE, 20.0),
        at(b"REFR", OTHER_CHEST, CHEST_BASE, 30.0),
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
    file.extend(group(*b"QUST", 0, &record(b"QUST", 0, QUEST, &quest)));
    let mut src = MemorySource::default();
    for s in library().iter().chain([&Script::new("Unused")]) {
        src.insert(s.name(), s.build());
    }
    let world = world_of(vec![("Test.esm", file)]);
    let mut rt = Runtime::new(world, src, MemoryLog::default());
    assert!(rt.start_quest(gid(QUEST)));
    rt.run_ops(100_000);
    rt
}

fn actor(r: u32) -> ObjRef {
    ObjRef::new(form_handle(gid(r)), "Actor")
}

#[test]
fn a_quest_object_is_not_the_players_to_part_with() {
    let mut rt = booted();
    let (item, player) = (gid(ITEM), rt.player());
    let claw = rt.alias_ref(gid(QUEST), 1).expect("made");
    // Its holder has it as one, and loses it to the player's hand in his
    // pocket as anything else.
    assert_eq!(rt.inventory(gid(GUARD)).quest.get(&item), Some(&1));
    assert_eq!(rt.transfer(gid(GUARD), player, item, 1), 1);
    assert_eq!(rt.inventory(player).quest.get(&item), Some(&1));
    assert_eq!(rt.player_may_part(item, 1, None), 0, "nor dropped");
    assert_eq!(rt.player_may_part(item, 1, Some(gid(OTHER_CHEST))), 0);
    assert_eq!(rt.player_may_part(item, 1, Some(gid(GUARD))), 0, "given");
    assert_eq!(rt.player_may_part(item, 1, Some(gid(CHEST))), 1, "its own");
    // Plain ones beside it go, and it stays.
    rt.add_item(player, item, 2);
    assert_eq!(rt.player_may_part(item, 9, None), 2);
    for _ in 0..2 {
        assert_ne!(rt.drop_item(player, item, 1), Some(claw), "a plain one");
    }
    assert!(rt.is_held(claw));
    assert_eq!(rt.player_may_part(item, 9, None), 0);
    // A save keeps it: the aliases say it again.
    let mut copy = booted();
    copy.restore(&rt.snapshot());
    assert_eq!(copy.inventory(player).quest.get(&item), Some(&1));
    // The quest over, it is anyone's.
    let quest = ObjRef::new(form_handle(gid(QUEST)), "Quest");
    let before = rt.inventory_revision();
    call(&mut rt, quest, "Stop", vec![]);
    assert_ne!(rt.inventory_revision(), before, "it weighs again");
    assert!(rt.inventory(player).quest.is_empty());
    assert_eq!(rt.player_may_part(item, 1, None), 1);
}

#[test]
fn it_weighs_nothing_and_remove_all_items_leaves_it() {
    let mut rt = booted();
    let (item, player) = (gid(ITEM), rt.player());
    rt.transfer(gid(GUARD), player, item, 1);
    // 100 of them weigh 500; the quest's own weighs nothing: 60 weigh
    // 300, what the player may carry.
    rt.add_item(player, item, 60);
    assert!(!rt.is_over_encumbered(player));
    rt.add_item(player, item, 1);
    assert!(rt.is_over_encumbered(player));
    let chest = Value::Object(ObjRef::new(
        form_handle(gid(OTHER_CHEST)),
        "ObjectReference",
    ));
    call(&mut rt, actor(0x14), "RemoveAllItems", vec![chest.clone()]);
    assert_eq!(rt.item_count(player, item), 1, "the quest's stays");
    assert_eq!(rt.item_count(gid(OTHER_CHEST), item), 61);
    let all = vec![chest, false.into(), true.into()];
    call(&mut rt, actor(0x14), "RemoveAllItems", all);
    assert_eq!(rt.item_count(player, item), 0);
    assert!(rt.inventory(gid(OTHER_CHEST)).quest.contains_key(&item));
}

#[test]
fn one_destroyed_by_its_base_does_not_make_the_next_the_quests() {
    let mut rt = booted();
    let (item, player) = (gid(ITEM), rt.player());
    let claw = rt.alias_ref(gid(QUEST), 1).expect("made");
    rt.transfer(gid(GUARD), player, item, 1);
    let base = Value::Object(ObjRef::new(form_handle(item), "MiscObject"));
    call(&mut rt, actor(0x14), "RemoveItem", vec![base]);
    assert!(!rt.is_held(claw), "gone with it");
    assert!(rt.is_disabled(claw));
    rt.add_item(player, item, 1);
    assert!(rt.inventory(player).quest.is_empty());
    assert_eq!(rt.player_may_part(item, 1, None), 1);
}

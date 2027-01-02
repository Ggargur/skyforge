use std::collections::HashMap;

use super::*;
use crate::item_fixture::*;

fn world() -> std::sync::Arc<World<'static>> {
    items_world().expect("items world")
}

#[test]
fn a_book_tells_its_text_and_what_reading_it_teaches() {
    let w = world();
    let book = w.book_info(iid(BOOK)).expect("book");
    assert_eq!(book.teaches, BookLesson::Nothing);
    assert_eq!(
        book.text,
        Some(sky_records::LString::Inline(
            "<p>Page one.</p>[pagebreak]<p>Page two.</p>".into()
        ))
    );
    assert_eq!(book.plugin, 0);
    assert!(!book.cant_be_taken);
    let skill = w.book_info(iid(SKILL_BOOK)).expect("skill book");
    assert_eq!(skill.teaches, BookLesson::Skill(20));
    let tome = w.book_info(iid(TOME)).expect("tome");
    assert_eq!(tome.teaches, BookLesson::Spell(iid(FLAMES)));
    assert_eq!(w.book_info(iid(SWORD)), None, "no book");
}

#[test]
fn each_kind_of_item_is_told_with_its_numbers() {
    let w = world();
    let info = |id| w.item_info(iid(id));
    let sword = info(SWORD).expect("sword");
    assert_eq!(sword.kind, ItemType::Weapon);
    assert_eq!((sword.value, sword.weight), (25, 9.0));
    assert_eq!(sword.damage, Some(7.0));
    assert!(sword.playable);
    assert_eq!(sword.edid, "IronSword");
    let cuirass = info(CUIRASS).expect("cuirass");
    assert_eq!(cuirass.kind, ItemType::Armor);
    assert_eq!(cuirass.armor, Some(25.0));
    assert_eq!((cuirass.value, cuirass.weight), (125, 30.0));
    for (id, kind) in [
        (POTION, ItemType::Potion),
        (POISON, ItemType::Poison),
        (APPLE, ItemType::Food),
        (BOOK, ItemType::Book),
        (KEY, ItemType::Key),
        (TORCH, ItemType::Light),
        (COIN, ItemType::Misc),
        (ARROW, ItemType::Ammo),
        (GEM, ItemType::SoulGem),
    ] {
        assert_eq!(info(id).map(|i| i.kind), Some(kind), "{id:X}");
    }
    assert_eq!(info(ARROW).and_then(|a| a.damage), Some(8.0));
    assert!(!info(CLAW).expect("claw").playable, "creature weapons");
    assert_eq!(info(LANTERN), None, "a light that is not carried");
    assert_eq!(info(CHEST), None, "a container is no item");
    assert_eq!(info(LVL_GEAR), None, "a leveled list is no item");
}

#[test]
fn a_container_lists_what_it_starts_with() {
    let w = world();
    let c = w.container_info(iid(CHEST)).expect("chest");
    assert!(c.respawns);
    assert_eq!(
        c.items,
        vec![
            (iid(COIN), 10),
            (iid(LVL_ALL), 1),
            (iid(LVL_COINS), 3),
            (iid(LVL_NOTHING), 1)
        ]
    );
    assert_eq!(w.container_info(iid(SWORD)), None);
}

#[test]
fn a_chest_rolls_its_lists_the_same_for_the_same_seed() {
    let w = world();
    let c = w.container_info(iid(CHEST)).unwrap();
    let lists = |id| w.leveled_items(id);
    let roll = |seed| resolve_items(&lists, &c.items, 1, seed);
    let items: HashMap<_, _> = roll(7).into_iter().collect();
    // Ten coins, five more for each of the three rolls of LVL_COINS.
    assert_eq!(items.get(&iid(COIN)), Some(&25));
    // Use all: the potions and one piece of gear, not the level 5 book.
    assert_eq!(items.get(&iid(POTION)), Some(&2));
    assert_eq!(items.get(&iid(BOOK)), None);
    let gear = items.get(&iid(SWORD)).copied().unwrap_or(0)
        + items.get(&iid(CUIRASS)).copied().unwrap_or(0);
    assert_eq!(gear, 1, "{items:?}");
    assert_eq!(roll(7), roll(7), "the same seed, the same items");
    // Some seed gives the other piece of gear.
    let other = (0..64).any(|s| {
        let a: HashMap<_, _> = roll(s).into_iter().collect();
        a.contains_key(&iid(SWORD)) != items.contains_key(&iid(SWORD))
    });
    assert!(other, "both pieces of gear come up");
    // At level 5 the book is in.
    let high: HashMap<_, _> = resolve_items(&lists, &c.items, 5, 7).into_iter().collect();
    assert_eq!(high.get(&iid(BOOK)), Some(&1));
}

#[test]
fn rolls_are_bounded_and_skip_nothing_counts() {
    let lists = |id: GlobalFormId| {
        (id == iid(1)).then(|| LeveledItems {
            flags: LVL_EACH_ITEM,
            chance_none: 0,
            entries: vec![(1, iid(1), 1), (1, iid(2), 1)],
            ..Default::default()
        })
    };
    let items = resolve_items(&lists, &[(iid(1), 1000), (iid(3), 0), (iid(4), -2)], 1, 1);
    let total: u32 = items.iter().map(|i| i.1).sum();
    assert!(total <= MAX_ROLLED, "{total}");
    assert!(items.iter().all(|i| i.0 == iid(2)), "{items:?}");
}

#[test]
fn an_npc_carries_its_outfit_and_inventory_rolled() {
    let w = world();
    let items: HashMap<_, _> = w.npc_items(iid(NPC), iid(ROOM_NPC)).into_iter().collect();
    assert_eq!(items.get(&iid(CUIRASS)), Some(&1), "the outfit");
    assert_eq!(items.get(&iid(SWORD)), Some(&1));
    assert_eq!(items.get(&iid(COIN)), Some(&10), "two rolls of five");
    assert!(w.npc_items(iid(SWORD), iid(ROOM_NPC)).is_empty());
}

/// Resolves `entries` over `lists`, counting the lists looked up; it must
/// end fast whatever the lists hold.
fn bounded(
    lists: impl Fn(GlobalFormId) -> Option<LeveledItems>,
    entries: &[(GlobalFormId, i32)],
) -> (Vec<(GlobalFormId, u32)>, u32) {
    let calls = std::cell::Cell::new(0u32);
    let t = cpu_time::ThreadTime::now();
    let items = resolve_items(
        &|id| {
            calls.set(calls.get() + 1);
            lists(id)
        },
        entries,
        1,
        9,
    );
    assert!(
        t.elapsed() < std::time::Duration::from_secs(1),
        "{:?}",
        t.elapsed()
    );
    assert!(calls.get() <= MAX_VISITS, "{} lookups", calls.get());
    (items, calls.get())
}

#[test]
fn a_list_that_holds_itself_gives_only_its_items() {
    // Use all: four entries that are the list, and a sword.
    let lists = |id: GlobalFormId| {
        (id == iid(1)).then(|| LeveledItems {
            flags: LVL_USE_ALL,
            chance_none: 0,
            entries: vec![
                (1, iid(1), 1),
                (1, iid(1), 1),
                (1, iid(1), 1),
                (1, iid(1), 1),
                (1, iid(SWORD), 1),
            ],
            ..Default::default()
        })
    };
    let (items, calls) = bounded(lists, &[(iid(1), 1)]);
    assert_eq!(items, vec![(iid(SWORD), 1)]);
    assert!(calls <= 2, "{calls}");
}

#[test]
fn two_lists_that_hold_each_other_end() {
    for flags in [LVL_USE_ALL, LVL_EACH_ITEM, 0] {
        let lists = move |id: GlobalFormId| {
            let other = match id.0 & 0xFFFF {
                1 => iid(2),
                2 => iid(1),
                _ => return None,
            };
            Some(LeveledItems {
                flags,
                chance_none: 0,
                entries: vec![(1, other, 50), (1, other, 50), (1, iid(COIN), 3)],
                ..Default::default()
            })
        };
        let (items, _) = bounded(lists, &[(iid(1), 100)]);
        assert!(items.iter().all(|i| i.0 == iid(COIN)), "{items:?}");
        let total: u32 = items.iter().map(|i| i.1).sum();
        assert!(total <= MAX_ROLLED, "{total}");
    }
}

#[test]
fn a_deep_fan_out_of_lists_is_cut_short() {
    // Every list holds eight others one level down, sixteen levels deep:
    // 8^16 lists if followed to the end.
    let lists = |id: GlobalFormId| {
        let depth = id.0 >> 40;
        (depth < 20).then(|| LeveledItems {
            flags: LVL_USE_ALL,
            chance_none: 0,
            entries: (0..8)
                .map(|i| {
                    (
                        1,
                        GlobalFormId(((depth + 1) << 40) | ((id.0 & 0xFF_FFFF) * 8 + i)),
                        2,
                    )
                })
                .collect(),
            ..Default::default()
        })
    };
    let (items, calls) = bounded(lists, &[(GlobalFormId(7), 1)]);
    assert!(calls <= MAX_VISITS);
    let total: u32 = items.iter().map(|i| i.1).sum();
    assert!(total <= MAX_ROLLED, "{total}");
}

#[test]
fn a_list_named_twice_rolls_twice() {
    // Pick one of many swords: the same list twice in a container (or
    // under a use-all list) rolls each time on its own.
    let lists = |id: GlobalFormId| {
        (id == iid(1)).then(|| LeveledItems {
            flags: 0,
            chance_none: 0,
            entries: (0..64).map(|i| (1, iid(0x100 + i), 1)).collect(),
            ..Default::default()
        })
    };
    let differs = (0..8u64).any(|seed| {
        let items = resolve_items(&lists, &[(iid(1), 1), (iid(1), 1)], 1, seed);
        items.len() == 2
    });
    assert!(differs, "two entries of one list always rolled the same");
    // The same seed still rolls the same.
    let once = resolve_items(&lists, &[(iid(1), 1), (iid(1), 1)], 1, 3);
    assert_eq!(
        once,
        resolve_items(&lists, &[(iid(1), 1), (iid(1), 1)], 1, 3)
    );
}

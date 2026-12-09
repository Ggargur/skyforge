use std::collections::HashMap;

use super::*;
use crate::item_fixture::*;

fn world() -> std::sync::Arc<World<'static>> {
    items_world().expect("items world")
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

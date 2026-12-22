//! Inventories and the player's death, over the synthetic plugins in
//! `common`.
use crate::common;

use common::social::*;
use common::*;

use sky_runtime::actor_values::{Hit, HitOutcome};
use sky_runtime::inventory::{Inventory, MAX_COUNT, MAX_STACKS};
use sky_runtime::{InventorySnapshot, Runtime};

fn booted() -> Runtime {
    let (mut rt, _) = common::social::runtime();
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    rt
}

// Any forms do as items: the runtime does not look at what they are.
const SWORD: u32 = SPELL;
const SHIELD: u32 = OTHER_SPELL;

#[test]
fn items_are_counted_and_only_carried_ones_are_equipped() {
    let mut rt = booted();
    let player = rt.player();
    let rev = rt.inventory_revision();
    assert_eq!(rt.item_count(player, gid(SWORD)), 0);
    assert!(!rt.set_equipped(player, gid(SWORD), true), "has none");
    assert_eq!(rt.inventory_revision(), rev, "nothing changed");
    assert_eq!(rt.add_item(player, gid(SWORD), 2), 2);
    assert_eq!(rt.add_item(player, gid(SHIELD), 1), 1);
    assert_eq!(rt.add_item(player, gid(SHIELD), 0), 0);
    assert!(rt.inventory_revision() > rev);
    assert!(rt.set_equipped(player, gid(SWORD), true));
    assert!(rt.set_equipped(player, gid(SHIELD), true));
    let inv = rt.inventory(player);
    assert_eq!(inv.items.get(&gid(SWORD)), Some(&2));
    assert!(inv.equipped.contains(&gid(SWORD)) && inv.equipped.contains(&gid(SHIELD)));
    // One of two sold: still equipped. The last one gone: not equipped.
    assert_eq!(rt.remove_item(player, gid(SWORD), 1), 1);
    assert!(rt.inventory(player).equipped.contains(&gid(SWORD)));
    assert_eq!(rt.remove_item(player, gid(SWORD), 5), 1, "only one left");
    let inv = rt.inventory(player);
    assert!(!inv.items.contains_key(&gid(SWORD)));
    assert!(!inv.equipped.contains(&gid(SWORD)));
    assert!(rt.set_equipped(player, gid(SHIELD), false));
    assert!(rt.inventory(player).equipped.is_empty());
    // Another holder's items are its own.
    assert_eq!(rt.add_item(gid(GUARD), gid(SWORD), 3), 3);
    assert_eq!(rt.item_count(gid(GUARD), gid(SWORD)), 3);
    assert_eq!(rt.item_count(player, gid(SWORD)), 0);
    assert_eq!(rt.remove_item(gid(GUARD), gid(SWORD), 3), 3);
    assert_eq!(rt.inventory(gid(GUARD)), Inventory::default());
}

#[test]
fn counts_and_stacks_are_bounded() {
    let mut rt = booted();
    let player = rt.player();
    assert_eq!(rt.add_item(player, gid(SWORD), u32::MAX), MAX_COUNT);
    assert_eq!(rt.add_item(player, gid(SWORD), 5), 0, "full");
    assert_eq!(rt.item_count(player, gid(SWORD)), MAX_COUNT);
    for i in 0..MAX_STACKS as u32 + 10 {
        rt.add_item(gid(GUARD), gid(0x10_0000 + i), 1);
    }
    assert_eq!(rt.inventory(gid(GUARD)).items.len(), MAX_STACKS);
}

#[test]
fn inventories_survive_a_snapshot_and_a_hostile_one_is_put_right() {
    let mut rt = booted();
    let player = rt.player();
    rt.add_item(player, gid(SWORD), 2);
    rt.add_item(player, gid(SHIELD), 1);
    rt.set_equipped(player, gid(SHIELD), true);
    rt.add_item(gid(GUARD), gid(SWORD), 4);
    let snap = rt.snapshot();
    assert_eq!(snap.inventories.len(), 2);
    let (mut copy, _) = runtime_over(common::social::world());
    let rev = copy.inventory_revision();
    copy.restore(&snap);
    assert_ne!(copy.inventory_revision(), rev, "a load is a change");
    assert_eq!(copy.inventory(player), rt.inventory(player));
    assert_eq!(copy.inventory(gid(GUARD)), rt.inventory(gid(GUARD)));
    assert_eq!(copy.snapshot().inventories, snap.inventories);

    // Zero counts, huge counts, repeats and equipped items it does not
    // carry: none of them reach the game.
    let mut bad = snap.clone();
    bad.inventories = vec![
        InventorySnapshot {
            holder: player,
            items: vec![
                (gid(SWORD), 0),
                (gid(SHIELD), u32::MAX),
                (gid(SHIELD), u32::MAX),
            ],
            equipped: vec![gid(SWORD), gid(SHIELD), gid(SHIELD), gid(PERK)],
            // More stolen than carried, and of what is not carried.
            stolen: vec![(gid(SHIELD), u32::MAX), (gid(PERK), 1)],
            hands: [None; 2],
        },
        InventorySnapshot {
            holder: gid(GUARD),
            items: vec![(gid(SWORD), 0)],
            equipped: vec![gid(SWORD)],
            stolen: Vec::new(),
            hands: [None; 2],
        },
    ];
    let (mut copy, _) = runtime_over(common::social::world());
    copy.restore(&bad);
    let inv = copy.inventory(player);
    assert_eq!(inv.items.len(), 1);
    assert_eq!(inv.items.get(&gid(SHIELD)), Some(&MAX_COUNT));
    assert_eq!(inv.stolen_count(gid(SHIELD)), MAX_COUNT);
    assert_eq!(inv.stolen.len(), 1);
    assert_eq!(inv.equipped.into_iter().collect::<Vec<_>>(), [gid(SHIELD)]);
    assert_eq!(
        copy.snapshot().inventories.len(),
        1,
        "empty ones are dropped"
    );
}

#[test]
fn the_player_dies_at_zero_health_and_a_snapshot_keeps_it_dead() {
    let mut rt = booted();
    let player = rt.player();
    let hit = |damage| Hit {
        target: player,
        attacker: Some(gid(GUARD)),
        source: None,
        damage,
        power: false,
        blocked: false,
    };
    assert_eq!(rt.hit(hit(40.0)), HitOutcome::Damaged(60.0));
    assert!(!rt.is_dead(player));
    assert_eq!(rt.hit(hit(500.0)), HitOutcome::Killed);
    assert!(rt.is_dead(player));
    assert!(!rt.is_bleeding_out(player));
    assert_eq!(rt.actor_value(player, "Health"), Some(0.0));
    assert_eq!(rt.hit(hit(1.0)), HitOutcome::Ignored, "dead already");
    // The dead do not regenerate.
    rt.regenerate(60.0);
    assert_eq!(rt.actor_value(player, "Health"), Some(0.0));
    let snap = rt.snapshot();
    let (mut copy, _) = runtime_over(common::social::world());
    copy.restore(&snap);
    assert!(copy.is_dead(player));
}

/// The hands (#103): what each holds is equipped; one form in both needs
/// two of it; losing it or taking it off empties the hand; a snapshot
/// keeps the hands, and a hostile one is put right.
#[test]
fn each_hand_holds_a_carried_item_and_a_snapshot_keeps_them() {
    use sky_runtime::inventory::{HAND_LEFT, HAND_RIGHT};
    let mut rt = booted();
    let player = rt.player();
    assert!(
        !rt.set_hand(player, HAND_LEFT, Some(gid(SWORD))),
        "has none"
    );
    rt.add_item(player, gid(SWORD), 1);
    rt.add_item(player, gid(SHIELD), 1);
    assert!(rt.set_hand(player, HAND_RIGHT, Some(gid(SWORD))));
    let inv = rt.inventory(player);
    assert_eq!(inv.hands, [None, Some(gid(SWORD))]);
    assert!(inv.equipped.contains(&gid(SWORD)));
    // One sword cannot be in both hands.
    assert!(!rt.set_hand(player, HAND_LEFT, Some(gid(SWORD))));
    rt.add_item(player, gid(SWORD), 1);
    assert!(rt.set_hand(player, HAND_LEFT, Some(gid(SWORD))));
    assert_eq!(rt.inventory(player).hands, [Some(gid(SWORD)); 2]);
    // One of the two gone: the left hand lets go.
    assert_eq!(rt.remove_item(player, gid(SWORD), 1), 1);
    let inv = rt.inventory(player);
    assert_eq!(inv.hands, [None, Some(gid(SWORD))]);
    assert!(inv.equipped.contains(&gid(SWORD)));
    // Taken off: the hand empties.
    assert!(rt.set_hand(player, HAND_LEFT, Some(gid(SHIELD))));
    assert!(rt.set_equipped(player, gid(SWORD), false));
    assert_eq!(rt.inventory(player).hands, [Some(gid(SHIELD)), None]);
    // Emptying a hand takes off what was in it.
    assert!(rt.set_hand(player, HAND_LEFT, None));
    let inv = rt.inventory(player);
    assert_eq!(inv.hands, [None, None]);
    assert!(!inv.equipped.contains(&gid(SHIELD)));
    // Kept by a snapshot.
    rt.add_item(player, gid(SWORD), 1);
    rt.set_hand(player, HAND_RIGHT, Some(gid(SWORD)));
    rt.set_hand(player, HAND_LEFT, Some(gid(SWORD)));
    let snap = rt.snapshot();
    let (mut copy, _) = runtime_over(common::social::world());
    copy.restore(&snap);
    assert_eq!(copy.inventory(player).hands, [Some(gid(SWORD)); 2]);
    // A hostile one: a hand holding what is not carried (or not
    // equipped), or one sword in both.
    let mut bad = snap.clone();
    for i in &mut bad.inventories {
        if i.holder == player {
            i.items.retain(|x| x.0 != gid(SWORD));
            i.items.push((gid(SWORD), 1));
            i.hands = [Some(gid(SWORD)), Some(gid(PERK))];
        }
    }
    copy.restore(&bad);
    assert_eq!(copy.inventory(player).hands, [Some(gid(SWORD)), None]);
    for i in &mut bad.inventories {
        if i.holder == player {
            i.hands = [Some(gid(SWORD)), Some(gid(SWORD))];
        }
    }
    copy.restore(&bad);
    assert_eq!(copy.inventory(player).hands, [None, Some(gid(SWORD))]);
}

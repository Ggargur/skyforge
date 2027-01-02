//! Items in the world: containers filled from their records, pickups,
//! theft, drops, the item natives and the inventory events, over
//! `sky_world::item_fixture`.
use crate::common;

use std::sync::Arc;

use common::{P, game_scripts, library, vmad};
use sky_esp::testutil::{group, sub, tes4};
use sky_loadorder::GlobalFormId;
use sky_papyrus::testutil::{Func, Script};
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_runtime::{Message, Runtime, form_handle};
use sky_world::World;
use sky_world::item_fixture::*;
use sky_world::perk_fixture as px;

fn chest_script() -> Script {
    let handler = |what: &str| {
        Func::new("None")
            .params(&[
                ("f", "Form"),
                ("n", "Int"),
                ("r", "ObjectReference"),
                ("o", "ObjectReference"),
            ])
            .locals(&[("::NoneVar", "None"), ("s", "String")])
            .code(&format!(
                "Cast s n\nStrCat s \"{what} \" s\nCallStatic Debug Trace ::NoneVar s 0"
            ))
    };
    Script::new("ChestScript")
        .extends("ObjectReference")
        .func("", "OnItemAdded", handler("added"))
        .func("", "OnItemRemoved", handler("removed"))
}

fn world() -> Arc<World<'static>> {
    let script = sub(b"VMAD", &vmad(&[("ChestScript", Vec::<(&str, P)>::new())]));
    common::world_of(vec![("Items.esm", items_plugin_with(&[script]))])
}

fn runtime_over(world: Arc<World<'static>>) -> (Runtime, MemoryLog) {
    let mut src = MemorySource::default();
    for s in library()
        .iter()
        .chain(game_scripts().iter())
        .chain([chest_script()].iter())
    {
        src.insert(s.name(), s.build());
    }
    let log = MemoryLog::default();
    let mut rt = Runtime::new(world, src, log.clone());
    rt.start_new_game().expect("startup");
    rt.reference_loaded(iid(ROOM_CHEST));
    rt.run_ops(1_000_000);
    rt.take_messages();
    (rt, log)
}

fn booted() -> (Runtime, MemoryLog) {
    runtime_over(world())
}

fn traces(rt: &mut Runtime) -> Vec<String> {
    rt.take_messages()
        .into_iter()
        .filter_map(|m| match m {
            Message::Trace { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

fn obj(id: GlobalFormId, class: &str) -> ObjRef {
    ObjRef::new(form_handle(id), class)
}

fn val(id: GlobalFormId, class: &str) -> Value {
    Value::Object(obj(id, class))
}

fn call(rt: &mut Runtime, this: ObjRef, name: &str, args: Vec<Value>) -> Value {
    common::call(rt, this, name, args)
}

#[test]
fn a_chest_is_filled_once_from_its_record_and_the_same_after_a_load() {
    let (mut rt, _) = booted();
    rt.set_item_seed(42);
    let chest = iid(ROOM_CHEST);
    assert!(!rt.is_filled(chest));
    assert!(rt.inventory(chest).items.is_empty(), "not filled yet");
    let peeked = rt.peek_inventory(chest);
    assert!(!rt.is_filled(chest), "a look moves nothing in");
    rt.fill_inventory(chest);
    assert!(rt.is_filled(chest));
    let inv = rt.inventory(chest);
    assert_eq!(peeked, inv, "a look sees what the fill puts in");
    assert_eq!(rt.peek_inventory(chest), inv, "and adds nothing after it");
    assert_eq!(inv.items.get(&iid(COIN)), Some(&25));
    assert_eq!(inv.items.get(&iid(POTION)), Some(&2));
    // Taken out, it does not fill again.
    let coins = rt.remove_item(chest, iid(COIN), 25);
    assert_eq!(coins, 25);
    rt.fill_inventory(chest);
    assert_eq!(rt.item_count(chest, iid(COIN)), 0);

    // A load keeps what is in it and that it was filled; the same seed
    // rolls the same items in another chest.
    let snap = rt.snapshot();
    assert_eq!(snap.items.seed, 42);
    assert_eq!(snap.items.filled, vec![chest]);
    let (mut copy, _) = runtime_over(world());
    copy.restore(&snap);
    copy.fill_inventory(chest);
    assert_eq!(copy.item_count(chest, iid(COIN)), 0);
    assert_eq!(copy.inventory(chest), rt.inventory(chest));
    assert_eq!(copy.snapshot().items, snap.items);
}

#[test]
fn a_dead_actor_carries_its_outfit_and_inventory() {
    let (mut rt, _) = booted();
    let npc = iid(ROOM_NPC);
    rt.fill_inventory(npc);
    let inv = rt.inventory(npc);
    assert_eq!(inv.items.get(&iid(CUIRASS)), Some(&1));
    assert_eq!(inv.items.get(&iid(SWORD)), Some(&1));
    assert_eq!(inv.items.get(&iid(COIN)), Some(&10));
    // The player is never filled from a record.
    let player = rt.player();
    rt.fill_inventory(player);
    assert!(!rt.is_filled(player));
}

#[test]
fn picking_up_hides_the_reference_and_an_owned_item_is_stolen() {
    let (mut rt, _) = booted();
    let player = rt.player();
    let potion = iid(ROOM_POTION);
    let p = rt.pick_up(potion, player).expect("picked up");
    assert_eq!(
        (p.form, p.count, p.stolen, p.owner),
        (iid(POTION), 1, 0, None)
    );
    assert!(rt.is_disabled(potion) && rt.is_held(potion));
    assert_eq!(rt.pick_up(potion, player), None, "held already");

    let sword = rt.pick_up(iid(ROOM_SWORD), player).expect("sword");
    assert_eq!(sword.owner, Some(iid(NPC)), "the NPC owns it");
    assert_eq!(
        rt.query_stat("Items Stolen"),
        1,
        "the sword, not the potion"
    );
    assert_eq!(sword.stolen, 1);
    assert_eq!(rt.inventory(player).stolen_count(iid(SWORD)), 1);

    let arrows = rt.pick_up(iid(ROOM_ARROWS), player).expect("arrows");
    assert_eq!(arrows.count, 12, "XCNT");
    assert_eq!(rt.pick_up(iid(ROOM_CHEST), player), None, "no item");
    let changed = rt.take_changed_references();
    assert!(changed.contains(&potion) && changed.contains(&iid(ROOM_ARROWS)));
}

#[test]
fn drops_put_the_reference_back_or_make_a_stack() {
    let (mut rt, _) = booted();
    let player = rt.player();
    let potion = iid(ROOM_POTION);
    rt.pick_up(potion, player);
    rt.set_player_placement([500.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    // The one potion it picked up goes back as the same reference.
    assert_eq!(rt.drop_item(player, iid(POTION), 1), Some(potion));
    assert!(!rt.is_disabled(potion) && !rt.is_held(potion));
    assert_eq!(
        rt.placement(potion).map(|p| p.position),
        Some([500.0, 0.0, 0.0])
    );

    // Arrows dropped: a new reference for the stack.
    rt.pick_up(iid(ROOM_ARROWS), player);
    rt.pick_up(iid(ROOM_SWORD), player);
    let stack = rt.drop_item(player, iid(ARROW), 5).expect("dropped");
    assert_ne!(stack, iid(ROOM_ARROWS));
    assert_eq!(rt.stack_size(stack), 5);
    assert_eq!(rt.item_count(player, iid(ARROW)), 7);
    let back = rt.pick_up(stack, player).expect("again");
    assert_eq!(back.count, 5);
    assert_eq!(rt.item_count(player, iid(ARROW)), 12);
    let sword = rt.drop_item(player, iid(SWORD), 1).expect("sword");
    assert_eq!(sword, iid(ROOM_SWORD));
    let again = rt.pick_up(sword, player).expect("sword again");
    assert_eq!(again.stolen, 1, "still the NPC's");
    assert_eq!(rt.drop_item(player, iid(BOOK), 1), None, "has none");

    // A load keeps the held references and the stacks.
    let snap = rt.snapshot();
    let (mut copy, _) = runtime_over(world());
    copy.restore(&snap);
    assert!(copy.is_held(iid(ROOM_ARROWS)) && copy.is_disabled(iid(ROOM_ARROWS)));
    assert_eq!(copy.inventory(player), rt.inventory(player));
    assert_eq!(copy.snapshot().items, snap.items);
}

#[test]
fn a_dropped_stack_of_stolen_items_stays_stolen() {
    let (mut rt, _) = booted();
    let player = rt.player();
    let chest = iid(ROOM_CHEST);
    rt.fill_inventory(chest);
    assert_eq!(rt.transfer_stolen(chest, player, iid(COIN), 10), 10);
    let stack = rt.drop_item(player, iid(COIN), 4).expect("dropped");
    assert_eq!(rt.stack_size(stack), 4);
    assert_eq!(rt.inventory(player).stolen_count(iid(COIN)), 6);
    // Through a save, then picked up again: still stolen, no new theft.
    let snap = rt.snapshot();
    let (mut copy, _) = runtime_over(world());
    copy.restore(&snap);
    let back = copy.pick_up(stack, player).expect("again");
    assert_eq!((back.count, back.stolen, back.owner), (4, 4, None));
    assert_eq!(copy.inventory(player).stolen_count(iid(COIN)), 10);
}

#[test]
fn taking_marked_things_back_leaves_the_honest_ones_unmarked() {
    let (mut rt, _) = booted();
    let player = rt.player();
    let chest = iid(ROOM_CHEST);
    rt.fill_inventory(chest);
    let had = rt.item_count(chest, iid(COIN));
    rt.transfer_stolen(chest, player, iid(COIN), 10);
    rt.transfer(player, chest, iid(COIN), 10);
    assert_eq!(rt.item_count(chest, iid(COIN)), had);
    rt.add_item(player, iid(COIN), 5);
    // The marked ones are the last a take gets: all of the chest's.
    assert_eq!(rt.transfer_stolen(chest, player, iid(COIN), had), had);
    assert_eq!(rt.inventory(player).stolen_count(iid(COIN)), had);
}

#[test]
fn what_the_player_dropped_is_no_ones_where_it_lies() {
    let (mut rt, _) = booted();
    let player = rt.player();
    // An unowned potion dropped and taken again is not stolen; the
    // owned sword the player stole stays its owner's when dropped.
    let potion = iid(ROOM_POTION);
    rt.pick_up(potion, player);
    rt.drop_item(player, iid(POTION), 1);
    assert_eq!(rt.stolen_from(potion, player), None);
    rt.pick_up(iid(ROOM_SWORD), player);
    rt.drop_item(player, iid(SWORD), 1);
    assert!(rt.stolen_from(iid(ROOM_SWORD), player).is_some());
}

#[test]
fn a_script_giving_an_owned_reference_is_no_theft() {
    let (mut rt, _) = booted();
    let player = rt.player();
    call(
        &mut rt,
        obj(player, "Actor"),
        "AddItem",
        vec![
            val(iid(ROOM_SWORD), "ObjectReference"),
            Value::Int(1),
            Value::Bool(true),
        ],
    );
    assert!(rt.is_held(iid(ROOM_SWORD)));
    let inv = rt.inventory(player);
    assert_eq!(inv.items.get(&iid(SWORD)), Some(&1));
    assert_eq!(inv.stolen_count(iid(SWORD)), 0, "a script moved it");
}

#[test]
fn equipping_a_potion_drinks_it_and_marks_nothing() {
    let (mut rt, _) = booted();
    let player = rt.player();
    rt.add_item(player, iid(POTION), 2);
    call(
        &mut rt,
        obj(player, "Actor"),
        "EquipItem",
        vec![val(iid(POTION), "Potion")],
    );
    let inv = rt.inventory(player);
    assert_eq!(inv.items.get(&iid(POTION)), Some(&1), "one drunk");
    assert!(!inv.equipped.contains(&iid(POTION)));
}

#[test]
fn item_natives_fill_count_move_and_tell_the_container() {
    let (mut rt, log) = booted();
    let player = rt.player();
    let chest = || obj(iid(ROOM_CHEST), "ObjectReference");
    let n = call(
        &mut rt,
        chest(),
        "GetItemCount",
        vec![val(iid(COIN), "Form")],
    );
    assert!(matches!(n, Value::Int(25)), "filled on asking: {n:?}");
    traces(&mut rt);
    assert!(!rt.is_filled(iid(ROOM_CHEST)), "a read moves nothing in");
    let Value::Int(swords) = call(
        &mut rt,
        chest(),
        "GetItemCount",
        vec![val(iid(SWORD), "Form")],
    ) else {
        panic!("no count");
    };
    let swords = swords as u32;
    call(
        &mut rt,
        chest(),
        "AddItem",
        vec![val(iid(SWORD), "Form"), Value::Int(2), Value::Bool(false)],
    );
    assert_eq!(rt.item_count(iid(ROOM_CHEST), iid(SWORD)), swords + 2);
    assert_eq!(traces(&mut rt), ["added 2"]);
    // Out of the chest into the player's inventory.
    call(
        &mut rt,
        chest(),
        "RemoveItem",
        vec![
            val(iid(COIN), "Form"),
            Value::Int(10),
            Value::Bool(false),
            val(player, "ObjectReference"),
        ],
    );
    assert_eq!(rt.item_count(player, iid(COIN)), 10);
    assert_eq!(rt.item_count(iid(ROOM_CHEST), iid(COIN)), 15);
    assert_eq!(traces(&mut rt), ["removed 10"]);
    let notes = rt.take_item_notes();
    assert_eq!(notes.len(), 1);
    assert!(notes[0].added && notes[0].count == 10 && notes[0].form == iid(COIN));
    // A leveled list is rolled; a silent add says nothing.
    let me = || obj(player, "Actor");
    call(
        &mut rt,
        me(),
        "AddItem",
        vec![
            val(iid(LVL_COINS), "Form"),
            Value::Int(2),
            Value::Bool(true),
        ],
    );
    assert_eq!(rt.item_count(player, iid(COIN)), 20);
    assert!(rt.take_item_notes().is_empty());
    // Equip: given when missing, marked, passed to the game.
    call(
        &mut rt,
        me(),
        "EquipItem",
        vec![
            val(iid(CUIRASS), "Form"),
            Value::Bool(false),
            Value::Bool(false),
        ],
    );
    assert!(rt.inventory(player).equipped.contains(&iid(CUIRASS)));
    assert_eq!(rt.take_equip_requests(), [(player, iid(CUIRASS), true)]);
    // `WornHasKeyword` and `WornApparelHasKeywordCount` lend the worn set
    // out of the inventory, and put it back.
    let worn_before = rt.inventory(player).equipped;
    for function in [682, 722] {
        let mut ctda = [0u8; 32];
        ctda[8..10].copy_from_slice(&u16::to_le_bytes(function));
        ctda[12..16].copy_from_slice(&1u32.to_le_bytes());
        let c = sky_records::condition::Condition::decode(&ctda).expect("ctda");
        let c = sky_conditions::Cond::resolve(&c, |_| Some(iid(COIN)));
        assert!(rt.conditions_pass(player, &[c]), "function {function}");
        assert_eq!(rt.inventory(player).equipped, worn_before);
    }
    let worn = call(
        &mut rt,
        me(),
        "GetEquippedArmorInSlot",
        vec![Value::Int(32)],
    );
    assert_eq!(target(&worn), Some(iid(CUIRASS)));
    // Dropped: a reference comes back.
    let dropped = call(
        &mut rt,
        me(),
        "DropObject",
        vec![val(iid(COIN), "Form"), Value::Int(3)],
    );
    assert!(matches!(dropped, Value::Object(_)), "{dropped:?}");
    assert_eq!(rt.item_count(player, iid(COIN)), 17);
    let placed = call(
        &mut rt,
        chest(),
        "PlaceAtMe",
        vec![
            val(iid(POTION), "Form"),
            Value::Int(4),
            Value::Bool(false),
            Value::Bool(false),
        ],
    );
    let r = target(&placed).expect("placed");
    assert_eq!(rt.stack_size(r), 4);
    assert_eq!(rt.placement(r).map(|p| p.position), Some(CHEST_AT));
    assert_eq!(summarize_errors(&log), 0, "{}", log.text());
}

fn target(v: &Value) -> Option<GlobalFormId> {
    match v {
        Value::Object(o) => match sky_runtime::handle_target(o.handle) {
            sky_runtime::Target::Form(id) => Some(id),
            _ => None,
        },
        _ => None,
    }
}

fn summarize_errors(log: &MemoryLog) -> usize {
    sky_runtime::summarize_log(&log.entries()).errors
}

#[test]
fn inventory_filters_keep_events_away() {
    let (mut rt, _) = booted();
    let chest = || obj(iid(ROOM_CHEST), "ChestScript");
    call(
        &mut rt,
        chest(),
        "AddInventoryEventFilter",
        vec![val(iid(SWORD), "Form")],
    );
    rt.fill_inventory(iid(ROOM_CHEST));
    traces(&mut rt);
    rt.add_item(iid(ROOM_CHEST), iid(BOOK), 1);
    rt.add_item(iid(ROOM_CHEST), iid(SWORD), 3);
    rt.run_ops(1_000_000);
    assert_eq!(traces(&mut rt), ["added 3"], "the book is filtered out");
}

/// `GetEquippedWeapon` and `GetEquippedItemType` by hand (#103): the
/// player's from its inventory's hands, an NPC's from what the game says
/// it holds; a torch and an empty hand.
#[test]
fn equipped_weapons_and_item_types_by_hand() {
    use sky_runtime::inventory::{HAND_LEFT, HAND_RIGHT};
    let (mut rt, log) = booted();
    let player = rt.player();
    let me = || obj(player, "Actor");
    let weapon = |rt: &mut Runtime, this: ObjRef, left: bool| {
        target(&call(
            rt,
            this,
            "GetEquippedWeapon",
            vec![Value::Bool(left)],
        ))
    };
    let kind = |rt: &mut Runtime, this: ObjRef, hand: i32| match call(
        rt,
        this,
        "GetEquippedItemType",
        vec![Value::Int(hand)],
    ) {
        Value::Int(k) => k,
        v => panic!("{v:?}"),
    };
    assert_eq!(weapon(&mut rt, me(), false), None);
    assert_eq!((kind(&mut rt, me(), 0), kind(&mut rt, me(), 1)), (0, 0));
    rt.add_item(player, iid(SWORD), 2);
    assert!(rt.set_hand(player, HAND_RIGHT, Some(iid(SWORD))));
    assert_eq!(weapon(&mut rt, me(), false), Some(iid(SWORD)));
    assert_eq!(weapon(&mut rt, me(), true), None, "nothing in the left");
    assert!(rt.set_hand(player, HAND_LEFT, Some(iid(SWORD))));
    assert_eq!(weapon(&mut rt, me(), true), Some(iid(SWORD)));
    assert_eq!((kind(&mut rt, me(), 0), kind(&mut rt, me(), 1)), (1, 1));
    // A torch in the left hand: type 11, no weapon there.
    rt.add_item(player, iid(TORCH), 1);
    assert!(rt.set_hand(player, HAND_LEFT, Some(iid(TORCH))));
    assert_eq!(weapon(&mut rt, me(), true), None);
    assert_eq!(kind(&mut rt, me(), 0), 11);
    // An NPC: what the game equipped it with.
    let npc = || obj(iid(ROOM_NPC), "Actor");
    assert_eq!(weapon(&mut rt, npc(), false), None);
    rt.set_held(iid(ROOM_NPC), [Some(iid(SWORD)), Some(iid(SWORD))]);
    assert_eq!(weapon(&mut rt, npc(), true), Some(iid(SWORD)));
    assert_eq!(kind(&mut rt, npc(), 1), 1);
    assert_eq!(summarize_errors(&log), 0, "{}", log.text());
}

/// A menu that pauses the game holds the waits, not the events it raises:
/// what a script does with an item taken or given runs while it is up.
#[test]
fn the_events_a_menu_raises_run_while_it_is_up() {
    let (mut rt, _) = booted();
    rt.advance_time(std::time::Duration::ZERO, true, 0.0);
    assert!(rt.menu_mode());
    rt.add_item(iid(ROOM_CHEST), iid(SWORD), 3);
    rt.run_ops(1_000_000);
    assert_eq!(traces(&mut rt), ["added 3"]);
}

/// A favourite ends with the last of what it marks; the rest of a stack
/// keeps it, and another holder's items are no business of the player's.
#[test]
fn a_favourite_is_forgotten_with_the_last_of_its_item() {
    let (mut rt, _) = booted();
    let player = rt.player();
    let chest = iid(ROOM_CHEST);
    rt.add_item(player, iid(POTION), 2);
    rt.add_item(player, iid(SWORD), 1);
    rt.add_item(chest, iid(POTION), 1);
    assert!(rt.toggle_favorite(iid(POTION)));
    assert!(rt.toggle_favorite(iid(SWORD)));
    assert!(rt.assign_hotkey(iid(POTION), 0));
    assert_eq!(rt.remove_item(chest, iid(POTION), 1), 1);
    assert_eq!(rt.remove_item(player, iid(POTION), 1), 1);
    assert_eq!(rt.hotkey_form(0), Some(iid(POTION)), "one is left");
    // Stored (or sold) away: the mark and the key go.
    assert_eq!(rt.transfer(player, chest, iid(POTION), 1), 1);
    assert!(!rt.is_favorite(iid(POTION)));
    assert_eq!(rt.hotkey_form(0), None);
    // Dropped, and picked up again: not a favourite any more.
    let dropped = rt.drop_item(player, iid(SWORD), 1).expect("dropped");
    assert!(!rt.is_favorite(iid(SWORD)));
    assert!(rt.pick_up(dropped, player).is_some());
    assert!(!rt.is_favorite(iid(SWORD)));
}

/// Keys: one favourite each, given again it is taken away, and a save's
/// restore keeps them.
#[test]
fn hotkeys_move_and_clear_and_are_restored() {
    let (mut rt, _) = booted();
    let (a, b) = (iid(POTION), iid(SWORD));
    assert!(!rt.assign_hotkey(a, 0), "not a favourite");
    rt.toggle_favorite(a);
    rt.toggle_favorite(b);
    assert!(!rt.assign_hotkey(a, 8));
    assert!(rt.assign_hotkey(a, 3));
    assert!(rt.assign_hotkey(b, 3), "taken from the first");
    assert_eq!(rt.hotkey_form(3), Some(b));
    assert!(
        rt.favorites()
            .iter()
            .any(|f| f.form == a && f.hotkey.is_none())
    );
    assert!(rt.assign_hotkey(b, 3), "again: taken away");
    assert_eq!(rt.hotkey_form(3), None);
    assert!(rt.assign_hotkey(b, 7));
    let snap = rt.snapshot();
    rt.toggle_favorite(b);
    rt.restore(&snap);
    assert_eq!(rt.hotkey_form(7), Some(b));
    assert!(rt.is_favorite(a));
    // Unmarked: the key goes with it.
    assert!(!rt.toggle_favorite(b));
    assert_eq!(rt.hotkey_form(7), None);
}

/// `RemoveSpell` ends the spell's favourite with it.
#[test]
fn a_favourite_spell_is_forgotten_when_a_script_removes_it() {
    let (mut rt, _) = booted();
    let player = rt.player();
    let spell = |rt: &mut Runtime, name| {
        let arg = vec![val(iid(FLAMES), "Spell")];
        call(rt, obj(player, "Actor"), name, arg)
    };
    assert!(matches!(spell(&mut rt, "AddSpell"), Value::Bool(true)));
    assert!(rt.toggle_favorite(iid(FLAMES)));
    assert!(rt.assign_hotkey(iid(FLAMES), 0));
    assert!(matches!(spell(&mut rt, "RemoveSpell"), Value::Bool(true)));
    assert!(!rt.is_favorite(iid(FLAMES)));
    assert_eq!(rt.hotkey_form(0), None);
}

#[test]
fn a_dropped_item_lies_in_the_players_cell() {
    let (mut rt, _) = booted();
    let player = rt.player();
    let elsewhere = iid(0xEEE);
    rt.pick_up(iid(ROOM_POTION), player);
    rt.set_player_cell(Some(elsewhere));
    let dropped = rt.drop_item(player, iid(POTION), 1).expect("dropped");
    assert_eq!(rt.parent_cell(dropped), Some(elsewhere));
}

/// What lies loose is what was dropped or made at play and is not held:
/// the cells' own items are not, a dropped one is until taken again, and
/// a save keeps it so.
#[test]
fn a_dropped_item_lies_loose_until_it_is_taken() {
    let (mut rt, _) = booted();
    let player = rt.player();
    assert!(rt.loose_items().is_empty());
    let potion = iid(ROOM_POTION);
    let cell = rt.parent_cell(potion).expect("cell");
    rt.set_player_cell(Some(cell));
    rt.pick_up(potion, player);
    assert_eq!(rt.loose_item(potion), None, "held");
    rt.drop_item(player, iid(POTION), 1);
    rt.pick_up(iid(ROOM_ARROWS), player);
    let stack = rt.drop_item(player, iid(ARROW), 5).expect("dropped");
    let made = rt.place_at(iid(SWORD), potion, 1).expect("made");
    let lying: Vec<_> = rt.loose_items().iter().map(|l| (l.id, l.cell)).collect();
    assert_eq!(lying, [(potion, cell), (stack, cell), (made, cell)]);

    let snap = rt.snapshot();
    let (mut copy, _) = runtime_over(world());
    copy.restore(&snap);
    assert_eq!(copy.loose_items(), rt.loose_items());

    rt.pick_up(stack, player);
    assert_eq!(rt.loose_item(stack), None, "taken");
    assert_eq!(rt.loose_items().len(), 2);
}

/// Anything but an actor made at play lies loose too, at the feet of a
/// player it was placed at or moved to (his position is his feet).
#[test]
fn what_is_placed_or_moved_to_the_player_stands_at_his_feet() {
    let (mut rt, _) = booted();
    rt.set_player_cell(Some(iid(ROOM)));
    let feet = [500.0, 0.0, 80.0];
    rt.set_player_placement(feet, [0.0, 0.0, 1.0]);
    let player = rt.player();
    let made = rt.place_at(iid(CHEST), player, 1).expect("made");
    assert_eq!(rt.placement(made).expect("there").position, feet);
    assert_eq!(rt.loose_item(made).map(|l| l.cell), Some(iid(ROOM)));
    // A new game's inventory of it, and both through a save.
    rt.fill_inventory(made);
    let (mut copy, _) = runtime_over(world());
    copy.restore(&rt.snapshot());
    assert_eq!(copy.loose_items(), rt.loose_items());
    assert_eq!(copy.inventory(made).items, rt.inventory(made).items);

    let arrows = obj(iid(ROOM_ARROWS), "ObjectReference");
    call(
        &mut rt,
        arrows,
        "MoveTo",
        vec![val(player, "ObjectReference")],
    );
    assert_eq!(
        rt.placement(iid(ROOM_ARROWS)).expect("there").position,
        feet
    );
}

/// An explosion placed goes off once, one placed disabled when it is
/// enabled; none is saved, and only the newest are kept.
#[test]
fn a_placed_explosion_goes_off_once_and_is_not_saved() {
    let (mut rt, _) = booted();
    let chest = iid(ROOM_CHEST);
    let boom = rt.place_at(iid(BOOM), chest, 1).expect("made");
    assert_eq!(rt.loose_item(boom), None, "no object");
    let gone = rt.take_blasts();
    assert_eq!(gone.len(), 1);
    assert_eq!((gone[0].base, gone[0].cell), (iid(BOOM), iid(ROOM)));
    assert_eq!(gone[0].position, CHEST_AT);
    assert!(rt.take_blasts().is_empty(), "once");

    let args = vec![val(iid(BOOM), "Form"), Value::Int(1)];
    let args = [args, vec![Value::Bool(false), Value::Bool(true)]].concat();
    let this = obj(chest, "ObjectReference");
    let Value::Object(late) = call(&mut rt, this, "PlaceAtMe", args) else {
        panic!("nothing placed");
    };
    assert!(rt.take_blasts().is_empty(), "disabled");
    call(&mut rt, late, "Enable", Vec::new());
    assert_eq!(rt.take_blasts().len(), 1);

    let (mut copy, _) = runtime_over(world());
    copy.restore(&rt.snapshot());
    assert_eq!(copy.base_of(boom), None);
    assert!(copy.take_blasts().is_empty());

    for _ in 0..200 {
        rt.place_at(iid(BOOM), chest, 1);
    }
    assert_eq!(rt.base_of(boom), None, "the oldest are gone");
    assert_eq!(rt.take_blasts().len(), 64);
}

/// CK wiki "RemoveAllItems - ObjectReference": what is moved keeps its
/// ownership (here the stolen mark) only with `abKeepOwnership`.
#[test]
fn remove_all_items_drops_ownership_unless_told_to_keep_it() {
    for (keep, stolen) in [(None, 0), (Some(false), 0), (Some(true), 1)] {
        let (mut rt, _) = booted();
        let (player, chest) = (rt.player(), iid(ROOM_CHEST));
        rt.add_item(chest, iid(SWORD), 1);
        rt.transfer_stolen(chest, player, iid(SWORD), 1);
        assert_eq!(rt.inventory(player).stolen_count(iid(SWORD)), 1);
        let mut args = vec![val(chest, "ObjectReference")];
        args.extend(keep.map(Value::Bool));
        call(&mut rt, obj(player, "Actor"), "RemoveAllItems", args);
        let inv = rt.inventory(chest);
        assert_eq!(inv.items.get(&iid(SWORD)), Some(&2), "{keep:?}");
        assert_eq!(inv.stolen_count(iid(SWORD)), stolen, "{keep:?}");
    }
}

#[test]
fn a_harvest_gives_once_stays_saved_and_an_owned_one_is_theft() {
    let (mut rt, _) = booted();
    let (me, bush) = (rt.player(), iid(ROOM_BUSH));
    let got = rt.harvest(bush, me, 0).expect("a plant");
    assert_eq!(got.items, [(iid(APPLE), 1)]);
    assert_eq!(got.owner, Some(iid(NPC)));
    assert_eq!(rt.item_count(me, iid(APPLE)), 1);
    assert_eq!(rt.peek_inventory(me).stolen.get(&iid(APPLE)), Some(&1));
    assert_eq!(rt.query_stat("Items Stolen"), 1);
    assert_eq!(rt.harvest(bush, me, 0), None, "nothing left");
    assert_eq!(rt.harvested_look(bush), Some(false), "a FLOR");
    // Nothing else is a plant.
    assert_eq!(rt.harvest(iid(ROOM_SWORD), me, 0), None);
    assert!(!rt.is_harvested(iid(ROOM_SWORD)));

    // A save brings it back, also over a game where it is not harvested.
    let saved = rt.snapshot();
    let (mut other, _) = booted();
    other.restore(&saved);
    assert!(other.is_harvested(bush));
    // So does a script's `Reset` of it.
    let at = obj(bush, "ObjectReference");
    common::call(&mut other, at, "Reset", vec![Value::None]);
    assert!(!other.is_harvested(bush), "reset");
    other.restore(&saved);
    // And a game loaded over takes a harvest back.
    other.restore(&booted().0.snapshot());
    assert!(!other.is_harvested(bush));
}

#[test]
fn a_harvest_rolls_leveled_lists_and_the_seasons_chance() {
    let (mut rt, _) = booted();
    let me = rt.player();
    // Four chances of 0 are no chance rule; a list is rolled.
    let got = rt.harvest(iid(ROOM_PURSE), me, 2).expect("a purse");
    assert_eq!(got.items, [(iid(COIN), 5)]);
    assert_eq!(got.owner, None);
    // 0 in spring: harvested, with nothing.
    let bush = iid(ROOM_WINTER_BUSH);
    let got = rt.harvest(bush, me, 0).expect("a plant");
    assert_eq!(got.items, []);
    assert!(rt.is_harvested(bush));
}

/// Green Thumb sets the count to 2, with no condition: two apples, and
/// a purse's coins as they were rolled.
#[test]
fn a_harvest_perk_doubles_the_ingredient_and_leaves_a_purse_alone() {
    let harvested = sky_records::perk::entry_point::MOD_INGREDIENTS_HARVESTED;
    let set_two = px::entry(harvested, px::FN_SET, 0, 2.0, &[]);
    let perk = px::perk(0x0100_0800, "GreenThumbTest", true, &[set_two]);
    let mut plugin = tes4(0, 0, &["Items.esm"], None);
    plugin.extend(group(*b"PERK", 0, &perk));
    let (mut rt, _) = runtime_over(common::world_of(vec![
        ("Items.esm", items_plugin_with(&[])),
        ("Thumb.esp", plugin),
    ]));
    let me = rt.player();
    assert!(rt.add_perk(me, GlobalFormId::new(1, 0x800)));
    let got = rt.harvest(iid(ROOM_BUSH), me, 0).expect("a plant");
    assert_eq!(got.items, [(iid(APPLE), 2)]);
    let got = rt.harvest(iid(ROOM_PURSE), me, 0).expect("a purse");
    assert_eq!(got.items, [(iid(COIN), 5)]);
}
